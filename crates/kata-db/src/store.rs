//! Core `fjall` 3.1.13 database handle, 7-keyspace layout, 4-tier atomic
//! deduplication/multi-edition ingestion, incremental counters, secondary trash
//! index, CRUD, and query engine.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};

use fjall::{
    Database, Keyspace, KeyspaceCreateOptions, KvSeparationOptions, OwnedWriteBatch, PersistMode,
};
use kata_core::GameTree;

use crate::dedup::{
    GameFingerprints, compute_fingerprints, extract_setup_and_mainline, is_mainline_prefix_d4,
};
use crate::error::{DbError, DbResult};
use crate::schema::{
    CollectionKind, CollectionMeta, DB_SCHEMA_VERSION, DEDUP_CANONICAL, DEDUP_PREFIX60, DEDUP_RAW,
    DbStats, EXT_AI_EVAL, EXT_COACH, EXT_TRANSLATION, EditionSummary, FLAG_AI_ANALYZED,
    FLAG_HAS_COACH, FLAG_HAS_COMMENTS, FLAG_HAS_I18N, FLAG_HAS_VARIATIONS, FLAG_IS_HANDICAP,
    FLAG_TRASHED, GameEdition, GameListItem, GameMeta, GameQuery, GameResultCode, GameSource,
    IN_MEMORY_SUMMARY_CAP, KS_DEDUP_IDX, KS_GAMES_EXT, KS_GAMES_META, KS_GAMES_SGF,
    KS_PLAYER_GAMES, KS_PLAYERS, KS_SYS_IDX, SYS_COLL_META, SYS_DATE_IDX, SYS_DOJO_ITEM,
    SYS_TRASH_IDX, UNKNOWN_PLAYER_ID, coll_member_key, coll_member_prefix, coll_meta_key,
    date_idx_key, dedup_key, edition_key, ext_key, ext_lang_key, game_key, now_unix_ms,
    parse_sgf_date, ruleset_to_code, sys_meta_key, trash_idx_key,
};

/// Parsed game prepared on a worker thread (e.g. via `rayon`) before atomic commit.
#[derive(Debug, Clone)]
pub struct PreparedGame {
    pub raw_file_hash: [u8; 32],
    pub normalized_sgf: Vec<u8>,
    pub fingerprints: GameFingerprints,
    pub pb_raw: String,
    pub pw_raw: String,
    pub br_raw: String,
    pub wr_raw: String,
    pub played_date: u32,
    pub event: String,
    pub game_name: String,
    pub board_x: u8,
    pub board_y: u8,
    pub komi_tenths: i16,
    pub handicap: u8,
    pub ruleset: u8,
    pub result: GameResultCode,
    pub result_raw: String,
    pub source: GameSource,
    pub source_label: String,
    pub coach_json: Option<Vec<u8>>,
    /// Mainline cache used only when prefix-60 collision check fires.
    pub setup_moves: Vec<kata_core::Move>,
    pub mainline_moves: Vec<kata_core::Move>,
}

impl PreparedGame {
    pub fn from_tree(
        tree: &GameTree,
        original_raw_bytes: &[u8],
        normalized_utf8_sgf: String,
        source: GameSource,
        source_label: String,
    ) -> Self {
        let root = tree.node(tree.root);
        let prop = |k: &str| root.get_property(k).unwrap_or_default().trim().to_string();
        let pb_raw = prop("PB");
        let pw_raw = prop("PW");
        let br_raw = prop("BR");
        let wr_raw = prop("WR");
        let event = prop("EV");
        let game_name = prop("GN");
        let result_raw = prop("RE");
        let result = GameResultCode::parse_sgf(&result_raw);
        let played_date = parse_sgf_date(&prop("DT"));
        let handicap = root
            .get_property("HA")
            .and_then(|s| s.trim().parse::<u8>().ok())
            .unwrap_or(0);
        let komi_tenths = (tree.komi * 10.0).round().clamp(-3000.0, 3000.0) as i16;
        let norm_bytes = normalized_utf8_sgf.into_bytes();
        let fingerprints = compute_fingerprints(tree, &norm_bytes);
        let raw_file_hash = *blake3::hash(original_raw_bytes).as_bytes();
        let (setup_moves, mainline_moves) = extract_setup_and_mainline(tree);
        Self {
            raw_file_hash,
            normalized_sgf: norm_bytes,
            fingerprints,
            pb_raw,
            pw_raw,
            br_raw,
            wr_raw,
            played_date,
            event,
            game_name,
            board_x: tree.board_size.x,
            board_y: tree.board_size.y,
            komi_tenths,
            handicap,
            ruleset: ruleset_to_code(&tree.ruleset),
            result,
            result_raw,
            source,
            source_label,
            coach_json: None,
            setup_moves,
            mainline_moves,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IngestOutcome {
    Inserted(u64),
    DedupRaw(u64),
    DedupMetaMerged(u64),
    NewEdition(u64, u16),
    UpgradedPartial(u64),
}

#[derive(Debug, Clone)]
struct SummaryRow {
    game_id: u64,
    board_x: u8,
    flags: u32,
    pb_lower: String,
    pw_lower: String,
    ev_lower: String,
    gn_lower: String,
    collections: Vec<u32>,
}

impl SummaryRow {
    fn from_meta(m: &GameMeta) -> Self {
        Self {
            game_id: m.game_id,
            board_x: m.board_x,
            flags: m.flags,
            pb_lower: m.pb_raw.to_lowercase(),
            pw_lower: m.pw_raw.to_lowercase(),
            ev_lower: m.event.to_lowercase(),
            gn_lower: m.game_name.to_lowercase(),
            collections: m.collections.clone(),
        }
    }

    fn matches(&self, q: &GameQuery, needle: &str) -> bool {
        let trashed = self.flags & FLAG_TRASHED != 0;
        if q.only_trashed {
            if !trashed {
                return false;
            }
        } else if !q.include_trashed && trashed {
            return false;
        }
        if q.only_commented && self.flags & FLAG_HAS_COMMENTS == 0 {
            return false;
        }
        if q.only_ai && self.flags & FLAG_AI_ANALYZED == 0 {
            return false;
        }
        if let Some(sz) = q.board_size
            && self.board_x != sz
        {
            return false;
        }
        if let Some(cid) = q.collection_id
            && !self.collections.contains(&cid)
        {
            return false;
        }
        needle.is_empty()
            || self.pb_lower.contains(needle)
            || self.pw_lower.contains(needle)
            || self.ev_lower.contains(needle)
            || self.gn_lower.contains(needle)
    }
}

pub struct GoDatabase {
    pub path: PathBuf,
    pub(crate) db: Database,
    pub(crate) ks_meta: Keyspace,
    pub(crate) ks_sgf: Keyspace,
    pub(crate) ks_ext: Keyspace,
    pub(crate) ks_dedup: Keyspace,
    pub(crate) ks_player_games: Keyspace,
    pub(crate) ks_players: Keyspace,
    pub(crate) ks_sys: Keyspace,
    next_game_id: AtomicU64,
    next_coll_id: AtomicU64,
    next_dojo_id: AtomicU64,
    next_dojo_pack_id: AtomicU64,
    // O(1) incremental stats counters (P0-2)
    stat_total_games: AtomicU64,
    stat_trashed_games: AtomicU64,
    stat_total_editions: AtomicU64,
    pub(crate) stat_total_dojo: AtomicU64,
    write_mu: Mutex<()>,
    /// Chronologically keyed compact summary index (enabled when <= 100,000 games).
    summaries: RwLock<Option<BTreeMap<(u32, u64), SummaryRow>>>,
    coll_cache: RwLock<HashMap<u32, CollectionMeta>>,
    /// Kept LAST so Rust drops `db` (flushing `fjall`) BEFORE releasing `.lanke.lock`.
    _lock: File,
}

impl std::fmt::Debug for GoDatabase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GoDatabase").field("path", &self.path).finish()
    }
}

impl GoDatabase {
    pub fn open(dir: impl AsRef<Path>) -> DbResult<Self> {
        let path = dir.as_ref().to_path_buf();
        std::fs::create_dir_all(&path)?;

        let lock_path = path.join(".lanke.lock");
        let lock_file = File::options()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)?;
        lock_file
            .try_lock()
            .map_err(|e| DbError::Locked(format!("{}: {e}", lock_path.display())))?;

        let db = Database::builder(&path)
            .cache_size(64 * 1024 * 1024)
            .open()?;

