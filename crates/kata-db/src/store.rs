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

use crate::aggregator::{
    PlayerStyleProfile, StyleBaseline, StyleQueryConfig, aggregate_player_style,
    calibrate_baseline_from_keyspace,
};
use crate::dedup::{
    GameFingerprints, compute_fingerprints, extract_setup_and_mainline, is_mainline_prefix_d4,
};
use crate::error::{DbError, DbResult};
use crate::players::{
    MatchContext, PlayerRegistry, canonical_dynamic_key, normalize_alias_key, parse_rank_hint,
    year_from_date,
};
use crate::schema::{
    CollectionKind, CollectionMeta, DB_SCHEMA_VERSION, DEDUP_CANONICAL, DEDUP_PREFIX60, DEDUP_RAW,
    DbStats, EXT_AI_EVAL, EXT_COACH, EXT_TRANSLATION, EditionSummary, FLAG_AI_ANALYZED,
    FLAG_HAS_COACH, FLAG_HAS_COMMENTS, FLAG_HAS_I18N, FLAG_HAS_VARIATIONS, FLAG_IS_HANDICAP,
    FLAG_TRASHED, FLAG_USER_EDITED, GameEdition, GameListItem, GameMeta, GamePage, GameQuery, GameResultCode,
    GameResultFilter, GameSource, GameTranslation, IN_MEMORY_SUMMARY_CAP, KS_DEDUP_IDX,
    KS_GAMES_EXT, KS_GAMES_META, KS_GAMES_SGF, KS_PLAYER_GAMES, KS_PLAYERS, KS_SYS_IDX,
    OPENING_UNKNOWN, PerGameStyleVec, PlayerEntity, PlayerListEntry, PlayerPage, PlayerQuery,
    PlayerSort, STYLE_FLAG_TRASHED, SYS_COLL_META, SYS_DATE_IDX, SYS_DOJO_ITEM, SYS_FOX_CHESSID,
    SYS_PLAYER_ALIAS, SYS_TRASH_IDX, UNKNOWN_PLAYER_ID, coll_member_key,
    coll_member_prefix, coll_meta_key, date_idx_key, dedup_key, edition_key, ext_key,
    ext_lang_key, fox_chessid_key, game_key, lang_to_id, now_unix_ms, parse_sgf_date,
    phrase_cache_key,
    player_alias_key, player_game_key, player_game_range, player_key, player_opening_key,
    player_opening_range, ruleset_to_code, sys_meta_key, trash_idx_key,
};
use crate::style::extract_l1_style_and_opening;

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
    /// Phase 2 L1 geometric style vectors & opening code computed in parallel worker.
    pub style_black: PerGameStyleVec,
    pub style_white: PerGameStyleVec,
    pub opening_code: u16,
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
        let (style_black, style_white, opening_code) = extract_l1_style_and_opening(tree, result);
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
            style_black,
            style_white,
            opening_code,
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
    black_id: u32,
    white_id: u32,
    opening_code: u16,
    played_date: u32,
    board_x: u8,
    result: GameResultCode,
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
            black_id: m.black_id,
            white_id: m.white_id,
            opening_code: m.opening_code,
            played_date: m.played_date,
            board_x: m.board_x,
            result: m.result,
            flags: m.flags,
            pb_lower: m.pb_raw.to_lowercase(),
            pw_lower: m.pw_raw.to_lowercase(),
            ev_lower: m.event.to_lowercase(),
            gn_lower: m.game_name.to_lowercase(),
            collections: m.collections.clone(),
        }
    }

    fn matches(&self, q: &GameQuery, needle: &str, matched_pids: &HashSet<u32>) -> bool {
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
        if q.only_variations && self.flags & FLAG_HAS_VARIATIONS == 0 {
            return false;
        }
        if q.only_coach && self.flags & FLAG_HAS_COACH == 0 {
            return false;
        }
        if q.only_i18n && self.flags & FLAG_HAS_I18N == 0 {
            return false;
        }
        match q.result_filter {
            GameResultFilter::All => {}
            GameResultFilter::BlackWin => {
                if !matches!(
                    self.result,
                    GameResultCode::BlackResign
                        | GameResultCode::BlackTime
                        | GameResultCode::BlackForfeit
                        | GameResultCode::BlackPoints(_)
                ) {
                    return false;
                }
            }
            GameResultFilter::WhiteWin => {
                if !matches!(
                    self.result,
                    GameResultCode::WhiteResign
                        | GameResultCode::WhiteTime
                        | GameResultCode::WhiteForfeit
                        | GameResultCode::WhitePoints(_)
                ) {
                    return false;
                }
            }
            GameResultFilter::Jigo => {
                if !matches!(self.result, GameResultCode::Jigo) {
                    return false;
                }
            }
            GameResultFilter::Resign => {
                if !matches!(
                    self.result,
                    GameResultCode::BlackResign | GameResultCode::WhiteResign
                ) {
                    return false;
                }
            }
            GameResultFilter::Counted => {
                if !matches!(
                    self.result,
                    GameResultCode::BlackPoints(_) | GameResultCode::WhitePoints(_)
                ) {
                    return false;
                }
            }
        }
        if let Some(dmin) = q.date_min
            && self.played_date < dmin
        {
            return false;
        }
        if let Some(dmax) = q.date_max
            && (self.played_date == 0 || self.played_date > dmax)
        {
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
        if let Some(pid) = q.player_id
            && self.black_id != pid
            && self.white_id != pid
        {
            return false;
        }
        if let Some(oc) = q.opening_code
            && self.opening_code != oc
        {
            return false;
        }
        needle.is_empty()
            || self.pb_lower.contains(needle)
            || self.pw_lower.contains(needle)
            || self.ev_lower.contains(needle)
            || self.gn_lower.contains(needle)
            || matched_pids.contains(&self.black_id)
            || matched_pids.contains(&self.white_id)
    }
}

fn record_distinct_pcount_delta(
    pcounts: &mut HashMap<u32, i64>,
    old_bid: u32,
    old_wid: u32,
    new_bid: u32,
    new_wid: u32,
) {
    let mut old_uniq = [UNKNOWN_PLAYER_ID; 2];
    let mut old_len = 0;
    if old_bid != UNKNOWN_PLAYER_ID {
        old_uniq[old_len] = old_bid;
        old_len += 1;
    }
    if old_wid != UNKNOWN_PLAYER_ID && old_wid != old_bid {
        old_uniq[old_len] = old_wid;
        old_len += 1;
    }
    let mut new_uniq = [UNKNOWN_PLAYER_ID; 2];
    let mut new_len = 0;
    if new_bid != UNKNOWN_PLAYER_ID {
        new_uniq[new_len] = new_bid;
        new_len += 1;
    }
    if new_wid != UNKNOWN_PLAYER_ID && new_wid != new_bid {
        new_uniq[new_len] = new_wid;
        new_len += 1;
    }
    for &p in &old_uniq[..old_len] {
        if !new_uniq[..new_len].contains(&p) {
            *pcounts.entry(p).or_insert(0) -= 1;
        }
    }
    for &p in &new_uniq[..new_len] {
        if !old_uniq[..old_len].contains(&p) {
            *pcounts.entry(p).or_insert(0) += 1;
        }
    }
}

