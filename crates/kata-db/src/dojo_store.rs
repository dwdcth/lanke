//! `fjall`-backed dojo problem repository (avoids 40k loose `.dojo.json` files).

use kata_core::{DojoProblem, DojoTopic, SrsCard};

use crate::dedup::canonical_dojo_hash;
use crate::error::{DbError, DbResult};
use crate::schema::{
    DojoPackMeta, SYS_DOJO_DUE_IDX, SYS_DOJO_ITEM, SYS_DOJO_PACK, SYS_DOJO_TOPIC_IDX,
    StoredDojoProblem, dojo_dedup_key, dojo_due_key, dojo_due_range, dojo_item_key,
    dojo_pack_key, dojo_topic_key,
};
use crate::store::GoDatabase;

pub fn topic_to_code(t: DojoTopic) -> u8 {
    match t {
        DojoTopic::Classroom => 0,
        DojoTopic::LifeDeath => 1,
        DojoTopic::Tesuji => 2,
        DojoTopic::Endgame => 3,
        DojoTopic::Ko => 4,
        DojoTopic::FromMistake => 5,
    }
}

impl GoDatabase {
    pub fn create_or_get_dojo_pack(&self, name: &str, ai_judge_only: bool) -> DbResult<u32> {
        let _g = self.lock_write();
        let trimmed = name.trim();
        for guard in self.ks_sys.prefix([SYS_DOJO_PACK]) {
            let (_k, v) = guard.into_inner()?;
            let pm: DojoPackMeta = postcard::from_bytes(&v)?;
            if pm.name == trimmed {
                return Ok(pm.id);
            }
        }
        let id = self.alloc_dojo_pack_id();
        let meta = DojoPackMeta {
            id,
            name: trimmed.to_string(),
            problem_count: 0,
            ai_judge_only,
        };
        let mut batch = self.db.batch();
        batch.insert(&self.ks_sys, dojo_pack_key(id), postcard::to_allocvec(&meta)?);
        self.save_dojo_counters(&mut batch);
        batch.commit()?;
        Ok(id)
    }