        let ks_meta = db.keyspace(KS_GAMES_META, KeyspaceCreateOptions::default)?;
        let ks_dedup = db.keyspace(KS_DEDUP_IDX, KeyspaceCreateOptions::default)?;
        let ks_player_games = db.keyspace(KS_PLAYER_GAMES, KeyspaceCreateOptions::default)?;
        let ks_players = db.keyspace(KS_PLAYERS, KeyspaceCreateOptions::default)?;
        let ks_sys = db.keyspace(KS_SYS_IDX, KeyspaceCreateOptions::default)?;

        let blob_opts = || {
            KeyspaceCreateOptions::default().with_kv_separation(Some(KvSeparationOptions::default()))
        };
        let ks_sgf = db.keyspace(KS_GAMES_SGF, blob_opts)?;
        let ks_ext = db.keyspace(KS_GAMES_EXT, blob_opts)?;

        let load_opt_u64 = |name: &str| -> DbResult<Option<u64>> {
            match ks_sys.get(sys_meta_key(name))? {
                Some(v) if v.len() == 8 => {
                    let mut buf = [0u8; 8];
                    buf.copy_from_slice(&v);
                    Ok(Some(u64::from_be_bytes(buf)))
                }
                Some(other) => Err(DbError::Invalid(format!(
                    "corrupt counter {name}: expected 8 bytes, got {}",
                    other.len()
                ))),
                None => Ok(None),
            }
        };

        if ks_sys.get(sys_meta_key("schema_version"))?.is_none() {
            ks_sys.insert(
                sys_meta_key("schema_version"),
                u64::from(DB_SCHEMA_VERSION).to_be_bytes(),
            )?;
        }
        let next_game_id = load_opt_u64("next_game_id")?.unwrap_or(1);
        let next_coll_id = load_opt_u64("next_coll_id")?.unwrap_or(1);
        let next_dojo_id = load_opt_u64("next_dojo_id")?.unwrap_or(1);
        let next_dojo_pack_id = load_opt_u64("next_dojo_pack_id")?.unwrap_or(1);

        let mut stat_total_games = load_opt_u64("stat_total_games")?;
        let mut stat_trashed_games = load_opt_u64("stat_trashed_games")?;
        let mut stat_total_editions = load_opt_u64("stat_total_editions")?;
        let stat_total_dojo = match load_opt_u64("stat_total_dojo")? {
            Some(v) => v,
            None => {
                let c = ks_sys.prefix([SYS_DOJO_ITEM]).count() as u64;
                ks_sys.insert(sys_meta_key("stat_total_dojo"), c.to_be_bytes())?;
                c
            }
        };

        // Load collection metadata cache.
        let mut coll_cache = HashMap::new();
        for guard in ks_sys.prefix([SYS_COLL_META]) {
            let (_k, v) = guard.into_inner()?;
            let cm: CollectionMeta = postcard::from_bytes(&v)?;
            coll_cache.insert(cm.id, cm);
        }

        // One-time backfill for older DBs missing incremental stats counters or trash index.
        let need_backfill = stat_total_games.is_none()
            || stat_trashed_games.is_none()
            || stat_total_editions.is_none();
        if need_backfill {
            let (mut tg, mut tr, mut te) = (0u64, 0u64, 0u64);
            let mut batch = db.batch();
            for guard in ks_meta.iter() {
                let (_k, v) = guard.into_inner()?;
                let meta: GameMeta = postcard::from_bytes(&v)?;
                tg += 1;
                te += u64::from(meta.edition_count);
                if meta.is_trashed() {
                    tr += 1;
                    batch.insert(&ks_sys, trash_idx_key(meta.played_date, meta.game_id), []);
                }
            }
            batch.insert(&ks_sys, sys_meta_key("stat_total_games"), tg.to_be_bytes());
            batch.insert(&ks_sys, sys_meta_key("stat_trashed_games"), tr.to_be_bytes());
            batch.insert(&ks_sys, sys_meta_key("stat_total_editions"), te.to_be_bytes());
            batch.commit()?;
            stat_total_games = Some(tg);
            stat_trashed_games = Some(tr);
            stat_total_editions = Some(te);
        }

        // Populate in-memory summary index when below IN_MEMORY_SUMMARY_CAP.
        let mut summaries_opt = None;
        if stat_total_games.unwrap_or(0) as usize <= IN_MEMORY_SUMMARY_CAP {
            let mut map = BTreeMap::new();
            let mut overflow = false;
            for guard in ks_meta.iter() {
                let (_k, v) = guard.into_inner()?;
                let meta: GameMeta = postcard::from_bytes(&v)?;
                map.insert((meta.played_date, meta.game_id), SummaryRow::from_meta(&meta));
                if map.len() > IN_MEMORY_SUMMARY_CAP {
                    overflow = true;
                    break;
                }
            }
            if !overflow {
                summaries_opt = Some(map);
            }
        }

        Ok(Self {
            path,
            db,
            ks_meta,
            ks_sgf,
            ks_ext,
            ks_dedup,
            ks_player_games,
            ks_players,
            ks_sys,
            next_game_id: AtomicU64::new(next_game_id),
            next_coll_id: AtomicU64::new(next_coll_id),
            next_dojo_id: AtomicU64::new(next_dojo_id),
            next_dojo_pack_id: AtomicU64::new(next_dojo_pack_id),
            stat_total_games: AtomicU64::new(stat_total_games.unwrap_or(0)),
            stat_trashed_games: AtomicU64::new(stat_trashed_games.unwrap_or(0)),
            stat_total_editions: AtomicU64::new(stat_total_editions.unwrap_or(0)),
            stat_total_dojo: AtomicU64::new(stat_total_dojo),
            write_mu: Mutex::new(()),
            summaries: RwLock::new(summaries_opt),
            coll_cache: RwLock::new(coll_cache),
            _lock: lock_file,
        })
    }

    pub fn persist(&self) -> DbResult<()> {
        self.db.persist(PersistMode::SyncAll)?;
        Ok(())
    }

    pub fn is_legacy_migrated(&self) -> bool {
        self.ks_sys
            .get(sys_meta_key("legacy_migrated"))
            .ok()
            .flatten()
            .is_some_and(|v| v.as_ref() == [1u8])
    }

    pub fn mark_legacy_migrated(&self) -> DbResult<()> {
        let _g = self.lock_write();
        self.ks_sys
            .insert(sys_meta_key("legacy_migrated"), [1u8])?;
        self.persist()
    }

    pub(crate) fn lock_write(&self) -> std::sync::MutexGuard<'_, ()> {
        self.write_mu.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn alloc_dojo_id(&self) -> u64 {
        self.next_dojo_id.fetch_add(1, Ordering::SeqCst)
    }

    pub(crate) fn alloc_dojo_pack_id(&self) -> u32 {
        self.next_dojo_pack_id.fetch_add(1, Ordering::SeqCst) as u32
    }

    pub(crate) fn save_dojo_counters(&self, batch: &mut OwnedWriteBatch) {
        batch.insert(
            &self.ks_sys,
            sys_meta_key("next_dojo_id"),
            self.next_dojo_id.load(Ordering::SeqCst).to_be_bytes(),
        );
        batch.insert(
            &self.ks_sys,
            sys_meta_key("next_dojo_pack_id"),
            self.next_dojo_pack_id.load(Ordering::SeqCst).to_be_bytes(),
        );
        batch.insert(
            &self.ks_sys,
            sys_meta_key("stat_total_dojo"),
            self.stat_total_dojo.load(Ordering::SeqCst).to_be_bytes(),
        );
    }

    fn save_game_counters(&self, batch: &mut OwnedWriteBatch) {
        batch.insert(
            &self.ks_sys,
            sys_meta_key("next_game_id"),
            self.next_game_id.load(Ordering::SeqCst).to_be_bytes(),
        );
        batch.insert(
            &self.ks_sys,
            sys_meta_key("next_coll_id"),
            self.next_coll_id.load(Ordering::SeqCst).to_be_bytes(),
        );
    }