/// Zero-allocation filter check directly against `GameMeta` (avoids cloning
/// `collections` and 4x `to_lowercase()` when `needle` is empty).
fn meta_matches_query(
    meta: &GameMeta,
    q: &GameQuery,
    needle: &str,
    matched_pids: &HashSet<u32>,
) -> bool {
    let trashed = meta.flags & FLAG_TRASHED != 0;
    if q.only_trashed {
        if !trashed {
            return false;
        }
    } else if !q.include_trashed && trashed {
        return false;
    }
    if q.only_commented && meta.flags & FLAG_HAS_COMMENTS == 0 {
        return false;
    }
    if q.only_ai && meta.flags & FLAG_AI_ANALYZED == 0 {
        return false;
    }
    if q.only_variations && meta.flags & FLAG_HAS_VARIATIONS == 0 {
        return false;
    }
    if q.only_coach && meta.flags & FLAG_HAS_COACH == 0 {
        return false;
    }
    if q.only_i18n && meta.flags & FLAG_HAS_I18N == 0 {
        return false;
    }
    match q.result_filter {
        GameResultFilter::All => {}
        GameResultFilter::BlackWin => {
            if !matches!(
                meta.result,
                GameResultCode::BlackResign
                    | GameResultCode::BlackTime
                    | GameResultCode::BlackForfeit
                    | GameResultCode::BlackPoints(_)
            ) {
                return false;
            }
        }
        GameResultFilter::WhiteWin => {
            if !matches!(
                meta.result,
                GameResultCode::WhiteResign
                    | GameResultCode::WhiteTime
                    | GameResultCode::WhiteForfeit
                    | GameResultCode::WhitePoints(_)
            ) {
                return false;
            }
        }
        GameResultFilter::Jigo => {
            if !matches!(meta.result, GameResultCode::Jigo) {
                return false;
            }
        }
        GameResultFilter::Resign => {
            if !matches!(
                meta.result,
                GameResultCode::BlackResign | GameResultCode::WhiteResign
            ) {
                return false;
            }
        }
        GameResultFilter::Counted => {
            if !matches!(
                meta.result,
                GameResultCode::BlackPoints(_) | GameResultCode::WhitePoints(_)
            ) {
                return false;
            }
        }
    }
    if let Some(dmin) = q.date_min
        && meta.played_date < dmin
    {
        return false;
    }
    if let Some(dmax) = q.date_max
        && (meta.played_date == 0 || meta.played_date > dmax)
    {
        return false;
    }
    if let Some(sz) = q.board_size
        && meta.board_x != sz
    {
        return false;
    }
    if let Some(cid) = q.collection_id
        && !meta.collections.contains(&cid)
    {
        return false;
    }
    if let Some(pid) = q.player_id
        && meta.black_id != pid
        && meta.white_id != pid
    {
        return false;
    }
    if let Some(oc) = q.opening_code
        && meta.opening_code != oc
    {
        return false;
    }
    if needle.is_empty() {
        return true;
    }
    meta.pb_raw.to_lowercase().contains(needle)
        || meta.pw_raw.to_lowercase().contains(needle)
        || meta.event.to_lowercase().contains(needle)
        || meta.game_name.to_lowercase().contains(needle)
        || matched_pids.contains(&meta.black_id)
        || matched_pids.contains(&meta.white_id)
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
    next_dynamic_player_id: AtomicU64,
    // O(1) incremental stats counters (P0-2)
    stat_total_games: AtomicU64,
    stat_trashed_games: AtomicU64,
    stat_total_editions: AtomicU64,
    pub(crate) stat_total_dojo: AtomicU64,
    stat_total_players: AtomicU64,
    write_mu: Mutex<()>,
    /// Chronologically keyed compact summary index (enabled when <= 100,000 games).
    summaries: RwLock<Option<BTreeMap<(u32, u64), SummaryRow>>>,
    coll_cache: RwLock<HashMap<u32, CollectionMeta>>,
    players: RwLock<PlayerRegistry>,
    player_game_counts: RwLock<HashMap<u32, u64>>,
    style_baseline: RwLock<StyleBaseline>,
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

        // `fjall` 3.1.13's `LockedFileGuard::try_acquire` omits `.create(true)`
        // during recovery, so ensure `lock` exists when opening a lock-free
        // copied database directory (safe here because `.lanke.lock` is held).
        if path.join("version").is_file() {
            let _ = File::options()
                .create(true)
                .write(true)
                .truncate(false)
                .open(path.join("lock"))?;
        }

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

        // Load player entities + custom/dynamic aliases & idempotently persist missing seeds.
        let mut persisted_entities = Vec::new();
        for guard in ks_players.iter() {
            let (_k, v) = guard.into_inner()?;
            if let Ok(ent) = postcard::from_bytes::<PlayerEntity>(&v) {
                persisted_entities.push(ent);
            }
        }
        let mut persisted_aliases = Vec::new();
        for guard in ks_sys.prefix([SYS_PLAYER_ALIAS]) {
            let (k, v) = guard.into_inner()?;
            if k.len() > 1
                && v.len() == 4
                && let Ok(alias) = std::str::from_utf8(&k[1..])
            {
                let mut pid_b = [0u8; 4];
                pid_b.copy_from_slice(&v);
                persisted_aliases.push((alias.to_string(), u32::from_be_bytes(pid_b)));
            }
        }
        let (registry, seed_missing) =
            PlayerRegistry::load_with_seed_diff(persisted_entities, persisted_aliases);
        if !seed_missing.is_empty() {
            let mut batch = db.batch();
            for ent in &seed_missing {
                batch.insert(
                    &ks_players,
                    player_key(ent.player_id),
                    postcard::to_allocvec(ent)?,
                );
            }
            batch.commit()?;
        }
        let next_dynamic_player_id = load_opt_u64("next_dynamic_player_id")?
            .unwrap_or(0)
            .max(registry.next_dynamic_id_from_existing());
        let stat_total_players = registry.len() as u64;

        let style_baseline = match ks_sys.get(sys_meta_key("style_baseline"))? {
            Some(bytes) => postcard::from_bytes::<StyleBaseline>(&bytes).unwrap_or_default(),
            None => StyleBaseline::default(),
        };

        // Populate in-memory active player game counts (deduplicated per `(pid, game_id)` so self-play counts once).
        let mut player_game_counts: HashMap<u32, u64> = HashMap::new();
        let mut seen_pid_gid: HashSet<(u32, u64)> = HashSet::new();
        let scan_values = stat_total_games.unwrap_or(0) as usize <= IN_MEMORY_SUMMARY_CAP;
        for guard in ks_player_games.iter() {
            let (k, v) = guard.into_inner()?;
            if k.len() != 17 {
                continue;
            }
            if scan_values
                && let Ok(sv) = postcard::from_bytes::<PerGameStyleVec>(&v)
                && (sv.flags & STYLE_FLAG_TRASHED) != 0
            {
                continue;
            }
            let mut pid_b = [0u8; 4];
            pid_b.copy_from_slice(&k[0..4]);
            let pid = u32::from_be_bytes(pid_b);
            let mut gid_b = [0u8; 8];
            gid_b.copy_from_slice(&k[9..17]);
            let gid = u64::from_be_bytes(gid_b);
            if seen_pid_gid.insert((pid, gid)) {
                *player_game_counts.entry(pid).or_insert(0) += 1;
            }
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

        let this = Self {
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
            next_dynamic_player_id: AtomicU64::new(next_dynamic_player_id),
            stat_total_games: AtomicU64::new(stat_total_games.unwrap_or(0)),
            stat_trashed_games: AtomicU64::new(stat_trashed_games.unwrap_or(0)),
            stat_total_editions: AtomicU64::new(stat_total_editions.unwrap_or(0)),
            stat_total_dojo: AtomicU64::new(stat_total_dojo),
            stat_total_players: AtomicU64::new(stat_total_players),
            write_mu: Mutex::new(()),
            summaries: RwLock::new(summaries_opt),
            coll_cache: RwLock::new(coll_cache),
            players: RwLock::new(registry),
            player_game_counts: RwLock::new(player_game_counts),
            style_baseline: RwLock::new(style_baseline),
            _lock: lock_file,
        };
        let need_player_backfill = this.stat_total_games.load(Ordering::SeqCst) > 0
            && this
                .ks_sys
                .get(sys_meta_key("players_backfilled_v1"))?
                .is_none();
        if need_player_backfill {
            this.backfill_players_and_styles()?;
        }
        let op_idx_key = sys_meta_key("player_opening_idx_v1");
        if this.ks_sys.get(&op_idx_key)?.is_none() {
            if this.stat_total_games.load(Ordering::SeqCst) > 0 {
                this.backfill_player_opening_idx()?;
            } else {
                this.ks_sys.insert(&op_idx_key, 1u64.to_be_bytes())?;
            }
        }
        Ok(this)
    }

    fn backfill_player_opening_idx(&self) -> DbResult<()> {
        let _g = self.lock_write();
        let op_idx_key = sys_meta_key("player_opening_idx_v1");
        if self.ks_sys.get(&op_idx_key)?.is_some() {
            return Ok(());
        }
        let mut batch = self.db.batch();
        let mut pending = 0usize;
        for guard in self.ks_meta.iter() {
            let (_k, v) = guard.into_inner()?;
            let Ok(meta) = postcard::from_bytes::<GameMeta>(&v) else {
                continue;
            };
            if meta.opening_code != OPENING_UNKNOWN {
                Self::insert_player_opening_idx(&mut batch, &self.ks_sys, &meta);
                pending += 1;
                if pending >= 2_000 {
                    batch.commit()?;
                    batch = self.db.batch();
                    pending = 0;
                }
            }
        }
        batch.insert(&self.ks_sys, op_idx_key, 1u64.to_be_bytes());
        batch.commit()?;
        Ok(())
    }

    pub fn persist(&self) -> DbResult<()> {
        self.db.persist(PersistMode::SyncAll)?;
        Ok(())
    }

    pub fn compact(&self) -> DbResult<()> {
        let _g = self.lock_write();
        // Reconcile `stat_total_dojo` against actual `SYS_DOJO_ITEM` keys to heal
        // DBs imported before the `save_dojo_counters` overwrite fix.
        let actual_dojo = self.ks_sys.prefix([SYS_DOJO_ITEM]).count() as u64;
        if actual_dojo != self.stat_total_dojo.load(Ordering::SeqCst) {
            self.ks_sys
                .insert(sys_meta_key("stat_total_dojo"), actual_dojo.to_be_bytes())?;
            self.stat_total_dojo.store(actual_dojo, Ordering::SeqCst);
        }
        let keyspaces = [
            &self.ks_meta,
            &self.ks_sgf,
            &self.ks_ext,
            &self.ks_dedup,
            &self.ks_player_games,
            &self.ks_players,
            &self.ks_sys,
        ];
        for ks in keyspaces {
            ks.rotate_memtable_and_wait()?;
        }
        for ks in keyspaces {
            ks.major_compact()?;
        }
        self.persist()?;
        Ok(())
    }

    pub fn is_legacy_migrated(&self) -> bool {
        self.ks_sys
            .get(sys_meta_key("legacy_migrated"))
            .ok()
            .flatten()
            .is_some_and(|v| v.as_ref() == [1u8])
    }

    pub fn is_bundled_seed_merged(&self) -> bool {
        self.ks_sys
            .get(sys_meta_key("bundled_db_merged_v1"))
            .ok()
            .flatten()
            .is_some_and(|v| v.as_ref() == [1u8])
    }

    pub fn bundled_seed_rev(&self) -> Option<String> {
        let raw = self.ks_sys.get(sys_meta_key("bundled_db_seed_rev")).ok()??;
        let s = std::str::from_utf8(&raw).ok()?.trim();
        (!s.is_empty()).then(|| s.to_string())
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
        batch.insert(
            &self.ks_sys,
            sys_meta_key("next_dynamic_player_id"),
            self.next_dynamic_player_id.load(Ordering::SeqCst).to_be_bytes(),
        );
    }

    fn resolve_or_stage_player(
        &self,
        batch: &mut OwnedWriteBatch,
        pending_players: &mut HashMap<String, (PlayerEntity, String)>,
        raw_name: &str,
        raw_rank: &str,
        played_date: u32,
    ) -> DbResult<u32> {
        let ctx = MatchContext {
            played_year: year_from_date(played_date),
            rank_hint: parse_rank_hint(raw_rank),
        };
        {
            let reg = self.players.read().unwrap_or_else(|e| e.into_inner());
            if let Some(pid) = reg.resolve_readonly(raw_name, ctx) {
                return Ok(pid);
            }
        }
        let Some((display, norm)) = canonical_dynamic_key(raw_name) else {
            return Ok(UNKNOWN_PLAYER_ID);
        };
        if let Some((ent, _)) = pending_players.get(&norm) {
            return Ok(ent.player_id);
        }
        let pid = self.next_dynamic_player_id.fetch_add(1, Ordering::SeqCst) as u32;
        let entity = PlayerEntity {
            player_id: pid,
            canonical_name: display,
            ..PlayerEntity::default()
        };
        batch.insert(
            &self.ks_players,
            player_key(pid),
            postcard::to_allocvec(&entity)?,
        );
        batch.insert(
            &self.ks_sys,
            player_alias_key(&norm),
            pid.to_be_bytes(),
        );
        pending_players.insert(norm.clone(), (entity, norm));
        Ok(pid)
    }

    fn commit_pending_players(&self, pending_players: HashMap<String, (PlayerEntity, String)>) {
        if pending_players.is_empty() {
            return;
        }
        let mut reg = self.players.write().unwrap_or_else(|e| e.into_inner());
        for (_, (ent, norm)) in pending_players {
            reg.insert_dynamic_entity(ent, &norm);
        }
        self.stat_total_players
            .store(reg.len() as u64, Ordering::SeqCst);
    }

    fn apply_player_count_deltas(&self, deltas: HashMap<u32, i64>) {
        if deltas.is_empty() {
            return;
        }
        let mut counts = self
            .player_game_counts
            .write()
            .unwrap_or_else(|e| e.into_inner());
        for (pid, d) in deltas {
            if pid == UNKNOWN_PLAYER_ID || d == 0 {
                continue;
            }
            let cur = counts.entry(pid).or_insert(0);
            if d > 0 {
                *cur = cur.saturating_add(d as u64);
            } else {
                *cur = cur.saturating_sub((-d) as u64);
                if *cur == 0 {
                    counts.remove(&pid);
                }
            }
        }
    }

    fn stage_style_rows(
        &self,
        batch: &mut OwnedWriteBatch,
        pcounts: &mut HashMap<u32, i64>,
        meta: &GameMeta,
        style_b: &PerGameStyleVec,
        style_w: &PerGameStyleVec,
    ) -> DbResult<()> {
        let trashed_bit = if meta.is_trashed() {
            STYLE_FLAG_TRASHED
        } else {
            0
        };
        if meta.black_id != UNKNOWN_PLAYER_ID {
            let mut sb = style_b.clone();
            sb.flags = (sb.flags & !STYLE_FLAG_TRASHED) | trashed_bit;
            batch.insert(
                &self.ks_player_games,
                player_game_key(meta.black_id, meta.played_date, false, meta.game_id),
                postcard::to_allocvec(&sb)?,
            );
            if !meta.is_trashed() {
                *pcounts.entry(meta.black_id).or_insert(0) += 1;
            }
        }
        if meta.white_id != UNKNOWN_PLAYER_ID {
            let mut sw = style_w.clone();
            sw.flags = (sw.flags & !STYLE_FLAG_TRASHED) | trashed_bit;
            batch.insert(
                &self.ks_player_games,
                player_game_key(meta.white_id, meta.played_date, true, meta.game_id),
                postcard::to_allocvec(&sw)?,
            );
            if !meta.is_trashed() && meta.white_id != meta.black_id {
                *pcounts.entry(meta.white_id).or_insert(0) += 1;
            }
        }
        Self::insert_player_opening_idx(batch, &self.ks_sys, meta);
        Ok(())
    }

    fn insert_player_opening_idx(batch: &mut OwnedWriteBatch, ks_sys: &Keyspace, meta: &GameMeta) {
        if meta.opening_code == OPENING_UNKNOWN {
            return;
        }
        if meta.black_id != UNKNOWN_PLAYER_ID {
            batch.insert(
                ks_sys,
                player_opening_key(
                    meta.black_id,
                    meta.opening_code,
                    meta.played_date,
                    false,
                    meta.game_id,
                ),
                [],
            );
        }
        if meta.white_id != UNKNOWN_PLAYER_ID && meta.white_id != meta.black_id {
            batch.insert(
                ks_sys,
                player_opening_key(
                    meta.white_id,
                    meta.opening_code,
                    meta.played_date,
                    true,
                    meta.game_id,
                ),
                [],
            );
        }
    }

    fn remove_player_opening_idx(
        batch: &mut OwnedWriteBatch,
        ks_sys: &Keyspace,
        black_id: u32,
        white_id: u32,
        opening_code: u16,
        played_date: u32,
        game_id: u64,
    ) {
        if opening_code == OPENING_UNKNOWN {
            return;
        }
        if black_id != UNKNOWN_PLAYER_ID {
            batch.remove(
                ks_sys,
                player_opening_key(black_id, opening_code, played_date, false, game_id),
            );
        }
        if white_id != UNKNOWN_PLAYER_ID && white_id != black_id {
            batch.remove(
                ks_sys,
                player_opening_key(white_id, opening_code, played_date, true, game_id),
            );
        }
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

    pub fn rename_collection(&self, collection_id: u32, new_name: &str) -> DbResult<()> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err(DbError::Invalid("collection name must not be empty".into()));
        }
        let _g = self.lock_write();
        let mut meta = {
            let cache = self.coll_cache.read().unwrap_or_else(|e| e.into_inner());
            if cache.values().any(|c| c.id != collection_id && c.name == trimmed) {
                return Err(DbError::Invalid(format!(
                    "collection '{trimmed}' already exists"
                )));
            }
            cache
                .get(&collection_id)
                .cloned()
                .ok_or_else(|| DbError::NotFound(format!("collection {collection_id}")))?
        };
        meta.name = trimmed.to_string();
        let mut batch = self.db.batch();
        batch.insert(
            &self.ks_sys,
            coll_meta_key(collection_id),
            postcard::to_allocvec(&meta)?,
        );
        batch.commit()?;
        self.coll_cache
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(collection_id, meta);
        Ok(())
    }

    /// Delete a collection, unlinking it from all member games without deleting the games.
    pub fn delete_collection(&self, collection_id: u32) -> DbResult<usize> {
        let _g = self.lock_write();
        {
            let cache = self.coll_cache.read().unwrap_or_else(|e| e.into_inner());
            if !cache.contains_key(&collection_id) {
                return Err(DbError::NotFound(format!("collection {collection_id}")));
            }
        }
        let mut batch = self.db.batch();
        batch.remove(&self.ks_sys, coll_meta_key(collection_id));
        let mut member_keys = Vec::new();
        let mut gids = Vec::new();
        for guard in self.ks_sys.prefix(coll_member_prefix(collection_id)) {
            let (k, _) = guard.into_inner()?;
            if k.len() == 17 {
                let mut gid_b = [0u8; 8];
                gid_b.copy_from_slice(&k[9..17]);
                gids.push(u64::from_be_bytes(gid_b));
            }
            member_keys.push(k.to_vec());
        }
        for k in member_keys {
            batch.remove(&self.ks_sys, k);
        }
        let mut updated_metas = Vec::new();
        for gid in gids {
            if let Some(mut meta) = self.get_game_meta(gid)?
                && meta.collections.contains(&collection_id)
            {
                meta.collections.retain(|&c| c != collection_id);
                meta.updated_ms = now_unix_ms();
                batch.insert(&self.ks_meta, game_key(gid), postcard::to_allocvec(&meta)?);
                updated_metas.push(meta);
            }
        }
        let unlinked = updated_metas.len();
        batch.commit()?;
        self.coll_cache
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&collection_id);
        for m in &updated_metas {
            self.insert_summary_row(m, None);
        }
        Ok(unlinked)
    }

    pub fn add_game_to_collection(
        &self,
        game_id: u64,
        edition_id: u16,
        collection_id: u32,
    ) -> DbResult<()> {
        let _g = self.lock_write();
        {
            let cache = self.coll_cache.read().unwrap_or_else(|e| e.into_inner());
            if !cache.contains_key(&collection_id) {
                return Err(DbError::NotFound(format!("collection {collection_id}")));
            }
        }
        let mut meta = self
            .get_game_meta(game_id)?
            .ok_or_else(|| DbError::NotFound(format!("game {game_id}")))?;
        let mut batch = self.db.batch();
        let mut pending_colls = HashMap::new();
        let newly_added = if meta.collections.contains(&collection_id) {
            false
        } else {
            meta.collections.push(collection_id);
            meta.updated_ms = now_unix_ms();
            batch.insert(&self.ks_meta, game_key(game_id), postcard::to_allocvec(&meta)?);
            true
        };
        batch.insert(
            &self.ks_sys,
            coll_member_key(collection_id, meta.played_date, game_id),
            edition_id.to_be_bytes(),
        );
        if newly_added && !meta.is_trashed() {
            self.stage_collection_delta(&mut batch, &mut pending_colls, collection_id, 1)?;
        }
        batch.commit()?;
        self.apply_collection_updates(pending_colls);
        if newly_added {
            self.insert_summary_row(&meta, None);
        }
        Ok(())
    }

    pub fn remove_game_from_collection(
        &self,
        game_id: u64,
        collection_id: u32,
    ) -> DbResult<()> {
        let _g = self.lock_write();
        let mut meta = self
            .get_game_meta(game_id)?
            .ok_or_else(|| DbError::NotFound(format!("game {game_id}")))?;
        if !meta.collections.contains(&collection_id) {
            return Ok(());
        }
        meta.collections.retain(|&c| c != collection_id);
        meta.updated_ms = now_unix_ms();
        let mut batch = self.db.batch();
        let mut pending_colls = HashMap::new();
        batch.remove(
            &self.ks_sys,
            coll_member_key(collection_id, meta.played_date, game_id),
        );
        batch.insert(&self.ks_meta, game_key(game_id), postcard::to_allocvec(&meta)?);
        if !meta.is_trashed() {
            self.stage_collection_delta(&mut batch, &mut pending_colls, collection_id, -1)?;
        }
        batch.commit()?;
        self.apply_collection_updates(pending_colls);
        self.insert_summary_row(&meta, None);
        Ok(())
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

    /// Look up a previously downloaded FoxWQ game by `chessid`.
    /// Returns `Ok(None)` if absent or if the mapped game was trashed/deleted.
    pub fn lookup_fox_chessid(&self, chessid: &str) -> DbResult<Option<(u64, u16)>> {
        let Some(bytes) = self.ks_sys.get(fox_chessid_key(chessid))? else {
            return Ok(None);
        };
        if bytes.len() != 10 {
            return Ok(None);
        }
        let mut gid_b = [0u8; 8];
        let mut ed_b = [0u8; 2];
        gid_b.copy_from_slice(&bytes[0..8]);
        ed_b.copy_from_slice(&bytes[8..10]);
        let gid = u64::from_be_bytes(gid_b);
        let ed = u16::from_be_bytes(ed_b);
        if let Some(meta) = self.get_game_meta(gid)?
            && (meta.flags & FLAG_TRASHED) == 0
        {
            return Ok(Some((gid, ed)));
        }
        Ok(None)
    }

    /// Persist a FoxWQ `chessid -> (game_id, edition_id)` mapping in `sys_idx`.
    pub fn record_fox_chessid(&self, chessid: &str, game_id: u64, edition_id: u16) -> DbResult<()> {
        let mut val = [0u8; 10];
        val[0..8].copy_from_slice(&game_id.to_be_bytes());
        val[8..10].copy_from_slice(&edition_id.to_be_bytes());
        self.ks_sys.insert(fox_chessid_key(chessid), val)?;
        Ok(())
    }

    /// List all non-trashed FoxWQ `chessid`s stored in this database.
    /// Uses the in-memory summary index when available to avoid N+1 `ks_meta` reads.
    pub fn list_fox_chessids(&self) -> DbResult<HashSet<String>> {
        let mut out = HashSet::new();
        let active_gids: Option<HashSet<u64>> = {
            let guard = self.summaries.read().unwrap_or_else(|e| e.into_inner());
            guard.as_ref().map(|map| {
                map.values()
                    .filter(|r| (r.flags & FLAG_TRASHED) == 0)
                    .map(|r| r.game_id)
                    .collect()
            })
        };
        for guard in self.ks_sys.prefix([SYS_FOX_CHESSID]) {
            let (k, v) = guard.into_inner()?;
            if k.len() <= 1 || v.len() != 10 {
                continue;
            }
            let mut gid_b = [0u8; 8];
            gid_b.copy_from_slice(&v[0..8]);
            let gid = u64::from_be_bytes(gid_b);
            let is_live = match &active_gids {
                Some(set) => set.contains(&gid),
                None => self
                    .get_game_meta(gid)?
                    .is_some_and(|m| (m.flags & FLAG_TRASHED) == 0),
            };
            if is_live && let Ok(id) = std::str::from_utf8(&k[1..]) {
                out.insert(id.to_string());
            }
        }
        Ok(out)
    }

    /// Parse, deduplicate, ingest a fetched FoxWQ SGF directly into `kata-db`,
    /// link it into `collection_name`, and record the `SYS_FOX_CHESSID` index entry.
    pub fn ingest_fox_game(
        &self,
        chessid: &str,
        sgf: &str,
        collection_name: &str,
        source_label: String,
        default_ruleset: kata_core::Ruleset,
    ) -> DbResult<(u64, u16, IngestOutcome)> {
        let tree = kata_core::parse_sgf_with_default_ruleset(sgf, default_ruleset)
            .map_err(|e| DbError::Invalid(format!("invalid FoxWQ SGF: {e}")))?;
        let coll_id = self.create_or_get_collection(collection_name, CollectionKind::Book)?;
        let pg = PreparedGame::from_tree(
            &tree,
            sgf.as_bytes(),
            sgf.to_string(),
            GameSource::FoxWq,
            source_label,
        );
        let outcome = self.ingest_game(pg, Some(coll_id))?;
        let (gid, ed) = match outcome {
            IngestOutcome::Inserted(id) => (id, 0),
            IngestOutcome::NewEdition(id, ed) => (id, ed),
            IngestOutcome::DedupRaw(id)
            | IngestOutcome::DedupMetaMerged(id)
            | IngestOutcome::UpgradedPartial(id) => {
                let def_ed = self
                    .get_game_meta(id)?
                    .map(|m| m.default_edition_id)
                    .unwrap_or(0);
                (id, def_ed)
            }
        };
        self.record_fox_chessid(chessid, gid, ed)?;
        Ok((gid, ed, outcome))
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
        let mut pending_players: HashMap<String, (PlayerEntity, String)> = HashMap::new();
        let mut pending_pcounts: HashMap<u32, i64> = HashMap::new();

        let flush_batch = |batch: &mut OwnedWriteBatch,
                           pending_count: &mut usize,
                           pending_raw: &mut HashSet<[u8; 32]>,
                           pending_canon: &mut HashSet<[u8; 32]>,
                           pending_p60: &mut HashSet<[u8; 32]>,
                           pending_metas: &mut Vec<GameMeta>,
                           pending_coll_adds: &mut u64,
                           pending_players: &mut HashMap<String, (PlayerEntity, String)>,
                           pending_pcounts: &mut HashMap<u32, i64>|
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
            self.commit_pending_players(std::mem::take(pending_players));
            self.apply_player_count_deltas(std::mem::take(pending_pcounts));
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
                    &mut pending_players,
                    &mut pending_pcounts,
                )?;
                outcomes.push(self.ingest_game_locked(pg, collection_id)?);
                continue;
            }

            let black_id = self.resolve_or_stage_player(
                &mut batch,
                &mut pending_players,
                &pg.pb_raw,
                &pg.br_raw,
                pg.played_date,
            )?;
            let white_id = self.resolve_or_stage_player(
                &mut batch,
                &mut pending_players,
                &pg.pw_raw,
                &pg.wr_raw,
                pg.played_date,
            )?;
            let (game_id, meta, edition) =
                self.build_new_game_records(&pg, collection_id, black_id, white_id);
            batch.insert(&self.ks_meta, game_key(game_id), postcard::to_allocvec(&meta)?);
            batch.insert(
                &self.ks_sgf,
                edition_key(game_id, 0),
                postcard::to_allocvec(&edition)?,
            );
            self.stage_style_rows(
                &mut batch,
                &mut pending_pcounts,
                &meta,
                &pg.style_black,
                &pg.style_white,
            )?;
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
                    &mut pending_players,
                    &mut pending_pcounts,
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
            &mut pending_players,
            &mut pending_pcounts,
        )?;
        Ok(outcomes)
    }

    fn build_new_game_records(
        &self,
        pg: &PreparedGame,
        collection_id: Option<u32>,
        black_id: u32,
        white_id: u32,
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
            black_id,
            white_id,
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
            opening_code: pg.opening_code,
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
                    let old_bid = meta.black_id;
                    let old_wid = meta.white_id;
                    let old_op = meta.opening_code;
                    merge_missing_meta(&mut meta, &pg);
                    meta.move_count = pg.fingerprints.move_count;
                    meta.richness_score = meta.richness_score.max(pg.fingerprints.richness_score);
                    if meta.opening_code == 0 {
                        meta.opening_code = pg.opening_code;
                    }
                    if pg.fingerprints.comment_count > 0 {
                        meta.flags |= FLAG_HAS_COMMENTS;
                    }
                    if pg.fingerprints.branch_count > 0 {
                        meta.flags |= FLAG_HAS_VARIATIONS;
                    }
                    let mut pending_players = HashMap::new();
                    let mut pending_pcounts = HashMap::new();
                    if meta.black_id == UNKNOWN_PLAYER_ID && !meta.pb_raw.is_empty() {
                        meta.black_id = self.resolve_or_stage_player(
                            &mut batch,
                            &mut pending_players,
                            &meta.pb_raw,
                            &meta.br_raw,
                            meta.played_date,
                        )?;
                    }
                    if meta.white_id == UNKNOWN_PLAYER_ID && !meta.pw_raw.is_empty() {
                        meta.white_id = self.resolve_or_stage_player(
                            &mut batch,
                            &mut pending_players,
                            &meta.pw_raw,
                            &meta.wr_raw,
                            meta.played_date,
                        )?;
                    }
                    if old_bid != UNKNOWN_PLAYER_ID {
                        batch.remove(
                            &self.ks_player_games,
                            player_game_key(old_bid, old_date, false, gid),
                        );
                        if !meta.is_trashed() {
                            *pending_pcounts.entry(old_bid).or_insert(0) -= 1;
                        }
                    }
                    if old_wid != UNKNOWN_PLAYER_ID {
                        batch.remove(
                            &self.ks_player_games,
                            player_game_key(old_wid, old_date, true, gid),
                        );
                        if !meta.is_trashed() && old_wid != old_bid {
                            *pending_pcounts.entry(old_wid).or_insert(0) -= 1;
                        }
                    }
                    Self::remove_player_opening_idx(
                        &mut batch,
                        &self.ks_sys,
                        old_bid,
                        old_wid,
                        old_op,
                        old_date,
                        gid,
                    );
                    // Stage fresh style rows at new played_date; skip moving old disk style rows in reindex!
                    self.stage_style_rows(
                        &mut batch,
                        &mut pending_pcounts,
                        &meta,
                        &pg.style_black,
                        &pg.style_white,
                    )?;
                    meta.updated_ms = now;
                    self.reindex_date_if_changed(&mut batch, &meta, old_date, false);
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
                    self.save_game_counters(&mut batch);
                    batch.commit()?;
                    self.commit_stats(next_stats);
                    self.apply_collection_updates(pending_colls);
                    self.commit_pending_players(pending_players);
                    self.apply_player_count_deltas(pending_pcounts);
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
        let mut batch = self.db.batch();
        let mut pending_colls = HashMap::new();
        let mut pending_players = HashMap::new();
        let mut pending_pcounts = HashMap::new();
        let black_id = self.resolve_or_stage_player(
            &mut batch,
            &mut pending_players,
            &pg.pb_raw,
            &pg.br_raw,
            pg.played_date,
        )?;
        let white_id = self.resolve_or_stage_player(
            &mut batch,
            &mut pending_players,
            &pg.pw_raw,
            &pg.wr_raw,
            pg.played_date,
        )?;
        let (gid, meta, edition) =
            self.build_new_game_records(&pg, collection_id, black_id, white_id);
        batch.insert(&self.ks_meta, game_key(gid), postcard::to_allocvec(&meta)?);
        batch.insert(
            &self.ks_sgf,
            edition_key(gid, 0),
            postcard::to_allocvec(&edition)?,
        );
        self.stage_style_rows(
            &mut batch,
            &mut pending_pcounts,
            &meta,
            &pg.style_black,
            &pg.style_white,
        )?;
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
        self.commit_pending_players(pending_players);
        self.apply_player_count_deltas(pending_pcounts);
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
        let old_bid = meta.black_id;
        let old_wid = meta.white_id;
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
            let mut pending_players = HashMap::new();
            let mut pending_pcounts = HashMap::new();
            if meta.black_id == UNKNOWN_PLAYER_ID && !meta.pb_raw.is_empty() {
                meta.black_id = self.resolve_or_stage_player(
                    &mut batch,
                    &mut pending_players,
                    &meta.pb_raw,
                    &meta.br_raw,
                    meta.played_date,
                )?;
            }
            if meta.white_id == UNKNOWN_PLAYER_ID && !meta.pw_raw.is_empty() {
                meta.white_id = self.resolve_or_stage_player(
                    &mut batch,
                    &mut pending_players,
                    &meta.pw_raw,
                    &meta.wr_raw,
                    meta.played_date,
                )?;
            }
            let old_op = meta.opening_code;
            if meta.opening_code == 0 {
                meta.opening_code = pg.opening_code;
            }
            self.reindex_date_if_changed(&mut batch, meta, old_date, true);
            if old_bid != meta.black_id || old_wid != meta.white_id {
                self.rekey_player_style_rows(
                    &mut batch,
                    &mut pending_pcounts,
                    meta,
                    old_date,
                    old_bid,
                    old_wid,
                    &pg.style_black,
                    &pg.style_white,
                )?;
            }
            if old_op != meta.opening_code
                || old_date != meta.played_date
                || old_bid != meta.black_id
                || old_wid != meta.white_id
            {
                Self::remove_player_opening_idx(
                    &mut batch,
                    &self.ks_sys,
                    old_bid,
                    old_wid,
                    old_op,
                    old_date,
                    gid,
                );
                Self::insert_player_opening_idx(&mut batch, &self.ks_sys, meta);
            }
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
            self.save_game_counters(&mut batch);
            batch.commit()?;
            self.apply_collection_updates(pending_colls);
            self.commit_pending_players(pending_players);
            self.apply_player_count_deltas(pending_pcounts);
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
        let mut pending_players = HashMap::new();
        let mut pending_pcounts = HashMap::new();
        if meta.black_id == UNKNOWN_PLAYER_ID && !meta.pb_raw.is_empty() {
            meta.black_id = self.resolve_or_stage_player(
                &mut batch,
                &mut pending_players,
                &meta.pb_raw,
                &meta.br_raw,
                meta.played_date,
            )?;
        }
        if meta.white_id == UNKNOWN_PLAYER_ID && !meta.pw_raw.is_empty() {
            meta.white_id = self.resolve_or_stage_player(
                &mut batch,
                &mut pending_players,
                &meta.pw_raw,
                &meta.wr_raw,
                meta.played_date,
            )?;
        }
        let old_op = meta.opening_code;
        if meta.opening_code == 0 {
            meta.opening_code = pg.opening_code;
        }
        if pg.fingerprints.richness_score > meta.richness_score {
            meta.richness_score = pg.fingerprints.richness_score;
            meta.default_edition_id = new_ed_id;
        }
        self.reindex_date_if_changed(&mut batch, meta, old_date, true);
        if old_bid != meta.black_id || old_wid != meta.white_id {
            self.rekey_player_style_rows(
                &mut batch,
                &mut pending_pcounts,
                meta,
                old_date,
                old_bid,
                old_wid,
                &pg.style_black,
                &pg.style_white,
            )?;
        }
        if old_op != meta.opening_code
            || old_date != meta.played_date
            || old_bid != meta.black_id
            || old_wid != meta.white_id
        {
            Self::remove_player_opening_idx(
                &mut batch,
                &self.ks_sys,
                old_bid,
                old_wid,
                old_op,
                old_date,
                gid,
            );
            Self::insert_player_opening_idx(&mut batch, &self.ks_sys, meta);
        }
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
        self.save_game_counters(&mut batch);
        batch.commit()?;
        self.commit_stats(next_stats);
        self.apply_collection_updates(pending_colls);
        self.commit_pending_players(pending_players);
        self.apply_player_count_deltas(pending_pcounts);
        self.insert_summary_row(meta, Some(old_date));
        Ok(IngestOutcome::NewEdition(gid, new_ed_id))
    }

    fn reindex_date_if_changed(
        &self,
        batch: &mut OwnedWriteBatch,
        meta: &GameMeta,
        old_date: u32,
        move_player_rows: bool,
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
        if move_player_rows {
            for (pid, is_white) in [(meta.black_id, false), (meta.white_id, true)] {
                if pid == UNKNOWN_PLAYER_ID {
                    continue;
                }
                let old_k = player_game_key(pid, old_date, is_white, meta.game_id);
                if let Ok(Some(val)) = self.ks_player_games.get(old_k) {
                    batch.remove(&self.ks_player_games, old_k);
                    batch.insert(
                        &self.ks_player_games,
                        player_game_key(pid, meta.played_date, is_white, meta.game_id),
                        val,
                    );
                }
            }
            Self::remove_player_opening_idx(
                batch,
                &self.ks_sys,
                meta.black_id,
                meta.white_id,
                meta.opening_code,
                old_date,
                meta.game_id,
            );
            Self::insert_player_opening_idx(batch, &self.ks_sys, meta);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rekey_player_style_rows(
        &self,
        batch: &mut OwnedWriteBatch,
        pcounts: &mut HashMap<u32, i64>,
        meta: &GameMeta,
        old_date: u32,
        old_bid: u32,
        old_wid: u32,
        fallback_b: &PerGameStyleVec,
        fallback_w: &PerGameStyleVec,
    ) -> DbResult<()> {
        let trashed_bit = if meta.is_trashed() {
            STYLE_FLAG_TRASHED
        } else {
            0
        };
        for (old_id, new_id, is_white, fb) in [
            (old_bid, meta.black_id, false, fallback_b),
            (old_wid, meta.white_id, true, fallback_w),
        ] {
            if old_id == new_id {
                continue;
            }
            let mut moved_blob: Option<Vec<u8>> = None;
            if old_id != UNKNOWN_PLAYER_ID {
                let old_k = player_game_key(old_id, old_date, is_white, meta.game_id);
                if let Some(val) = self.ks_player_games.get(old_k)? {
                    moved_blob = Some(val.to_vec());
                }
                batch.remove(&self.ks_player_games, old_k);
            }
            if new_id != UNKNOWN_PLAYER_ID {
                let bytes = match moved_blob {
                    Some(b) => b,
                    None => {
                        let mut sv = fb.clone();
                        sv.flags = (sv.flags & !STYLE_FLAG_TRASHED) | trashed_bit;
                        postcard::to_allocvec(&sv)?
                    }
                };
                batch.insert(
                    &self.ks_player_games,
                    player_game_key(new_id, meta.played_date, is_white, meta.game_id),
                    bytes,
                );
            }
        }
        if !meta.is_trashed() {
            record_distinct_pcount_delta(pcounts, old_bid, old_wid, meta.black_id, meta.white_id);
        }
        Ok(())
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
        let old_bid = meta.black_id;
        let old_wid = meta.white_id;
        let mut pb_changed = false;
        let mut pw_changed = false;
        if let Some(gn) = game_name {
            meta.game_name = gn;
        }
        if let Some(b) = pb
            && b != meta.pb_raw
        {
            meta.pb_raw = b;
            pb_changed = true;
        }
        if let Some(w) = pw
            && w != meta.pw_raw
        {
            meta.pw_raw = w;
            pw_changed = true;
        }
        if let Some(ev) = event {
            meta.event = ev;
        }
        meta.flags |= FLAG_USER_EDITED;
        let mut batch = self.db.batch();
        let mut pending_players = HashMap::new();
        let mut pending_pcounts = HashMap::new();
        if pb_changed {
            meta.black_id = self.resolve_or_stage_player(
                &mut batch,
                &mut pending_players,
                &meta.pb_raw,
                &meta.br_raw,
                meta.played_date,
            )?;
        }
        if pw_changed {
            meta.white_id = self.resolve_or_stage_player(
                &mut batch,
                &mut pending_players,
                &meta.pw_raw,
                &meta.wr_raw,
                meta.played_date,
            )?;
        }
        if old_bid != meta.black_id || old_wid != meta.white_id {
            let old_op = meta.opening_code;
            let need_fallback = (old_bid == UNKNOWN_PLAYER_ID && meta.black_id != UNKNOWN_PLAYER_ID)
                || (old_wid == UNKNOWN_PLAYER_ID && meta.white_id != UNKNOWN_PLAYER_ID);
            let (fb_b, fb_w) = if need_fallback
                && let Some(ed0) = self.get_game_edition(game_id, 0)?
                && let Ok(tree) = kata_core::parse_sgf(&String::from_utf8_lossy(&ed0.utf8_sgf))
            {
                let (sb, sw, opening) = extract_l1_style_and_opening(&tree, meta.result);
                if meta.opening_code == 0 {
                    meta.opening_code = opening;
                }
                (sb, sw)
            } else {
                (PerGameStyleVec::default(), PerGameStyleVec::default())
            };
            self.rekey_player_style_rows(
                &mut batch,
                &mut pending_pcounts,
                &meta,
                meta.played_date,
                old_bid,
                old_wid,
                &fb_b,
                &fb_w,
            )?;
            Self::remove_player_opening_idx(
                &mut batch,
                &self.ks_sys,
                old_bid,
                old_wid,
                old_op,
                meta.played_date,
                game_id,
            );
            Self::insert_player_opening_idx(&mut batch, &self.ks_sys, &meta);
        }
        meta.updated_ms = now_unix_ms();
        batch.insert(&self.ks_meta, game_key(game_id), postcard::to_allocvec(&meta)?);
        if !pending_players.is_empty() {
            self.save_game_counters(&mut batch);
        }
        batch.commit()?;
        self.commit_pending_players(pending_players);
        self.apply_player_count_deltas(pending_pcounts);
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
            let (mut sb, mut sw, opening) = extract_l1_style_and_opening(&tree, meta.result);
            let old_op = meta.opening_code;
            meta.opening_code = opening;
            if old_op != opening {
                Self::remove_player_opening_idx(
                    &mut batch,
                    &self.ks_sys,
                    meta.black_id,
                    meta.white_id,
                    old_op,
                    meta.played_date,
                    game_id,
                );
                Self::insert_player_opening_idx(&mut batch, &self.ks_sys, &meta);
            }
            let trashed_bit = if meta.is_trashed() {
                STYLE_FLAG_TRASHED
            } else {
                0
            };
            let preserve_l2 = old_canon == fp.canonical_hash;
            let copy_l2 = |dst: &mut PerGameStyleVec, key: [u8; 17]| {
                if preserve_l2
                    && let Ok(Some(raw)) = self.ks_player_games.get(key)
                    && let Ok(prev) = postcard::from_bytes::<PerGameStyleVec>(&raw)
                    && prev.ai_analyzed
                {
                    dst.ai_analyzed = true;
                    dst.avg_delta_stdev = prev.avg_delta_stdev;
                    dst.opening_acpl = prev.opening_acpl;
                    dst.middlegame_acpl = prev.middlegame_acpl;
                    dst.endgame_acpl = prev.endgame_acpl;
                    dst.top1_match_ratio = prev.top1_match_ratio;
                }
            };
            if meta.black_id != UNKNOWN_PLAYER_ID {
                let bk = player_game_key(meta.black_id, meta.played_date, false, game_id);
                copy_l2(&mut sb, bk);
                sb.flags = (sb.flags & !STYLE_FLAG_TRASHED) | trashed_bit;
                batch.insert(
                    &self.ks_player_games,
                    bk,
                    postcard::to_allocvec(&sb)?,
                );
            }
            if meta.white_id != UNKNOWN_PLAYER_ID {
                let wk = player_game_key(meta.white_id, meta.played_date, true, game_id);
                copy_l2(&mut sw, wk);
                sw.flags = (sw.flags & !STYLE_FLAG_TRASHED) | trashed_bit;
                batch.insert(
                    &self.ks_player_games,
                    wk,
                    postcard::to_allocvec(&sw)?,
                );
            }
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
        meta.flags |= FLAG_USER_EDITED;
        // Clear cached translations for this game so edited SGFs never show stale text.
        let mut tr_prefix = [0u8; 9];
        tr_prefix[0] = EXT_TRANSLATION;
        tr_prefix[1..9].copy_from_slice(&game_id.to_be_bytes());
        for guard in self.ks_ext.prefix(tr_prefix) {
            let (k, _) = guard.into_inner()?;
            batch.remove(&self.ks_ext, k);
        }
        meta.flags &= !FLAG_HAS_I18N;
        // Preserve AI eval and Coach cache on comment-only edits; drop them only when
        // the canonical mainline signature changes.
        let new_sig = kata_core::mainline_sig(&tree);
        if let Some(raw_ai) = self.ks_ext.get(ext_key(EXT_AI_EVAL, game_id))? {
            let stale_ai = postcard::from_bytes::<crate::l2_eval::GameAiEval>(&raw_ai)
                .ok()
                .is_none_or(|ev| ev.edition_id == edition_id && ev.mainline_sig != new_sig);
            if stale_ai {
                batch.remove(&self.ks_ext, ext_key(EXT_AI_EVAL, game_id));
                meta.flags &= !FLAG_AI_ANALYZED;
            }
        }
        if let Some(raw_coach) = self.ks_ext.get(ext_key(EXT_COACH, game_id))? {
            let stale_coach = serde_json::from_slice::<serde_json::Value>(&raw_coach)
                .ok()
                .and_then(|v| v.get("sg").and_then(|s| s.as_str()).map(str::to_string))
                .is_none_or(|sg| sg != new_sig);
            if stale_coach {
                batch.remove(&self.ks_ext, ext_key(EXT_COACH, game_id));
                meta.flags &= !FLAG_HAS_COACH;
            }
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
        let mut pending_colls = HashMap::new();
        let mut pending_pcounts = HashMap::new();
        if trashed {
            meta.flags |= FLAG_TRASHED;
            batch.insert(&self.ks_sys, trash_idx_key(meta.played_date, game_id), []);
        } else {
            meta.flags &= !FLAG_TRASHED;
            batch.remove(&self.ks_sys, trash_idx_key(meta.played_date, game_id));
        }
        let d_coll: i64 = if trashed { -1 } else { 1 };
        for &cid in &meta.collections {
            self.stage_collection_delta(&mut batch, &mut pending_colls, cid, d_coll)?;
        }
        for (pid, is_white) in [(meta.black_id, false), (meta.white_id, true)] {
            if pid == UNKNOWN_PLAYER_ID {
                continue;
            }
            let pk = player_game_key(pid, meta.played_date, is_white, game_id);
            if let Some(bytes) = self.ks_player_games.get(pk)?
                && let Ok(mut sv) = postcard::from_bytes::<PerGameStyleVec>(&bytes)
            {
                if trashed {
                    sv.flags |= STYLE_FLAG_TRASHED;
                } else {
                    sv.flags &= !STYLE_FLAG_TRASHED;
                }
                batch.insert(&self.ks_player_games, pk, postcard::to_allocvec(&sv)?);
                if !is_white || pid != meta.black_id {
                    *pending_pcounts.entry(pid).or_insert(0) += d_coll;
                }
            }
        }
        meta.updated_ms = now_unix_ms();
        batch.insert(&self.ks_meta, game_key(game_id), postcard::to_allocvec(&meta)?);
        let d_trash = if trashed { 1 } else { -1 };
        let next_stats = self.save_stats_delta(&mut batch, 0, d_trash, 0);
        batch.commit()?;
        self.commit_stats(next_stats);
        self.apply_collection_updates(pending_colls);
        self.apply_player_count_deltas(pending_pcounts);
        self.insert_summary_row(&meta, None);
        Ok(())
    }

    /// Permanently delete a game using stored edition hashes (zero SGF re-parsing!).
    pub fn purge_game(&self, game_id: u64) -> DbResult<()> {
        let _g = self.lock_write();
        let mut batch = self.db.batch();
        let mut pending_colls = HashMap::new();
        let mut pending_pcounts = HashMap::new();
        let Some((removed_date, was_trashed, ed_count)) = self.stage_purge_game(
            &mut batch,
            &mut pending_colls,
            &mut pending_pcounts,
            game_id,
        )?
        else {
            return Ok(());
        };
        let d_trash = if was_trashed { -1 } else { 0 };
        let next_stats = self.save_stats_delta(&mut batch, -1, d_trash, -(ed_count as i64));
        batch.commit()?;
        self.commit_stats(next_stats);
        self.apply_collection_updates(pending_colls);
        self.apply_player_count_deltas(pending_pcounts);
        self.remove_summary_row(removed_date, game_id);
        Ok(())
    }

    fn stage_purge_game(
        &self,
        batch: &mut OwnedWriteBatch,
        pending_colls: &mut HashMap<u32, CollectionMeta>,
        pending_pcounts: &mut HashMap<u32, i64>,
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

        for (pid, is_white) in [(meta.black_id, false), (meta.white_id, true)] {
            if pid == UNKNOWN_PLAYER_ID {
                continue;
            }
            batch.remove(
                &self.ks_player_games,
                player_game_key(pid, meta.played_date, is_white, game_id),
            );
            if !was_trashed && (!is_white || pid != meta.black_id) {
                *pending_pcounts.entry(pid).or_insert(0) -= 1;
            }
        }
        Self::remove_player_opening_idx(
            batch,
            &self.ks_sys,
            meta.black_id,
            meta.white_id,
            meta.opening_code,
            meta.played_date,
            game_id,
        );

        for &cid in &meta.collections {
            batch.remove(&self.ks_sys, coll_member_key(cid, meta.played_date, game_id));
            if !was_trashed {
                self.stage_collection_delta(batch, pending_colls, cid, -1)?;
            }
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
            let mut pending_pcounts = HashMap::new();
            let mut removed_rows = Vec::with_capacity(ids.len());
            let mut d_games = 0i64;
            let mut d_trash = 0i64;
            let mut d_eds = 0i64;
            for gid in ids {
                if let Some((dt, was_t, eds)) = self.stage_purge_game(
                    &mut batch,
                    &mut pending_colls,
                    &mut pending_pcounts,
                    gid,
                )? {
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
            self.apply_player_count_deltas(pending_pcounts);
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
        let matched_pids = if needle.is_empty() {
            HashSet::new()
        } else {
            self.players
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .matching_player_ids(&needle)
        };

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
                if !meta_matches_query(&meta, q, &needle, &matched_pids) {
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
                if !meta_matches_query(&meta, q, &needle, &matched_pids) {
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

        // Fast (player, opening) secondary index path once backfill marker is committed.
        if let (Some(pid), Some(op)) = (q.player_id, q.opening_code)
            && q.collection_id.is_none()
            && op != OPENING_UNKNOWN
            && self
                .ks_sys
                .get(sys_meta_key("player_opening_idx_v1"))?
                .is_some()
        {
            let (start_k, end_k) = player_opening_range(pid, op);
            let mut out = Vec::new();
            let mut skipped = 0usize;
            for guard in self.ks_sys.range(start_k..=end_k).rev() {
                let (k, _) = guard.into_inner()?;
                if k.len() != 20 {
                    continue;
                }
                let mut gid_b = [0u8; 8];
                gid_b.copy_from_slice(&k[12..20]);
                let gid = u64::from_be_bytes(gid_b);
                let Some(meta) = self.get_game_meta(gid)? else {
                    continue;
                };
                if !meta_matches_query(&meta, q, &needle, &matched_pids) {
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

        // Fast player covering index path (instant even at 500k+ games).
        if let Some(pid) = q.player_id
            && q.collection_id.is_none()
        {
            let (start_k, end_k) = player_game_range(pid, 0, u32::MAX);
            let mut out = Vec::new();
            let mut seen_gids: HashSet<u64> = HashSet::new();
            let mut skipped = 0usize;
            for guard in self.ks_player_games.range(start_k..=end_k).rev() {
                let (k, v) = guard.into_inner()?;
                if k.len() != 17 {
                    continue;
                }
                if !q.include_trashed
                    && !q.only_trashed
                    && let Ok(sv) = postcard::from_bytes::<PerGameStyleVec>(&v)
                    && (sv.flags & STYLE_FLAG_TRASHED) != 0
                {
                    continue;
                }
                let mut gid_b = [0u8; 8];
                gid_b.copy_from_slice(&k[9..17]);
                let gid = u64::from_be_bytes(gid_b);
                if !seen_gids.insert(gid) {
                    continue;
                }
                let Some(meta) = self.get_game_meta(gid)? else {
                    continue;
                };
                if !meta_matches_query(&meta, q, &needle, &matched_pids) {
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

        // In-memory index path (<= 100k games).
        let matched_ids: Option<Vec<u64>> = {
            let guard = self.summaries.read().unwrap_or_else(|e| e.into_inner());
            guard.as_ref().map(|map| {
                map.values()
                    .rev()
                    .filter(|r| r.matches(q, &needle, &matched_pids))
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
            if !SummaryRow::from_meta(&meta).matches(q, &needle, &matched_pids) {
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

    /// Paginated game listing supporting expanded filters, `sort_asc`, O(1)
    /// unfiltered totals, and capped streaming counts (`5_000+`) above 100k games.
    pub fn list_games_paged(&self, q: &GameQuery) -> DbResult<GamePage> {
        const STREAM_COUNT_CAP: usize = 5_000;
        let limit = if q.limit == 0 { 50 } else { q.limit };
        let needle = q.text.trim().to_lowercase();
        let matched_pids = if needle.is_empty() {
            HashSet::new()
        } else {
            self.players
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .matching_player_ids(&needle)
        };
        let has_secondary = !needle.is_empty()
            || q.only_commented
            || q.only_ai
            || q.only_variations
            || q.only_coach
            || q.only_i18n
            || q.result_filter != GameResultFilter::All
            || q.date_min.is_some()
            || q.date_max.is_some()
            || q.board_size.is_some()
            || q.opening_code.is_some();

        // Determine O(1) exact total when no secondary filters apply.
        let o1_total: Option<usize> = if !has_secondary {
            if q.only_trashed && q.collection_id.is_none() && q.player_id.is_none() {
                Some(self.stat_trashed_games.load(Ordering::SeqCst) as usize)
            } else if !q.include_trashed && q.collection_id.is_none() && q.player_id.is_none() {
                let total = self.stat_total_games.load(Ordering::SeqCst);
                let trashed = self.stat_trashed_games.load(Ordering::SeqCst);
                Some(total.saturating_sub(trashed) as usize)
            } else if let Some(cid) = q.collection_id
                && q.player_id.is_none()
                && !q.only_trashed
                && !q.include_trashed
            {
                self.coll_cache
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&cid)
                    .map(|m| m.game_count as usize)
            } else if let Some(pid) = q.player_id
                && q.collection_id.is_none()
                && !q.only_trashed
                && !q.include_trashed
            {
                let c = self
                    .player_game_counts
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&pid)
                    .copied()
                    .unwrap_or(0) as usize;
                Some(c)
            } else {
                None
            }
        } else {
            None
        };

        let count_cap = STREAM_COUNT_CAP.max(q.offset.saturating_add(limit).saturating_add(1));
        let need_more_for_page = |out_len: usize, matched: usize| -> bool {
            if out_len < limit {
                true
            } else if o1_total.is_some() {
                false
            } else {
                matched < count_cap
            }
        };

        // Fast trash path.
        if q.only_trashed {
            let mut items = Vec::new();
            let mut matched = 0usize;
            let mut capped = false;
            let mut handle = |k: &[u8]| -> DbResult<bool> {
                if k.len() != 13 {
                    return Ok(true);
                }
                if !has_secondary
                    && q.player_id.is_none()
                    && q.collection_id.is_none()
                    && matched < q.offset
                {
                    matched += 1;
                    return Ok(true);
                }
                let mut gid_b = [0u8; 8];
                gid_b.copy_from_slice(&k[5..13]);
                let gid = u64::from_be_bytes(gid_b);
                let Some(meta) = self.get_game_meta(gid)? else {
                    return Ok(true);
                };
                if !meta_matches_query(&meta, q, &needle, &matched_pids) {
                    return Ok(true);
                }
                if !need_more_for_page(items.len(), matched) {
                    capped = true;
                    return Ok(false);
                }
                if matched >= q.offset && items.len() < limit {
                    let ed = meta.default_edition_id;
                    items.push(GameListItem { meta, edition_id: ed });
                }
                matched += 1;
                Ok(need_more_for_page(items.len(), matched))
            };
            let t_start = trash_idx_key(q.date_min.unwrap_or(0), 0);
            let t_end = trash_idx_key(q.date_max.unwrap_or(u32::MAX), u64::MAX);
            if q.sort_asc {
                for guard in self.ks_sys.range(t_start..=t_end) {
                    let (k, _) = guard.into_inner()?;
                    if !handle(&k)? {
                        break;
                    }
                }
            } else {
                for guard in self.ks_sys.range(t_start..=t_end).rev() {
                    let (k, _) = guard.into_inner()?;
                    if !handle(&k)? {
                        break;
                    }
                }
            }
            let (total_matching, total_capped) = match o1_total {
                Some(t) => (t, false),
                None => (matched, capped),
            };
            return Ok(GamePage {
                items,
                total_matching,
                total_capped,
            });
        }

        // Fast collection path.
        if let Some(cid) = q.collection_id {
            let mut items = Vec::new();
            let mut matched = 0usize;
            let mut capped = false;
            let mut handle = |k: &[u8], v: &[u8]| -> DbResult<bool> {
                if k.len() != 17 || v.len() != 2 {
                    return Ok(true);
                }
                let mut gid_b = [0u8; 8];
                gid_b.copy_from_slice(&k[9..17]);
                let gid = u64::from_be_bytes(gid_b);
                let mut ed_b = [0u8; 2];
                ed_b.copy_from_slice(v);
                let edition_id = u16::from_be_bytes(ed_b);
                let Some(meta) = self.get_game_meta(gid)? else {
                    return Ok(true);
                };
                if !meta_matches_query(&meta, q, &needle, &matched_pids) {
                    return Ok(true);
                }
                if matched >= q.offset && items.len() < limit {
                    items.push(GameListItem { meta, edition_id });
                }
                matched += 1;
                if items.len() >= limit && o1_total.is_none() && matched >= count_cap {
                    capped = true;
                    return Ok(false);
                }
                Ok(need_more_for_page(items.len(), matched))
            };
            if q.sort_asc {
                for guard in self.ks_sys.prefix(coll_member_prefix(cid)) {
                    let (k, v) = guard.into_inner()?;
                    if !handle(&k, &v)? {
                        break;
                    }
                }
            } else {
                for guard in self.ks_sys.prefix(coll_member_prefix(cid)).rev() {
                    let (k, v) = guard.into_inner()?;
                    if !handle(&k, &v)? {
                        break;
                    }
                }
            }
            let (total_matching, total_capped) = match o1_total {
                Some(t) => (t, false),
                None => (matched, capped),
            };
            return Ok(GamePage {
                items,
                total_matching,
                total_capped,
            });
        }

        // Fast (player, opening) secondary index path.
        if let (Some(pid), Some(op)) = (q.player_id, q.opening_code)
            && q.collection_id.is_none()
            && op != OPENING_UNKNOWN
            && self
                .ks_sys
                .get(sys_meta_key("player_opening_idx_v1"))?
                .is_some()
        {
            let (start_k, end_k) = player_opening_range(pid, op);
            let mut items = Vec::new();
            let mut matched = 0usize;
            let mut capped = false;
            let mut handle = |k: &[u8]| -> DbResult<bool> {
                if k.len() != 20 {
                    return Ok(true);
                }
                let mut gid_b = [0u8; 8];
                gid_b.copy_from_slice(&k[12..20]);
                let gid = u64::from_be_bytes(gid_b);
                let Some(meta) = self.get_game_meta(gid)? else {
                    return Ok(true);
                };
                if !meta_matches_query(&meta, q, &needle, &matched_pids) {
                    return Ok(true);
                }
                if matched >= q.offset && items.len() < limit {
                    let ed = meta.default_edition_id;
                    items.push(GameListItem { meta, edition_id: ed });
                }
                matched += 1;
                if items.len() >= limit && matched >= count_cap {
                    capped = true;
                    return Ok(false);
                }
                Ok(true)
            };
            if q.sort_asc {
                for guard in self.ks_sys.range(start_k..=end_k) {
                    let (k, _) = guard.into_inner()?;
                    if !handle(&k)? {
                        break;
                    }
                }
            } else {
                for guard in self.ks_sys.range(start_k..=end_k).rev() {
                    let (k, _) = guard.into_inner()?;
                    if !handle(&k)? {
                        break;
                    }
                }
            }
            return Ok(GamePage {
                items,
                total_matching: matched,
                total_capped: capped,
            });
        }

        // Fast player covering index path.
        if let Some(pid) = q.player_id
            && q.collection_id.is_none()
        {
            let (start_k, end_k) = player_game_range(pid, q.date_min.unwrap_or(0), q.date_max.unwrap_or(u32::MAX));
            let mut items = Vec::new();
            let mut seen_gids: HashSet<u64> = HashSet::new();
            let mut matched = 0usize;
            let mut capped = false;
            let mut handle = |k: &[u8], v: &[u8]| -> DbResult<bool> {
                if k.len() != 17 {
                    return Ok(true);
                }
                if !q.include_trashed
                    && !q.only_trashed
                    && let Ok(sv) = postcard::from_bytes::<PerGameStyleVec>(v)
                    && (sv.flags & STYLE_FLAG_TRASHED) != 0
                {
                    return Ok(true);
                }
                let mut gid_b = [0u8; 8];
                gid_b.copy_from_slice(&k[9..17]);
                let gid = u64::from_be_bytes(gid_b);
                if !seen_gids.insert(gid) {
                    return Ok(true);
                }
                let Some(meta) = self.get_game_meta(gid)? else {
                    return Ok(true);
                };
                if !meta_matches_query(&meta, q, &needle, &matched_pids) {
                    return Ok(true);
                }
                if matched >= q.offset && items.len() < limit {
                    let ed = meta.default_edition_id;
                    items.push(GameListItem { meta, edition_id: ed });
                }
                matched += 1;
                if items.len() >= limit && o1_total.is_none() && matched >= count_cap {
                    capped = true;
                    return Ok(false);
                }
                Ok(need_more_for_page(items.len(), matched))
            };
            if q.sort_asc {
                for guard in self.ks_player_games.range(start_k..=end_k) {
                    let (k, v) = guard.into_inner()?;
                    if !handle(&k, &v)? {
                        break;
                    }
                }
            } else {
                for guard in self.ks_player_games.range(start_k..=end_k).rev() {
                    let (k, v) = guard.into_inner()?;
                    if !handle(&k, &v)? {
                        break;
                    }
                }
            }
            let (total_matching, total_capped) = match o1_total {
                Some(t) => (t, false),
                None => (matched, capped),
            };
            return Ok(GamePage {
                items,
                total_matching,
                total_capped,
            });
        }

        // Exact in-memory index path (<= 100k games).
        let mem_res: Option<(Vec<u64>, usize)> = {
            let guard = self.summaries.read().unwrap_or_else(|e| e.into_inner());
            guard.as_ref().map(|map| {
                let mut ids = Vec::with_capacity(limit);
                if let Some(exact_total) = o1_total
                    && !has_secondary
                {
                    if q.sort_asc {
                        ids.extend(
                            map.values()
                                .filter(|r| r.matches(q, &needle, &matched_pids))
                                .skip(q.offset)
                                .take(limit)
                                .map(|r| r.game_id),
                        );
                    } else {
                        ids.extend(
                            map.values()
                                .rev()
                                .filter(|r| r.matches(q, &needle, &matched_pids))
                                .skip(q.offset)
                                .take(limit)
                                .map(|r| r.game_id),
                        );
                    }
                    return (ids, exact_total);
                }
                let mut total = 0usize;
                if q.sort_asc {
                    for r in map.values() {
                        if r.matches(q, &needle, &matched_pids) {
                            if total >= q.offset && ids.len() < limit {
                                ids.push(r.game_id);
                            }
                            total += 1;
                        }
                    }
                } else {
                    for r in map.values().rev() {
                        if r.matches(q, &needle, &matched_pids) {
                            if total >= q.offset && ids.len() < limit {
                                ids.push(r.game_id);
                            }
                            total += 1;
                        }
                    }
                }
                (ids, total)
            })
        };
        if let Some((ids, total_matching)) = mem_res {
            let mut items = Vec::with_capacity(ids.len());
            for gid in ids {
                if let Some(meta) = self.get_game_meta(gid)? {
                    let ed = meta.default_edition_id;
                    items.push(GameListItem { meta, edition_id: ed });
                }
            }
            return Ok(GamePage {
                items,
                total_matching,
                total_capped: false,
            });
        }

        // Streaming fallback over date index (> 100k games).
        let mut items = Vec::new();
        let mut matched = 0usize;
        let mut capped = false;
        let mut handle = |k: &[u8]| -> DbResult<bool> {
            if k.len() != 13 {
                return Ok(true);
            }
            let mut gid_b = [0u8; 8];
            gid_b.copy_from_slice(&k[5..13]);
            let gid = u64::from_be_bytes(gid_b);
            let Some(meta) = self.get_game_meta(gid)? else {
                return Ok(true);
            };
            if !meta_matches_query(&meta, q, &needle, &matched_pids) {
                return Ok(true);
            }
            if matched >= q.offset && items.len() < limit {
                let ed = meta.default_edition_id;
                items.push(GameListItem { meta, edition_id: ed });
            }
            matched += 1;
            if items.len() >= limit && o1_total.is_none() && matched >= count_cap {
                capped = true;
                return Ok(false);
            }
            Ok(need_more_for_page(items.len(), matched))
        };
        let d_start = date_idx_key(q.date_min.unwrap_or(0), 0);
        let d_end = date_idx_key(q.date_max.unwrap_or(u32::MAX), u64::MAX);
        if q.sort_asc {
            for guard in self.ks_sys.range(d_start..=d_end) {
                let (k, _) = guard.into_inner()?;
                if !handle(&k)? {
                    break;
                }
            }
        } else {
            for guard in self.ks_sys.range(d_start..=d_end).rev() {
                let (k, _) = guard.into_inner()?;
                if !handle(&k)? {
                    break;
                }
            }
        }
        let (total_matching, total_capped) = match o1_total {
            Some(t) => (t, false),
            None => (matched, capped),
        };
        Ok(GamePage {
            items,
            total_matching,
            total_capped,
        })
    }

    /// Return up to `max_ids` matching game IDs for persistent cross-page batch selection.
    pub fn list_matching_game_ids(&self, q: &GameQuery, max_ids: usize) -> DbResult<Vec<u64>> {
        let cap = if max_ids == 0 { 10_000 } else { max_ids };
        let page_size = 500usize.min(cap);
        let mut ids = Vec::new();
        let mut offset = 0usize;
        while ids.len() < cap {
            let mut pq = q.clone();
            pq.offset = offset;
            pq.limit = page_size.min(cap - ids.len());
            let page = self.list_games_paged(&pq)?;
            if page.items.is_empty() {
                break;
            }
            let fetched = page.items.len();
            ids.extend(page.items.into_iter().map(|it| it.meta.game_id));
            if fetched < pq.limit {
                break;
            }
            offset += fetched;
        }
        Ok(ids)
    }
    pub fn stats(&self) -> DbResult<DbStats> {
        let total_collections = self
            .coll_cache
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .len() as u64;
        let total_players = self.stat_total_players.load(Ordering::SeqCst);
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
        let Some(mut meta) = self.get_game_meta(game_id)? else {
            return Ok(());
        };
        let mut batch = self.db.batch();
        batch.insert(&self.ks_ext, ext_key(kind, game_id), payload);
        match kind {
            EXT_AI_EVAL => meta.flags |= FLAG_AI_ANALYZED,
            EXT_COACH => meta.flags |= FLAG_HAS_COACH,
            _ => {}
        }
        meta.updated_ms = now_unix_ms();
        batch.insert(
            &self.ks_meta,
            game_key(game_id),
            postcard::to_allocvec(&meta)?,
        );
        batch.commit()?;
        self.insert_summary_row(&meta, None);
        Ok(())
    }

    pub fn get_ext(&self, kind: u8, game_id: u64) -> DbResult<Option<Vec<u8>>> {
        Ok(self.ks_ext.get(ext_key(kind, game_id))?.map(|s| s.to_vec()))
    }

    /// Atomically persist a compact `GameAiEval` in `games_ext[EXT_AI_EVAL]`,
    /// patch L2 fields onto Black & White `player_games` rows (leaving all L1
    /// fields untouched), and set `FLAG_AI_ANALYZED` on `GameMeta`.
    pub fn put_game_ai_eval_and_backfill(
        &self,
        game_id: u64,
        eval: &crate::l2_eval::GameAiEval,
        black_patch: crate::l2_eval::L2StylePatch,
        white_patch: crate::l2_eval::L2StylePatch,
    ) -> DbResult<bool> {
        let _g = self.lock_write();
        let Some(mut meta) = self.get_game_meta(game_id)? else {
            return Ok(false);
        };
        if meta.default_edition_id != eval.edition_id {
            return Ok(false);
        }
        let patch_vec = |raw_opt: Option<fjall::Slice>,
                         patch: crate::l2_eval::L2StylePatch|
         -> DbResult<Option<Vec<u8>>> {
            let Some(slice) = raw_opt else {
                return Ok(None);
            };
            let mut style: PerGameStyleVec = postcard::from_bytes(&slice)?;
            style.ai_analyzed = true;
            style.avg_delta_stdev = patch.avg_delta_stdev;
            style.opening_acpl = patch.opening_acpl;
            style.middlegame_acpl = patch.middlegame_acpl;
            style.endgame_acpl = patch.endgame_acpl;
            style.top1_match_ratio = patch.top1_match_ratio;
            Ok(Some(postcard::to_allocvec(&style)?))
        };

        let b_key = player_game_key(meta.black_id, meta.played_date, false, game_id);
        let w_key = player_game_key(meta.white_id, meta.played_date, true, game_id);
        let b_bytes = if meta.black_id != UNKNOWN_PLAYER_ID {
            patch_vec(self.ks_player_games.get(b_key)?, black_patch)?
        } else {
            None
        };
        let w_bytes = if meta.white_id != UNKNOWN_PLAYER_ID {
            patch_vec(self.ks_player_games.get(w_key)?, white_patch)?
        } else {
            None
        };

        let mut batch = self.db.batch();
        batch.insert(
            &self.ks_ext,
            ext_key(EXT_AI_EVAL, game_id),
            postcard::to_allocvec(eval)?,
        );
        if let Some(bb) = b_bytes {
            batch.insert(&self.ks_player_games, b_key, bb);
        }
        if let Some(wb) = w_bytes {
            batch.insert(&self.ks_player_games, w_key, wb);
        }
        meta.flags |= FLAG_AI_ANALYZED;
        meta.updated_ms = now_unix_ms();
        batch.insert(
            &self.ks_meta,
            game_key(game_id),
            postcard::to_allocvec(&meta)?,
        );
        batch.commit()?;
        self.insert_summary_row(&meta, None);
        Ok(true)
    }

    pub fn get_game_ai_eval(
        &self,
        game_id: u64,
    ) -> DbResult<Option<crate::l2_eval::GameAiEval>> {
        let Some(bytes) = self.get_ext(EXT_AI_EVAL, game_id)? else {
            return Ok(None);
        };
        Ok(Some(postcard::from_bytes::<crate::l2_eval::GameAiEval>(
            &bytes,
        )?))
    }

    /// Persist raw `.coach.json` bytes under `games_ext[EXT_COACH]`, returning
    /// `Ok(false)` if the game no longer exists (no orphan row).
    pub fn put_game_coach_json(&self, game_id: u64, json_bytes: &[u8]) -> DbResult<bool> {
        let _g = self.lock_write();
        let Some(mut meta) = self.get_game_meta(game_id)? else {
            return Ok(false);
        };
        let mut batch = self.db.batch();
        batch.insert(&self.ks_ext, ext_key(EXT_COACH, game_id), json_bytes);
        meta.flags |= FLAG_HAS_COACH;
        meta.updated_ms = now_unix_ms();
        batch.insert(
            &self.ks_meta,
            game_key(game_id),
            postcard::to_allocvec(&meta)?,
        );
        batch.commit()?;
        self.insert_summary_row(&meta, None);
        Ok(true)
    }

    pub fn get_game_coach_json(&self, game_id: u64) -> DbResult<Option<Vec<u8>>> {
        self.get_ext(EXT_COACH, game_id)
    }

    pub fn put_translation(&self, game_id: u64, lang_id: u8, payload: &[u8]) -> DbResult<()> {
        let _g = self.lock_write();
        let Some(mut meta) = self.get_game_meta(game_id)? else {
            return Ok(());
        };
        let mut batch = self.db.batch();
        batch.insert(
            &self.ks_ext,
            ext_lang_key(EXT_TRANSLATION, game_id, lang_id),
            payload,
        );
        meta.flags |= FLAG_HAS_I18N;
        meta.updated_ms = now_unix_ms();
        batch.insert(
            &self.ks_meta,
            game_key(game_id),
            postcard::to_allocvec(&meta)?,
        );
        batch.commit()?;
        self.insert_summary_row(&meta, None);
        Ok(())
    }

    pub fn get_translation(&self, game_id: u64, lang_id: u8) -> DbResult<Option<Vec<u8>>> {
        Ok(self
            .ks_ext
            .get(ext_lang_key(EXT_TRANSLATION, game_id, lang_id))?
            .map(|s| s.to_vec()))
    }

    pub fn get_game_translation(
        &self,
        game_id: u64,
        lang: kata_core::Lang,
    ) -> DbResult<Option<GameTranslation>> {
        let Some(bytes) = self.get_translation(game_id, lang_to_id(lang))? else {
            return Ok(None);
        };
        Ok(Some(postcard::from_bytes::<GameTranslation>(&bytes)?))
    }

    pub fn put_game_translation(&self, game_id: u64, tr: &GameTranslation) -> DbResult<()> {
        let bytes = postcard::to_allocvec(tr)?;
        self.put_translation(game_id, tr.target_lang_id, &bytes)
    }

    pub fn get_cached_phrase(
        &self,
        lang_id: u8,
        normalized_phrase: &str,
    ) -> DbResult<Option<String>> {
        if normalized_phrase.is_empty() || normalized_phrase.len() > 240 {
            return Ok(None);
        }
        let h = *blake3::hash(normalized_phrase.as_bytes()).as_bytes();
        match self.ks_sys.get(phrase_cache_key(lang_id, &h))? {
            Some(v) => Ok(std::str::from_utf8(&v).ok().map(str::to_string)),
            None => Ok(None),
        }
    }

    pub fn put_cached_phrase(
        &self,
        lang_id: u8,
        normalized_phrase: &str,
        translated: &str,
    ) -> DbResult<()> {
        if normalized_phrase.is_empty()
            || normalized_phrase.len() > 240
            || translated.is_empty()
            || translated.len() > 720
        {
            return Ok(());
        }
        let h = *blake3::hash(normalized_phrase.as_bytes()).as_bytes();
        self.ks_sys
            .insert(phrase_cache_key(lang_id, &h), translated.as_bytes())?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Phase 2: Players, Custom Aliases, Style Profiles & Baseline Calibration
    // -----------------------------------------------------------------------

    pub fn get_player(&self, player_id: u32) -> Option<PlayerEntity> {
        self.players
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(player_id)
            .cloned()
    }

    pub fn list_players(&self, query: &str, limit: usize) -> Vec<PlayerListEntry> {
        let needle = query.trim().to_lowercase();
        let needle_norm = normalize_alias_key(query.trim());
        let cap = if limit == 0 { 200 } else { limit };
        let counts = self
            .player_game_counts
            .read()
            .unwrap_or_else(|e| e.into_inner());
        let reg = self.players.read().unwrap_or_else(|e| e.into_inner());
        let mut out: Vec<PlayerListEntry> = reg
            .all_entities()
            .filter(|e| {
                if needle.is_empty() {
                    return true;
                }
                let matches_str = |s: &str| {
                    s.to_lowercase().contains(&needle)
                        || (!needle_norm.is_empty()
                            && normalize_alias_key(s).contains(&needle_norm))
                };
                matches_str(&e.canonical_name)
                    || e.zh_hans.as_deref().is_some_and(matches_str)
                    || e.zh_hant.as_deref().is_some_and(matches_str)
                    || e.ja.as_deref().is_some_and(matches_str)
                    || e.ko.as_deref().is_some_and(matches_str)
                    || e.en.as_deref().is_some_and(matches_str)
                    || e.custom_aliases.iter().any(|a| matches_str(a))
            })
            .map(|e| PlayerListEntry {
                game_count: counts.get(&e.player_id).copied().unwrap_or(0),
                entity: e.clone(),
            })
            .collect();
        out.sort_by(|a, b| {
            b.game_count
                .cmp(&a.game_count)
                .then_with(|| a.entity.player_id.cmp(&b.entity.player_id))
        });
        out.truncate(cap);
        out
    }

    /// Paginated player directory with region, minimum-games, and sort filters.
    pub fn list_players_paged(&self, q: &PlayerQuery) -> PlayerPage {
        let needle = q.text.trim().to_lowercase();
        let needle_norm = normalize_alias_key(q.text.trim());
        let region = q.region.trim().to_ascii_uppercase();
        let limit = if q.limit == 0 { 50 } else { q.limit };
        let counts = self
            .player_game_counts
            .read()
            .unwrap_or_else(|e| e.into_inner());
        let reg = self.players.read().unwrap_or_else(|e| e.into_inner());
        let mut matched: Vec<(u64, &PlayerEntity)> = reg
            .all_entities()
            .filter_map(|e| {
                let count = counts.get(&e.player_id).copied().unwrap_or(0);
                if count < u64::from(q.min_games) {
                    return None;
                }
                if !region.is_empty() {
                    let c = e.country.trim().to_ascii_uppercase();
                    if region == "OTHER" {
                        if matches!(c.as_str(), "CN" | "JP" | "KR" | "TW" | "AI") {
                            return None;
                        }
                    } else if c != region {
                        return None;
                    }
                }
                if !needle.is_empty() {
                    let matches_str = |s: &str| {
                        s.to_lowercase().contains(&needle)
                            || (!needle_norm.is_empty()
                                && normalize_alias_key(s).contains(&needle_norm))
                    };
                    let hit = matches_str(&e.canonical_name)
                        || e.zh_hans.as_deref().is_some_and(matches_str)
                        || e.zh_hant.as_deref().is_some_and(matches_str)
                        || e.ja.as_deref().is_some_and(matches_str)
                        || e.ko.as_deref().is_some_and(matches_str)
                        || e.en.as_deref().is_some_and(matches_str)
                        || e.custom_aliases.iter().any(|a| matches_str(a));
                    if !hit {
                        return None;
                    }
                }
                Some((count, e))
            })
            .collect();
        match q.sort {
            PlayerSort::GamesDesc => {
                matched.sort_by(|a, b| {
                    b.0.cmp(&a.0)
                        .then_with(|| a.1.player_id.cmp(&b.1.player_id))
                });
            }
            PlayerSort::NameAsc => {
                matched.sort_by_cached_key(|(_, e)| {
                    (e.canonical_name.to_lowercase(), e.player_id)
                });
            }
        }
        let total_matching = matched.len();
        let start = q.offset.min(total_matching);
        let end = start.saturating_add(limit).min(total_matching);
        let items = matched[start..end]
            .iter()
            .map(|(count, e)| PlayerListEntry {
                game_count: *count,
                entity: (*e).clone(),
            })
            .collect();
        PlayerPage {
            items,
            total_matching,
        }
    }

    /// Bind an online handle/alias to `player_id`, rejecting silent hijacking of
    /// another built-in seed pro and migrating historical games from conflicting
    /// dynamic players (`>= DYNAMIC_PLAYER_ID_START`). Returns migrated side count.
    pub fn bind_player_alias(&self, alias: &str, player_id: u32) -> DbResult<usize> {
        let trimmed = alias.trim();
        let norm = normalize_alias_key(trimmed);
        if trimmed.is_empty() || norm.is_empty() {
            return Err(DbError::Invalid("alias must not be empty".into()));
        }
        let _g = self.lock_write();
        let (mut entity, old_owners, old_dyn_entities) = {
            let reg = self.players.read().unwrap_or_else(|e| e.into_inner());
            let target = reg
                .get(player_id)
                .cloned()
                .ok_or_else(|| DbError::NotFound(format!("player {player_id}")))?;
            let owners = reg.exact_owners(&norm);
            for &oid in &owners {
                if oid != player_id && PlayerRegistry::is_seed_id(oid) {
                    return Err(DbError::Invalid(format!(
                        "alias '{trimmed}' already belongs to built-in player #{oid}"
                    )));
                }
            }
            let dyn_ents: Vec<PlayerEntity> = owners
                .iter()
                .copied()
                .filter(|&oid| oid != player_id && !PlayerRegistry::is_seed_id(oid))
                .filter_map(|oid| reg.get(oid).cloned())
                .collect();
            (target, owners, dyn_ents)
        };
        if !entity.custom_aliases.iter().any(|a| a == trimmed) {
            entity.custom_aliases.push(trimmed.to_string());
        }

        let mut batch = self.db.batch();
        let mut pending_pcounts: HashMap<u32, i64> = HashMap::new();
        let mut updated_metas: Vec<GameMeta> = Vec::new();
        let mut migrated = 0usize;

        for mut old_ent in old_dyn_entities {
            let old_pid = old_ent.player_id;
            let old_canon_norm = normalize_alias_key(&old_ent.canonical_name);
            let mut rows_to_move = Vec::new();
            let (start_k, end_k) = player_game_range(old_pid, 0, u32::MAX);
            for guard in self.ks_player_games.range(start_k..=end_k) {
                let (k, v) = guard.into_inner()?;
                if k.len() == 17 {
                    let mut gid_b = [0u8; 8];
                    gid_b.copy_from_slice(&k[9..17]);
                    let gid = u64::from_be_bytes(gid_b);
                    let is_white = k[8] != 0;
                    rows_to_move.push((k.to_vec(), v.to_vec(), gid, is_white));
                }
            }
            for (old_k, val_bytes, gid, is_white) in rows_to_move {
                let Some(mut meta) = self.get_game_meta(gid)? else {
                    continue;
                };
                let side_raw = if is_white { &meta.pw_raw } else { &meta.pb_raw };
                let side_norm = canonical_dynamic_key(side_raw)
                    .map(|(_, k)| k)
                    .unwrap_or_else(|| normalize_alias_key(side_raw));
                if side_norm != norm && old_canon_norm != norm {
                    continue;
                }
                batch.remove(&self.ks_player_games, old_k);
                let new_k = player_game_key(player_id, meta.played_date, is_white, gid);
                batch.insert(&self.ks_player_games, new_k, val_bytes);
                let old_bid = meta.black_id;
                let old_wid = meta.white_id;
                if is_white {
                    meta.white_id = player_id;
                } else {
                    meta.black_id = player_id;
                }
                if meta.opening_code != OPENING_UNKNOWN {
                    Self::remove_player_opening_idx(
                        &mut batch,
                        &self.ks_sys,
                        old_bid,
                        old_wid,
                        meta.opening_code,
                        meta.played_date,
                        gid,
                    );
                    Self::insert_player_opening_idx(&mut batch, &self.ks_sys, &meta);
                }
                meta.updated_ms = now_unix_ms();
                batch.insert(&self.ks_meta, game_key(gid), postcard::to_allocvec(&meta)?);
                if !meta.is_trashed() {
                    record_distinct_pcount_delta(
                        &mut pending_pcounts,
                        old_bid,
                        old_wid,
                        meta.black_id,
                        meta.white_id,
                    );
                }
                updated_metas.push(meta);
                migrated += 1;
            }
            let before = old_ent.custom_aliases.len();
            old_ent
                .custom_aliases
                .retain(|a| normalize_alias_key(a) != norm);
            if old_ent.custom_aliases.len() != before {
                batch.insert(
                    &self.ks_players,
                    player_key(old_pid),
                    postcard::to_allocvec(&old_ent)?,
                );
            }
        }

        batch.insert(
            &self.ks_players,
            player_key(player_id),
            postcard::to_allocvec(&entity)?,
        );
        batch.insert(&self.ks_sys, player_alias_key(&norm), player_id.to_be_bytes());
        batch.commit()?;
        self.players
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .reassign_alias(trimmed, &old_owners, player_id);
        self.apply_player_count_deltas(pending_pcounts);
        for m in &updated_metas {
            self.insert_summary_row(m, None);
        }
        Ok(migrated)
    }

    pub fn remove_player_alias(&self, player_id: u32, raw_alias: &str) -> DbResult<bool> {
        let trimmed = raw_alias.trim();
        let norm = normalize_alias_key(trimmed);
        if trimmed.is_empty() || norm.is_empty() {
            return Ok(false);
        }
        let _g = self.lock_write();
        let mut entity = {
            let reg = self.players.read().unwrap_or_else(|e| e.into_inner());
            reg.get(player_id)
                .cloned()
                .ok_or_else(|| DbError::NotFound(format!("player {player_id}")))?
        };
        let before = entity.custom_aliases.len();
        entity
            .custom_aliases
            .retain(|a| normalize_alias_key(a) != norm && a != trimmed);
        if entity.custom_aliases.len() == before {
            return Ok(false);
        }
        let mut batch = self.db.batch();
        batch.insert(
            &self.ks_players,
            player_key(player_id),
            postcard::to_allocvec(&entity)?,
        );
        if let Some(bytes) = self.ks_sys.get(player_alias_key(&norm))?
            && bytes.len() == 4
        {
            let mut id_b = [0u8; 4];
            id_b.copy_from_slice(&bytes);
            if u32::from_be_bytes(id_b) == player_id {
                batch.remove(&self.ks_sys, player_alias_key(&norm));
            }
        }
        batch.commit()?;
        self.players
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove_custom_alias(player_id, trimmed);
        Ok(true)
    }

    /// One-time Phase-1 -> Phase-2 backfill resolving missing `black_id`/`white_id`
    /// and populating `ks_player_games` + `opening_code` in 500-game atomic batches.
    pub fn backfill_players_and_styles(&self) -> DbResult<usize> {
        let _g = self.lock_write();
        let mut game_ids: Vec<u64> = Vec::new();
        for guard in self.ks_meta.iter() {
            let (_k, v) = guard.into_inner()?;
            if let Ok(meta) = postcard::from_bytes::<GameMeta>(&v)
                && ((meta.black_id == UNKNOWN_PLAYER_ID && !meta.pb_raw.trim().is_empty())
                    || (meta.white_id == UNKNOWN_PLAYER_ID && !meta.pw_raw.trim().is_empty()))
            {
                game_ids.push(meta.game_id);
            }
        }

        let mut updated = 0usize;
        for chunk in game_ids.chunks(500) {
            let mut batch = self.db.batch();
            let mut pending_players: HashMap<String, (PlayerEntity, String)> = HashMap::new();
            let mut pending_pcounts: HashMap<u32, i64> = HashMap::new();
            let mut updated_metas: Vec<GameMeta> = Vec::new();
            for &gid in chunk {
                let Some(mut meta) = self.get_game_meta(gid)? else {
                    continue;
                };
                let old_bid = meta.black_id;
                let old_wid = meta.white_id;
                if meta.black_id == UNKNOWN_PLAYER_ID && !meta.pb_raw.trim().is_empty() {
                    meta.black_id = self.resolve_or_stage_player(
                        &mut batch,
                        &mut pending_players,
                        &meta.pb_raw,
                        &meta.br_raw,
                        meta.played_date,
                    )?;
                }
                if meta.white_id == UNKNOWN_PLAYER_ID && !meta.pw_raw.trim().is_empty() {
                    meta.white_id = self.resolve_or_stage_player(
                        &mut batch,
                        &mut pending_players,
                        &meta.pw_raw,
                        &meta.wr_raw,
                        meta.played_date,
                    )?;
                }
                if meta.black_id == old_bid && meta.white_id == old_wid {
                    continue;
                }
                let (sb, sw) = if let Some(ed0) = self.get_game_edition(gid, 0)?
                    && let Ok(tree) = kata_core::parse_sgf(&String::from_utf8_lossy(&ed0.utf8_sgf))
                {
                    let (b, w, opening) = extract_l1_style_and_opening(&tree, meta.result);
                    if meta.opening_code == 0 {
                        meta.opening_code = opening;
                    }
                    (b, w)
                } else {
                    (PerGameStyleVec::default(), PerGameStyleVec::default())
                };
                self.rekey_player_style_rows(
                    &mut batch,
                    &mut pending_pcounts,
                    &meta,
                    meta.played_date,
                    old_bid,
                    old_wid,
                    &sb,
                    &sw,
                )?;
                meta.updated_ms = now_unix_ms();
                batch.insert(&self.ks_meta, game_key(gid), postcard::to_allocvec(&meta)?);
                updated_metas.push(meta);
                updated += 1;
            }
            if !pending_players.is_empty() {
                self.save_game_counters(&mut batch);
            }
            batch.commit()?;
            self.commit_pending_players(pending_players);
            self.apply_player_count_deltas(pending_pcounts);
            for m in &updated_metas {
                self.insert_summary_row(m, None);
            }
        }
        self.ks_sys
            .insert(sys_meta_key("players_backfilled_v1"), [1u8])?;
        Ok(updated)
    }

    pub fn style_baseline(&self) -> StyleBaseline {
        self.style_baseline
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn calibrate_style_baseline(&self) -> DbResult<StyleBaseline> {
        let baseline = calibrate_baseline_from_keyspace(&self.ks_player_games)?;
        let _g = self.lock_write();
        self.ks_sys.insert(
            sys_meta_key("style_baseline"),
            postcard::to_allocvec(&baseline)?,
        )?;
        *self.style_baseline.write().unwrap_or_else(|e| e.into_inner()) = baseline.clone();
        Ok(baseline)
    }

    pub fn player_style_profile(
        &self,
        player_id: u32,
        cfg: &StyleQueryConfig,
    ) -> DbResult<PlayerStyleProfile> {
        let baseline = self.style_baseline();
        aggregate_player_style(&self.ks_player_games, player_id, &baseline, cfg)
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

/// Read the optional revision stamp from `<bundled_dir>/seed_rev`.
pub fn read_bundled_seed_rev(bundled_dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(bundled_dir.join("seed_rev")).ok()?;
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn copy_db_tree_no_locks(src: &Path, dst: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == "lock" || name == ".lanke.lock" || name == "seed_rev" {
            continue;
        }
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            continue;
        }
        let src_path = entry.path();
        let dst_path = dst.join(&name);
        if ft.is_dir() {
            std::fs::create_dir_all(&dst_path)?;
            copy_db_tree_no_locks(&src_path, &dst_path)?;
        } else if ft.is_file() {
            std::fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

/// Atomically seed `target_dir` from a bundled read-only `fjall` database
/// directory when `target_dir` is missing or completely empty (`0` games,
/// `0` dojo problems, `0` collections). Never overwrites a populated or locked
/// database, and skips `lock` / `.lanke.lock` files while copying.
pub fn seed_db_from_bundle_if_empty(target_dir: &Path, bundled_dir: &Path) -> DbResult<bool> {
    if !bundled_dir.join("version").is_file() || !bundled_dir.join("keyspaces").is_dir() {
        return Ok(false);
    }
    if target_dir.exists()
        && let (Ok(t_canon), Ok(b_canon)) = (
            std::fs::canonicalize(target_dir),
            std::fs::canonicalize(bundled_dir),
        )
        && t_canon == b_canon
    {
        return Ok(false);
    }

    let (needs_seed, target_existed) = if !target_dir.exists() {
        (true, false)
    } else if target_dir.join("version").is_file() {
        let existing = GoDatabase::open(target_dir)?;
        let st = existing.stats()?;
        let empty =
            st.total_games == 0 && st.total_dojo_problems == 0 && st.total_collections == 0;
        drop(existing);
        if !empty {
            return Ok(false);
        }
        (true, true)
    } else {
        let mut only_locks = true;
        for entry in std::fs::read_dir(target_dir)? {
            let name = entry?.file_name();
            if name != "lock" && name != ".lanke.lock" {
                only_locks = false;
                break;
            }
        }
        if !only_locks {
            return Ok(false);
        }
        (true, true)
    };
    if !needs_seed {
        return Ok(false);
    }

    let parent = match target_dir.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    std::fs::create_dir_all(parent)?;

    let staging = parent.join(format!(".db_seed_tmp_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;

    if let Err(e) = copy_db_tree_no_locks(bundled_dir, &staging) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e.into());
    }

    if !target_existed {
        if let Err(e) = std::fs::rename(&staging, target_dir) {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(e.into());
        }
    } else {
        let backup = parent.join(format!(".db_empty_bak_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&backup);
        if let Err(e) = std::fs::rename(target_dir, &backup) {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(e.into());
        }
        if let Err(e) = std::fs::rename(&staging, target_dir) {
            let _ = std::fs::rename(&backup, target_dir);
            let _ = std::fs::remove_dir_all(&staging);
            return Err(e.into());
        }
        let _ = std::fs::remove_dir_all(&backup);
    }

    if let Some(rev) = read_bundled_seed_rev(bundled_dir) {
        let db = GoDatabase::open(target_dir)?;
        db.ks_sys
            .insert(sys_meta_key("bundled_db_seed_rev"), rev.as_bytes())?;
        db.persist()?;
    }

    Ok(true)
}

#[derive(Debug, Clone, Default)]
pub struct MergeBundledReport {
    pub preserved_games: usize,
    pub preserved_dojo: usize,
    pub total_games: u64,
    pub total_dojo: u64,
}

fn read_l2_patch_from_player_games(
    db: &GoDatabase,
    player_id: u32,
    played_date: u32,
    is_white: bool,
    game_id: u64,
) -> crate::l2_eval::L2StylePatch {
    if player_id == UNKNOWN_PLAYER_ID {
        return crate::l2_eval::L2StylePatch::default();
    }
    let key = player_game_key(player_id, played_date, is_white, game_id);
    db.ks_player_games
        .get(key)
        .ok()
        .flatten()
        .and_then(|raw| postcard::from_bytes::<PerGameStyleVec>(&raw).ok())
        .map(|sv| crate::l2_eval::L2StylePatch {
            avg_delta_stdev: sv.avg_delta_stdev,
            opening_acpl: sv.opening_acpl,
            middlegame_acpl: sv.middlegame_acpl,
            endgame_acpl: sv.endgame_acpl,
            top1_match_ratio: sv.top1_match_ratio,
        })
        .unwrap_or_default()
}

/// Losslessly merge an existing user database at `target_dir` onto a fresh copy
/// of the bundled seed database at `bundled_dir`, preserving user collections,
/// game editions, coach JSON, AI evals, translations, trashed state, dojo packs,
/// and dojo SRS progress.
pub fn merge_user_db_onto_bundled(
    target_dir: &Path,
    bundled_dir: &Path,
) -> DbResult<MergeBundledReport> {
    if !bundled_dir.join("version").is_file() || !bundled_dir.join("keyspaces").is_dir() {
        return Err(DbError::Invalid(format!(
            "invalid bundled db dir: {}",
            bundled_dir.display()
        )));
    }
    if target_dir.exists()
        && let (Ok(t_canon), Ok(b_canon)) = (
            std::fs::canonicalize(target_dir),
            std::fs::canonicalize(bundled_dir),
        )
        && t_canon == b_canon
    {
        return Err(DbError::Invalid(
            "target_dir and bundled_dir must be distinct".to_string(),
        ));
    }

    if !target_dir.exists() || !target_dir.join("version").is_file() {
        seed_db_from_bundle_if_empty(target_dir, bundled_dir)?;
        let db = GoDatabase::open(target_dir)?;
        db.ks_sys
            .insert(sys_meta_key("bundled_db_merged_v1"), [1u8])?;
        if let Some(rev) = read_bundled_seed_rev(bundled_dir) {
            db.ks_sys
                .insert(sys_meta_key("bundled_db_seed_rev"), rev.as_bytes())?;
        }
        let st = db.stats()?;
        db.persist()?;
        return Ok(MergeBundledReport {
            preserved_games: 0,
            preserved_dojo: 0,
            total_games: st.total_games,
            total_dojo: st.total_dojo_problems,
        });
    }

    let parent = match target_dir.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    std::fs::create_dir_all(parent)?;

    let staging = parent.join(format!(".db_merge_tmp_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;

    if let Err(e) = copy_db_tree_no_locks(bundled_dir, &staging) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e.into());
    }

    let merge_res: DbResult<MergeBundledReport> = (|| {
        let old_db = GoDatabase::open(target_dir)?;
        let new_db = GoDatabase::open(&staging)?;

        let bundled_coll_names: HashSet<String> = new_db
            .list_collections()
            .into_iter()
            .map(|c| c.name)
            .collect();
        let mut old_bundled_cids: HashSet<u32> = HashSet::new();
        let mut coll_map: HashMap<u32, u32> = HashMap::new();
        for c in old_db.list_collections() {
            if bundled_coll_names.contains(&c.name) {
                old_bundled_cids.insert(c.id);
            }
            let new_cid = new_db.create_or_get_collection(&c.name, c.kind)?;
            coll_map.insert(c.id, new_cid);
        }

        let mut preserved_games = 0usize;
        let old_metas: Vec<GameMeta> = old_db
            .ks_meta
            .iter()
            .filter_map(|g| g.into_inner().ok())
            .filter_map(|(_k, v)| postcard::from_bytes::<GameMeta>(&v).ok())
            .collect();

        for meta in old_metas {
            // Skip unmodified games originating solely from a previous bundled revision:
            // O(1) fast upgrade and prevents stale corrupted r1 names from re-entering r2.
            let is_unmodified_bundled = !meta.collections.is_empty()
                && meta
                    .collections
                    .iter()
                    .all(|cid| old_bundled_cids.contains(cid))
                && (meta.flags
                    & (FLAG_HAS_COACH
                        | FLAG_AI_ANALYZED
                        | FLAG_HAS_I18N
                        | FLAG_TRASHED
                        | FLAG_USER_EDITED))
                    == 0;
            if is_unmodified_bundled {
                continue;
            }
            let editions = old_db.list_editions(meta.game_id)?;
            let mut target_gid: Option<u64> = None;
            let mut linked_cids: HashSet<u32> = HashSet::new();
            let mut first_pg: Option<PreparedGame> = None;

            for ed_sum in editions {
                let Some(ed) = old_db.get_game_edition(meta.game_id, ed_sum.edition_id)? else {
                    continue;
                };
                let sgf_str = String::from_utf8_lossy(&ed.utf8_sgf);
                let Ok(tree) = kata_core::parse_sgf(&sgf_str) else {
                    continue;
                };
                let pg = PreparedGame::from_tree(
                    &tree,
                    &ed.utf8_sgf,
                    sgf_str.into_owned(),
                    meta.source,
                    ed.source_label.clone(),
                );
                let mapped_cid = ed
                    .collection_id
                    .and_then(|old_cid| coll_map.get(&old_cid).copied());
                if let Some(mc) = mapped_cid {
                    linked_cids.insert(mc);
                }
                if first_pg.is_none() {
                    first_pg = Some(pg.clone());
                }
                let out = new_db.ingest_game(pg, mapped_cid)?;
                let gid = match out {
                    IngestOutcome::Inserted(id)
                    | IngestOutcome::DedupRaw(id)
                    | IngestOutcome::DedupMetaMerged(id)
                    | IngestOutcome::NewEdition(id, _)
                    | IngestOutcome::UpgradedPartial(id) => id,
                };
                if target_gid.is_none() {
                    target_gid = Some(gid);
                }
            }

            if let Some(gid) = target_gid {
                if let Some(pg0) = first_pg {
                    for old_cid in &meta.collections {
                        if let Some(&new_cid) = coll_map.get(old_cid)
                            && linked_cids.insert(new_cid)
                        {
                            let _ = new_db.ingest_game(pg0.clone(), Some(new_cid))?;
                        }
                    }
                }
                if let Some(coach_bytes) = old_db.get_game_coach_json(meta.game_id)? {
                    let _ = new_db.put_game_coach_json(gid, &coach_bytes)?;
                }
                if let Some(eval) = old_db.get_game_ai_eval(meta.game_id)? {
                    let b_patch = read_l2_patch_from_player_games(
                        &old_db,
                        meta.black_id,
                        meta.played_date,
                        false,
                        meta.game_id,
                    );
                    let w_patch = read_l2_patch_from_player_games(
                        &old_db,
                        meta.white_id,
                        meta.played_date,
                        true,
                        meta.game_id,
                    );
                    let _ = new_db.put_game_ai_eval_and_backfill(gid, &eval, b_patch, w_patch)?;
                }
                for guard in old_db.ks_ext.prefix(ext_key(EXT_TRANSLATION, meta.game_id)) {
                    let (k, v) = guard.into_inner()?;
                    if k.len() == 10 {
                        new_db.put_translation(gid, k[9], &v)?;
                    }
                }
                if meta.is_trashed() {
                    let _ = new_db.trash_game(gid);
                }
                if (meta.flags & FLAG_USER_EDITED) != 0
                    && let Some(mut new_meta) = new_db.get_game_meta(gid)?
                    && (new_meta.flags & FLAG_USER_EDITED) == 0
                {
                    new_meta.flags |= FLAG_USER_EDITED;
                    let bytes = postcard::to_allocvec(&new_meta)?;
                    new_db.ks_meta.insert(game_key(gid), bytes)?;
                }
                preserved_games += 1;
            }
        }

        let bundled_pack_names: HashSet<String> = new_db
            .list_dojo_packs()?
            .into_iter()
            .map(|p| p.name)
            .collect();
        let mut old_bundled_pack_ids: HashSet<u32> = HashSet::new();
        let mut pack_map: HashMap<u32, u32> = HashMap::new();
        for p in old_db.list_dojo_packs()? {
            if bundled_pack_names.contains(&p.name) {
                old_bundled_pack_ids.insert(p.id);
            }
            let new_pid = new_db.create_or_get_dojo_pack(&p.name, p.ai_judge_only)?;
            pack_map.insert(p.id, new_pid);
        }

        let mut preserved_dojo = 0usize;
        for guard in old_db.ks_sys.prefix([SYS_DOJO_ITEM]) {
            let (_k, v) = guard.into_inner()?;
            let Ok(stored) = postcard::from_bytes::<crate::schema::StoredDojoProblem>(&v) else {
                continue;
            };
            let has_srs = stored.problem.srs.reps > 0 || stored.problem.srs.lapses > 0;
            if old_bundled_pack_ids.contains(&stored.pack_id) && !has_srs {
                continue;
            }
            let mapped_pid = match pack_map.get(&stored.pack_id).copied() {
                Some(pid) => pid,
                None => new_db.create_or_get_dojo_pack("Imported", stored.ai_judge_only)?,
            };
            match new_db.ingest_dojo_problem(
                mapped_pid,
                stored.problem.clone(),
                stored.ai_judge_only,
            )? {
                Some(_) => {
                    preserved_dojo += 1;
                }
                None if has_srs => {
                    let hash = crate::dedup::canonical_dojo_hash(&stored.problem);
                    if let Some(raw_id) =
                        new_db.ks_sys.get(crate::schema::dojo_dedup_key(&hash))?
                        && raw_id.len() == 8
                    {
                        let mut b = [0u8; 8];
                        b.copy_from_slice(&raw_id);
                        let existing_id = u64::from_be_bytes(b);
                        let _ = new_db.update_dojo_srs(existing_id, stored.problem.srs.clone());
                    }
                }
                None => {}
            }
        }

        // Preserve user-bound custom player aliases across bundled DB upgrades.
        let alias_pairs: Vec<(u32, String, Vec<String>)> = {
            let reg = old_db.players.read().unwrap_or_else(|e| e.into_inner());
            reg.all_entities()
                .filter(|e| !e.custom_aliases.is_empty())
                .map(|e| (e.player_id, e.canonical_name.clone(), e.custom_aliases.clone()))
                .collect()
        };
        for (old_pid, canonical, aliases) in alias_pairs {
            let target_pid = if new_db.get_player(old_pid).is_some_and(|e| e.canonical_name == canonical) {
                Some(old_pid)
            } else {
                let reg = new_db.players.read().unwrap_or_else(|e| e.into_inner());
                let norm = normalize_alias_key(&canonical);
                reg.all_entities()
                    .find(|e| normalize_alias_key(&e.canonical_name) == norm)
                    .map(|e| e.player_id)
            };
            if let Some(pid) = target_pid {
                for alias in aliases {
                    let _ = new_db.bind_player_alias(&alias, pid);
                }
            }
        }

        new_db
            .ks_sys
            .insert(sys_meta_key("bundled_db_merged_v1"), [1u8])?;
        if let Some(rev) = read_bundled_seed_rev(bundled_dir) {
            new_db
                .ks_sys
                .insert(sys_meta_key("bundled_db_seed_rev"), rev.as_bytes())?;
        }
        let st = new_db.stats()?;
        new_db.persist()?;
        drop(new_db);
        drop(old_db);
        Ok(MergeBundledReport {
            preserved_games,
            preserved_dojo,
            total_games: st.total_games,
            total_dojo: st.total_dojo_problems,
        })
    })();

    let report = match merge_res {
        Ok(r) => r,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(e);
        }
    };

    let backup = parent.join(format!(".db_pre_merge_bak_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&backup);
    if let Err(e) = std::fs::rename(target_dir, &backup) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e.into());
    }
    if let Err(e) = std::fs::rename(&staging, target_dir) {
        let _ = std::fs::rename(&backup, target_dir);
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e.into());
    }
    let _ = std::fs::remove_dir_all(&backup);

    Ok(report)
}

fn unique_temp_suffix() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}_{nanos}", std::process::id())
}

/// Return `true` when `dir` looks like a complete `fjall` database directory.
pub fn is_valid_db_dir(dir: &Path) -> bool {
    dir.is_dir() && dir.join("version").is_file() && dir.join("keyspaces").is_dir()
}

fn zip_clean_segments(raw: &str) -> Option<Vec<String>> {
    if raw.contains('\0') {
        return None;
    }
    let norm = raw.replace('\\', "/");
    if norm.starts_with('/') {
        return None;
    }
    let mut parts = Vec::new();
    for (idx, seg) in norm.split('/').enumerate() {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || (idx == 0 && seg.len() >= 2 && seg.as_bytes()[1] == b':') {
            return None;
        }
        parts.push(seg.to_string());
    }
    Some(parts)
}

fn zip_entry_decoded_name<R: std::io::Read>(entry: &zip::read::ZipFile<'_, R>) -> String {
    // ZIP general purpose bit 11 signals explicit UTF-8 filename encoding;
    // `decode_zip_entry_name` also handles flagless UTF-8 and GB18030.
    crate::importer::decode_zip_entry_name(entry.name_raw(), false)
}

fn detect_db_zip_prefix<R: std::io::Read + std::io::Seek>(
    archive: &mut zip::ZipArchive<R>,
) -> Option<Vec<String>> {
    let mut all_parts: Vec<Vec<String>> = Vec::new();
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i).ok()?;
        let name = zip_entry_decoded_name(&entry);
        if crate::importer::is_junk_archive_path(&name) {
            continue;
        }
        let parts = zip_clean_segments(&name)?;
        if parts.is_empty() {
            continue;
        }
        all_parts.push(parts);
    }
    if all_parts.is_empty() {
        return None;
    }
    let check_prefix = |prefix: &[String]| -> bool {
        let plen = prefix.len();
        let mut has_version = false;
        let mut has_keyspaces = false;
        for parts in &all_parts {
            if parts.len() <= plen || parts[..plen] != *prefix {
                return false;
            }
            let rel = &parts[plen..];
            if rel.len() == 1 && rel[0] == "version" {
                has_version = true;
            } else if rel.len() >= 2 && rel[0] == "keyspaces" {
                has_keyspaces = true;
            }
        }
        has_version && has_keyspaces
    };
    if check_prefix(&[]) {
        return Some(Vec::new());
    }
    let first_top = all_parts[0][0].clone();
    let wrapped = vec![first_top];
    if check_prefix(&wrapped) {
        return Some(wrapped);
    }
    None
}

/// Return `true` when `zip_path` is a `fjall` database archive (flat root or
/// wrapped in a single top-level directory) containing `version` and `keyspaces/`.
pub fn is_db_zip_archive(zip_path: &Path) -> bool {
    if !zip_path.is_file() {
        return false;
    }
    let Ok(file) = File::open(zip_path) else {
        return false;
    };
    let Ok(mut archive) = zip::ZipArchive::new(file) else {
        return false;
    };
    detect_db_zip_prefix(&mut archive).is_some()
}

/// Safely extract a `fjall` database `.zip` archive into a brand-new `dest_dir`.
///
/// Strips an optional single wrapper directory, blocks zip-slip paths and
/// symlinks, skips `lock`/`.lanke.lock`/junk entries, enforces a 2 GiB
/// cumulative uncompressed cap via streaming `Read::take`, and atomically
/// renames a staging directory into `dest_dir`.
pub fn extract_db_zip_to_dir(zip_path: &Path, dest_dir: &Path) -> DbResult<PathBuf> {
    if dest_dir.exists() {
        return Err(DbError::Invalid(format!(
            "destination directory already exists: {}",
            dest_dir.display()
        )));
    }
    let file = File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    let prefix = detect_db_zip_prefix(&mut archive).ok_or_else(|| {
        DbError::Invalid(format!(
            "archive is not a valid LanKe fjall database zip: {}",
            zip_path.display()
        ))
    })?;

    let parent = match dest_dir.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    std::fs::create_dir_all(parent)?;
    let staging = parent.join(format!(".db_extract_tmp_{}", unique_temp_suffix()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;

    let extract_res: DbResult<()> = (|| {
        use std::io::{BufWriter, Read as _};
        let mut total_written: u64 = 0;
        let plen = prefix.len();
        for i in 0..archive.len() {
            let entry = archive.by_index(i)?;
            if entry.is_dir() {
                continue;
            }
            if entry
                .unix_mode()
                .is_some_and(|m| (m & 0o170000) == 0o120000)
            {
                continue;
            }
            let name = zip_entry_decoded_name(&entry);
            if crate::importer::is_junk_archive_path(&name) {
                continue;
            }
            let parts = zip_clean_segments(&name).ok_or_else(|| {
                DbError::Invalid(format!("unsafe path inside database zip: {name}"))
            })?;
            if parts.len() <= plen || parts[..plen] != *prefix {
                continue;
            }
            let rel = &parts[plen..];
            if rel.len() == 1 && (rel[0] == "lock" || rel[0] == ".lanke.lock") {
                continue;
            }
            let mut out_path = staging.clone();
            for seg in rel {
                out_path.push(seg);
            }
            if let Some(p) = out_path.parent() {
                std::fs::create_dir_all(p)?;
            }
            let remaining = crate::importer::MAX_ZIP_TOTAL_BYTES.saturating_sub(total_written);
            if remaining == 0 {
                return Err(DbError::Invalid(format!(
                    "database zip exceeded cumulative extraction cap ({} bytes)",
                    crate::importer::MAX_ZIP_TOTAL_BYTES
                )));
            }
            let out_file = File::create(&out_path)?;
            let mut writer = BufWriter::new(out_file);
            let mut limited = entry.take(remaining.saturating_add(1));
            let copied = std::io::copy(&mut limited, &mut writer)?;
            if copied > remaining {
                return Err(DbError::Invalid(format!(
                    "database zip exceeded cumulative extraction cap ({} bytes)",
                    crate::importer::MAX_ZIP_TOTAL_BYTES
                )));
            }
            total_written = total_written.saturating_add(copied);
        }
        if !is_valid_db_dir(&staging) {
            return Err(DbError::Invalid(format!(
                "extracted archive is missing version or keyspaces/: {}",
                zip_path.display()
            )));
        }
        Ok(())
    })();

    if let Err(e) = extract_res {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    if dest_dir.exists() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(DbError::Invalid(format!(
            "destination directory already exists: {}",
            dest_dir.display()
        )));
    }
    if let Err(e) = std::fs::rename(&staging, dest_dir) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e.into());
    }
    Ok(dest_dir.to_path_buf())
}

/// Import an external `fjall` database directory or `.zip` archive into
/// `default_dir` via copy/merge, preserving existing user games, editions,
/// coach notes, AI evals, translations, trash, and dojo SRS progress.
pub fn import_external_db_to_default(
    source_path: &Path,
    default_dir: &Path,
) -> DbResult<MergeBundledReport> {
    if source_path.exists()
        && default_dir.exists()
        && let (Ok(s_canon), Ok(d_canon)) = (
            std::fs::canonicalize(source_path),
            std::fs::canonicalize(default_dir),
        )
        && s_canon == d_canon
    {
        return Err(DbError::Invalid(
            "source database and default database directory are identical".to_string(),
        ));
    }

    if source_path.is_dir() {
        if !is_valid_db_dir(source_path) {
            return Err(DbError::Invalid(format!(
                "invalid database directory: {}",
                source_path.display()
            )));
        }
        return merge_user_db_onto_bundled(default_dir, source_path);
    }

    if source_path.is_file()
        && source_path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
    {
        if !is_db_zip_archive(source_path) {
            return Err(DbError::Invalid(format!(
                "zip file is not a valid LanKe database archive: {}",
                source_path.display()
            )));
        }
        let parent = match default_dir.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        std::fs::create_dir_all(parent)?;
        let tmp_extract = parent.join(format!(".db_zip_import_tmp_{}", unique_temp_suffix()));
        let _ = std::fs::remove_dir_all(&tmp_extract);
        let extract_res = extract_db_zip_to_dir(source_path, &tmp_extract);
        let res = match extract_res {
            Ok(_) => merge_user_db_onto_bundled(default_dir, &tmp_extract),
            Err(e) => Err(e),
        };
        let _ = std::fs::remove_dir_all(&tmp_extract);
        return res;
    }

    Err(DbError::Invalid(format!(
        "unsupported external database source: {}",
        source_path.display()
    )))
}