    pub fn list_dojo_packs(&self) -> DbResult<Vec<DojoPackMeta>> {
        let mut out: Vec<DojoPackMeta> = Vec::new();
        for guard in self.ks_sys.prefix([SYS_DOJO_PACK]) {
            let (_k, v) = guard.into_inner()?;
            out.push(postcard::from_bytes(&v)?);
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    /// Insert a dojo problem with D4 position deduplication. Returns `Ok(None)`
    /// if an identical problem position already exists.
    pub fn ingest_dojo_problem(
        &self,
        pack_id: u32,
        problem: DojoProblem,
        ai_judge_only: bool,
    ) -> DbResult<Option<u64>> {
        let mut res = self.ingest_dojo_batch(pack_id, vec![(problem, ai_judge_only)])?;
        Ok(res.pop().flatten())
    }

    /// Insert a batch of dojo problems atomically in a single `WriteBatch`.
    pub fn ingest_dojo_batch(
        &self,
        pack_id: u32,
        items: Vec<(DojoProblem, bool)>,
    ) -> DbResult<Vec<Option<u64>>> {
        use std::collections::HashSet;
        use std::sync::atomic::Ordering;
        let _g = self.lock_write();
        let mut batch = self.db.batch();
        let mut pending_hashes: HashSet<[u8; 32]> = HashSet::new();
        let mut out = Vec::with_capacity(items.len());
        let mut inserted = 0u64;

        for (problem, ai_judge_only) in items {
            let hash = canonical_dojo_hash(&problem);
            if pending_hashes.contains(&hash)
                || self.ks_sys.get(dojo_dedup_key(&hash))?.is_some()
            {
                out.push(None);
                continue;
            }
            let dojo_id = self.alloc_dojo_id();
            let topic = topic_to_code(problem.topic);
            let next_due_ms = problem.srs.next_due_ms;
            let mut due_val = [0u8; 5];
            due_val[0] = topic;
            due_val[1..5].copy_from_slice(&pack_id.to_be_bytes());
            let stored = StoredDojoProblem {
                dojo_id,
                pack_id,
                topic,
                ai_judge_only,
                canonical_hash: hash,
                problem,
            };
            batch.insert(
                &self.ks_sys,
                dojo_item_key(dojo_id),
                postcard::to_allocvec(&stored)?,
            );
            batch.insert(&self.ks_sys, dojo_topic_key(topic, pack_id, dojo_id), []);
            batch.insert(&self.ks_sys, dojo_due_key(next_due_ms, dojo_id), due_val);
            batch.insert(&self.ks_sys, dojo_dedup_key(&hash), dojo_id.to_be_bytes());
            pending_hashes.insert(hash);
            out.push(Some(dojo_id));
            inserted += 1;
        }
        if inserted > 0 {
            if let Some(v) = self.ks_sys.get(dojo_pack_key(pack_id))? {
                let mut pm: DojoPackMeta = postcard::from_bytes(&v)?;
                pm.problem_count = pm.problem_count.saturating_add(inserted);
                batch.insert(&self.ks_sys, dojo_pack_key(pack_id), postcard::to_allocvec(&pm)?);
            }
            let next_total = self.stat_total_dojo.load(Ordering::SeqCst).saturating_add(inserted);
            batch.insert(
                &self.ks_sys,
                crate::schema::sys_meta_key("stat_total_dojo"),
                next_total.to_be_bytes(),
            );
            self.save_dojo_counters(&mut batch);
            batch.commit()?;
            self.stat_total_dojo.store(next_total, Ordering::SeqCst);
        }
        Ok(out)
    }

    pub fn get_dojo_problem(&self, dojo_id: u64) -> DbResult<Option<StoredDojoProblem>> {
        match self.ks_sys.get(dojo_item_key(dojo_id))? {
            Some(v) => Ok(Some(postcard::from_bytes(&v)?)),
            None => Ok(None),
        }
    }

    pub fn list_dojo_problems(
        &self,
        topic: Option<DojoTopic>,
        pack_id: Option<u32>,
        offset: usize,
        limit: usize,
    ) -> DbResult<Vec<StoredDojoProblem>> {
        let cap = if limit == 0 { 100 } else { limit };
        let prefix: Vec<u8> = match (topic, pack_id) {
            (Some(t), Some(pid)) => {
                let mut p = Vec::with_capacity(6);
                p.push(SYS_DOJO_TOPIC_IDX);
                p.push(topic_to_code(t));
                p.extend_from_slice(&pid.to_be_bytes());
                p
            }
            (Some(t), None) => vec![SYS_DOJO_TOPIC_IDX, topic_to_code(t)],
            (None, _) => vec![SYS_DOJO_TOPIC_IDX],
        };
        let mut out: Vec<StoredDojoProblem> = Vec::new();
        let mut skipped = 0usize;
        for guard in self.ks_sys.prefix(&prefix) {
            let (k, _v) = guard.into_inner()?;
            if k.len() != 14 {
                continue;
            }
            if let Some(pid) = pack_id {
                let mut pb = [0u8; 4];
                pb.copy_from_slice(&k[2..6]);
                if u32::from_be_bytes(pb) != pid {
                    continue;
                }
            }
            if skipped < offset {
                skipped += 1;
                continue;
            }
            let mut db_id = [0u8; 8];
            db_id.copy_from_slice(&k[6..14]);
            if let Some(item) = self.get_dojo_problem(u64::from_be_bytes(db_id))? {
                out.push(item);
                if out.len() >= cap {
                    break;
                }
            }
        }
        Ok(out)
    }

    /// Return up to `max_ids` matching dojo problem IDs for batch selection across pages.
    pub fn list_matching_dojo_ids(
        &self,
        pack_id: Option<u32>,
        topic: Option<DojoTopic>,
        max_ids: usize,
    ) -> DbResult<Vec<u64>> {
        let cap = if max_ids == 0 { 10_000 } else { max_ids };
        let prefix: Vec<u8> = match (topic, pack_id) {
            (Some(t), Some(pid)) => {
                let mut p = Vec::with_capacity(6);
                p.push(SYS_DOJO_TOPIC_IDX);
                p.push(topic_to_code(t));
                p.extend_from_slice(&pid.to_be_bytes());
                p
            }
            (Some(t), None) => vec![SYS_DOJO_TOPIC_IDX, topic_to_code(t)],
            (None, _) => vec![SYS_DOJO_TOPIC_IDX],
        };
        let mut ids = Vec::new();
        for guard in self.ks_sys.prefix(&prefix) {
            let (k, _v) = guard.into_inner()?;
            if k.len() != 14 {
                continue;
            }
            if let Some(pid) = pack_id {
                let mut pb = [0u8; 4];
                pb.copy_from_slice(&k[2..6]);
                if u32::from_be_bytes(pb) != pid {
                    continue;
                }
            }
            let mut db_id = [0u8; 8];
            db_id.copy_from_slice(&k[6..14]);
            ids.push(u64::from_be_bytes(db_id));
            if ids.len() >= cap {
                break;
            }
        }
        Ok(ids)
    }

    pub fn update_dojo_srs(&self, dojo_id: u64, srs: SrsCard) -> DbResult<()> {
        let _g = self.lock_write();
        let mut item = self
            .get_dojo_problem(dojo_id)?
            .ok_or_else(|| DbError::NotFound(format!("dojo problem {dojo_id}")))?;
        let old_due = item.problem.srs.next_due_ms;
        let new_due = srs.next_due_ms;
        let mut due_val = [0u8; 5];
        due_val[0] = item.topic;
        due_val[1..5].copy_from_slice(&item.pack_id.to_be_bytes());
        item.problem.srs = srs;
        let mut batch = self.db.batch();
        if old_due != new_due {
            batch.remove(&self.ks_sys, dojo_due_key(old_due, dojo_id));
        }
        batch.insert(&self.ks_sys, dojo_due_key(new_due, dojo_id), due_val);
        batch.insert(
            &self.ks_sys,
            dojo_item_key(dojo_id),
            postcard::to_allocvec(&item)?,
        );
        batch.commit()?;
        Ok(())
    }

    /// Ensure the `SYS_DOJO_DUE_IDX` secondary index is populated for legacy DBs
    /// created before Phase 5 review fixes.
    pub fn ensure_dojo_due_index(&self) -> DbResult<()> {
        use std::sync::atomic::Ordering;
        if self.stat_total_dojo.load(Ordering::SeqCst) == 0
            || self.ks_sys.prefix([SYS_DOJO_DUE_IDX]).next().is_some()
        {
            return Ok(());
        }
        let _g = self.lock_write();
        if self.ks_sys.prefix([SYS_DOJO_DUE_IDX]).next().is_some() {
            return Ok(());
        }
        let mut batch = self.db.batch();
        let mut pending = 0usize;
        for guard in self.ks_sys.prefix([SYS_DOJO_ITEM]) {
            let (k, v) = guard.into_inner()?;
            if k.len() != 9 {
                continue;
            }
            let Ok(item) = postcard::from_bytes::<StoredDojoProblem>(&v) else {
                continue;
            };
            let mut due_val = [0u8; 5];
            due_val[0] = item.topic;
            due_val[1..5].copy_from_slice(&item.pack_id.to_be_bytes());
            batch.insert(
                &self.ks_sys,
                dojo_due_key(item.problem.srs.next_due_ms, item.dojo_id),
                due_val,
            );
            pending += 1;
            if pending >= 2_000 {
                batch.commit()?;
                batch = self.db.batch();
                pending = 0;
            }
        }
        if pending > 0 {
            batch.commit()?;
        }
        Ok(())
    }

    /// Count dojo problems matching optional topic and pack filters.
    /// `(None, None)` and `(None, Some(pack))` are O(1) counter/meta reads.
    pub fn count_dojo_problems(
        &self,
        topic: Option<DojoTopic>,
        pack_id: Option<u32>,
    ) -> DbResult<usize> {
        use std::sync::atomic::Ordering;
        match (topic, pack_id) {
            (None, None) => return Ok(self.stat_total_dojo.load(Ordering::SeqCst) as usize),
            (None, Some(pid)) => {
                return match self.ks_sys.get(dojo_pack_key(pid))? {
                    Some(v) => {
                        let pm: DojoPackMeta = postcard::from_bytes(&v)?;
                        Ok(pm.problem_count as usize)
                    }
                    None => Ok(0),
                };
            }
            (Some(_), _) => {}
        }
        let prefix: Vec<u8> = match (topic, pack_id) {
            (Some(t), Some(pid)) => {
                let mut p = Vec::with_capacity(6);
                p.push(SYS_DOJO_TOPIC_IDX);
                p.push(topic_to_code(t));
                p.extend_from_slice(&pid.to_be_bytes());
                p
            }
            (Some(t), None) => vec![SYS_DOJO_TOPIC_IDX, topic_to_code(t)],
            (None, _) => unreachable!(),
        };
        let mut count = 0usize;
        for guard in self.ks_sys.prefix(&prefix) {
            let (k, _) = guard.into_inner()?;
            if k.len() != 14 {
                continue;
            }
            count += 1;
        }
        Ok(count)
    }

    /// Return due SRS dojo problems matching optional filters using the
    /// `SYS_DOJO_DUE_IDX` secondary index (no silent `10_000` scan truncation).
    pub fn list_due_dojo_problems(
        &self,
        now_ms: u64,
        topic: Option<DojoTopic>,
        pack_id: Option<u32>,
        limit: usize,
    ) -> DbResult<Vec<StoredDojoProblem>> {
        self.ensure_dojo_due_index()?;
        let cap = if limit == 0 { 50 } else { limit };
        let topic_filter = topic.map(topic_to_code);
        let (start, end) = dojo_due_range(now_ms);
        let mut out = Vec::new();
        for guard in self.ks_sys.range(start..=end) {
            let (k, v) = guard.into_inner()?;
            if k.len() != 17 || v.len() != 5 {
                continue;
            }
            if let Some(tc) = topic_filter
                && v[0] != tc
            {
                continue;
            }
            if let Some(pid) = pack_id {
                let mut pb = [0u8; 4];
                pb.copy_from_slice(&v[1..5]);
                if u32::from_be_bytes(pb) != pid {
                    continue;
                }
            }
            let mut db_id = [0u8; 8];
            db_id.copy_from_slice(&k[9..17]);
            if let Some(item) = self.get_dojo_problem(u64::from_be_bytes(db_id))?
                && item.problem.srs.is_due(now_ms)
            {
                out.push(item);
                if out.len() >= cap {
                    break;
                }
            }
        }
        Ok(out)
    }

    /// Sample calibrated dojo problems with non-empty solution trees and
    /// parseable rank labels closest to `target_kyu` (for adaptive Mode A exams).
    pub fn sample_calibrated_dojo_problems(
        &self,
        target_kyu: f64,
        topic: Option<DojoTopic>,
        exclude_ids: &std::collections::HashSet<u64>,
        limit: usize,
    ) -> DbResult<Vec<(u64, f64, StoredDojoProblem)>> {
        const MAX_SCAN: usize = 8_000;
        let cap = if limit == 0 { 5 } else { limit };
        let mut cands: Vec<(f64, u64, f64, StoredDojoProblem)> = Vec::new();
        for (scanned, guard) in self.ks_sys.prefix([SYS_DOJO_ITEM]).enumerate() {
            if scanned >= MAX_SCAN {
                break;
            }
            let (k, v) = guard.into_inner()?;
            if k.len() != 9 {
                continue;
            }
            let mut id_b = [0u8; 8];
            id_b.copy_from_slice(&k[1..9]);
            let dojo_id = u64::from_be_bytes(id_b);
            if exclude_ids.contains(&dojo_id) {
                continue;
            }
            let Ok(stored) = postcard::from_bytes::<StoredDojoProblem>(&v) else {
                continue;
            };
            if let Some(t) = topic
                && stored.problem.topic != t
            {
                continue;
            }
            if stored.problem.solution_tree_sgf.trim().is_empty() {
                continue;
            }
            let Some(kyu) = kata_core::parse_rank_label_to_kyu(&stored.problem.rank_label) else {
                continue;
            };
            cands.push(((kyu - target_kyu).abs(), dojo_id, kyu, stored));
        }
        cands.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        cands.truncate(cap);
        Ok(cands
            .into_iter()
            .map(|(_, id, kyu, st)| (id, kyu, st))
            .collect())
    }
}