    fn save_stats_delta(
        &self,
        batch: &mut OwnedWriteBatch,
        d_games: i64,
        d_trashed: i64,
        d_editions: i64,
    ) -> (u64, u64, u64) {
        let apply = |cur: u64, d: i64| -> u64 {
            if d >= 0 {
                cur.saturating_add(d as u64)
            } else {
                cur.saturating_sub((-d) as u64)
            }
        };
        let ng = apply(self.stat_total_games.load(Ordering::SeqCst), d_games);
        let nt = apply(self.stat_trashed_games.load(Ordering::SeqCst), d_trashed);
        let ne = apply(self.stat_total_editions.load(Ordering::SeqCst), d_editions);
        batch.insert(&self.ks_sys, sys_meta_key("stat_total_games"), ng.to_be_bytes());
        batch.insert(&self.ks_sys, sys_meta_key("stat_trashed_games"), nt.to_be_bytes());
        batch.insert(&self.ks_sys, sys_meta_key("stat_total_editions"), ne.to_be_bytes());
        (ng, nt, ne)
    }

    fn commit_stats(&self, vals: (u64, u64, u64)) {
        self.stat_total_games.store(vals.0, Ordering::SeqCst);
        self.stat_trashed_games.store(vals.1, Ordering::SeqCst);
        self.stat_total_editions.store(vals.2, Ordering::SeqCst);
    }

    // -----------------------------------------------------------------------
    // Collections / Books (post-commit cache update to prevent drift on error)
    // -----------------------------------------------------------------------

