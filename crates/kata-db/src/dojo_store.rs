//! `fjall`-backed dojo problem repository (avoids 40k loose `.dojo.json` files).

use kata_core::{DojoProblem, DojoTopic, SrsCard};

use crate::dedup::canonical_dojo_hash;
use crate::error::{DbError, DbResult};
use crate::schema::{
    DojoPackMeta, SYS_DOJO_PACK, SYS_DOJO_TOPIC_IDX, StoredDojoProblem, dojo_dedup_key,
    dojo_item_key, dojo_pack_key, dojo_topic_key,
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

    pub fn update_dojo_srs(&self, dojo_id: u64, srs: SrsCard) -> DbResult<()> {
        let _g = self.lock_write();
        let mut item = self
            .get_dojo_problem(dojo_id)?
            .ok_or_else(|| DbError::NotFound(format!("dojo problem {dojo_id}")))?;
        item.problem.srs = srs;
        self.ks_sys
            .insert(dojo_item_key(dojo_id), postcard::to_allocvec(&item)?)?;
        Ok(())
    }
}