    pub fn create_or_get_collection(&self, name: &str, kind: CollectionKind) -> DbResult<u32> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(DbError::Invalid("collection name must not be empty".into()));
        }
        let _g = self.lock_write();
        {
            let cache = self.coll_cache.read().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = cache.values().find(|c| c.name == trimmed) {
                return Ok(existing.id);
            }
        }
        let id = self.next_coll_id.fetch_add(1, Ordering::SeqCst) as u32;
        let meta = CollectionMeta {
            id,
            name: trimmed.to_string(),
            kind,
            parent_id: None,
            game_count: 0,
        };
        let mut batch = self.db.batch();
        batch.insert(&self.ks_sys, coll_meta_key(id), postcard::to_allocvec(&meta)?);
        self.save_game_counters(&mut batch);
        batch.commit()?;
        self.coll_cache
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, meta);
        Ok(id)
    }

    pub fn list_collections(&self) -> Vec<CollectionMeta> {
        let mut out: Vec<CollectionMeta> = self
            .coll_cache
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        out
    }

    fn stage_collection_delta(
        &self,
        batch: &mut OwnedWriteBatch,
        pending: &mut HashMap<u32, CollectionMeta>,
        cid: u32,
        delta: i64,
    ) -> DbResult<()> {
        let mut next = if let Some(cm) = pending.get(&cid) {
            cm.clone()
        } else {
            let cache = self.coll_cache.read().unwrap_or_else(|e| e.into_inner());
            match cache.get(&cid) {
                Some(cm) => cm.clone(),
                None => return Ok(()),
            }
        };
        if delta >= 0 {
            next.game_count = next.game_count.saturating_add(delta as u64);
        } else {
            next.game_count = next.game_count.saturating_sub((-delta) as u64);
        }
        batch.insert(&self.ks_sys, coll_meta_key(cid), postcard::to_allocvec(&next)?);
        pending.insert(cid, next);
        Ok(())
    }

    fn apply_collection_updates(&self, pending: HashMap<u32, CollectionMeta>) {
        if pending.is_empty() {
            return;
        }
        let mut cache = self.coll_cache.write().unwrap_or_else(|e| e.into_inner());
        for (cid, cm) in pending {
            cache.insert(cid, cm);
        }
    }

    /// Stream `(game_id, edition_id)` pairs inside a collection without loading all metas.
    pub fn for_each_collection_member<F>(&self, collection_id: u32, mut f: F) -> DbResult<()>
    where
        F: FnMut(u64, u16) -> DbResult<()>,
    {
        for guard in self.ks_sys.prefix(coll_member_prefix(collection_id)).rev() {
            let (k, v) = guard.into_inner()?;
            if k.len() != 17 || v.len() != 2 {
                continue;
            }
            let mut gid_b = [0u8; 8];
            gid_b.copy_from_slice(&k[9..17]);
            let mut ed_b = [0u8; 2];
            ed_b.copy_from_slice(&v);
            f(u64::from_be_bytes(gid_b), u16::from_be_bytes(ed_b))?;
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // 4-Tier Non-Error Ingestion (Raw / Meta-Merge / Prefix-60 / Multi-Edition)
    // -----------------------------------------------------------------------

    fn lookup_dedup_id(&self, tag: u8, hash: &[u8; 32]) -> DbResult<Option<u64>> {
        match self.ks_dedup.get(dedup_key(tag, hash))? {
            Some(v) if v.len() == 8 => {
                let mut buf = [0u8; 8];
                buf.copy_from_slice(&v);
                Ok(Some(u64::from_be_bytes(buf)))
            }
            _ => Ok(None),
        }
    }

    fn insert_summary_row(&self, meta: &GameMeta, old_date: Option<u32>) {
        let mut guard = self.summaries.write().unwrap_or_else(|e| e.into_inner());
        if let Some(map) = guard.as_mut() {
            if let Some(od) = old_date
                && od != meta.played_date
            {
                map.remove(&(od, meta.game_id));
            }
            map.insert(
                (meta.played_date, meta.game_id),
                SummaryRow::from_meta(meta),
            );
            if map.len() > IN_MEMORY_SUMMARY_CAP {
                *guard = None;
            }
        }
    }

    fn remove_summary_row(&self, played_date: u32, game_id: u64) {
        if let Some(map) = self
            .summaries
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
        {
            map.remove(&(played_date, game_id));
        }
    }

    pub fn ingest_game(
        &self,
        prepared: PreparedGame,
        collection_id: Option<u32>,
    ) -> DbResult<IngestOutcome> {
        let _g = self.lock_write();
        self.ingest_game_locked(prepared, collection_id)
    }

    /// Ingest a batch of prepared games efficiently. Clean new games share a
    /// 500-item `WriteBatch` commit; collisions fall through to exact 4-tier semantics.
    pub fn ingest_batch(
        &self,
        items: Vec<PreparedGame>,
        collection_id: Option<u32>,
    ) -> DbResult<Vec<IngestOutcome>> {
        let _g = self.lock_write();
        let mut outcomes = Vec::with_capacity(items.len());
        let mut batch = self.db.batch();
        let mut pending_count = 0usize;
        let mut pending_raw: HashSet<[u8; 32]> = HashSet::new();
        let mut pending_canon: HashSet<[u8; 32]> = HashSet::new();
        let mut pending_p60: HashSet<[u8; 32]> = HashSet::new();
        let mut pending_metas: Vec<GameMeta> = Vec::new();
        let mut pending_coll_adds = 0u64;

        let flush_batch = |batch: &mut OwnedWriteBatch,
                           pending_count: &mut usize,
                           pending_raw: &mut HashSet<[u8; 32]>,
                           pending_canon: &mut HashSet<[u8; 32]>,
                           pending_p60: &mut HashSet<[u8; 32]>,
                           pending_metas: &mut Vec<GameMeta>,
                           pending_coll_adds: &mut u64|
         -> DbResult<()> {
            if *pending_count == 0 {
                return Ok(());
            }
            let mut pending_colls = HashMap::new();
            if let Some(cid) = collection_id
                && *pending_coll_adds > 0
            {
                self.stage_collection_delta(batch, &mut pending_colls, cid, *pending_coll_adds as i64)?;
            }
            let n = *pending_count as i64;
            let next_stats = self.save_stats_delta(batch, n, 0, n);
            self.save_game_counters(batch);
            let old = std::mem::replace(batch, self.db.batch());
            old.commit()?;
            self.commit_stats(next_stats);
            self.apply_collection_updates(pending_colls);
            for m in pending_metas.drain(..) {
                self.insert_summary_row(&m, None);
            }
            *pending_count = 0;
            pending_raw.clear();
            pending_canon.clear();
            pending_p60.clear();
            *pending_coll_adds = 0;
            Ok(())
        };

        for pg in items {
            let collides_pending = pending_raw.contains(&pg.raw_file_hash)
                || pending_raw.contains(&pg.fingerprints.raw_hash)
                || pending_canon.contains(&pg.fingerprints.canonical_hash)
                || pg
                    .fingerprints
                    .prefix_60_hash
                    .is_some_and(|h| pending_p60.contains(&h));

            let collides_db = !collides_pending
                && (self.lookup_dedup_id(DEDUP_RAW, &pg.raw_file_hash)?.is_some()
                    || self
                        .lookup_dedup_id(DEDUP_RAW, &pg.fingerprints.raw_hash)?
                        .is_some()
                    || self
                        .lookup_dedup_id(DEDUP_CANONICAL, &pg.fingerprints.canonical_hash)?
                        .is_some()
                    || match pg.fingerprints.prefix_60_hash {
                        Some(p60) => self.lookup_dedup_id(DEDUP_PREFIX60, &p60)?.is_some(),
                        None => false,
                    });

            if collides_pending || collides_db {
                flush_batch(
                    &mut batch,
                    &mut pending_count,
                    &mut pending_raw,
                    &mut pending_canon,
                    &mut pending_p60,
                    &mut pending_metas,
                    &mut pending_coll_adds,
                )?;
                outcomes.push(self.ingest_game_locked(pg, collection_id)?);
                continue;
            }

            let (game_id, meta, edition) = self.build_new_game_records(&pg, collection_id);
            batch.insert(&self.ks_meta, game_key(game_id), postcard::to_allocvec(&meta)?);
            batch.insert(
                &self.ks_sgf,
                edition_key(game_id, 0),
                postcard::to_allocvec(&edition)?,
            );
            batch.insert(
                &self.ks_dedup,
                dedup_key(DEDUP_RAW, &pg.raw_file_hash),
                game_key(game_id),
            );
            pending_raw.insert(pg.raw_file_hash);
            if pg.fingerprints.raw_hash != pg.raw_file_hash {
                batch.insert(
                    &self.ks_dedup,
                    dedup_key(DEDUP_RAW, &pg.fingerprints.raw_hash),
                    game_key(game_id),
                );
                pending_raw.insert(pg.fingerprints.raw_hash);
            }
            batch.insert(
                &self.ks_dedup,
                dedup_key(DEDUP_CANONICAL, &pg.fingerprints.canonical_hash),
                game_key(game_id),
            );
            pending_canon.insert(pg.fingerprints.canonical_hash);
            if let Some(p60) = pg.fingerprints.prefix_60_hash {
                batch.insert(&self.ks_dedup, dedup_key(DEDUP_PREFIX60, &p60), game_key(game_id));
                pending_p60.insert(p60);
            }
            batch.insert(&self.ks_sys, date_idx_key(meta.played_date, game_id), []);
            if let Some(cid) = collection_id {
                batch.insert(
                    &self.ks_sys,
                    coll_member_key(cid, meta.played_date, game_id),
                    0u16.to_be_bytes(),
                );
                pending_coll_adds += 1;
            }
            if let Some(coach) = pg.coach_json {
                batch.insert(&self.ks_ext, ext_key(EXT_COACH, game_id), coach);
            }
            pending_metas.push(meta);
            pending_count += 1;
            outcomes.push(IngestOutcome::Inserted(game_id));

            if pending_count >= 500 {
                flush_batch(
                    &mut batch,
                    &mut pending_count,
                    &mut pending_raw,
                    &mut pending_canon,
                    &mut pending_p60,
                    &mut pending_metas,
                    &mut pending_coll_adds,
                )?;
            }
        }

        flush_batch(
            &mut batch,
            &mut pending_count,
            &mut pending_raw,
            &mut pending_canon,
            &mut pending_p60,
            &mut pending_metas,
            &mut pending_coll_adds,
        )?;
        Ok(outcomes)
    }

    fn build_new_game_records(
        &self,
        pg: &PreparedGame,
        collection_id: Option<u32>,
    ) -> (u64, GameMeta, GameEdition) {
        let game_id = self.next_game_id.fetch_add(1, Ordering::SeqCst);
        let now = now_unix_ms();
        let mut flags = 0u32;
        if pg.fingerprints.comment_count > 0 {
            flags |= FLAG_HAS_COMMENTS;
        }
        if pg.fingerprints.branch_count > 0 {
            flags |= FLAG_HAS_VARIATIONS;
        }
        if pg.handicap >= 2 {
            flags |= FLAG_IS_HANDICAP;
        }
        if pg.coach_json.is_some() {
            flags |= FLAG_HAS_COACH;
        }
        let collections = collection_id.into_iter().collect();
        let meta = GameMeta {
            schema_version: DB_SCHEMA_VERSION,
            game_id,
            black_id: UNKNOWN_PLAYER_ID,
            white_id: UNKNOWN_PLAYER_ID,
            pb_raw: pg.pb_raw.clone(),
            pw_raw: pg.pw_raw.clone(),
            br_raw: pg.br_raw.clone(),
            wr_raw: pg.wr_raw.clone(),
            played_date: pg.played_date,
            event: pg.event.clone(),
            game_name: pg.game_name.clone(),
            board_x: pg.board_x,
            board_y: pg.board_y,
            komi_tenths: pg.komi_tenths,
            handicap: pg.handicap,
            ruleset: pg.ruleset,
            result: pg.result,
            result_raw: pg.result_raw.clone(),
            move_count: pg.fingerprints.move_count,
            richness_score: pg.fingerprints.richness_score,
            default_edition_id: 0,
            edition_count: 1,
            source: pg.source,
            collections,
            opening_code: 0,
            flags,
            created_ms: now,
            updated_ms: now,
        };
        let edition = GameEdition {
            edition_id: 0,
            d4_sym: pg.fingerprints.canonical_sym,
            source_label: pg.source_label.clone(),
            collection_id,
            lang_hint: pg.fingerprints.lang_hint,
            comment_count: pg.fingerprints.comment_count,
            branch_count: pg.fingerprints.branch_count,
            move_count: pg.fingerprints.move_count,
            richness_score: pg.fingerprints.richness_score,
            raw_hash: pg.raw_file_hash,
            canonical_hash: pg.fingerprints.canonical_hash,
            prefix_60_hash: pg.fingerprints.prefix_60_hash,
            content_hash: pg.fingerprints.content_hash,
            utf8_sgf: pg.normalized_sgf.clone(),
        };
        (game_id, meta, edition)
    }

    fn ingest_game_locked(
        &self,
        pg: PreparedGame,
        collection_id: Option<u32>,
    ) -> DbResult<IngestOutcome> {
        let now = now_unix_ms();

        // Tier 1: Exact raw byte hash match -> 0-byte dedup, link collection.
        if let Some(gid) = self
            .lookup_dedup_id(DEDUP_RAW, &pg.raw_file_hash)?
            .or(self.lookup_dedup_id(DEDUP_RAW, &pg.fingerprints.raw_hash)?)
            && let Some(mut meta) = self.get_game_meta(gid)?
        {
            let mut batch = self.db.batch();
            let mut pending_colls = HashMap::new();
            let mut meta_changed = false;
            if let Some(cid) = collection_id
                && !meta.collections.contains(&cid)
            {
                meta.collections.push(cid);
                meta.updated_ms = now;
                batch.insert(
                    &self.ks_sys,
                    coll_member_key(cid, meta.played_date, gid),
                    meta.default_edition_id.to_be_bytes(),
                );
                self.stage_collection_delta(&mut batch, &mut pending_colls, cid, 1)?;
                meta_changed = true;
            }
            if let Some(coach) = pg.coach_json
                && meta.flags & FLAG_HAS_COACH == 0
            {
                meta.flags |= FLAG_HAS_COACH;
                meta.updated_ms = now;
                batch.insert(&self.ks_ext, ext_key(EXT_COACH, gid), coach);
                meta_changed = true;
            }
            if meta_changed {
                batch.insert(&self.ks_meta, game_key(gid), postcard::to_allocvec(&meta)?);
                batch.commit()?;
                self.apply_collection_updates(pending_colls);
                self.insert_summary_row(&meta, None);
            }
            return Ok(IngestOutcome::DedupRaw(gid));
        }

        // Tier 2 / Tier 4: Canonical D4 mainline match.
        if let Some(gid) = self.lookup_dedup_id(DEDUP_CANONICAL, &pg.fingerprints.canonical_hash)?
            && let Some(mut meta) = self.get_game_meta(gid)?
        {
            return self.commit_canonical_collision(gid, &mut meta, pg, collection_id, now);
        }

        // Tier 3: First-60-moves prefix match (partial vs complete game).
        if let Some(p60) = pg.fingerprints.prefix_60_hash
            && let Some(gid) = self.lookup_dedup_id(DEDUP_PREFIX60, &p60)?
            && let Some(mut meta) = self.get_game_meta(gid)?
            && let Some(ed0) = self.get_game_edition(gid, 0)?
            && pg.fingerprints.move_count != ed0.move_count
        {
            let existing_text = String::from_utf8_lossy(&ed0.utf8_sgf);
            if let Ok(existing_tree) = kata_core::parse_sgf(&existing_text) {
                let (ex_setup, ex_moves) = extract_setup_and_mainline(&existing_tree);
                let size = kata_core::BoardSize::new(meta.board_x, meta.board_y);
                if is_mainline_prefix_d4(
                    size,
                    &ex_setup,
                    &ex_moves,
                    &pg.setup_moves,
                    &pg.mainline_moves,
                ) {
                    // Incoming is fuller than existing edition 0 -> upgrade!
                    let mut batch = self.db.batch();
                    let mut pending_colls = HashMap::new();
                    let old_date = meta.played_date;
                    let old_canon = ed0.canonical_hash;
                    let mut added_editions = 0i64;
                    if ed0.comment_count > 0 || ed0.branch_count > 0 {
                        let archived_id = meta.edition_count;
                        let mut archived = ed0;
                        archived.edition_id = archived_id;
                        batch.insert(
                            &self.ks_sgf,
                            edition_key(gid, archived_id),
                            postcard::to_allocvec(&archived)?,
                        );
                        meta.edition_count = meta.edition_count.saturating_add(1);
                        added_editions = 1;
                    }
                    let new_ed0 = GameEdition {
                        edition_id: 0,
                        d4_sym: pg.fingerprints.canonical_sym,
                        source_label: pg.source_label.clone(),
                        collection_id,
                        lang_hint: pg.fingerprints.lang_hint,
                        comment_count: pg.fingerprints.comment_count,
                        branch_count: pg.fingerprints.branch_count,
                        move_count: pg.fingerprints.move_count,
                        richness_score: pg.fingerprints.richness_score,
                        raw_hash: pg.raw_file_hash,
                        canonical_hash: pg.fingerprints.canonical_hash,
                        prefix_60_hash: pg.fingerprints.prefix_60_hash,
                        content_hash: pg.fingerprints.content_hash,
                        utf8_sgf: pg.normalized_sgf.clone(),
                    };
                    batch.insert(
                        &self.ks_sgf,
                        edition_key(gid, 0),
                        postcard::to_allocvec(&new_ed0)?,
                    );
                    if old_canon != pg.fingerprints.canonical_hash {
                        batch.remove(&self.ks_dedup, dedup_key(DEDUP_CANONICAL, &old_canon));
                    }
                    batch.insert(
                        &self.ks_dedup,
                        dedup_key(DEDUP_CANONICAL, &pg.fingerprints.canonical_hash),
                        game_key(gid),
                    );
                    batch.insert(
                        &self.ks_dedup,
                        dedup_key(DEDUP_RAW, &pg.raw_file_hash),
                        game_key(gid),
                    );
                    if pg.fingerprints.raw_hash != pg.raw_file_hash {
                        batch.insert(
                            &self.ks_dedup,
                            dedup_key(DEDUP_RAW, &pg.fingerprints.raw_hash),
                            game_key(gid),
                        );
                    }
                    merge_missing_meta(&mut meta, &pg);
                    meta.move_count = pg.fingerprints.move_count;
                    meta.richness_score = meta.richness_score.max(pg.fingerprints.richness_score);
                    if pg.fingerprints.comment_count > 0 {
                        meta.flags |= FLAG_HAS_COMMENTS;
                    }
                    if pg.fingerprints.branch_count > 0 {
                        meta.flags |= FLAG_HAS_VARIATIONS;
                    }
                    meta.updated_ms = now;
                    self.reindex_date_if_changed(&mut batch, &meta, old_date);
                    if let Some(cid) = collection_id {
                        if !meta.collections.contains(&cid) {
                            meta.collections.push(cid);
                            self.stage_collection_delta(&mut batch, &mut pending_colls, cid, 1)?;
                        }
                        batch.insert(
                            &self.ks_sys,
                            coll_member_key(cid, meta.played_date, gid),
                            0u16.to_be_bytes(),
                        );
                    }
                    batch.insert(&self.ks_meta, game_key(gid), postcard::to_allocvec(&meta)?);
                    let next_stats = self.save_stats_delta(&mut batch, 0, 0, added_editions);
                    batch.commit()?;
                    self.commit_stats(next_stats);
                    self.apply_collection_updates(pending_colls);
                    self.insert_summary_row(&meta, Some(old_date));
                    return Ok(IngestOutcome::UpgradedPartial(gid));
                }
                if is_mainline_prefix_d4(
                    size,
                    &pg.setup_moves,
                    &pg.mainline_moves,
                    &ex_setup,
                    &ex_moves,
                ) {
                    return self.commit_canonical_collision(gid, &mut meta, pg, collection_id, now);
                }
            }
        }

        // New unique canonical game.
        let (gid, meta, edition) = self.build_new_game_records(&pg, collection_id);
        let mut batch = self.db.batch();
        let mut pending_colls = HashMap::new();
        batch.insert(&self.ks_meta, game_key(gid), postcard::to_allocvec(&meta)?);
        batch.insert(
            &self.ks_sgf,
            edition_key(gid, 0),
            postcard::to_allocvec(&edition)?,
        );
        batch.insert(
            &self.ks_dedup,
            dedup_key(DEDUP_RAW, &pg.raw_file_hash),
            game_key(gid),
        );
        if pg.fingerprints.raw_hash != pg.raw_file_hash {
            batch.insert(
                &self.ks_dedup,
                dedup_key(DEDUP_RAW, &pg.fingerprints.raw_hash),
                game_key(gid),
            );
        }
        batch.insert(
            &self.ks_dedup,
            dedup_key(DEDUP_CANONICAL, &pg.fingerprints.canonical_hash),
            game_key(gid),
        );
        if let Some(p60) = pg.fingerprints.prefix_60_hash {
            batch.insert(&self.ks_dedup, dedup_key(DEDUP_PREFIX60, &p60), game_key(gid));
        }
        batch.insert(&self.ks_sys, date_idx_key(meta.played_date, gid), []);
        if let Some(cid) = collection_id {
            batch.insert(
                &self.ks_sys,
                coll_member_key(cid, meta.played_date, gid),
                0u16.to_be_bytes(),
            );
            self.stage_collection_delta(&mut batch, &mut pending_colls, cid, 1)?;
        }
        if let Some(coach) = pg.coach_json {
            batch.insert(&self.ks_ext, ext_key(EXT_COACH, gid), coach);
        }
        let next_stats = self.save_stats_delta(&mut batch, 1, 0, 1);
        self.save_game_counters(&mut batch);
        batch.commit()?;
        self.commit_stats(next_stats);
        self.apply_collection_updates(pending_colls);
        self.insert_summary_row(&meta, None);
        Ok(IngestOutcome::Inserted(gid))
    }

    fn commit_canonical_collision(
        &self,
        gid: u64,
        meta: &mut GameMeta,
        pg: PreparedGame,
        collection_id: Option<u32>,
        now: u64,
    ) -> DbResult<IngestOutcome> {
        let old_date = meta.played_date;
        let has_distinct_notes =
            pg.fingerprints.comment_count > 0 || pg.fingerprints.branch_count > 0;

        let mut matching_ed: Option<u16> = None;
        for ed_id in 0..meta.edition_count {
            if let Some(ed) = self.get_game_edition(gid, ed_id)?
                && ed.content_hash == pg.fingerprints.content_hash
            {
                matching_ed = Some(ed_id);
                break;
            }
        }

        let mut batch = self.db.batch();
        let mut pending_colls = HashMap::new();
        batch.insert(
            &self.ks_dedup,
            dedup_key(DEDUP_RAW, &pg.raw_file_hash),
            game_key(gid),
        );
        if pg.fingerprints.raw_hash != pg.raw_file_hash {
            batch.insert(
                &self.ks_dedup,
                dedup_key(DEDUP_RAW, &pg.fingerprints.raw_hash),
                game_key(gid),
            );
        }
        if let Some(coach) = pg.coach_json.as_ref()
            && meta.flags & FLAG_HAS_COACH == 0
        {
            meta.flags |= FLAG_HAS_COACH;
            batch.insert(&self.ks_ext, ext_key(EXT_COACH, gid), coach.as_slice());
        }

        // Case 2: Same content OR incoming bare record -> merge metadata only.
        if matching_ed.is_some() || !has_distinct_notes {
            let bind_ed = matching_ed.unwrap_or(meta.default_edition_id);
            merge_missing_meta(meta, &pg);
            self.reindex_date_if_changed(&mut batch, meta, old_date);
            if let Some(cid) = collection_id {
                if !meta.collections.contains(&cid) {
                    meta.collections.push(cid);
                    self.stage_collection_delta(&mut batch, &mut pending_colls, cid, 1)?;
                }
                batch.insert(
                    &self.ks_sys,
                    coll_member_key(cid, meta.played_date, gid),
                    bind_ed.to_be_bytes(),
                );
            }
            meta.updated_ms = now;
            batch.insert(&self.ks_meta, game_key(gid), postcard::to_allocvec(meta)?);
            batch.commit()?;
            self.apply_collection_updates(pending_colls);
            self.insert_summary_row(meta, Some(old_date));
            return Ok(IngestOutcome::DedupMetaMerged(gid));
        }

        // Case 4: Distinct commentary or variation branches -> add new Edition!
        let new_ed_id = meta.edition_count;
        let new_ed = GameEdition {
            edition_id: new_ed_id,
            d4_sym: pg.fingerprints.canonical_sym,
            source_label: pg.source_label.clone(),
            collection_id,
            lang_hint: pg.fingerprints.lang_hint,
            comment_count: pg.fingerprints.comment_count,
            branch_count: pg.fingerprints.branch_count,
            move_count: pg.fingerprints.move_count,
            richness_score: pg.fingerprints.richness_score,
            raw_hash: pg.raw_file_hash,
            canonical_hash: pg.fingerprints.canonical_hash,
            prefix_60_hash: pg.fingerprints.prefix_60_hash,
            content_hash: pg.fingerprints.content_hash,
            utf8_sgf: pg.normalized_sgf.clone(),
        };
        batch.insert(
            &self.ks_sgf,
            edition_key(gid, new_ed_id),
            postcard::to_allocvec(&new_ed)?,
        );
        meta.edition_count = meta.edition_count.saturating_add(1);
        if pg.fingerprints.comment_count > 0 {
            meta.flags |= FLAG_HAS_COMMENTS;
        }
        if pg.fingerprints.branch_count > 0 {
            meta.flags |= FLAG_HAS_VARIATIONS;
        }
        merge_missing_meta(meta, &pg);
        if pg.fingerprints.richness_score > meta.richness_score {
            meta.richness_score = pg.fingerprints.richness_score;
            meta.default_edition_id = new_ed_id;
        }
        self.reindex_date_if_changed(&mut batch, meta, old_date);
        if let Some(cid) = collection_id {
            if !meta.collections.contains(&cid) {
                meta.collections.push(cid);
                self.stage_collection_delta(&mut batch, &mut pending_colls, cid, 1)?;
            }
            batch.insert(
                &self.ks_sys,
                coll_member_key(cid, meta.played_date, gid),
                new_ed_id.to_be_bytes(),
            );
        }
        meta.updated_ms = now;
        batch.insert(&self.ks_meta, game_key(gid), postcard::to_allocvec(meta)?);
        let next_stats = self.save_stats_delta(&mut batch, 0, 0, 1);
        batch.commit()?;
        self.commit_stats(next_stats);
        self.apply_collection_updates(pending_colls);
        self.insert_summary_row(meta, Some(old_date));
        Ok(IngestOutcome::NewEdition(gid, new_ed_id))
    }

    fn reindex_date_if_changed(
        &self,
        batch: &mut OwnedWriteBatch,
        meta: &GameMeta,
        old_date: u32,
    ) {
        if old_date == meta.played_date {
            return;
        }
        batch.remove(&self.ks_sys, date_idx_key(old_date, meta.game_id));
        batch.insert(&self.ks_sys, date_idx_key(meta.played_date, meta.game_id), []);
        if meta.is_trashed() {
            batch.remove(&self.ks_sys, trash_idx_key(old_date, meta.game_id));
            batch.insert(&self.ks_sys, trash_idx_key(meta.played_date, meta.game_id), []);
        }
        for &cid in &meta.collections {
            if let Ok(Some(val)) = self.ks_sys.get(coll_member_key(cid, old_date, meta.game_id)) {
                batch.remove(&self.ks_sys, coll_member_key(cid, old_date, meta.game_id));
                batch.insert(
                    &self.ks_sys,
                    coll_member_key(cid, meta.played_date, meta.game_id),
                    val,
                );
            }
        }
    }

    // -----------------------------------------------------------------------
    // Read, Edit, Trash, Restore, Purge
    // -----------------------------------------------------------------------

    pub fn get_game_meta(&self, game_id: u64) -> DbResult<Option<GameMeta>> {
        match self.ks_meta.get(game_key(game_id))? {
            Some(v) => Ok(Some(postcard::from_bytes(&v)?)),
            None => Ok(None),
        }
    }

    pub fn get_game_edition(&self, game_id: u64, edition_id: u16) -> DbResult<Option<GameEdition>> {
        match self.ks_sgf.get(edition_key(game_id, edition_id))? {
            Some(v) => Ok(Some(postcard::from_bytes(&v)?)),
            None => Ok(None),
        }
    }

    pub fn list_editions(&self, game_id: u64) -> DbResult<Vec<EditionSummary>> {
        let mut out = Vec::new();
        for guard in self.ks_sgf.prefix(game_key(game_id)) {
            let (_k, v) = guard.into_inner()?;
            let ed: GameEdition = postcard::from_bytes(&v)?;
            out.push(EditionSummary {
                edition_id: ed.edition_id,
                d4_sym: ed.d4_sym,
                source_label: ed.source_label,
                collection_id: ed.collection_id,
                lang_hint: ed.lang_hint,
                comment_count: ed.comment_count,
                branch_count: ed.branch_count,
                move_count: ed.move_count,
                richness_score: ed.richness_score,
            });
        }
        out.sort_by_key(|e| e.edition_id);
        Ok(out)
    }

    pub fn update_game_metadata(
        &self,
        game_id: u64,
        game_name: Option<String>,
        pb: Option<String>,
        pw: Option<String>,
        event: Option<String>,
    ) -> DbResult<GameMeta> {
        let _g = self.lock_write();
        let mut meta = self
            .get_game_meta(game_id)?
            .ok_or_else(|| DbError::NotFound(format!("game {game_id}")))?;
        if let Some(gn) = game_name {
            meta.game_name = gn;
        }
        if let Some(b) = pb {
            meta.pb_raw = b;
        }
        if let Some(w) = pw {
            meta.pw_raw = w;
        }
        if let Some(ev) = event {
            meta.event = ev;
        }
        meta.updated_ms = now_unix_ms();
        self.ks_meta
            .insert(game_key(game_id), postcard::to_allocvec(&meta)?)?;
        self.insert_summary_row(&meta, None);
        Ok(meta)
    }

    /// Replace an edition's SGF atomically while keeping `dedup_idx` keys and
    /// `GameMeta` stats fully synchronized (P1-2).
    pub fn overwrite_edition_sgf(
        &self,
        game_id: u64,
        edition_id: u16,
        new_utf8_sgf: String,
    ) -> DbResult<()> {
        let _g = self.lock_write();
        let mut meta = self
            .get_game_meta(game_id)?
            .ok_or_else(|| DbError::NotFound(format!("game {game_id}")))?;
        let mut ed = self
            .get_game_edition(game_id, edition_id)?
            .ok_or_else(|| DbError::NotFound(format!("edition {game_id}:{edition_id}")))?;
        let old_raw = ed.raw_hash;
        let old_norm = *blake3::hash(&ed.utf8_sgf).as_bytes();
        let old_canon = ed.canonical_hash;
        let old_p60 = ed.prefix_60_hash;

        let bytes = new_utf8_sgf.into_bytes();
        let tree = kata_core::parse_sgf(&String::from_utf8_lossy(&bytes))?;
        let fp = compute_fingerprints(&tree, &bytes);

        let mut batch = self.db.batch();
        // Remove stale dedup entries before registering new ones.
        batch.remove(&self.ks_dedup, dedup_key(DEDUP_RAW, &old_raw));
        batch.remove(&self.ks_dedup, dedup_key(DEDUP_RAW, &old_norm));
        batch.insert(
            &self.ks_dedup,
            dedup_key(DEDUP_RAW, &fp.raw_hash),
            game_key(game_id),
        );
        if edition_id == 0 {
            if old_canon != fp.canonical_hash {
                batch.remove(&self.ks_dedup, dedup_key(DEDUP_CANONICAL, &old_canon));
            }
            if let Some(op60) = old_p60
                && old_p60 != fp.prefix_60_hash
            {
                batch.remove(&self.ks_dedup, dedup_key(DEDUP_PREFIX60, &op60));
            }
            batch.insert(
                &self.ks_dedup,
                dedup_key(DEDUP_CANONICAL, &fp.canonical_hash),
                game_key(game_id),
            );
            if let Some(p60) = fp.prefix_60_hash {
                batch.insert(&self.ks_dedup, dedup_key(DEDUP_PREFIX60, &p60), game_key(game_id));
            }
            meta.move_count = fp.move_count;
        }

        ed.utf8_sgf = bytes;
        ed.raw_hash = fp.raw_hash;
        ed.canonical_hash = fp.canonical_hash;
        ed.prefix_60_hash = fp.prefix_60_hash;
        ed.comment_count = fp.comment_count;
        ed.branch_count = fp.branch_count;
        ed.move_count = fp.move_count;
        ed.richness_score = fp.richness_score;
        ed.content_hash = fp.content_hash;
        ed.lang_hint = fp.lang_hint;
        if fp.comment_count > 0 {
            meta.flags |= FLAG_HAS_COMMENTS;
        }
        if fp.branch_count > 0 {
            meta.flags |= FLAG_HAS_VARIATIONS;
        }
        meta.updated_ms = now_unix_ms();
        batch.insert(
            &self.ks_sgf,
            edition_key(game_id, edition_id),
            postcard::to_allocvec(&ed)?,
        );
        batch.insert(&self.ks_meta, game_key(game_id), postcard::to_allocvec(&meta)?);
        batch.commit()?;
        self.insert_summary_row(&meta, None);
        Ok(())
    }

    pub fn trash_game(&self, game_id: u64) -> DbResult<()> {
        self.set_trashed(game_id, true)
    }

    pub fn restore_game(&self, game_id: u64) -> DbResult<()> {
        self.set_trashed(game_id, false)
    }

    fn set_trashed(&self, game_id: u64, trashed: bool) -> DbResult<()> {
        let _g = self.lock_write();
        let mut meta = self
            .get_game_meta(game_id)?
            .ok_or_else(|| DbError::NotFound(format!("game {game_id}")))?;
        let was_trashed = meta.is_trashed();
        if was_trashed == trashed {
            return Ok(());
        }
        let mut batch = self.db.batch();
        if trashed {
            meta.flags |= FLAG_TRASHED;
            batch.insert(&self.ks_sys, trash_idx_key(meta.played_date, game_id), []);
        } else {
            meta.flags &= !FLAG_TRASHED;
            batch.remove(&self.ks_sys, trash_idx_key(meta.played_date, game_id));
        }
        meta.updated_ms = now_unix_ms();
        batch.insert(&self.ks_meta, game_key(game_id), postcard::to_allocvec(&meta)?);
        let d_trash = if trashed { 1 } else { -1 };
        let next_stats = self.save_stats_delta(&mut batch, 0, d_trash, 0);
        batch.commit()?;
        self.commit_stats(next_stats);
        self.insert_summary_row(&meta, None);
        Ok(())
    }

    /// Permanently delete a game using stored edition hashes (zero SGF re-parsing!).
    pub fn purge_game(&self, game_id: u64) -> DbResult<()> {
        let _g = self.lock_write();
        let mut batch = self.db.batch();
        let mut pending_colls = HashMap::new();
        let Some((removed_date, was_trashed, ed_count)) =
            self.stage_purge_game(&mut batch, &mut pending_colls, game_id)?
        else {
            return Ok(());
        };
        let d_trash = if was_trashed { -1 } else { 0 };
        let next_stats = self.save_stats_delta(&mut batch, -1, d_trash, -(ed_count as i64));
        batch.commit()?;
        self.commit_stats(next_stats);
        self.apply_collection_updates(pending_colls);
        self.remove_summary_row(removed_date, game_id);
        Ok(())
    }

    fn stage_purge_game(
        &self,
        batch: &mut OwnedWriteBatch,
        pending_colls: &mut HashMap<u32, CollectionMeta>,
        game_id: u64,
    ) -> DbResult<Option<(u32, bool, u64)>> {
        let Some(meta) = self.get_game_meta(game_id)? else {
            return Ok(None);
        };
        let was_trashed = meta.is_trashed();
        batch.remove(&self.ks_meta, game_key(game_id));
        batch.remove(&self.ks_sys, date_idx_key(meta.played_date, game_id));
        if was_trashed {
            batch.remove(&self.ks_sys, trash_idx_key(meta.played_date, game_id));
        }

        for &cid in &meta.collections {
            batch.remove(&self.ks_sys, coll_member_key(cid, meta.played_date, game_id));
            self.stage_collection_delta(batch, pending_colls, cid, -1)?;
        }

        let mut ed_count = 0u64;
        for guard in self.ks_sgf.prefix(game_key(game_id)) {
            let (k, v) = guard.into_inner()?;
            if let Ok(ed) = postcard::from_bytes::<GameEdition>(&v) {
                batch.remove(&self.ks_dedup, dedup_key(DEDUP_RAW, &ed.raw_hash));
                let norm_hash = *blake3::hash(&ed.utf8_sgf).as_bytes();
                batch.remove(&self.ks_dedup, dedup_key(DEDUP_RAW, &norm_hash));
                batch.remove(&self.ks_dedup, dedup_key(DEDUP_CANONICAL, &ed.canonical_hash));
                if let Some(p60) = ed.prefix_60_hash {
                    batch.remove(&self.ks_dedup, dedup_key(DEDUP_PREFIX60, &p60));
                }
            }
            batch.remove(&self.ks_sgf, k);
            ed_count += 1;
        }

        batch.remove(&self.ks_ext, ext_key(EXT_AI_EVAL, game_id));
        batch.remove(&self.ks_ext, ext_key(EXT_COACH, game_id));
        // Scan all translation language keys for this game_id (no hardcoded 0..=16 cap).
        let mut tr_prefix = [0u8; 9];
        tr_prefix[0] = EXT_TRANSLATION;
        tr_prefix[1..9].copy_from_slice(&game_id.to_be_bytes());
        for guard in self.ks_ext.prefix(tr_prefix) {
            let (k, _) = guard.into_inner()?;
            batch.remove(&self.ks_ext, k);
        }
        let _ = ext_lang_key;
        Ok(Some((meta.played_date, was_trashed, ed_count)))
    }

    /// Empty all trashed games in batches of 500 with zero 100k cap (P1-8).
    pub fn empty_trash(&self) -> DbResult<usize> {
        let mut total_purged = 0usize;
        loop {
            let mut ids = Vec::with_capacity(500);
            for guard in self.ks_sys.prefix([SYS_TRASH_IDX]) {
                let (k, _) = guard.into_inner()?;
                if k.len() == 13 {
                    let mut gid_b = [0u8; 8];
                    gid_b.copy_from_slice(&k[5..13]);
                    ids.push(u64::from_be_bytes(gid_b));
                    if ids.len() >= 500 {
                        break;
                    }
                }
            }
            if ids.is_empty() {
                break;
            }
            let _g = self.lock_write();
            let mut batch = self.db.batch();
            let mut pending_colls = HashMap::new();
            let mut removed_rows = Vec::with_capacity(ids.len());
            let mut d_games = 0i64;
            let mut d_trash = 0i64;
            let mut d_eds = 0i64;
            for gid in ids {
                if let Some((dt, was_t, eds)) =
                    self.stage_purge_game(&mut batch, &mut pending_colls, gid)?
                {
                    d_games -= 1;
                    if was_t {
                        d_trash -= 1;
                    }
                    d_eds -= eds as i64;
                    removed_rows.push((dt, gid));
                    total_purged += 1;
                }
            }
            let next_stats = self.save_stats_delta(&mut batch, d_games, d_trash, d_eds);
            batch.commit()?;
            self.commit_stats(next_stats);
            self.apply_collection_updates(pending_colls);
            for (dt, gid) in removed_rows {
                self.remove_summary_row(dt, gid);
            }
        }
        if total_purged > 0 {
            self.persist()?;
        }
        Ok(total_purged)
    }

    // -----------------------------------------------------------------------
    // Queries (O(1) stats, secondary trash index, fast in-memory <= 100k)
    // -----------------------------------------------------------------------

    pub fn list_games(&self, q: &GameQuery) -> DbResult<Vec<GameListItem>> {
        let limit = if q.limit == 0 { 200 } else { q.limit };
        let needle = q.text.trim().to_lowercase();

        // Fast trash path: secondary index `sys_idx[b'T']` (P0-2).
        if q.only_trashed {
            let mut out = Vec::new();
            let mut skipped = 0usize;
            for guard in self.ks_sys.prefix([SYS_TRASH_IDX]).rev() {
                let (k, _) = guard.into_inner()?;
                if k.len() != 13 {
                    continue;
                }
                let mut gid_b = [0u8; 8];
                gid_b.copy_from_slice(&k[5..13]);
                let gid = u64::from_be_bytes(gid_b);
                let Some(meta) = self.get_game_meta(gid)? else {
                    continue;
                };
                if !SummaryRow::from_meta(&meta).matches(q, &needle) {
                    continue;
                }
                if skipped < q.offset {
                    skipped += 1;
                    continue;
                }
                let ed = meta.default_edition_id;
                out.push(GameListItem {
                    meta,
                    edition_id: ed,
                });
                if out.len() >= limit {
                    break;
                }
            }
            return Ok(out);
        }

        // Fast collection path: `sys_idx[b'L' + cid]` carries exact `edition_id`.
        if let Some(cid) = q.collection_id {
            let mut out = Vec::new();
            let mut skipped = 0usize;
            for guard in self.ks_sys.prefix(coll_member_prefix(cid)).rev() {
                let (k, v) = guard.into_inner()?;
                if k.len() != 17 || v.len() != 2 {
                    continue;
                }
                let mut gid_b = [0u8; 8];
                gid_b.copy_from_slice(&k[9..17]);
                let gid = u64::from_be_bytes(gid_b);
                let mut ed_b = [0u8; 2];
                ed_b.copy_from_slice(&v);
                let edition_id = u16::from_be_bytes(ed_b);
                let Some(meta) = self.get_game_meta(gid)? else {
                    continue;
                };
                if !SummaryRow::from_meta(&meta).matches(q, &needle) {
                    continue;
                }
                if skipped < q.offset {
                    skipped += 1;
                    continue;
                }
                out.push(GameListItem { meta, edition_id });
                if out.len() >= limit {
                    break;
                }
            }
            return Ok(out);
        }

        // In-memory index path (<= 100k games).
        let matched_ids: Option<Vec<u64>> = {
            let guard = self.summaries.read().unwrap_or_else(|e| e.into_inner());
            guard.as_ref().map(|map| {
                map.values()
                    .rev()
                    .filter(|r| r.matches(q, &needle))
                    .skip(q.offset)
                    .take(limit)
                    .map(|r| r.game_id)
                    .collect()
            })
        };
        if let Some(ids) = matched_ids {
            let mut out = Vec::with_capacity(ids.len());
            for gid in ids {
                if let Some(meta) = self.get_game_meta(gid)? {
                    let ed = meta.default_edition_id;
                    out.push(GameListItem {
                        meta,
                        edition_id: ed,
                    });
                }
            }
            return Ok(out);
        }

        // Streaming fallback over date index (> 100k games).
        let mut out = Vec::new();
        let mut skipped = 0usize;
        for guard in self.ks_sys.prefix([SYS_DATE_IDX]).rev() {
            let (k, _v) = guard.into_inner()?;
            if k.len() != 13 {
                continue;
            }
            let mut gid_b = [0u8; 8];
            gid_b.copy_from_slice(&k[5..13]);
            let gid = u64::from_be_bytes(gid_b);
            let Some(meta) = self.get_game_meta(gid)? else {
                continue;
            };
            if !SummaryRow::from_meta(&meta).matches(q, &needle) {
                continue;
            }
            if skipped < q.offset {
                skipped += 1;
                continue;
            }
            let ed = meta.default_edition_id;
            out.push(GameListItem {
                meta,
                edition_id: ed,
            });
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    /// O(1) incremental database stats (zero full-table scan, P0-2).
    pub fn stats(&self) -> DbResult<DbStats> {
        let total_collections = self
            .coll_cache
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .len() as u64;
        let total_players = self.ks_players.approximate_len() as u64;
        let disk_bytes = self.ks_meta.disk_space()
            + self.ks_sgf.disk_space()
            + self.ks_ext.disk_space()
            + self.ks_dedup.disk_space()
            + self.ks_player_games.disk_space()
            + self.ks_players.disk_space()
            + self.ks_sys.disk_space();
        let in_memory_index_active = self
            .summaries
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .is_some();
        Ok(DbStats {
            total_games: self.stat_total_games.load(Ordering::SeqCst),
            trashed_games: self.stat_trashed_games.load(Ordering::SeqCst),
            total_editions: self.stat_total_editions.load(Ordering::SeqCst),
            total_collections,
            total_players,
            total_dojo_problems: self.stat_total_dojo.load(Ordering::SeqCst),
            disk_bytes,
            in_memory_index_active,
        })
    }

    // -----------------------------------------------------------------------
    // Extension blobs (AI / Coach / Translation)
    // -----------------------------------------------------------------------

    pub fn put_ext(&self, kind: u8, game_id: u64, payload: &[u8]) -> DbResult<()> {
        let _g = self.lock_write();
        let mut batch = self.db.batch();
        batch.insert(&self.ks_ext, ext_key(kind, game_id), payload);
        if let Some(mut meta) = self.get_game_meta(game_id)? {
            match kind {
                EXT_AI_EVAL => meta.flags |= FLAG_AI_ANALYZED,
                EXT_COACH => meta.flags |= FLAG_HAS_COACH,
                _ => {}
            }
            meta.updated_ms = now_unix_ms();
            batch.insert(&self.ks_meta, game_key(game_id), postcard::to_allocvec(&meta)?);
            batch.commit()?;
            self.insert_summary_row(&meta, None);
            return Ok(());
        }
        batch.commit()?;
        Ok(())
    }

    pub fn get_ext(&self, kind: u8, game_id: u64) -> DbResult<Option<Vec<u8>>> {
        Ok(self.ks_ext.get(ext_key(kind, game_id))?.map(|s| s.to_vec()))
    }

    pub fn put_translation(&self, game_id: u64, lang_id: u8, payload: &[u8]) -> DbResult<()> {
        let _g = self.lock_write();
        let mut batch = self.db.batch();
        batch.insert(
            &self.ks_ext,
            ext_lang_key(EXT_TRANSLATION, game_id, lang_id),
            payload,
        );
        if let Some(mut meta) = self.get_game_meta(game_id)? {
            meta.flags |= FLAG_HAS_I18N;
            meta.updated_ms = now_unix_ms();
            batch.insert(&self.ks_meta, game_key(game_id), postcard::to_allocvec(&meta)?);
            batch.commit()?;
            self.insert_summary_row(&meta, None);
            return Ok(());
        }
        batch.commit()?;
        Ok(())
    }

    pub fn get_translation(&self, game_id: u64, lang_id: u8) -> DbResult<Option<Vec<u8>>> {
        Ok(self
            .ks_ext
            .get(ext_lang_key(EXT_TRANSLATION, game_id, lang_id))?
            .map(|s| s.to_vec()))
    }
}

fn merge_missing_meta(meta: &mut GameMeta, pg: &PreparedGame) {
    if meta.event.is_empty() && !pg.event.is_empty() {
        meta.event = pg.event.clone();
    }
    if meta.game_name.is_empty() && !pg.game_name.is_empty() {
        meta.game_name = pg.game_name.clone();
    }
    if meta.played_date == 0 && pg.played_date != 0 {
        meta.played_date = pg.played_date;
    }
    if meta.pb_raw.is_empty() && !pg.pb_raw.is_empty() {
        meta.pb_raw = pg.pb_raw.clone();
    }
    if meta.pw_raw.is_empty() && !pg.pw_raw.is_empty() {
        meta.pw_raw = pg.pw_raw.clone();
    }
    if meta.br_raw.is_empty() && !pg.br_raw.is_empty() {
        meta.br_raw = pg.br_raw.clone();
    }
    if meta.wr_raw.is_empty() && !pg.wr_raw.is_empty() {
        meta.wr_raw = pg.wr_raw.clone();
    }
    if meta.result == GameResultCode::Unknown && pg.result != GameResultCode::Unknown {
        meta.result = pg.result;
        meta.result_raw = pg.result_raw.clone();
    }
}
