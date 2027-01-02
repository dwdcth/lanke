//! Local `RecordLibrary` controller integration (ZERO `cpui`).

use kata_core::{
    AppMode, Game, RecordEntry, RecordLibrary, patch_comment_at_node, write_file_atomic,
    write_sgf_preserving_encoding,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::controller::AppController;

fn era_date_bounds(era: u8) -> (Option<u32>, Option<u32>) {
    match era {
        1 => (Some(20_200_101), Some(20_991_231)),
        2 => (Some(20_100_101), Some(20_191_231)),
        3 => (Some(20_000_101), Some(20_091_231)),
        4 => (Some(1), Some(19_991_231)),
        _ => (None, None),
    }
}

#[derive(Debug)]
pub struct PendingTranslationJob {
    pub epoch: u64,
    pub game_gen: u64,
    pub game_id: Option<u64>,
    pub edition_id: u16,
    pub target_lang: kata_core::Lang,
    pub tree: kata_core::GameTree,
    pub db: Option<Arc<kata_db::GoDatabase>>,
    pub coach_config: kata_core::CoachConfig,
    pub cancel: Arc<AtomicBool>,
}

#[derive(Debug)]
pub enum DbImportJobKind {
    Paths(Vec<PathBuf>),
    DojoPaths(Vec<PathBuf>),
    MigrateLegacy {
        root: PathBuf,
        collection_name: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbLocationOpMode {
    ExtractZipInPlace,
    ImportToDefault,
    MergeBundled,
}

#[derive(Debug, Clone)]
pub struct PendingDbSource {
    pub path: PathBuf,
    pub is_zip: bool,
    pub is_cloud_sync: bool,
}

#[derive(Debug)]
pub struct PendingDbLocationJob {
    pub epoch: u64,
    pub mode: DbLocationOpMode,
    pub source: PathBuf,
    pub dest_dir: PathBuf,
}

/// Detect common cloud-sync folders where live `fjall` lock/WAL files risk
/// conflict copies or corruption.
pub fn is_cloud_sync_path(path: &std::path::Path) -> bool {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    const MARKERS: &[&str] = &[
        "icloud",
        "mobile documents",
        "dropbox",
        "onedrive",
        "google drive",
        "googledrive",
        "nutstore",
        "baidunetdisk",
    ];
    if MARKERS.iter().any(|m| lower.contains(m)) {
        return true;
    }
    let raw = path.to_string_lossy();
    raw.contains("坚果云") || raw.contains("百度网盘")
}

fn unique_sibling_extract_dir(zip_path: &std::path::Path) -> PathBuf {
    let parent = match zip_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => std::path::Path::new("."),
    };
    let stem = zip_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("lanke_db");
    let first = parent.join(stem);
    if !first.exists() {
        return first;
    }
    for i in 2..=99 {
        let cand = parent.join(format!("{stem}-{i}"));
        if !cand.exists() {
            return cand;
        }
    }
    parent.join(format!("{stem}-{}", std::process::id()))
}

#[derive(Debug)]
pub struct PendingDbImportJob {
    pub epoch: u64,
    pub db: Arc<kata_db::GoDatabase>,
    pub kind: DbImportJobKind,
}

/// Low-priority single-engine KataGo L2 backfill queue (zero `tokio`,
/// Background L2 backfill game load job `(epoch, db, game_id)`.
pub type L2LoadJob = (u64, Arc<kata_db::GoDatabase>, u64);

/// Background L2 backfill finalize job `(epoch, db, game_id, edition_id, tree)`.
pub type L2FinalizeJob = (u64, Arc<kata_db::GoDatabase>, u64, u16, kata_core::GameTree);

/// Background single-engine KataGo L2 backfill queue state (reuses `self.engine`,
/// zero second KataGo process, never mutates `self.game.tree`).
#[derive(Debug, Default)]
pub struct DbL2BackfillState {
    pub active: bool,
    pub epoch: u64,
    pub engine_epoch: u64,
    pub visits: u32,
    pub total_games: usize,
    pub completed_games: usize,
    pub failed_games: usize,
    pub queue: VecDeque<u64>,
    pub current_game_id: Option<u64>,
    pub current_edition_id: u16,
    pub current_tree: Option<kata_core::GameTree>,
    pub current_mainline: Vec<kata_core::NodeId>,
    pub next_node_idx: usize,
    pub loading_game: bool,
    pub pending_load_job: Option<L2LoadJob>,
    pub pending_finalize_jobs: Vec<L2FinalizeJob>,
    pub finalizing_count: usize,
    /// `QueryId -> (epoch, engine_epoch, game_id, node_id)`
    pub pending_queries: HashMap<kata_engine::QueryId, (u64, u64, u64, kata_core::NodeId)>,
    /// Recently terminated/cancelled query IDs swallowed so late engine events
    /// never fall through into `on_analysis_result` and pollute `self.game.tree` (P0-4).
    pub dead_queries: HashSet<kata_engine::QueryId>,
    /// Timestamp of last dispatch/completion for stuck-query watchdog recovery (P1-5).
    pub last_progress_at: Option<std::time::Instant>,
    pub last_error: Option<String>,
}

/// Load and parse a single un-trashed DB game's default edition for L2 backfill.
/// Shared by background worker threads and synchronous headless unit tests.
pub(crate) fn load_l2_backfill_game(
    db: &kata_db::GoDatabase,
    gid: u64,
) -> Option<(u16, kata_core::GameTree, Vec<kata_core::NodeId>)> {
    db.get_game_meta(gid).ok().flatten().and_then(|meta| {
        if meta.is_trashed() {
            return None;
        }
        let ed_id = meta.default_edition_id;
        let ed = db.get_game_edition(gid, ed_id).ok().flatten()?;
        let sgf = String::from_utf8_lossy(&ed.utf8_sgf);
        let tree = kata_core::parse_sgf(&sgf).ok()?;
        let mainline = kata_db::collect_mainline_nodes(&tree);
        (mainline.len() >= 2).then_some((ed_id, tree, mainline))
    })
}

/// Extract and persist L2 analysis stats for a completed backfill game tree.
/// Shared by background worker threads and synchronous headless unit tests.
pub(crate) fn finalize_l2_backfill_game(
    db: &kata_db::GoDatabase,
    gid: u64,
    ed_id: u16,
    tree: &kata_core::GameTree,
) -> bool {
    let cfg = kata_db::L2EvalConfig::default();
    let still_valid = db
        .get_game_meta(gid)
        .ok()
        .flatten()
        .is_some_and(|m| !m.is_trashed() && m.default_edition_id == ed_id);
    if !still_valid {
        return false;
    }
    let Some((eval, b_patch, w_patch)) = kata_db::extract_l2_from_analyzed_tree(tree, ed_id, &cfg)
    else {
        return false;
    };
    matches!(
        db.put_game_ai_eval_and_backfill(gid, &eval, b_patch, w_patch),
        Ok(true)
    )
}

#[derive(Debug)]
pub struct RecordsControllerState {
    /// Override directory injected by headless tests; falls back to
    /// `config.records.dir` or `<data_dir>/records`.
    pub dir_override: Option<PathBuf>,
    pub entries: Vec<RecordEntry>,
    pub trash_entries: Vec<kata_core::TrashedRecordEntry>,
    pub active_name: Option<String>,
    /// `(mainline_sig, nodes.len())` captured when `active_name` was loaded or
    /// full-saved, so in-place `C[]` patching never writes the wrong node after
    /// structural tree edits.
    pub loaded_sig: Option<(String, usize)>,
    pub last_error: Option<String>,
    // --- Phase 1 `kata-db` (fjall 3.x) state ---
    pub db: Option<Arc<kata_db::GoDatabase>>,
    pub db_items: Vec<kata_db::GameListItem>,
    pub db_trash: Vec<kata_db::GameListItem>,
    pub db_collections: Vec<kata_db::CollectionMeta>,
    /// Persistent cross-filter/cross-page selection sets (keyed by stable IDs, never row index).
    pub selected_db_game_ids: std::collections::BTreeSet<u64>,
    pub selected_db_collection_ids: std::collections::BTreeSet<u32>,
    pub selected_legacy_names: std::collections::BTreeSet<String>,
    pub db_stats: kata_db::DbStats,
    pub active_db_game: Option<(u64, u16)>,
    pub active_editions: Vec<kata_db::EditionSummary>,
    pub last_import_report: Option<kata_db::ImportReport>,
    pub db_query_text: String,
    pub db_filter_collection: Option<u32>,
    pub db_filter_player: Option<u32>,
    pub db_filter_commented: bool,
    pub db_filter_board: Option<u8>,
    pub db_importing: bool,
    pub db_import_epoch: u64,
    pub pending_db_import_job: Option<PendingDbImportJob>,
    /// Enabled by `LanKeApp::new`; defaults `false` so headless controller tests run synchronously.
    pub db_async_import: bool,
    pub legacy_migrated_done: bool,
    // --- Phase 2 players & 6-axis style radar ---
    pub db_player_query: String,
    pub db_players: Vec<kata_db::PlayerListEntry>,
    pub db_selected_player: Option<u32>,
    pub db_compare_player: Option<u32>,
    pub db_selected_profile: Option<kata_db::PlayerStyleProfile>,
    pub db_compare_profile: Option<kata_db::PlayerStyleProfile>,
    // --- Phase 3 on-demand LLM SGF translation ---
    pub active_translation: Option<kata_db::GameTranslation>,
    pub translation_view_mode: kata_db::TranslationViewMode,
    pub translating: bool,
    pub translation_epoch: u64,
    pub translation_cancel: Arc<AtomicBool>,
    pub pending_translation_job: Option<PendingTranslationJob>,
    // --- Phase 4 L2 KataGo backfill dedup guard `(game_id, tree_analysis_rev, visits)` ---
    pub last_l2_backfilled: Option<(u64, u64, u32)>,
    /// Canonical `mainline_sig` of the currently opened/saved DB edition (P1-1: prevents
    /// trial moves or branch edits from polluting DB L2 stats).
    pub db_edition_sig: Option<String>,
    // --- Phase 5 opening filter & expanded player analytics ---
    pub db_filter_opening: Option<u16>,
    pub db_filter_ai: bool,
    pub db_filter_coach: bool,
    pub db_filter_variations: bool,
    pub db_filter_i18n: bool,
    pub db_filter_result: kata_db::GameResultFilter,
    /// `0=All, 1=2020+, 2=2010s, 3=2000s, 4=<2000`
    pub db_filter_era: u8,
    pub db_sort_asc: bool,
    pub db_page: usize,
    pub db_page_size: usize,
    pub db_total_matching: usize,
    pub db_total_capped: bool,
    pub db_trash_page: usize,
    pub db_trash_total: usize,
    pub db_player_page: usize,
    pub db_player_page_size: usize,
    pub db_player_total_matching: usize,
    pub db_player_region: String,
    pub db_player_min_games: u32,
    pub db_player_sort: kata_db::PlayerSort,
    pub db_player_filter_white: Option<bool>,
    /// `0=All, 1=2020+, 2=2010s, 3=2000s, 4=<2000`
    pub db_player_era: u8,
    pub db_player_std19_only: bool,
    pub db_player_h2h: Option<kata_db::HeadToHeadReport>,
    pub db_player_openings: Vec<kata_db::OpeningStat>,
    pub db_player_trend: Vec<kata_db::CareerBucket>,
    pub db_player_game_stats: Option<kata_db::PlayerGameProfileStats>,
    // --- Phase 6 deep L2 stats & background single-engine backfill queue ---
    pub db_player_l2_deep: Option<kata_db::PlayerL2DeepStats>,
    pub l2_backfill: DbL2BackfillState,
    // --- Bundled DB merge offer & inline player recent games ---
    pub bundled_seed_available: bool,
    pub db_player_recent_games: Vec<kata_db::GameListItem>,
    // --- External/movable database location management ---
    pub db_path_missing: Option<PathBuf>,
    pub pending_db_source: Option<PendingDbSource>,
    pub db_location_notice: Option<String>,
    pub db_location_busy: bool,
    pub db_location_epoch: u64,
    pub pending_db_location_job: Option<PendingDbLocationJob>,
    // --- Async background GoDatabase::open (enabled once UiBus is attached in App::update) ---
    pub db_async_open: bool,
    pub db_opening: bool,
    pub pending_db_open: Option<(u64, PathBuf, Option<PathBuf>)>,
    // --- Async L2 backfill SGF load/parse & DB finalize (enabled once UiBus is attached) ---
    pub db_async_l2_io: bool,
    // --- Memoization key for player analytics so Tab 0 pagination skips recomputation ---
    pub style_baseline_rev: u64,
    pub db_analytics_key: Option<DbAnalyticsKey>,
    /// Lazy-refresh dirty flags so Tab 0 pagination/search skips unrelated scans.
    pub db_aux_dirty: bool,
    /// Pending background style-baseline calibration job (consumed by `app.rs`).
    pub pending_calibrate_db: Option<Arc<kata_db::GoDatabase>>,
    pub db_calibrating: bool,
}

/// Tuple memoization key guarding `refresh_player_analytics` inside `refresh_db`.
pub type DbAnalyticsKey = (Option<u32>, Option<u32>, Option<bool>, u8, bool, u64, u64, u64);

impl Default for RecordsControllerState {
    fn default() -> Self {
        Self {
            dir_override: None,
            entries: Vec::new(),
            trash_entries: Vec::new(),
            active_name: None,
            loaded_sig: None,
            last_error: None,
            db: None,
            db_items: Vec::new(),
            db_trash: Vec::new(),
            db_collections: Vec::new(),
            selected_db_game_ids: std::collections::BTreeSet::new(),
            selected_db_collection_ids: std::collections::BTreeSet::new(),
            selected_legacy_names: std::collections::BTreeSet::new(),
            db_stats: kata_db::DbStats::default(),
            active_db_game: None,
            active_editions: Vec::new(),
            last_import_report: None,
            db_query_text: String::new(),
            db_filter_collection: None,
            db_filter_player: None,
            db_filter_commented: false,
            db_filter_board: None,
            db_importing: false,
            db_import_epoch: 0,
            pending_db_import_job: None,
            db_async_import: false,
            legacy_migrated_done: false,
            db_player_query: String::new(),
            db_players: Vec::new(),
            db_selected_player: None,
            db_compare_player: None,
            db_selected_profile: None,
            db_compare_profile: None,
            active_translation: None,
            translation_view_mode: kata_db::TranslationViewMode::default(),
            translating: false,
            translation_epoch: 0,
            translation_cancel: Arc::new(AtomicBool::new(false)),
            pending_translation_job: None,
            last_l2_backfilled: None,
            db_edition_sig: None,
            db_filter_opening: None,
            db_filter_ai: false,
            db_filter_coach: false,
            db_filter_variations: false,
            db_filter_i18n: false,
            db_filter_result: kata_db::GameResultFilter::All,
            db_filter_era: 0,
            db_sort_asc: false,
            db_page: 0,
            db_page_size: 50,
            db_total_matching: 0,
            db_total_capped: false,
            db_trash_page: 0,
            db_trash_total: 0,
            db_player_page: 0,
            db_player_page_size: 50,
            db_player_total_matching: 0,
            db_player_region: String::new(),
            db_player_min_games: 0,
            db_player_sort: kata_db::PlayerSort::GamesDesc,
            db_player_filter_white: None,
            db_player_era: 0,
            db_player_std19_only: true,
            db_player_h2h: None,
            db_player_openings: Vec::new(),
            db_player_trend: Vec::new(),
            db_player_game_stats: None,
            db_player_l2_deep: None,
            l2_backfill: DbL2BackfillState::default(),
            bundled_seed_available: false,
            db_player_recent_games: Vec::new(),
            db_path_missing: None,
            pending_db_source: None,
            db_location_notice: None,
            db_location_busy: false,
            db_location_epoch: 0,
            pending_db_location_job: None,
            db_async_open: false,
            db_opening: false,
            pending_db_open: None,
            db_async_l2_io: false,
            style_baseline_rev: 0,
            db_analytics_key: None,
            db_aux_dirty: true,
            pending_calibrate_db: None,
            db_calibrating: false,
        }
    }
}

impl AppController {
    /// Resolve the active records root without touching `~/.lanke` when
    /// tests inject `dir_override`.
    pub fn records_library(&self) -> RecordLibrary {
        if let Some(dir) = &self.records.dir_override {
            return RecordLibrary::new(dir.clone());
        }
        let configured = self.config.records.dir.trim();
        if !configured.is_empty() {
            return RecordLibrary::new(PathBuf::from(configured));
        }
        RecordLibrary::new(kata_engine::local::lanke_data_dir().join("records"))
    }

    pub fn default_records_db_dir(&self) -> PathBuf {
        if let Some(dir) = &self.records.dir_override {
            return dir.join("lanke_db");
        }
        kata_engine::local::lanke_data_dir().join("db")
    }

    pub fn is_using_default_db_dir(&self) -> bool {
        self.config.records.db_dir.trim().is_empty()
    }

    pub fn records_db_dir(&self) -> PathBuf {
        let configured = self.config.records.db_dir.trim();
        if !configured.is_empty() {
            return PathBuf::from(configured);
        }
        self.default_records_db_dir()
    }

    pub fn records_db(&mut self) -> Result<Arc<kata_db::GoDatabase>, String> {
        if self.records.db_location_busy {
            return Err("database switch/import operation in progress".into());
        }
        if let Some(db) = &self.records.db {
            return Ok(Arc::clone(db));
        }
        let dir = self.records_db_dir();
        let is_custom = !self.is_using_default_db_dir();
        if is_custom && !kata_db::is_valid_db_dir(&dir) {
            self.records.db_path_missing = Some(dir.clone());
            return Err(format!("database directory not found: {}", dir.display()));
        }
        self.records.db_path_missing = None;
        if self.records.dir_override.is_none()
            && !is_custom
            && let Some(bundled) = kata_engine::local::find_bundled_seed_db()
        {
            match kata_db::seed_db_from_bundle_if_empty(&dir, &bundled) {
                Ok(true) => self.set_status_bi(
                    "已从内置数据包初始化棋谱库与道场题库",
                    "Initialized game & dojo database from bundled data",
                ),
                Ok(false) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        let db = kata_db::GoDatabase::open(&dir).map_err(|e| e.to_string())?;
        let arc = Arc::new(db);
        self.records.db = Some(Arc::clone(&arc));
        Ok(arc)
    }

    pub(crate) fn maybe_start_async_db_open(&mut self) -> bool {
        if !self.records.db_async_open
            || self.records.db.is_some()
            || self.records.db_opening
            || self.records.db_location_busy
        {
            return false;
        }
        let dir = self.records_db_dir();
        let is_custom = !self.is_using_default_db_dir();
        if is_custom && !kata_db::is_valid_db_dir(&dir) {
            self.records.db_path_missing = Some(dir);
            return false;
        }
        self.records.db_path_missing = None;
        let bundled = if self.records.dir_override.is_none() && !is_custom {
            kata_engine::local::find_bundled_seed_db()
        } else {
            None
        };
        self.records.db_location_epoch = self.records.db_location_epoch.wrapping_add(1);
        let epoch = self.records.db_location_epoch;
        self.records.db_opening = true;
        self.records.pending_db_open = Some((epoch, dir, bundled));
        true
    }

    pub fn on_db_opened(
        &mut self,
        epoch: u64,
        seeded: bool,
        result: Result<Arc<kata_db::GoDatabase>, String>,
    ) {
        if epoch != self.records.db_location_epoch {
            return;
        }
        self.records.db_opening = false;
        match result {
            Ok(db) => {
                self.records.db = Some(db);
                self.records.db_analytics_key = None;
                self.records.db_aux_dirty = true;
                self.records.last_error = None;
                if seeded {
                    self.set_status_bi(
                        "已从内置数据包初始化棋谱库与道场题库",
                        "Initialized game & dojo database from bundled data",
                    );
                }
                self.refresh_fox_downloaded_ids();
                self.refresh_db();
                if self.dojo.use_db_source {
                    self.refresh_dojo_db();
                }
            }
            Err(e) => {
                self.records.last_error = Some(e.clone());
                self.set_status_bi(format!("打开棋库失败: {e}"), format!("DB open failed: {e}"));
            }
        }
    }

    /// Fast game-list-only refresh for Tab 0 pagination, search & filter toggles.
    /// Avoids cascading Fox N+1 scans, full player sorts, trash queries, and `db.stats()`.
    /// Intentionally skips auxiliary caches (`db_trash`, `db_collections`, `db_stats`).
    pub(crate) fn refresh_db_games_only(&mut self) {
        if self.records.db.is_none()
            && (self.records.db_opening || self.maybe_start_async_db_open())
        {
            return;
        }
        let Ok(db) = self.records_db() else { return };
        let (date_min, date_max) = era_date_bounds(self.records.db_filter_era);
        let page_size = self.records.db_page_size.clamp(10, 200);
        self.records.db_page_size = page_size;
        let query = kata_db::GameQuery {
            text: self.records.db_query_text.clone(),
            collection_id: self.records.db_filter_collection,
            player_id: self.records.db_filter_player,
            opening_code: self.records.db_filter_opening,
            only_commented: self.records.db_filter_commented,
            only_ai: self.records.db_filter_ai,
            only_variations: self.records.db_filter_variations,
            only_coach: self.records.db_filter_coach,
            only_i18n: self.records.db_filter_i18n,
            result_filter: self.records.db_filter_result,
            date_min,
            date_max,
            board_size: self.records.db_filter_board,
            sort_asc: self.records.db_sort_asc,
            offset: self.records.db_page.saturating_mul(page_size),
            limit: page_size,
            ..kata_db::GameQuery::default()
        };
        match db.list_games_paged(&query) {
            Ok(mut page) => {
                if page.items.is_empty() && self.records.db_page > 0 && page.total_matching > 0 {
                    let last_page = page.total_matching.saturating_sub(1) / page_size;
                    self.records.db_page = last_page;
                    let mut clamped_q = query;
                    clamped_q.offset = last_page * page_size;
                    if let Ok(retry) = db.list_games_paged(&clamped_q) {
                        page = retry;
                    }
                }
                self.records.db_items = page.items;
                self.records.db_total_matching = page.total_matching;
                self.records.db_total_capped = page.total_capped;
            }
            Err(e) => self.records.last_error = Some(e.to_string()),
        }
    }

    /// Refresh only the trashed-games page (`db_trash` and `db_trash_total`).
    pub(crate) fn refresh_db_trash_only(&mut self) {
        if self.records.db.is_none()
            && (self.records.db_opening || self.maybe_start_async_db_open())
        {
            return;
        }
        let Ok(db) = self.records_db() else { return };
        let trash_page_size = 50usize;
        let trash_q = kata_db::GameQuery {
            only_trashed: true,
            offset: self.records.db_trash_page.saturating_mul(trash_page_size),
            limit: trash_page_size,
            ..kata_db::GameQuery::default()
        };
        if let Ok(mut trash_page) = db.list_games_paged(&trash_q) {
            if trash_page.items.is_empty()
                && self.records.db_trash_page > 0
                && trash_page.total_matching > 0
            {
                let last_page = trash_page.total_matching.saturating_sub(1) / trash_page_size;
                self.records.db_trash_page = last_page;
                let mut retry_q = trash_q;
                retry_q.offset = last_page * trash_page_size;
                if let Ok(retry) = db.list_games_paged(&retry_q) {
                    trash_page = retry;
                }
            }
            self.records.db_trash = trash_page.items;
            self.records.db_trash_total = trash_page.total_matching;
        }
    }

    pub(crate) fn refresh_db(&mut self) {
        self.records.db_aux_dirty = true;
        if self.records.db.is_none()
            && (self.records.db_opening || self.maybe_start_async_db_open())
        {
            return;
        }
        let db = match self.records_db() {
            Ok(d) => d,
            Err(e) => {
                self.records.last_error = Some(e);
                if self.records.db_path_missing.is_some() {
                    self.records.db_items.clear();
                    self.records.db_trash.clear();
                    self.records.db_collections.clear();
                    self.records.db_players.clear();
                    self.records.db_stats = kata_db::DbStats::default();
                    self.records.bundled_seed_available = false;
                }
                return;
            }
        };
        let (date_min, date_max) = era_date_bounds(self.records.db_filter_era);
        let page_size = self.records.db_page_size.clamp(10, 200);
        self.records.db_page_size = page_size;
        let query = kata_db::GameQuery {
            text: self.records.db_query_text.clone(),
            collection_id: self.records.db_filter_collection,
            player_id: self.records.db_filter_player,
            opening_code: self.records.db_filter_opening,
            only_commented: self.records.db_filter_commented,
            only_ai: self.records.db_filter_ai,
            only_variations: self.records.db_filter_variations,
            only_coach: self.records.db_filter_coach,
            only_i18n: self.records.db_filter_i18n,
            result_filter: self.records.db_filter_result,
            date_min,
            date_max,
            board_size: self.records.db_filter_board,
            sort_asc: self.records.db_sort_asc,
            offset: self.records.db_page.saturating_mul(page_size),
            limit: page_size,
            ..kata_db::GameQuery::default()
        };
        let trash_page_size = 50usize;
        let trash_q = kata_db::GameQuery {
            only_trashed: true,
            offset: self.records.db_trash_page.saturating_mul(trash_page_size),
            limit: trash_page_size,
            ..kata_db::GameQuery::default()
        };
        match db.list_games_paged(&query) {
            Ok(mut page) => {
                if page.items.is_empty() && self.records.db_page > 0 && page.total_matching > 0 {
                    let last_page = page.total_matching.saturating_sub(1) / page_size;
                    self.records.db_page = last_page;
                    let mut clamped_q = query.clone();
                    clamped_q.offset = last_page * page_size;
                    if let Ok(retry) = db.list_games_paged(&clamped_q) {
                        page = retry;
                    }
                }
                self.records.db_items = page.items;
                self.records.db_total_matching = page.total_matching;
                self.records.db_total_capped = page.total_capped;
            }
            Err(e) => self.records.last_error = Some(e.to_string()),
        }
        if let Ok(mut trash_page) = db.list_games_paged(&trash_q) {
            if trash_page.items.is_empty()
                && self.records.db_trash_page > 0
                && trash_page.total_matching > 0
            {
                let last_page = trash_page.total_matching.saturating_sub(1) / trash_page_size;
                self.records.db_trash_page = last_page;
                let mut retry_q = trash_q;
                retry_q.offset = last_page * trash_page_size;
                if let Ok(retry) = db.list_games_paged(&retry_q) {
                    trash_page = retry;
                }
            }
            self.records.db_trash = trash_page.items;
            self.records.db_trash_total = trash_page.total_matching;
        }
        self.records.db_collections = db.list_collections();
        self.records.legacy_migrated_done = db.is_legacy_migrated();
        if let Ok(stats) = db.stats() {
            self.records.db_stats = stats;
        }
        self.records.bundled_seed_available = self.records.dir_override.is_none()
            && self.is_using_default_db_dir()
            && kata_engine::local::find_bundled_seed_db().is_some_and(|bundled| {
                let needs_initial = self.records.db_stats.total_games < 10_000
                    && !db.is_bundled_seed_merged();
                let needs_rev_upgrade = kata_db::read_bundled_seed_rev(&bundled)
                    .is_some_and(|rev| db.bundled_seed_rev().as_deref() != Some(rev.as_str()));
                needs_initial || needs_rev_upgrade
            });
        self.refresh_fox_downloaded_ids();
        self.refresh_db_players();
        self.records.db_aux_dirty = false;
        let analytics_key = (
            self.records.db_selected_player,
            self.records.db_compare_player,
            self.records.db_player_filter_white,
            self.records.db_player_era,
            self.records.db_player_std19_only,
            self.records.db_stats.total_games,
            self.records.db_stats.trashed_games,
            self.records.style_baseline_rev,
        );
        if self.records.db_analytics_key != Some(analytics_key) {
            self.records.db_analytics_key = Some(analytics_key);
            self.refresh_player_analytics();
        }
    }

    pub fn active_style_query_config(&self) -> kata_db::StyleQueryConfig {
        let date_range = match self.records.db_player_era {
            1 => Some((20_200_101, 20_991_231)),
            2 => Some((20_100_101, 20_191_231)),
            3 => Some((20_000_101, 20_091_231)),
            4 => Some((1, 19_991_231)),
            _ => None,
        };
        kata_db::StyleQueryConfig {
            filter_white: self.records.db_player_filter_white,
            std19_only: self.records.db_player_std19_only,
            date_range,
            ..kata_db::StyleQueryConfig::default()
        }
    }

    pub(crate) fn refresh_player_analytics(&mut self) {
        let Ok(db) = self.records_db() else {
            self.records.db_selected_profile = None;
            self.records.db_compare_profile = None;
            self.records.db_player_h2h = None;
            self.records.db_player_openings.clear();
            self.records.db_player_trend.clear();
            self.records.db_player_game_stats = None;
            self.records.db_player_l2_deep = None;
            return;
        };
        let cfg = self.active_style_query_config();
        let sel = self.records.db_selected_player;
        let cmp = self.records.db_compare_player;
        self.records.db_selected_profile =
            sel.and_then(|pid| db.player_style_profile(pid, &cfg).ok());
        self.records.db_compare_profile =
            cmp.and_then(|pid| db.player_style_profile(pid, &cfg).ok());
        if let Some(pid) = sel
            && let Ok(bundle) = db.player_analytics_bundle(pid, cmp, &cfg)
        {
            self.records.db_player_h2h = bundle.h2h;
            self.records.db_player_openings = bundle.openings;
            self.records.db_player_trend = bundle.trend;
            self.records.db_player_game_stats = Some(bundle.game_stats);
            self.records.db_player_l2_deep = Some(bundle.l2_deep);
            self.records.db_player_recent_games = db
                .list_games(&kata_db::GameQuery {
                    player_id: Some(pid),
                    limit: 15,
                    ..kata_db::GameQuery::default()
                })
                .unwrap_or_default();
        } else {
            self.records.db_player_h2h = None;
            self.records.db_player_openings.clear();
            self.records.db_player_trend.clear();
            self.records.db_player_game_stats = None;
            self.records.db_player_l2_deep = None;
            self.records.db_player_recent_games.clear();
        }
        self.records.db_analytics_key = Some((
            self.records.db_selected_player,
            self.records.db_compare_player,
            self.records.db_player_filter_white,
            self.records.db_player_era,
            self.records.db_player_std19_only,
            self.records.db_stats.total_games,
            self.records.db_stats.trashed_games,
            self.records.style_baseline_rev,
        ));
    }

    pub(crate) fn refresh_db_players(&mut self) {
        let Ok(db) = self.records_db() else { return };
        let page_size = self.records.db_player_page_size.clamp(10, 200);
        self.records.db_player_page_size = page_size;
        let q = kata_db::PlayerQuery {
            text: self.records.db_player_query.clone(),
            region: self.records.db_player_region.clone(),
            min_games: self.records.db_player_min_games,
            sort: self.records.db_player_sort,
            offset: self.records.db_player_page.saturating_mul(page_size),
            limit: page_size,
        };
        let mut page = db.list_players_paged(&q);
        if page.items.is_empty() && self.records.db_player_page > 0 && page.total_matching > 0 {
            let last_page = page.total_matching.saturating_sub(1) / page_size;
            self.records.db_player_page = last_page;
            let mut retry_q = q;
            retry_q.offset = last_page * page_size;
            page = db.list_players_paged(&retry_q);
        }
        self.records.db_players = page.items;
        self.records.db_player_total_matching = page.total_matching;
    }

    pub(crate) fn set_db_player_style_filters(
        &mut self,
        filter_white: Option<bool>,
        era: u8,
        std19_only: bool,
    ) {
        self.records.db_player_filter_white = filter_white;
        self.records.db_player_era = era;
        self.records.db_player_std19_only = std19_only;
        self.refresh_player_analytics();
    }

    pub(crate) fn calibrate_db_style_baseline(&mut self) {
        if self.records.db_calibrating {
            return;
        }
        let Ok(db) = self.records_db() else { return };
        if self.records.db_async_open {
            self.records.db_calibrating = true;
            self.records.pending_calibrate_db = Some(db);
            self.set_status_bi(
                "正在后台校准风格百分位基准…",
                "Calibrating style percentile baseline in background…",
            );
            return;
        }
        match db.calibrate_style_baseline() {
            Ok(_) => {
                if let Err(e) = db.persist() {
                    self.records.last_error = Some(e.to_string());
                }
                self.on_db_style_calibrated(Ok(()));
            }
            Err(e) => self.on_db_style_calibrated(Err(e.to_string())),
        }
    }

    pub fn on_db_style_calibrated(&mut self, result: Result<(), String>) {
        self.records.db_calibrating = false;
        match result {
            Ok(()) => {
                self.records.style_baseline_rev =
                    self.records.style_baseline_rev.wrapping_add(1);
                self.records.db_analytics_key = None;
                self.refresh_player_analytics();
                self.set_status_bi(
                    "已根据当前棋库校准风格百分位基准",
                    "Calibrated style percentile baseline from database",
                );
            }
            Err(e) => {
                self.records.last_error = Some(e);
                self.set_status_bi(
                    "校准基准失败，请查看日志",
                    "Failed to calibrate baseline; check logs",
                );
            }
        }
    }

    pub(crate) fn select_db_player(&mut self, player_id: Option<u32>) {
        self.records.db_selected_player = player_id;
        self.refresh_player_analytics();
    }

    pub(crate) fn compare_db_player(&mut self, player_id: Option<u32>) {
        self.records.db_compare_player = player_id;
        self.refresh_player_analytics();
    }

    pub(crate) fn filter_db_by_player(&mut self, player_id: Option<u32>) {
        if player_id.is_some() {
            self.records.db_filter_collection = None;
            self.records.db_filter_opening = None;
            self.records.db_filter_commented = false;
            self.records.db_filter_ai = false;
            self.records.db_filter_coach = false;
            self.records.db_filter_variations = false;
            self.records.db_filter_i18n = false;
            self.records.db_filter_result = kata_db::GameResultFilter::All;
            self.records.db_filter_era = 0;
            self.records.db_filter_board = None;
            self.records.db_query_text.clear();
        } else if self.records.db_filter_player != player_id {
            self.records.db_filter_opening = None;
        }
        self.records.db_filter_player = player_id;
        self.records.db_page = 0;
        self.refresh_db();
    }

    pub(crate) fn merge_bundled_seed_db(&mut self) {
        if self.records.dir_override.is_some()
            || !self.is_using_default_db_dir()
            || self.records.db_location_busy
        {
            return;
        }
        let Some(bundled) = kata_engine::local::find_bundled_seed_db() else {
            return;
        };
        let dir = self.records_db_dir();
        // Release active `fjall` & `.lanke.lock` handles before swapping directories.
        self.records.db = None;
        if self.records.db_async_open {
            self.records.db_location_epoch = self.records.db_location_epoch.wrapping_add(1);
            self.records.db_location_busy = true;
            self.records.pending_db_location_job = Some(PendingDbLocationJob {
                epoch: self.records.db_location_epoch,
                mode: DbLocationOpMode::MergeBundled,
                source: bundled,
                dest_dir: dir,
            });
            self.set_status_bi(
                "正在后台合并内置棋谱库…",
                "Merging bundled database in background…",
            );
            return;
        }
        match kata_db::merge_user_db_onto_bundled(&dir, &bundled) {
            Ok(rep) => {
                self.records.last_error = None;
                self.refresh_db();
                self.refresh_db_players();
                self.dojo.db_total_all = rep.total_dojo as usize;
                if self.dojo.use_db_source {
                    self.refresh_dojo_db();
                }
                self.set_status_bi(
                    format!(
                        "已合并内置棋谱库（共 {} 局 / {} 题，保留原有 {} 局）",
                        rep.total_games, rep.total_dojo, rep.preserved_games
                    ),
                    format!(
                        "Merged bundled DB ({} games / {} dojo, preserved {} existing games)",
                        rep.total_games, rep.total_dojo, rep.preserved_games
                    ),
                );
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("合并内置棋谱库失败: {e}"),
                    format!("Failed to merge bundled DB: {e}"),
                );
            }
        }
    }

    // --- External/movable database location management ---

    fn same_dir_path(a: &std::path::Path, b: &std::path::Path) -> bool {
        if a == b {
            return true;
        }
        if let (Ok(ca), Ok(cb)) = (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            return ca == cb;
        }
        false
    }

    fn record_recent_db_dir(&mut self, dir: &std::path::Path) {
        let s = dir.to_string_lossy().into_owned();
        if s.trim().is_empty() || Self::same_dir_path(dir, &self.default_records_db_dir()) {
            return;
        }
        let target_path = std::path::Path::new(&s);
        self.config
            .records
            .recent_db_dirs
            .retain(|existing| !Self::same_dir_path(std::path::Path::new(existing), target_path));
        self.config.records.recent_db_dirs.insert(0, s);
        self.config.records.recent_db_dirs.truncate(5);
    }

    fn clear_active_db_view_state(&mut self) {
        self.stop_db_l2_backfill();
        self.records.db = None;
        self.records.active_db_game = None;
        self.records.active_editions.clear();
        self.records.db_edition_sig = None;
        self.records.last_l2_backfilled = None;
        self.records.db_filter_collection = None;
        self.records.db_filter_player = None;
        self.records.db_filter_opening = None;
        self.records.db_selected_player = None;
        self.records.db_compare_player = None;
        self.records.db_selected_profile = None;
        self.records.db_compare_profile = None;
        self.records.db_player_h2h = None;
        self.records.db_player_openings.clear();
        self.records.db_player_trend.clear();
        self.records.db_player_game_stats = None;
        self.records.db_player_l2_deep = None;
        self.records.db_player_recent_games.clear();
        self.records.db_items.clear();
        self.records.db_trash.clear();
        self.records.db_collections.clear();
        self.records.selected_db_game_ids.clear();
        self.records.selected_db_collection_ids.clear();
        self.records.selected_legacy_names.clear();
        self.records.db_players.clear();
        self.records.db_stats = kata_db::DbStats::default();
        self.records.bundled_seed_available = false;
        if self.dojo.use_db_source {
            self.dojo.active_db_dojo_id = None;
        }
    }

    pub(crate) fn select_external_db_source(&mut self, path: &std::path::Path) {
        if self.records.db_location_busy || self.records.db_importing {
            return;
        }
        if path.is_dir() {
            if !kata_db::is_valid_db_dir(path) {
                let msg = format!(
                    "not a valid LanKe database directory: {}",
                    path.display()
                );
                self.records.last_error = Some(msg);
                self.set_status_bi(
                    "所选文件夹不是有效的 LanKe 棋谱库（缺少 version 或 keyspaces）",
                    "Selected folder is not a valid LanKe DB (missing version or keyspaces)",
                );
                return;
            }
            self.records.pending_db_source = Some(PendingDbSource {
                path: path.to_path_buf(),
                is_zip: false,
                is_cloud_sync: is_cloud_sync_path(path),
            });
            self.records.last_error = None;
        } else if path.is_file()
            && path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        {
            if !kata_db::is_db_zip_archive(path) {
                let msg = format!(
                    "not a valid LanKe database zip archive: {}",
                    path.display()
                );
                self.records.last_error = Some(msg);
                self.set_status_bi(
                    "所选压缩包不是有效的 LanKe 棋谱库（缺少 version 或 keyspaces）",
                    "Selected ZIP is not a valid LanKe DB archive",
                );
                return;
            }
            self.records.pending_db_source = Some(PendingDbSource {
                path: path.to_path_buf(),
                is_zip: true,
                is_cloud_sync: is_cloud_sync_path(path),
            });
            self.records.last_error = None;
        } else {
            self.records.last_error = Some(format!(
                "unsupported database source: {}",
                path.display()
            ));
            self.set_status_bi(
                "请选择棋谱库目录或 .zip 压缩包",
                "Please select a database folder or .zip archive",
            );
        }
    }

    pub(crate) fn open_db_dir_in_place(&mut self, path: &std::path::Path) {
        if self.records.db_location_busy || self.records.db_importing {
            return;
        }
        if path.is_file()
            && path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        {
            if !kata_db::is_db_zip_archive(path) {
                self.records.pending_db_source = None;
                self.set_status_bi(
                    "所选压缩包不是有效的 LanKe 棋谱库",
                    "Selected ZIP is not a valid LanKe DB archive",
                );
                return;
            }
            let dest_dir = unique_sibling_extract_dir(path);
            self.records.pending_db_source = None;
            self.records.db_location_busy = true;
            self.records.db_location_epoch = self.records.db_location_epoch.wrapping_add(1);
            let epoch = self.records.db_location_epoch;
            if self.records.db_async_import {
                self.records.pending_db_location_job = Some(PendingDbLocationJob {
                    epoch,
                    mode: DbLocationOpMode::ExtractZipInPlace,
                    source: path.to_path_buf(),
                    dest_dir,
                });
            } else {
                let res = kata_db::extract_db_zip_to_dir(path, &dest_dir);
                match res {
                    Ok(out_dir) => self.on_db_location_op_finished(
                        epoch,
                        DbLocationOpMode::ExtractZipInPlace,
                        path.to_path_buf(),
                        out_dir,
                        None,
                        None,
                    ),
                    Err(e) => self.on_db_location_op_finished(
                        epoch,
                        DbLocationOpMode::ExtractZipInPlace,
                        path.to_path_buf(),
                        dest_dir,
                        None,
                        Some(e.to_string()),
                    ),
                }
            }
            return;
        }

        if !kata_db::is_valid_db_dir(path) {
            self.records.pending_db_source = None;
            self.records.db_path_missing = Some(path.to_path_buf());
            self.records.last_error = Some(format!("database directory not found: {}", path.display()));
            self.set_status_bi(
                format!("未找到有效棋谱库：{}", path.display()),
                format!("Valid database not found: {}", path.display()),
            );
            return;
        }

        if Self::same_dir_path(path, &self.default_records_db_dir()) {
            self.reset_db_to_default_dir();
            return;
        }

        self.clear_active_db_view_state();
        self.config.records.db_dir = path.to_string_lossy().into_owned();
        self.record_recent_db_dir(path);
        self.records.pending_db_source = None;
        self.records.db_path_missing = None;
        self.records.last_error = None;
        let lang = self.config.general.parsed_lang();
        self.records.db_location_notice = is_cloud_sync_path(path)
            .then(|| crate::i18n::tr_ui(lang, "records:db_cloud_sync_warn"));
        self.persist_config();
        self.refresh_db();
        if self.dojo.use_db_source {
            self.refresh_dojo_db();
        }
        self.set_status_bi(
            format!("已切换棋谱库：{}", path.display()),
            format!("Switched database: {}", path.display()),
        );
    }

    pub(crate) fn import_external_db_to_default(&mut self, source_path: &std::path::Path) {
        if self.records.db_location_busy || self.records.db_importing {
            return;
        }
        let default_dir = self.default_records_db_dir();
        if source_path.exists()
            && default_dir.exists()
            && Self::same_dir_path(source_path, &default_dir)
        {
            self.records.pending_db_source = None;
            self.set_status_bi(
                "所选目录已经是默认棋谱库",
                "Selected folder is already the default database",
            );
            return;
        }
        let valid_dir = source_path.is_dir() && kata_db::is_valid_db_dir(source_path);
        let valid_zip = source_path.is_file()
            && source_path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
            && kata_db::is_db_zip_archive(source_path);
        if !valid_dir && !valid_zip {
            self.records.pending_db_source = None;
            self.set_status_bi(
                "所选路径不是有效的棋谱库目录或压缩包",
                "Selected path is not a valid database folder or archive",
            );
            return;
        }

        if self.config.records.db_dir.trim().is_empty() {
            self.clear_active_db_view_state();
        }
        self.records.pending_db_source = None;
        self.records.db_location_busy = true;
        self.records.db_location_epoch = self.records.db_location_epoch.wrapping_add(1);
        let epoch = self.records.db_location_epoch;
        if self.records.db_async_import {
            self.records.pending_db_location_job = Some(PendingDbLocationJob {
                epoch,
                mode: DbLocationOpMode::ImportToDefault,
                source: source_path.to_path_buf(),
                dest_dir: default_dir,
            });
        } else {
            match kata_db::import_external_db_to_default(source_path, &default_dir) {
                Ok(rep) => self.on_db_location_op_finished(
                    epoch,
                    DbLocationOpMode::ImportToDefault,
                    source_path.to_path_buf(),
                    default_dir,
                    Some(rep),
                    None,
                ),
                Err(e) => self.on_db_location_op_finished(
                    epoch,
                    DbLocationOpMode::ImportToDefault,
                    source_path.to_path_buf(),
                    default_dir,
                    None,
                    Some(e.to_string()),
                ),
            }
        }
    }

    pub(crate) fn reset_db_to_default_dir(&mut self) {
        if self.records.db_location_busy || self.records.db_importing {
            return;
        }
        self.clear_active_db_view_state();
        self.config.records.db_dir.clear();
        self.records.pending_db_source = None;
        self.records.db_path_missing = None;
        self.records.db_location_notice = None;
        self.records.last_error = None;
        self.persist_config();
        self.refresh_db();
        if self.dojo.use_db_source {
            self.refresh_dojo_db();
        }
        self.set_status_bi("已恢复默认棋谱库", "Restored default database");
    }

    pub fn on_db_location_op_finished(
        &mut self,
        epoch: u64,
        mode: DbLocationOpMode,
        source: PathBuf,
        result_dir: PathBuf,
        report: Option<kata_db::MergeBundledReport>,
        error: Option<String>,
    ) {
        if epoch != self.records.db_location_epoch {
            return;
        }
        self.records.db_location_busy = false;
        if let Some(err) = error {
            if self.records.db.is_none() {
                self.refresh_db();
            }
            self.records.last_error = Some(err.clone());
            self.set_status_bi(
                format!("棋谱库操作失败: {err}"),
                format!("Database operation failed: {err}"),
            );
            return;
        }
        let lang = self.config.general.parsed_lang();
        match mode {
            DbLocationOpMode::ExtractZipInPlace => {
                self.clear_active_db_view_state();
                self.config.records.db_dir = result_dir.to_string_lossy().into_owned();
                self.record_recent_db_dir(&result_dir);
                self.records.db_path_missing = None;
                self.records.last_error = None;
                let mut notice = kata_core::i18n::tr_format(
                    lang,
                    "records:db_extract_success_delete_hint",
                    &[
                        ("src", kata_core::i18n::FmtArg::Text(source.display().to_string())),
                        ("dest", kata_core::i18n::FmtArg::Text(result_dir.display().to_string())),
                    ],
                );
                if is_cloud_sync_path(&result_dir) {
                    notice.push('\n');
                    notice.push_str(&crate::i18n::tr_ui(lang, "records:db_cloud_sync_warn"));
                }
                self.records.db_location_notice = Some(notice);
                self.persist_config();
                self.refresh_db();
                if self.dojo.use_db_source {
                    self.refresh_dojo_db();
                }
                self.set_status_bi(
                    format!("已解压并打开棋谱库：{}", result_dir.display()),
                    format!("Extracted and opened database: {}", result_dir.display()),
                );
            }
            DbLocationOpMode::ImportToDefault => {
                self.clear_active_db_view_state();
                self.config.records.db_dir.clear();
                self.records.db_path_missing = None;
                self.records.last_error = None;
                let rep = report.unwrap_or_default();
                self.records.db_location_notice = Some(kata_core::i18n::tr_format(
                    lang,
                    "records:db_import_success_delete_hint",
                    &[
                        ("games", kata_core::i18n::FmtArg::Int(rep.total_games as i64)),
                        ("dojo", kata_core::i18n::FmtArg::Int(rep.total_dojo as i64)),
                        (
                            "preserved",
                            kata_core::i18n::FmtArg::Int(rep.preserved_games as i64),
                        ),
                        ("src", kata_core::i18n::FmtArg::Text(source.display().to_string())),
                    ],
                ));
                self.persist_config();
                self.refresh_db();
                self.dojo.db_total_all = rep.total_dojo as usize;
                if self.dojo.use_db_source {
                    self.refresh_dojo_db();
                }
                self.set_status_bi(
                    format!(
                        "已导入到默认目录（共 {} 局 / {} 题），原文件可以安全删除",
                        rep.total_games, rep.total_dojo
                    ),
                    format!(
                        "Imported to default DB ({} games / {} dojo); source can be safely deleted",
                        rep.total_games, rep.total_dojo
                    ),
                );
            }
            DbLocationOpMode::MergeBundled => {
                let rep = report.unwrap_or_default();
                self.records.last_error = None;
                self.refresh_db();
                self.dojo.db_total_all = rep.total_dojo as usize;
                if self.dojo.use_db_source {
                    self.refresh_dojo_db();
                }
                self.set_status_bi(
                    format!(
                        "已合并内置棋谱库（共 {} 局 / {} 题，保留原有 {} 局）",
                        rep.total_games, rep.total_dojo, rep.preserved_games
                    ),
                    format!(
                        "Merged bundled DB ({} games / {} dojo, preserved {} existing games)",
                        rep.total_games, rep.total_dojo, rep.preserved_games
                    ),
                );
            }
        }
    }

    // --- Phase 6 background single-engine KataGo L2 backfill queue ---

    pub(crate) fn start_db_l2_backfill(
        &mut self,
        player_id: Option<u32>,
        limit: usize,
        visits: u32,
    ) {
        if self.is_ogs_analysis_blocked() {
            self.set_status(self.ogs_lock_message());
            return;
        }
        if !self.ensure_engine() {
            self.set_status_bi(
                "引擎未启动，无法执行 AI 补算",
                "Engine stopped; cannot run AI L2 backfill",
            );
            return;
        }
        if self.records.l2_backfill.active {
            self.stop_db_l2_backfill();
        }
        let Ok(db) = self.records_db() else {
            return;
        };
        let cap = limit.clamp(1, 200);
        let page_size = 200usize;
        let max_pages = 20usize;
        let mut queue = VecDeque::new();
        for page_idx in 0..max_pages {
            let q = kata_db::GameQuery {
                player_id,
                offset: page_idx * page_size,
                limit: page_size,
                ..kata_db::GameQuery::default()
            };
            let Ok(page) = db.list_games_paged(&q) else {
                break;
            };
            if page.items.is_empty() {
                break;
            }
            for it in &page.items {
                if !it.meta.is_trashed()
                    && (it.meta.flags & kata_db::FLAG_AI_ANALYZED) == 0
                {
                    queue.push_back(it.meta.game_id);
                    if queue.len() >= cap {
                        break;
                    }
                }
            }
            if queue.len() >= cap || page.items.len() < page_size {
                break;
            }
        }
        if queue.is_empty() {
            self.set_status_bi(
                "没有待补算的未分析对局",
                "No unanalyzed games pending L2 backfill",
            );
            return;
        }
        let total = queue.len();
        let next_epoch = self.records.l2_backfill.epoch.wrapping_add(1);
        self.records.l2_backfill = DbL2BackfillState {
            active: true,
            epoch: next_epoch,
            engine_epoch: self.engine_instance_epoch,
            visits: visits.max(10),
            total_games: total,
            completed_games: 0,
            failed_games: 0,
            queue,
            current_game_id: None,
            current_edition_id: 0,
            current_tree: None,
            current_mainline: Vec::new(),
            next_node_idx: 0,
            loading_game: false,
            pending_load_job: None,
            pending_finalize_jobs: Vec::new(),
            finalizing_count: 0,
            pending_queries: HashMap::new(),
            dead_queries: HashSet::new(),
            last_progress_at: Some(std::time::Instant::now()),
            last_error: None,
        };
        self.set_status_bi(
            format!("开始后台 AI 补算：{total} 局"),
            format!("Started background AI backfill: {total} games"),
        );
        self.pump_db_l2_backfill();
    }

    fn mark_dead_backfill_query(&mut self, qid: kata_engine::QueryId) {
        if self.records.l2_backfill.dead_queries.len() >= 512 {
            self.records.l2_backfill.dead_queries.clear();
        }
        self.records.l2_backfill.dead_queries.insert(qid);
    }

    fn fail_current_l2_backfill_game(&mut self, msg: Option<String>) {
        if let Some(m) = msg {
            self.records.l2_backfill.last_error = Some(m);
        }
        let stale: Vec<kata_engine::QueryId> = self
            .records
            .l2_backfill
            .pending_queries
            .keys()
            .cloned()
            .collect();
        if let Some(engine) = &self.engine {
            for qid in &stale {
                engine.terminate_query(qid);
            }
        }
        self.records.l2_backfill.pending_queries.clear();
        for qid in stale {
            self.mark_dead_backfill_query(qid);
        }
        self.records.l2_backfill.failed_games += 1;
        self.records.l2_backfill.current_game_id = None;
        self.records.l2_backfill.current_tree = None;
        self.records.l2_backfill.current_mainline.clear();
        self.records.l2_backfill.next_node_idx = 0;
        self.records.l2_backfill.loading_game = false;
        self.records.l2_backfill.pending_load_job = None;
        self.records.l2_backfill.last_progress_at = Some(std::time::Instant::now());
    }

    /// Reconcile active backfill when the engine queue drops to `0` (e.g. after
    /// `on_new_game()` or `terminate_all()` silently cleared engine registrations, P0-3).
    pub(crate) fn on_l2_backfill_queue_count(&mut self, engine_remaining: usize) {
        if engine_remaining == 0
            && self.records.l2_backfill.active
            && !self.records.l2_backfill.pending_queries.is_empty()
        {
            self.fail_current_l2_backfill_game(Some(
                "engine queue cleared before backfill queries completed".into(),
            ));
            self.pump_db_l2_backfill();
        }
    }

    /// Watchdog recovery for silent engine drops (`AE` paths, `noResults`, generation races, P1-5).
    pub fn poll_db_l2_backfill_watchdog(&mut self) {
        const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
        if !self.records.l2_backfill.active || self.records.l2_backfill.pending_queries.is_empty() {
            return;
        }
        if self
            .records
            .l2_backfill
            .last_progress_at
            .is_some_and(|t| t.elapsed() >= TIMEOUT)
        {
            self.fail_current_l2_backfill_game(Some("backfill query timed out".into()));
            self.pump_db_l2_backfill();
        }
    }

    pub(crate) fn stop_db_l2_backfill(&mut self) {
        if !self.records.l2_backfill.active
            && self.records.l2_backfill.pending_queries.is_empty()
        {
            return;
        }
        let pending_ids: Vec<kata_engine::QueryId> = self
            .records
            .l2_backfill
            .pending_queries
            .keys()
            .cloned()
            .collect();
        if let Some(engine) = &self.engine {
            for qid in &pending_ids {
                engine.terminate_query(qid);
            }
        }
        self.records.l2_backfill.pending_queries.clear();
        for qid in pending_ids {
            self.mark_dead_backfill_query(qid);
        }
        let completed = self.records.l2_backfill.completed_games;
        let next_epoch = self.records.l2_backfill.epoch.wrapping_add(1);
        self.records.l2_backfill.active = false;
        self.records.l2_backfill.epoch = next_epoch;
        self.records.l2_backfill.queue.clear();
        self.records.l2_backfill.current_game_id = None;
        self.records.l2_backfill.current_tree = None;
        self.records.l2_backfill.current_mainline.clear();
        self.records.l2_backfill.next_node_idx = 0;
        self.records.l2_backfill.loading_game = false;
        self.records.l2_backfill.pending_load_job = None;
        self.records.l2_backfill.pending_finalize_jobs.clear();
        self.records.l2_backfill.finalizing_count = 0;
        self.records.l2_backfill.last_progress_at = None;
        if completed > 0 {
            if let Ok(db) = self.records_db() {
                let _ = db.persist();
            }
            self.refresh_db();
        }
        self.set_status_bi(
            format!("已停止 AI 补算（已完成 {completed} 局）"),
            format!("Stopped AI backfill ({completed} completed)"),
        );
    }

    fn finish_db_l2_backfill(&mut self) {
        let completed = self.records.l2_backfill.completed_games;
        let failed = self.records.l2_backfill.failed_games;
        let pending_ids: Vec<kata_engine::QueryId> = self
            .records
            .l2_backfill
            .pending_queries
            .keys()
            .cloned()
            .collect();
        self.records.l2_backfill.pending_queries.clear();
        for qid in pending_ids {
            self.mark_dead_backfill_query(qid);
        }
        self.records.l2_backfill.active = false;
        self.records.l2_backfill.current_game_id = None;
        self.records.l2_backfill.current_tree = None;
        self.records.l2_backfill.current_mainline.clear();
        self.records.l2_backfill.next_node_idx = 0;
        self.records.l2_backfill.loading_game = false;
        self.records.l2_backfill.pending_load_job = None;
        self.records.l2_backfill.pending_finalize_jobs.clear();
        self.records.l2_backfill.finalizing_count = 0;
        self.records.l2_backfill.last_progress_at = None;
        if completed > 0 {
            if let Ok(db) = self.records_db() {
                let _ = db.persist();
            }
            self.refresh_db();
        }
        self.set_status_bi(
            format!("AI 补算完成：成功 {completed} · 失败 {failed}"),
            format!("AI backfill done: {completed} ok · {failed} failed"),
        );
    }

    pub(crate) fn pump_db_l2_backfill(&mut self) {
        const MAX_IN_FLIGHT: usize = 4;
        if !self.records.l2_backfill.active || self.is_ogs_analysis_blocked() {
            return;
        }
        let Some(engine) = self.engine.clone() else {
            self.stop_db_l2_backfill();
            return;
        };
        let Ok(db) = self.records_db() else {
            self.stop_db_l2_backfill();
            return;
        };

        loop {
            if !self.records.l2_backfill.active {
                return;
            }
            // Load the next game when idle.
            if self.records.l2_backfill.current_tree.is_none() {
                if self.records.l2_backfill.loading_game {
                    return;
                }
                let Some(next_gid) = self.records.l2_backfill.queue.pop_front() else {
                    if self.records.l2_backfill.pending_queries.is_empty()
                        && self.records.l2_backfill.finalizing_count == 0
                    {
                        self.finish_db_l2_backfill();
                    }
                    return;
                };
                if self.records.db_async_l2_io {
                    let epoch = self.records.l2_backfill.epoch;
                    self.records.l2_backfill.loading_game = true;
                    self.records.l2_backfill.pending_load_job =
                        Some((epoch, Arc::clone(&db), next_gid));
                    self.records.l2_backfill.last_progress_at = Some(std::time::Instant::now());
                    return;
                }
                match load_l2_backfill_game(&db, next_gid) {
                    Some((ed_id, tree, mainline)) => {
                        self.records.l2_backfill.current_game_id = Some(next_gid);
                        self.records.l2_backfill.current_edition_id = ed_id;
                        self.records.l2_backfill.current_tree = Some(tree);
                        self.records.l2_backfill.current_mainline = mainline;
                        self.records.l2_backfill.next_node_idx = 0;
                    }
                    None => {
                        self.records.l2_backfill.failed_games += 1;
                        continue;
                    }
                }
            }

            // Dispatch up to MAX_IN_FLIGHT low-priority queries for the current game.
            while self.records.l2_backfill.pending_queries.len() < MAX_IN_FLIGHT {
                let idx = self.records.l2_backfill.next_node_idx;
                let total_nodes = self.records.l2_backfill.current_mainline.len();
                if idx >= total_nodes {
                    break;
                }
                let nid = self.records.l2_backfill.current_mainline[idx];
                let gid = self.records.l2_backfill.current_game_id.unwrap_or(0);
                let epoch = self.records.l2_backfill.epoch;
                let eng_epoch = self.records.l2_backfill.engine_epoch;
                let visits = self.records.l2_backfill.visits;
                let mut opts = kata_engine::QueryOptions::standard();
                opts.priority = kata_core::PRIORITY_GAME_ANALYSIS - 100;
                opts.visits = Some(visits);
                opts.analyze_fast = true;
                opts.time_limit = false;
                opts.ownership = Some(idx == 70 || idx + 1 == total_nodes || idx % 50 == 0);
                let req = self
                    .records
                    .l2_backfill
                    .current_tree
                    .as_ref()
                    .map(|t| engine.request_analysis(t, nid, opts, None));
                match req {
                    Some(Ok(qid)) => {
                        self.records
                            .l2_backfill
                            .pending_queries
                            .insert(qid, (epoch, eng_epoch, gid, nid));
                        self.records.l2_backfill.next_node_idx = idx + 1;
                        self.records.l2_backfill.last_progress_at =
                            Some(std::time::Instant::now());
                    }
                    Some(Err(e)) => {
                        self.fail_current_l2_backfill_game(Some(e.to_string()));
                        break;
                    }
                    None => break,
                }
            }

            // Finalize current game if every node has been dispatched and answered.
            let done_game = self.records.l2_backfill.current_tree.is_some()
                && self.records.l2_backfill.next_node_idx
                    >= self.records.l2_backfill.current_mainline.len()
                && self.records.l2_backfill.pending_queries.is_empty();
            if done_game {
                let gid = self.records.l2_backfill.current_game_id.take().unwrap_or(0);
                let ed_id = self.records.l2_backfill.current_edition_id;
                let epoch = self.records.l2_backfill.epoch;
                if let Some(tree) = self.records.l2_backfill.current_tree.take() {
                    if self.records.db_async_l2_io {
                        self.records.l2_backfill.finalizing_count += 1;
                        self.records
                            .l2_backfill
                            .pending_finalize_jobs
                            .push((epoch, Arc::clone(&db), gid, ed_id, tree));
                    } else if finalize_l2_backfill_game(&db, gid, ed_id, &tree) {
                        self.records.l2_backfill.completed_games += 1;
                        self.records.style_baseline_rev =
                            self.records.style_baseline_rev.wrapping_add(1);
                        self.records.db_analytics_key = None;
                    } else {
                        self.records.l2_backfill.failed_games += 1;
                    }
                }
                self.records.l2_backfill.current_mainline.clear();
                self.records.l2_backfill.next_node_idx = 0;
                self.records.l2_backfill.last_progress_at = Some(std::time::Instant::now());
                continue;
            }
            return;
        }
    }

    pub(crate) fn on_l2_game_loaded(
        &mut self,
        epoch: u64,
        game_id: u64,
        result: Option<(u16, kata_core::GameTree, Vec<kata_core::NodeId>)>,
    ) {
        if !self.records.l2_backfill.active || epoch != self.records.l2_backfill.epoch {
            return;
        }
        self.records.l2_backfill.loading_game = false;
        self.records.l2_backfill.last_progress_at = Some(std::time::Instant::now());
        match result {
            Some((ed_id, tree, mainline)) => {
                self.records.l2_backfill.current_game_id = Some(game_id);
                self.records.l2_backfill.current_edition_id = ed_id;
                self.records.l2_backfill.current_tree = Some(tree);
                self.records.l2_backfill.current_mainline = mainline;
                self.records.l2_backfill.next_node_idx = 0;
            }
            None => {
                self.records.l2_backfill.failed_games += 1;
            }
        }
        self.pump_db_l2_backfill();
    }

    pub(crate) fn on_l2_game_finalized(&mut self, epoch: u64, _game_id: u64, ok: bool) {
        if !self.records.l2_backfill.active || epoch != self.records.l2_backfill.epoch {
            return;
        }
        self.records.l2_backfill.finalizing_count =
            self.records.l2_backfill.finalizing_count.saturating_sub(1);
        self.records.l2_backfill.last_progress_at = Some(std::time::Instant::now());
        if ok {
            self.records.l2_backfill.completed_games += 1;
            self.records.style_baseline_rev = self.records.style_baseline_rev.wrapping_add(1);
            self.records.db_analytics_key = None;
        } else {
            self.records.l2_backfill.failed_games += 1;
        }
        self.pump_db_l2_backfill();
    }

    pub(crate) fn on_l2_backfill_result(
        &mut self,
        query_id: &kata_engine::QueryId,
        response: &kata_core::AnalysisResponse,
        partial: bool,
    ) -> bool {
        if self.records.l2_backfill.dead_queries.contains(query_id) {
            if !partial {
                self.records.l2_backfill.dead_queries.remove(query_id);
            }
            return true;
        }
        let Some(&(epoch, eng_epoch, gid, nid)) =
            self.records.l2_backfill.pending_queries.get(query_id)
        else {
            return false;
        };
        if partial {
            return true;
        }
        self.records.l2_backfill.pending_queries.remove(query_id);
        self.records.l2_backfill.last_progress_at = Some(std::time::Instant::now());
        if !self.records.l2_backfill.active
            || epoch != self.records.l2_backfill.epoch
            || eng_epoch != self.engine_instance_epoch
        {
            return true;
        }
        if self.records.l2_backfill.current_game_id != Some(gid) {
            self.pump_db_l2_backfill();
            return true;
        }
        if let Some(tree) = self.records.l2_backfill.current_tree.as_mut()
            && nid.0 < tree.nodes.len()
        {
            tree.set_analysis(nid, response, None, false, None, false);
        }
        self.pump_db_l2_backfill();
        true
    }

    pub(crate) fn on_l2_backfill_query_error(
        &mut self,
        query_id: &kata_engine::QueryId,
        message: &str,
    ) -> bool {
        if self.records.l2_backfill.dead_queries.remove(query_id) {
            return true;
        }
        let Some((epoch, _eng_epoch, gid, _nid)) =
            self.records.l2_backfill.pending_queries.remove(query_id)
        else {
            return false;
        };
        if !self.records.l2_backfill.active || epoch != self.records.l2_backfill.epoch {
            return true;
        }
        self.records.l2_backfill.last_error = Some(message.to_string());
        if self.records.l2_backfill.current_game_id == Some(gid) {
            self.fail_current_l2_backfill_game(None);
        }
        self.pump_db_l2_backfill();
        true
    }

    pub(crate) fn bind_db_player_alias(&mut self, alias: &str, player_id: u32) {
        let trimmed = alias.trim();
        if trimmed.is_empty() {
            return;
        }
        let Ok(db) = self.records_db() else { return };
        let migrated = match db.bind_player_alias(trimmed, player_id) {
            Ok(n) => n,
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(e.to_string());
                return;
            }
        };
        let _ = db.persist();
        self.records.db_analytics_key = None;
        self.refresh_db();
        let lang = self.config.general.parsed_lang();
        let msg = crate::i18n::tr_ui(lang, "records:db_alias_bound");
        if migrated > 0 {
            self.set_status(format!("{msg}: {trimmed} -> #{player_id} ({migrated})"));
        } else {
            self.set_status(format!("{msg}: {trimmed} -> #{player_id}"));
        }
    }

    pub(crate) fn remove_db_player_alias(&mut self, player_id: u32, alias: &str) {
        let trimmed = alias.trim();
        if trimmed.is_empty() {
            return;
        }
        let Ok(db) = self.records_db() else { return };
        match db.remove_player_alias(player_id, trimmed) {
            Ok(true) => {
                let _ = db.persist();
                self.records.db_analytics_key = None;
                self.refresh_db();
                self.set_status_bi(
                    format!("已移除别名：{trimmed}"),
                    format!("Removed alias: {trimmed}"),
                );
            }
            Ok(false) => {}
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(e.to_string());
            }
        }
    }

    pub(crate) fn create_db_collection(&mut self, name: &str) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        let Ok(db) = self.records_db() else { return };
        match db.create_or_get_collection(trimmed, kata_db::CollectionKind::UserFolder) {
            Ok(_) => {
                let _ = db.persist();
                self.records.last_error = None;
                self.refresh_db();
                self.set_status_bi(
                    format!("已创建棋谱集：{trimmed}"),
                    format!("Created collection: {trimmed}"),
                );
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(e.to_string());
            }
        }
    }

    pub(crate) fn rename_db_collection(&mut self, id: u32, name: &str) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        let Ok(db) = self.records_db() else { return };
        match db.rename_collection(id, trimmed) {
            Ok(()) => {
                let _ = db.persist();
                self.records.last_error = None;
                self.refresh_db();
                self.set_status_bi(
                    format!("已重命名棋谱集：{trimmed}"),
                    format!("Renamed collection: {trimmed}"),
                );
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(e.to_string());
            }
        }
    }

    pub(crate) fn delete_db_collection(&mut self, id: u32) {
        let Ok(db) = self.records_db() else { return };
        match db.delete_collection(id) {
            Ok(unlinked) => {
                let _ = db.persist();
                if self.records.db_filter_collection == Some(id) {
                    self.records.db_filter_collection = None;
                }
                self.records.selected_db_collection_ids.remove(&id);
                self.records.last_error = None;
                self.refresh_db();
                self.set_status_bi(
                    format!("已删除棋谱集（解除 {unlinked} 局关联）"),
                    format!("Deleted collection ({unlinked} game(s) unlinked)"),
                );
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(e.to_string());
            }
        }
    }

    pub(crate) fn add_game_to_db_collection(
        &mut self,
        game_id: u64,
        edition_id: u16,
        collection_id: u32,
    ) {
        let Ok(db) = self.records_db() else { return };
        match db.add_game_to_collection(game_id, edition_id, collection_id) {
            Ok(()) => {
                let _ = db.persist();
                self.records.last_error = None;
                self.refresh_db();
                self.set_status_bi("已加入棋谱集", "Added game to collection");
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(e.to_string());
            }
        }
    }

    pub(crate) fn remove_game_from_db_collection(&mut self, game_id: u64, collection_id: u32) {
        let Ok(db) = self.records_db() else { return };
        match db.remove_game_from_collection(game_id, collection_id) {
            Ok(()) => {
                let _ = db.persist();
                self.records.last_error = None;
                self.refresh_db();
                self.set_status_bi("已移出棋谱集", "Removed game from collection");
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(e.to_string());
            }
        }
    }

    pub(crate) fn export_db_collection_zip(&mut self, collection_id: u32, path: &std::path::Path) {
        let Ok(db) = self.records_db() else { return };
        match kata_db::export_collection_zip(&db, collection_id, path) {
            Ok(count) => self.set_status_bi(
                format!("已导出棋谱集 ZIP（{count} 局）：{}", path.display()),
                format!("Exported collection ZIP ({count} game(s)): {}", path.display()),
            ),
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(format!("导出 ZIP 失败: {e}"), format!("ZIP export failed: {e}"));
            }
        }
    }

    pub(crate) fn compact_db(&mut self) {
        let Ok(db) = self.records_db() else { return };
        match db.compact() {
            Ok(()) => {
                self.records.last_error = None;
                self.refresh_db();
                self.set_status_bi("棋谱库压缩整理完成", "Database compaction complete");
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(format!("压缩失败: {e}"), format!("Compaction failed: {e}"));
            }
        }
    }

    // --- Persistent cross-filter multi-select & batch export ---

    fn current_db_filter_query(&self, only_trashed: bool) -> kata_db::GameQuery {
        if only_trashed {
            return kata_db::GameQuery {
                only_trashed: true,
                ..kata_db::GameQuery::default()
            };
        }
        let (date_min, date_max) = era_date_bounds(self.records.db_filter_era);
        kata_db::GameQuery {
            text: self.records.db_query_text.clone(),
            collection_id: self.records.db_filter_collection,
            player_id: self.records.db_filter_player,
            opening_code: self.records.db_filter_opening,
            only_commented: self.records.db_filter_commented,
            only_ai: self.records.db_filter_ai,
            only_variations: self.records.db_filter_variations,
            only_coach: self.records.db_filter_coach,
            only_i18n: self.records.db_filter_i18n,
            result_filter: self.records.db_filter_result,
            date_min,
            date_max,
            board_size: self.records.db_filter_board,
            sort_asc: self.records.db_sort_asc,
            ..kata_db::GameQuery::default()
        }
    }

    pub(crate) fn select_all_filtered_db_games(&mut self, only_trashed: bool) {
        let Ok(db) = self.records_db() else { return };
        let q = self.current_db_filter_query(only_trashed);
        match db.list_matching_game_ids(&q, 10_000) {
            Ok(ids) => {
                let added = ids.len();
                for id in ids {
                    self.records.selected_db_game_ids.insert(id);
                }
                let total = self.records.selected_db_game_ids.len();
                self.set_status_bi(
                    format!("已加入筛选结果 {added} 局（当前累计已选 {total} 局）"),
                    format!("Added {added} filtered game(s) ({total} selected total)"),
                );
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(e.to_string());
            }
        }
    }

    pub(crate) fn select_player_filtered_db_games(&mut self, player_id: u32) {
        let Ok(db) = self.records_db() else { return };
        let q = kata_db::GameQuery {
            player_id: Some(player_id),
            ..kata_db::GameQuery::default()
        };
        match db.list_matching_game_ids(&q, 10_000) {
            Ok(ids) => {
                let added = ids.len();
                for id in ids {
                    self.records.selected_db_game_ids.insert(id);
                }
                let total = self.records.selected_db_game_ids.len();
                self.set_status_bi(
                    format!("已加入该棋手 {added} 局对局（当前累计已选 {total} 局）"),
                    format!("Added {added} player game(s) ({total} selected total)"),
                );
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(e.to_string());
            }
        }
    }

    pub(crate) fn batch_export_db_games(
        &mut self,
        game_ids: &[u64],
        path: &std::path::Path,
        as_zip: bool,
    ) {
        if game_ids.is_empty() {
            return;
        }
        let Ok(db) = self.records_db() else { return };
        let res = if as_zip {
            kata_db::export_games_zip(&db, game_ids, path)
        } else {
            kata_db::export_games_dir(&db, game_ids, path)
        };
        match res {
            Ok(n) => self.set_status_bi(
                format!("已批量导出 {n} 局棋谱：{}", path.display()),
                format!("Exported {n} game(s): {}", path.display()),
            ),
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(format!("批量导出失败: {e}"), format!("Batch export failed: {e}"));
            }
        }
    }

    pub(crate) fn batch_export_db_collections(
        &mut self,
        collection_ids: &[u32],
        path: &std::path::Path,
        as_zip: bool,
    ) {
        if collection_ids.is_empty() {
            return;
        }
        let Ok(db) = self.records_db() else { return };
        let res = if as_zip {
            kata_db::export_collections_zip(&db, collection_ids, path)
        } else {
            kata_db::export_collections_dir(&db, collection_ids, path)
        };
        match res {
            Ok(n) => self.set_status_bi(
                format!("已从 {} 个棋谱集导出 {n} 局（已去重）：{}", collection_ids.len(), path.display()),
                format!("Exported {n} unique game(s) from {} collection(s): {}", collection_ids.len(), path.display()),
            ),
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(format!("批量导出失败: {e}"), format!("Batch export failed: {e}"));
            }
        }
    }

    pub(crate) fn batch_export_legacy_records(
        &mut self,
        names: &[String],
        path: &std::path::Path,
        as_zip: bool,
    ) {
        if names.is_empty() {
            return;
        }
        let lib = self.records_library();
        let mut items = Vec::with_capacity(names.len());
        for name in names {
            if let Ok(safe) = lib.safe_record_name(name)
                && let Ok(bytes) = std::fs::read(lib.root.join(&safe))
            {
                let decoded = kata_core::sgf::decode_sgf_bytes(&bytes);
                items.push((safe, decoded.into_bytes()));
            }
        }
        let res = if as_zip {
            kata_db::export_sgf_bundle_zip(&items, path)
        } else {
            kata_db::export_sgf_bundle_dir(&items, path)
        };
        match res {
            Ok(n) => self.set_status_bi(
                format!("已批量导出 {n} 份本地棋谱：{}", path.display()),
                format!("Exported {n} local record(s): {}", path.display()),
            ),
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(format!("批量导出失败: {e}"), format!("Batch export failed: {e}"));
            }
        }
    }

    pub(crate) fn batch_export_fox_downloaded(
        &mut self,
        chessids: &[String],
        path: &std::path::Path,
        as_zip: bool,
    ) {
        if chessids.is_empty() {
            return;
        }
        let Ok(db) = self.records_db() else { return };
        let mut gids = Vec::new();
        for cid in chessids {
            if let Ok(Some((gid, _))) = db.lookup_fox_chessid(cid) {
                gids.push(gid);
            }
        }
        if gids.is_empty() {
            self.set_status_bi("所选野狐对局尚未下载入库", "Selected Fox games are not downloaded yet");
            return;
        }
        self.batch_export_db_games(&gids, path, as_zip);
    }

    // --- Phase 3 on-demand LLM SGF translation ---

    pub fn cancel_game_translation(&mut self) {
        self.records
            .translation_cancel
            .store(true, Ordering::Release);
        self.records.translation_epoch = self.records.translation_epoch.wrapping_add(1);
        self.records.translating = false;
        self.records.pending_translation_job = None;
    }

    pub(crate) fn start_game_translation(&mut self) {
        let lang = self.config.general.parsed_lang();
        let (units, cur_hash) = kata_db::collect_translatable_units(&self.game.tree);
        if units.is_empty() {
            self.set_status(crate::i18n::tr_ui(lang, "tr:no_comments"));
            return;
        }
        if let Some((gid, ed_id)) = self.records.active_db_game
            && let Some(db) = self.records.db.as_ref()
            && let Ok(Some(cached)) = db.get_game_translation(gid, lang)
            && cached.edition_id == ed_id
            && cached.source_content_hash == cur_hash
        {
            self.records.active_translation = Some(cached);
            if self.records.translation_view_mode == kata_db::TranslationViewMode::Original {
                self.records.translation_view_mode = kata_db::TranslationViewMode::Bilingual;
            }
            return;
        }
        if self.config.coach.backend == kata_core::CoachBackend::Disabled {
            self.set_status(crate::i18n::tr_ui(lang, "tr:need_llm_config"));
            return;
        }
        self.cancel_game_translation();
        let cancel = Arc::new(AtomicBool::new(false));
        let epoch = self.records.translation_epoch;
        let (game_id, edition_id) = match self.records.active_db_game {
            Some((g, e)) => (Some(g), e),
            None => (None, 0),
        };
        self.records.translation_cancel = Arc::clone(&cancel);
        self.records.translating = true;
        self.records.pending_translation_job = Some(PendingTranslationJob {
            epoch,
            game_gen: self.game.game_gen,
            game_id,
            edition_id,
            target_lang: lang,
            tree: self.game.tree.clone(),
            db: self.records.db.clone(),
            coach_config: self.config.coach.clone(),
            cancel,
        });
        self.set_status(crate::i18n::tr_ui(lang, "tr:translating"));
    }

    pub fn on_translation_finished(
        &mut self,
        epoch: u64,
        game_gen: u64,
        game_id: Option<u64>,
        target_lang: kata_core::Lang,
        result: Result<(kata_db::GameTranslation, kata_db::TranslationStats), String>,
    ) {
        if epoch != self.records.translation_epoch || game_gen != self.game.game_gen {
            return;
        }
        self.records.translating = false;
        let lang = self.config.general.parsed_lang();
        match result {
            Ok((tr, stats)) => {
                let hash_ok = kata_db::tree_translation_content_hash(&self.game.tree)
                    == tr.source_content_hash;
                if target_lang == lang
                    && hash_ok
                    && (game_id.is_none()
                        || self.records.active_db_game.map(|(g, _)| g) == game_id)
                {
                    self.records.active_translation = Some(tr);
                    if self.records.translation_view_mode == kata_db::TranslationViewMode::Original
                    {
                        self.records.translation_view_mode =
                            kata_db::TranslationViewMode::Bilingual;
                    }
                }
                if !hash_ok {
                    return;
                }
                if game_id.is_some() {
                    self.refresh_db();
                }
                let msg = kata_core::i18n::tr_format(
                    lang,
                    "tr:done_status",
                    &[
                        ("llm", kata_core::i18n::FmtArg::Int(stats.llm_translated as i64)),
                        ("cache", kata_core::i18n::FmtArg::Int(stats.phrase_cache_hits as i64)),
                        ("fallback", kata_core::i18n::FmtArg::Int(stats.coord_fallbacks as i64)),
                    ],
                );
                self.set_status(msg);
            }
            Err(e) => {
                self.records.last_error = Some(e);
                self.set_status(crate::i18n::tr_ui(lang, "tr:failed"));
            }
        }
    }

    /// True when an in-memory translation exists and still matches the current game tree hash.
    pub fn active_translation_is_fresh(&self) -> bool {
        self.records.active_translation.as_ref().is_some_and(|tr| {
            kata_db::tree_translation_content_hash(&self.game.tree) == tr.source_content_hash
        })
    }

    /// Drop the active translation if the current game tree no longer matches its source hash.
    pub(crate) fn clear_stale_active_translation(&mut self) {
        if self.records.active_translation.is_some() && !self.active_translation_is_fresh() {
            self.records.active_translation = None;
            self.records.translation_view_mode = kata_db::TranslationViewMode::Original;
        }
    }

    pub fn current_node_translated_comment(&self) -> Option<&str> {
        let tr = self.records.active_translation.as_ref()?;
        if kata_db::tree_translation_content_hash(&self.game.tree) != tr.source_content_hash {
            return None;
        }
        let path = kata_db::node_path_for(&self.game.tree, self.game.current)?;
        tr.node_comments.get(&path).map(String::as_str)
    }

    pub(crate) fn export_translated_sgf(&mut self, path: &std::path::Path) {
        let Some(tr) = self.records.active_translation.as_ref() else {
            return;
        };
        if kata_db::tree_translation_content_hash(&self.game.tree) != tr.source_content_hash {
            let lang = self.config.general.parsed_lang();
            self.records.active_translation = None;
            self.records.translation_view_mode = kata_db::TranslationViewMode::Original;
            self.set_status(crate::i18n::tr_ui(lang, "tr:failed"));
            return;
        }
        let mode = match self.records.translation_view_mode {
            kata_db::TranslationViewMode::Original => kata_db::TranslationViewMode::Bilingual,
            other => other,
        };
        match kata_db::export_tree_with_translation(&self.game.tree, tr, mode, path) {
            Ok(()) => {
                let name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("translated.sgf");
                self.set_status_bi(
                    format!("已导出译谱：{name}"),
                    format!("Exported translated SGF: {name}"),
                );
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(
                    "导出译谱失败，请检查路径或权限。",
                    "Failed to export translated SGF. Check path or permissions.",
                );
            }
        }
    }

    /// Extract & atomically backfill L2 KataGo metrics for the active DB game
    /// once its entire mainline has root analysis. Returns `true` when persisted.
    pub fn try_backfill_active_db_l2_eval(&mut self) -> bool {
        let Some((gid, ed_id)) = self.records.active_db_game else {
            return false;
        };
        if self
            .records
            .last_l2_backfilled
            .is_some_and(|(g, r, _)| g == gid && r == self.tree_analysis_rev)
        {
            return false;
        }
        let Some(db) = self.records.db.clone() else {
            return false;
        };
        let cur_sig = kata_core::mainline_sig(&self.game.tree);
        if self.records.db_edition_sig.as_deref() != Some(cur_sig.as_str()) {
            return false;
        }
        let Some((eval, b_patch, w_patch)) = kata_db::extract_l2_from_analyzed_tree(
            &self.game.tree,
            ed_id,
            &kata_db::L2EvalConfig::default(),
        ) else {
            return false;
        };
        let key = (gid, self.tree_analysis_rev, eval.visits_per_turn);
        if self.records.last_l2_backfilled == Some(key) {
            return false;
        }
        if let Ok(Some(existing)) = db.get_game_ai_eval(gid)
            && existing.edition_id == ed_id
            && existing.mainline_sig == eval.mainline_sig
            && existing.visits_per_turn >= eval.visits_per_turn
        {
            self.records.last_l2_backfilled = Some(key);
            return false;
        }
        match db.put_game_ai_eval_and_backfill(gid, &eval, b_patch, w_patch) {
            Ok(true) => {
                if let Err(e) = db.persist() {
                    self.records.last_error = Some(e.to_string());
                }
                self.records.last_l2_backfilled = Some(key);
                self.records.style_baseline_rev =
                    self.records.style_baseline_rev.wrapping_add(1);
                self.refresh_db();
                true
            }
            Ok(false) => false,
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                false
            }
        }
    }

    pub(crate) fn open_db_game(&mut self, game_id: u64, edition_id: u16) -> bool {
        let rewind = self.config.general.load_sgf_rewind;
        self.open_db_game_with_rewind(game_id, edition_id, rewind)
    }

    pub(crate) fn open_db_game_with_rewind(
        &mut self,
        game_id: u64,
        edition_id: u16,
        rewind: bool,
    ) -> bool {
        let db = match self.records_db() {
            Ok(d) => d,
            Err(e) => {
                self.records.last_error = Some(e.clone());
                self.set_status_bi(format!("打开棋库失败: {e}"), format!("DB open failed: {e}"));
                return false;
            }
        };
        let ed = match db.get_game_edition(game_id, edition_id) {
            Ok(Some(e)) => e,
            Ok(None) => {
                let lang = self.config.general.parsed_lang();
                self.records.last_error = Some(crate::i18n::tr_bi(
                    lang,
                    &format!("未找到版本 {game_id}:{edition_id}"),
                    &format!("Edition {game_id}:{edition_id} not found"),
                ));
                return false;
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                return false;
            }
        };
        let sgf_text = String::from_utf8_lossy(&ed.utf8_sgf);
        let tree = match kata_core::parse_sgf_with_default_ruleset(
            &sgf_text,
            self.config.game.ruleset(),
        ) {
            Ok(t) => t,
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(format!("解析棋谱失败: {e}"), format!("Failed to parse game: {e}"));
                return false;
            }
        };
        let meta = db.get_game_meta(game_id).ok().flatten();
        let editions = db.list_editions(game_id).unwrap_or_default();
        match Game::from_tree(tree, None) {
            Ok(mut game) => {
                // Phase 4: hydrate cached L2 KataGo analysis immediately (0ms GPU wait).
                if let Ok(Some(ai_eval)) = db.get_game_ai_eval(game_id)
                    && ai_eval.edition_id == edition_id
                {
                    let _ = kata_db::hydrate_tree_from_ai_eval(&mut game.tree, &ai_eval);
                }
                let sig = (kata_core::mainline_sig(&game.tree), game.tree.nodes.len());
                self.start_game(game, None, AppMode::Analyze);
                if self.records.db_items.len() > 1
                    && let Some(pos) = self
                        .records
                        .db_items
                        .iter()
                        .position(|it| it.meta.game_id == game_id)
                {
                    self.collection.sgf_games.clear();
                    self.collection.db_game_ids = self
                        .records
                        .db_items
                        .iter()
                        .map(|it| (it.meta.game_id, it.edition_id))
                        .collect();
                    self.collection.source_label.clear();
                    self.collection.index = pos;
                }
                self.records.active_name = None;
                self.records.active_db_game = Some((game_id, edition_id));
                self.records.active_editions = editions;
                self.records.loaded_sig = Some(sig.clone());
                self.records.db_edition_sig = Some(sig.0);
                self.records.last_error = None;
                self.records.last_l2_backfilled = None;
                // Auto-load cached translation for active UI locale if hash still matches.
                let ui_lang = self.config.general.parsed_lang();
                let (_, cur_hash) = kata_db::collect_translatable_units(&self.game.tree);
                if let Ok(Some(tr)) = db.get_game_translation(game_id, ui_lang)
                    && tr.edition_id == edition_id
                    && tr.source_content_hash == cur_hash
                {
                    self.records.active_translation = Some(tr);
                } else {
                    self.records.active_translation = None;
                }
                let fast = self.config.general.load_fast_analysis;
                self.after_sgf_load_impl_pub(fast, rewind);
                let title = meta
                    .as_ref()
                    .map(|m| match (m.pb_raw.trim(), m.pw_raw.trim()) {
                        ("", "") => format!("#{game_id}"),
                        (b, w) => format!("{b} vs {w}"),
                    })
                    .unwrap_or_else(|| format!("#{game_id}"));
                let cur_move = self.game.tree.node(self.game.current).depth;
                let total_moves = self.game.tree.line_end_depth(self.game.current);
                self.set_status_bi(
                    format!("已打开：{title}（版本 #{edition_id}，第 {cur_move}/{total_moves} 手）"),
                    format!("Opened: {title} (ed #{edition_id}, move {cur_move}/{total_moves})"),
                );
                true
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                false
            }
        }
    }

    pub(crate) fn switch_db_edition(&mut self, edition_id: u16) {
        let Some((gid, _)) = self.records.active_db_game else {
            return;
        };
        let rewind = self.config.general.load_sgf_rewind;
        let _ = self.open_db_game_with_rewind(gid, edition_id, rewind);
    }

    pub(crate) fn save_current_to_db(
        &mut self,
        collection_name: Option<String>,
        label: Option<String>,
    ) {
        let db = match self.records_db() {
            Ok(d) => d,
            Err(e) => {
                self.records.last_error = Some(e.clone());
                self.set_status_bi(format!("保存失败: {e}"), format!("Save failed: {e}"));
                return;
            }
        };
        let lang = self.config.general.parsed_lang();
        let coll_name = collection_name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| crate::i18n::tr_ui(lang, "records:db_coll_local"));
        let coll_id = match db.create_or_get_collection(&coll_name, kata_db::CollectionKind::Book) {
            Ok(id) => Some(id),
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                return;
            }
        };
        let sgf = self.sgf_string();
        let src_label = label
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| self.game.generate_filename());
        let pg = kata_db::PreparedGame::from_tree(
            &self.game.tree,
            sgf.as_bytes(),
            sgf.clone(),
            kata_db::GameSource::LocalPlay,
            src_label,
        );
        let prev_active = self.records.active_db_game;
        match db.ingest_game(pg, coll_id) {
            Ok(outcome) => {
                // P1-4: force durable fsync on single-game UI saves.
                let _ = db.persist();
                // P1-15: preserve the currently viewed edition when dedup hits the same game_id.
                let (gid, ed) = match outcome {
                    kata_db::IngestOutcome::Inserted(id) => (id, 0),
                    kata_db::IngestOutcome::DedupRaw(id)
                    | kata_db::IngestOutcome::DedupMetaMerged(id)
                    | kata_db::IngestOutcome::UpgradedPartial(id) => {
                        if let Some((pid, ped)) = prev_active
                            && pid == id
                        {
                            (id, ped)
                        } else {
                            let def_ed = db
                                .get_game_meta(id)
                                .ok()
                                .flatten()
                                .map(|m| m.default_edition_id)
                                .unwrap_or(0);
                            (id, def_ed)
                        }
                    }
                    kata_db::IngestOutcome::NewEdition(id, ed) => (id, ed),
                };
                self.records.active_db_game = Some((gid, ed));
                self.records.active_editions = db.list_editions(gid).unwrap_or_default();
                self.records.db_edition_sig = Some(kata_core::mainline_sig(&self.game.tree));
                self.records.last_error = None;
                self.refresh_db();
                self.set_status_bi(
                    format!("已入库：#{gid}（版本 #{ed}）"),
                    format!("Saved to DB: #{gid} (ed #{ed})"),
                );
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(format!("入库失败: {e}"), format!("DB save failed: {e}"));
            }
        }
    }

    pub(crate) fn import_paths_to_db(&mut self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        let db = match self.records_db() {
            Ok(d) => d,
            Err(e) => {
                self.records.last_error = Some(e.clone());
                return;
            }
        };
        if self.records.db_async_import {
            self.records.db_import_epoch = self.records.db_import_epoch.wrapping_add(1);
            let epoch = self.records.db_import_epoch;
            self.records.db_importing = true;
            self.records.last_error = None;
            self.records.pending_db_import_job = Some(PendingDbImportJob {
                epoch,
                db,
                kind: DbImportJobKind::Paths(paths.to_vec()),
            });
            self.set_status_bi("正在后台导入棋谱…", "Importing records in background…");
            return;
        }
        let mut total = kata_db::ImportReport::default();
        for p in paths {
            match kata_db::import_path(&db, p, None) {
                Ok(rep) => total.merge(rep),
                Err(e) => {
                    total.skipped_broken += 1;
                    if total.errors.len() < 32 {
                        total.errors.push(format!("{}: {e}", p.display()));
                    }
                }
            }
        }
        self.on_db_import_finished(self.records.db_import_epoch, Some(total), false, false, None);
    }

    pub(crate) fn migrate_legacy_records_to_db(&mut self) {
        let legacy_root = self.records_library().root;
        let lang = self.config.general.parsed_lang();
        let coll_name = crate::i18n::tr_ui(lang, "records:db_coll_migrated");
        let db = match self.records_db() {
            Ok(d) => d,
            Err(e) => {
                self.records.last_error = Some(e.clone());
                return;
            }
        };
        if self.records.db_async_import {
            self.records.db_import_epoch = self.records.db_import_epoch.wrapping_add(1);
            let epoch = self.records.db_import_epoch;
            self.records.db_importing = true;
            self.records.last_error = None;
            self.records.pending_db_import_job = Some(PendingDbImportJob {
                epoch,
                db,
                kind: DbImportJobKind::MigrateLegacy {
                    root: legacy_root,
                    collection_name: coll_name,
                },
            });
            self.set_status_bi("正在后台迁入旧棋谱…", "Migrating legacy records in background…");
            return;
        }
        match kata_db::migrate_legacy_records_into(&db, &legacy_root, &coll_name) {
            Ok(rep) => {
                self.on_db_import_finished(
                    self.records.db_import_epoch,
                    Some(rep),
                    true,
                    false,
                    None,
                );
            }
            Err(e) => {
                self.on_db_import_finished(
                    self.records.db_import_epoch,
                    None,
                    true,
                    false,
                    Some(e.to_string()),
                );
            }
        }
    }

    pub fn on_db_import_finished(
        &mut self,
        epoch: u64,
        report: Option<kata_db::ImportReport>,
        is_migration: bool,
        is_dojo: bool,
        error: Option<String>,
    ) {
        if epoch != self.records.db_import_epoch {
            return;
        }
        self.records.db_importing = false;
        if is_dojo {
            self.dojo.use_db_source = true;
            if let Some(err) = error {
                self.dojo.last_error = Some(err.clone());
                self.set_status_bi(
                    format!("题库导入失败: {err}"),
                    format!("Dojo DB import failed: {err}"),
                );
                return;
            }
            if let Some(total) = report {
                if let Some(first_err) = total.errors.first() {
                    self.dojo.last_error = Some(first_err.clone());
                } else {
                    self.dojo.last_error = None;
                }
                self.refresh_dojo_db();
                self.set_status_bi(
                    format!(
                        "题库导入完成：新增 {} · 去重 {} · 跳过 {}",
                        total.inserted, total.dedup_raw, total.skipped_broken
                    ),
                    format!(
                        "Dojo DB import done: +{} · {} dedup · {} skipped",
                        total.inserted, total.dedup_raw, total.skipped_broken
                    ),
                );
            } else {
                self.refresh_dojo_db();
            }
            return;
        }
        if let Some(err) = error {
            self.records.last_error = Some(err.clone());
            self.set_status_bi(
                format!("导入/迁入失败: {err}"),
                format!("Import/migration failed: {err}"),
            );
            return;
        }
        if is_migration
            && let Ok(db) = self.records_db()
        {
            let _ = db.mark_legacy_migrated();
            self.records.legacy_migrated_done = true;
        }
        if let Some(total) = report {
            if is_migration {
                self.set_status_bi(
                    format!(
                        "旧棋谱迁入完成（原文件未删）：新增 {} · 去重 {} · 新注本 {}",
                        total.inserted,
                        total.dedup_raw + total.dedup_meta_merged,
                        total.new_editions
                    ),
                    format!(
                        "Migrated legacy records (originals kept): +{} new · {} dedup · {} editions",
                        total.inserted,
                        total.dedup_raw + total.dedup_meta_merged,
                        total.new_editions
                    ),
                );
            } else {
                self.set_status_bi(
                    format!(
                        "导入完成：新增 {} · 秒传 {} · 新注本 {} · 升级 {} · 跳过/损坏 {}",
                        total.inserted,
                        total.dedup_raw + total.dedup_meta_merged,
                        total.new_editions,
                        total.upgraded_partial,
                        total.skipped_junk + total.skipped_broken
                    ),
                    format!(
                        "Import done: +{} new · {} dedup · {} editions · {} upgraded · {} skipped",
                        total.inserted,
                        total.dedup_raw + total.dedup_meta_merged,
                        total.new_editions,
                        total.upgraded_partial,
                        total.skipped_junk + total.skipped_broken
                    ),
                );
            }
            self.records.last_import_report = Some(total);
        }
        self.records.last_error = None;
        self.refresh_db();
    }

    pub(crate) fn trash_db_game(&mut self, game_id: u64) {
        let Ok(db) = self.records_db() else { return };
        if let Err(e) = db.trash_game(game_id) {
            self.records.last_error = Some(e.to_string());
            return;
        }
        let _ = db.persist();
        if self.records.active_db_game.is_some_and(|(id, _)| id == game_id) {
            self.records.active_db_game = None;
            self.records.active_editions.clear();
            self.records.last_l2_backfilled = None;
            self.records.db_edition_sig = None;
            self.cancel_game_translation();
            self.records.active_translation = None;
            self.records.translation_view_mode = kata_db::TranslationViewMode::Original;
        }
        self.records.db_analytics_key = None;
        self.refresh_db();
        self.set_status_bi(format!("已移入回收站：#{game_id}"), format!("Moved to trash: #{game_id}"));
    }

    pub(crate) fn restore_db_game(&mut self, game_id: u64) {
        let Ok(db) = self.records_db() else { return };
        if let Err(e) = db.restore_game(game_id) {
            self.records.last_error = Some(e.to_string());
            return;
        }
        let _ = db.persist();
        self.records.db_analytics_key = None;
        self.refresh_db();
        self.set_status_bi(format!("已恢复：#{game_id}"), format!("Restored: #{game_id}"));
    }

    pub(crate) fn purge_db_game(&mut self, game_id: u64) {
        let Ok(db) = self.records_db() else { return };
        if let Err(e) = db.purge_game(game_id) {
            self.records.last_error = Some(e.to_string());
            return;
        }
        let _ = db.persist();
        if self.records.active_db_game.is_some_and(|(id, _)| id == game_id) {
            self.records.active_db_game = None;
            self.records.active_editions.clear();
            self.records.last_l2_backfilled = None;
            self.records.db_edition_sig = None;
            self.cancel_game_translation();
            self.records.active_translation = None;
            self.records.translation_view_mode = kata_db::TranslationViewMode::Original;
        }
        self.records.selected_db_game_ids.remove(&game_id);
        self.records.db_analytics_key = None;
        self.refresh_db();
        self.set_status_bi(format!("已彻底删除：#{game_id}"), format!("Purged: #{game_id}"));
    }

    pub(crate) fn empty_db_trash(&mut self) {
        let Ok(db) = self.records_db() else { return };
        let trashed_ids = db
            .list_matching_game_ids(
                &kata_db::GameQuery {
                    only_trashed: true,
                    ..kata_db::GameQuery::default()
                },
                usize::MAX,
            )
            .unwrap_or_default();
        match db.empty_trash() {
            Ok(n) => {
                if let Some((gid, _)) = self.records.active_db_game
                    && db.get_game_meta(gid).ok().flatten().is_none()
                {
                    self.records.active_db_game = None;
                    self.records.active_editions.clear();
                    self.records.last_l2_backfilled = None;
                    self.records.db_edition_sig = None;
                    self.cancel_game_translation();
                    self.records.active_translation = None;
                    self.records.translation_view_mode = kata_db::TranslationViewMode::Original;
                }
                for gid in trashed_ids {
                    self.records.selected_db_game_ids.remove(&gid);
                }
                for t in &self.records.db_trash {
                    self.records.selected_db_game_ids.remove(&t.meta.game_id);
                }
                self.records.db_analytics_key = None;
                self.refresh_db();
                self.set_status_bi(
                    format!("已清空棋库回收站（{n} 局）"),
                    format!("Emptied DB trash ({n} game(s))"),
                );
            }
            Err(e) => self.records.last_error = Some(e.to_string()),
        }
    }

    pub(crate) fn export_db_game_sgf(&mut self, game_id: u64, edition_id: u16, path: &std::path::Path) {
        let Ok(db) = self.records_db() else { return };
        let fname = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("game.sgf");
        match kata_db::export_game_sgf(&db, game_id, edition_id, path) {
            Ok(()) => self.set_status_bi(
                format!("已导出 SGF：{fname}"),
                format!("Exported SGF: {fname}"),
            ),
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(format!("导出失败: {e}"), format!("Export failed: {e}"));
            }
        }
    }

    pub(crate) fn update_db_game_meta(
        &mut self,
        game_id: u64,
        game_name: String,
        pb: String,
        pw: String,
        event: String,
    ) {
        let Ok(db) = self.records_db() else { return };
        match db.update_game_metadata(game_id, Some(game_name), Some(pb), Some(pw), Some(event)) {
            Ok(_) => {
                let _ = db.persist();
                self.records.db_analytics_key = None;
                self.records.last_error = None;
                self.refresh_db();
                self.set_status_bi("已更新棋谱信息", "Game metadata updated");
            }
            Err(e) => self.records.last_error = Some(e.to_string()),
        }
    }

    pub(crate) fn refresh_records(&mut self) {
        let lib = self.records_library();
        if !lib.root.exists() {
            self.records.entries.clear();
            self.records.trash_entries.clear();
            self.records.last_error = None;
            self.refresh_db();
            return;
        }
        match lib.list() {
            Ok(entries) => {
                self.records.entries = entries;
                self.records.trash_entries = lib.list_trash().unwrap_or_default();
                self.records.last_error = None;
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("读取棋谱库失败: {e}"),
                    format!("Failed to list records: {e}"),
                );
            }
        }
        self.refresh_db();
    }

    pub(crate) fn open_record(&mut self, name: &str) {
        let rewind = self.config.general.load_sgf_rewind;
        let _ = self.open_record_with_rewind(name, rewind);
    }

    pub(crate) fn open_record_with_rewind(&mut self, name: &str, rewind: bool) -> bool {
        let lib = self.records_library();
        let safe_name = match lib.safe_record_name(name) {
            Ok(n) => n,
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("打开棋谱失败: {e}"),
                    format!("Failed to open record: {e}"),
                );
                return false;
            }
        };
        // Ensure canonical containment inside library root (rejects symlink escapes).
        let path = lib.root.join(&safe_name);
        match (lib.root.canonicalize(), path.canonicalize()) {
            (Ok(canon_root), Ok(canon_path)) if canon_path.starts_with(&canon_root) => {}
            _ => {
                let msg = format!("棋谱不存在或越界：{safe_name}");
                self.records.last_error = Some(msg.clone());
                self.set_status_bi(
                    format!("打开棋谱失败: {msg}"),
                    format!("Failed to open record: {msg}"),
                );
                return false;
            }
        }
        let tree = match kata_core::parse_game_file_with_default_ruleset(
            &path,
            self.config.game.ruleset(),
        ) {
            Ok(t) => t,
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("解析棋谱失败: {e}"),
                    format!("Failed to parse record: {e}"),
                );
                return false;
            }
        };
        match Game::from_tree(tree, Some(path.clone())) {
            Ok(game) => {
                let sig = (kata_core::mainline_sig(&game.tree), game.tree.nodes.len());
                // P0-3: switch `active_name` AFTER `start_game` so `cancel_coach()` flushes
                // the previous game's sidecar to the previous file, never to the newly opened one.
                self.start_game(game, Some(path), AppMode::Analyze);
                self.records.active_name = Some(safe_name.clone());
                self.records.loaded_sig = Some(sig);
                self.records.last_error = None;
                let fast = self.config.general.load_fast_analysis;
                self.after_sgf_load_impl_pub(fast, rewind);
                let cur_move = self.game.tree.node(self.game.current).depth;
                let total_moves = self.game.tree.line_end_depth(self.game.current);
                self.set_status_bi(
                    format!("已打开棋谱：{safe_name}（第 {cur_move}/{total_moves} 手）"),
                    format!("Opened record: {safe_name} (move {cur_move}/{total_moves})"),
                );
                true
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("载入棋谱失败: {e}"),
                    format!("Failed to load record: {e}"),
                );
                false
            }
        }
    }

    pub(crate) fn save_current_to_records(&mut self, requested_name: Option<String>) {
        let lib = self.records_library();
        let raw_name = requested_name
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.records.active_name.clone())
            .unwrap_or_else(|| self.game.generate_filename());
        // `self.sgf_string()` always emits SGF; never write SGF bytes under `.ngf`/`.gib`/`.zgf`.
        let lower = raw_name.to_ascii_lowercase();
        let name = if lower.ends_with(".sgf") {
            raw_name
        } else if let Some(stem) = [".ngf", ".gib", ".zgf"]
            .iter()
            .find_map(|ext| lower.ends_with(ext).then(|| &raw_name[..raw_name.len() - ext.len()]))
        {
            format!("{stem}.sgf")
        } else {
            format!("{raw_name}.sgf")
        };
        let text = self.sgf_string();
        match lib.save(&name, &text, encoding_rs::UTF_8) {
            Ok(()) => {
                let sig = (
                    kata_core::mainline_sig(&self.game.tree),
                    self.game.tree.nodes.len(),
                );
                self.records.active_name = Some(name.clone());
                self.records.loaded_sig = Some(sig);
                self.game.sgf_filename = Some(lib.root.join(&name));
                self.records.last_error = None;
                self.refresh_records();
                self.set_status_bi(
                    format!("已保存至棋谱库：{name}"),
                    format!("Saved to records: {name}"),
                );
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("保存棋谱失败: {e}"),
                    format!("Failed to save record: {e}"),
                );
            }
        }
    }

    pub(crate) fn rename_record(&mut self, old_name: &str, new_name: &str) {
        let lib = self.records_library();
        match lib.rename(old_name, new_name) {
            Ok(()) => {
                if self.records.active_name.as_deref() == Some(old_name) {
                    self.records.active_name = Some(new_name.to_string());
                    self.game.sgf_filename = Some(lib.root.join(new_name));
                }
                self.records.last_error = None;
                self.refresh_records();
                self.set_status_bi(
                    format!("已重命名为：{new_name}"),
                    format!("Renamed to: {new_name}"),
                );
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("重命名失败: {e}"),
                    format!("Failed to rename record: {e}"),
                );
            }
        }
    }

    pub(crate) fn delete_record(&mut self, name: &str) {
        let lib = self.records_library();
        match lib.trash_delete(name) {
            Ok(_) => {
                let deleted_path = lib.root.join(name);
                if self.records.active_name.as_deref() == Some(name)
                    || self.game.sgf_filename.as_deref() == Some(deleted_path.as_path())
                {
                    self.records.active_name = None;
                    self.records.loaded_sig = None;
                    self.game.sgf_filename = None;
                }
                self.records.last_error = None;
                self.refresh_records();
                self.set_status_bi(
                    format!("已移入回收站：{name}"),
                    format!("Moved to trash: {name}"),
                );
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("删除棋谱失败: {e}"),
                    format!("Failed to delete record: {e}"),
                );
            }
        }
    }

    pub(crate) fn restore_trashed_record(&mut self, name: &str) {
        let lib = self.records_library();
        match lib.restore_from_trash(name) {
            Ok(restored) => {
                self.records.last_error = None;
                self.refresh_records();
                self.set_status_bi(
                    format!("已从回收站恢复：{restored}"),
                    format!("Restored from trash: {restored}"),
                );
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("恢复棋谱失败: {e}"),
                    format!("Failed to restore record: {e}"),
                );
            }
        }
    }

    pub(crate) fn purge_trashed_record(&mut self, name: &str) {
        let lib = self.records_library();
        match lib.purge_trash_item(name) {
            Ok(()) => {
                self.records.last_error = None;
                self.refresh_records();
                self.set_status_bi(
                    format!("已彻底删除：{name}"),
                    format!("Permanently deleted: {name}"),
                );
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("彻底删除失败: {e}"),
                    format!("Failed to purge record: {e}"),
                );
            }
        }
    }

    pub(crate) fn empty_records_trash(&mut self) {
        let lib = self.records_library();
        match lib.empty_trash() {
            Ok(removed) => {
                self.records.last_error = None;
                self.refresh_records();
                self.set_status_bi(
                    format!("已清空回收站（共删除 {removed} 份棋谱）"),
                    format!("Emptied trash ({removed} record(s) removed)"),
                );
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("清空回收站失败: {e}"),
                    format!("Failed to empty trash: {e}"),
                );
            }
        }
    }

    pub(crate) fn set_record_note(&mut self, name: &str, note: &str) {
        let lib = self.records_library();
        match lib.set_note(name, note) {
            Ok(()) => {
                self.records.last_error = None;
                self.refresh_records();
                self.set_status_bi("已更新棋谱备注", "Record note updated");
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("更新备注失败: {e}"),
                    format!("Failed to update note: {e}"),
                );
            }
        }
    }

    pub(crate) fn set_record_players(&mut self, name: &str, black: &str, white: &str) {
        let lib = self.records_library();
        match lib.set_players(name, black, white) {
            Ok(()) => {
                self.records.last_error = None;
                self.refresh_records();
                self.set_status_bi("已更新棋手信息", "Record players updated");
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("更新棋手失败: {e}"),
                    format!("Failed to update players: {e}"),
                );
            }
        }
    }

    pub(crate) fn migrate_records_dir(&mut self, target_dir: &std::path::Path) {
        let old_root = self.records_library().root;
        let target_lib = RecordLibrary::new(target_dir.to_path_buf());
        match target_lib.migrate_dir(&old_root) {
            Ok(moved) => {
                self.config.records.dir = target_dir.to_string_lossy().into_owned();
                if self.records.dir_override.is_some() {
                    self.records.dir_override = Some(target_dir.to_path_buf());
                }
                if let Some(active) = &self.records.active_name
                    && !old_root.join(active).exists()
                    && target_dir.join(active).is_file()
                {
                    self.game.sgf_filename = Some(target_dir.join(active));
                }
                self.persist_config();
                self.records.last_error = None;
                self.refresh_records();
                self.set_status_bi(
                    format!("已迁移 {moved} 份棋谱至新目录"),
                    format!("Migrated {moved} record(s) to new directory"),
                );
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("迁移棋谱目录失败: {e}"),
                    format!("Failed to migrate records directory: {e}"),
                );
            }
        }
    }

    /// Update current node's comment in memory, and if backed by an `.sgf`
    /// file in the active `RecordLibrary` whose structure still matches
    /// `loaded_sig`, patch `C[]` in place by preorder document index; after
    /// structural tree edits, fall back cleanly to a full atomic SGF save.
    pub(crate) fn save_comment_at_current(&mut self, comment: String) {
        let node = self.game.current;
        self.game.tree.node_mut(node).note = comment.clone();
        self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
        self.clear_stale_active_translation();
        if let Some(active) = self.records.active_name.clone() {
            if !active.to_ascii_lowercase().ends_with(".sgf") {
                self.set_status_bi(
                    "解说已更新（仅 SGF 棋谱支持写回文件）",
                    "Comment updated in memory (write-back supported for SGF only)",
                );
                return;
            }
            let lib = self.records_library();
            let cur_sig = (
                kata_core::mainline_sig(&self.game.tree),
                self.game.tree.nodes.len(),
            );
            let doc_idx = dfs_node_doc_index(&self.game.tree, node);
            if self.records.loaded_sig.as_ref() == Some(&cur_sig)
                && let Some(idx) = doc_idx
                && let Ok(rec) = lib.read(&active)
                && let Ok(patched) = patch_comment_at_node(&rec.text, idx, &comment)
            {
                let encoded = write_sgf_preserving_encoding(&patched, rec.encoding);
                if let Err(e) = write_file_atomic(&lib.root.join(&active), &encoded.bytes) {
                    self.set_status_bi(
                        format!("原位写入解说失败: {e}"),
                        format!("Failed to patch comment in place: {e}"),
                    );
                } else {
                    self.set_status_bi("已原位保存解说词", "Comment saved in place");
                }
                return;
            }
            let Some((loaded_mainline_sig, _loaded_nodes)) = self.records.loaded_sig.clone() else {
                self.set_status_bi(
                    "解说仅在内存更新（未绑定有效谱库指纹，已拒绝覆盖原文件）",
                    "Comment updated in memory (missing record signature; refused overwrite)",
                );
                return;
            };
            let existing = lib.read(&active).ok();
            let board_mismatch = existing
                .as_ref()
                .and_then(|r| kata_core::parse_sgf(&r.text).ok())
                .is_some_and(|t| {
                    t.board_size != self.game.tree.board_size
                        || kata_core::mainline_sig(&t) != loaded_mainline_sig
                });
            if board_mismatch {
                self.set_status_bi(
                    "解说仅在内存更新（目标谱库文件与当前对局不匹配，已拒绝覆盖）",
                    "Comment updated in memory (record mismatch; refused overwrite)",
                );
                return;
            }
            let encoding = existing
                .map(|r| r.encoding)
                .unwrap_or(encoding_rs::UTF_8);
            match lib.save(&active, &self.sgf_string(), encoding) {
                Ok(()) => {
                    self.records.loaded_sig = Some(cur_sig);
                    self.set_status_bi(
                        "树结构已变更，已全量保存解说词",
                        "Tree structure changed; full SGF saved with comment",
                    );
                }
                Err(e) => self.set_status_bi(
                    format!("保存解说失败: {e}"),
                    format!("Failed to save comment: {e}"),
                ),
            }
        } else if let Some((game_id, edition_id)) = self.records.active_db_game {
            let Ok(db) = self.records_db() else {
                self.set_status_bi(
                    "解说已在内存更新（无法打开棋谱库）",
                    "Comment updated in memory (database unavailable)",
                );
                return;
            };
            let cur_sig = kata_core::mainline_sig(&self.game.tree);
            let doc_idx = dfs_node_doc_index(&self.game.tree, node);
            let new_sgf = if self.records.db_edition_sig.as_ref() == Some(&cur_sig)
                && let Some(idx) = doc_idx
                && let Ok(Some(ed)) = db.get_game_edition(game_id, edition_id)
                && let Ok(patched) =
                    patch_comment_at_node(&String::from_utf8_lossy(&ed.utf8_sgf), idx, &comment)
            {
                patched
            } else {
                self.sgf_string()
            };
            match db.overwrite_edition_sgf(game_id, edition_id, new_sgf) {
                Ok(_) => {
                    let _ = db.persist();
                    self.records.db_edition_sig = Some(cur_sig);
                    self.records.db_aux_dirty = true;
                    self.set_status_bi(
                        "已保存解说词到棋谱库",
                        "Comment saved to database",
                    );
                }
                Err(e) => {
                    self.records.last_error = Some(e.to_string());
                    self.set_status_bi(
                        format!("保存解说到棋谱库失败: {e}"),
                        format!("Failed to save comment to database: {e}"),
                    );
                }
            }
        }
    }
}

/// Preorder DFS index matching `serialize_sgf` / `index_sgf_nodes` order.
fn dfs_node_doc_index(tree: &kata_core::GameTree, target: kata_core::NodeId) -> Option<usize> {
    let mut stack = vec![tree.root];
    let mut idx = 0usize;
    while let Some(nid) = stack.pop() {
        if nid == target {
            return Some(idx);
        }
        idx += 1;
        for &cid in tree.node(nid).children.iter().rev() {
            stack.push(cid);
        }
    }
    None
}

#[cfg(test)]
mod db_tests {
    use super::*;
    use crate::actions::UserAction;
    use crate::controller::AppController;

    fn temp_dir(tag: &str) -> PathBuf {
        static CTR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = CTR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("lanke-ui-db-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn db_controller_save_import_editions_migrate_trash_and_export() {
        let dir = temp_dir("flow");
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.records.dir_override = Some(dir.clone());

        // Write a legacy file directly into `dir` to test lossless migration
        std::fs::write(
            dir.join("legacy.sgf"),
            "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[旧黑]PW[旧白];B[pd];W[dd])",
        )
        .unwrap();
        ctrl.dispatch(UserAction::MigrateLegacyRecordsToDb);
        assert!(dir.join("legacy.sgf").exists(), "legacy file must stay intact");
        assert_eq!(ctrl.records.db_items.len(), 1);
        let gid = ctrl.records.db_items[0].meta.game_id;

        // Import same moves with commentary -> second edition on same game!
        let ann_path = dir.join("ann.sgf");
        std::fs::write(
            &ann_path,
            "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[旧黑]PW[旧白]C[名家注解];B[pd];W[dd])",
        )
        .unwrap();
        ctrl.dispatch(UserAction::ImportPathsToDb(vec![ann_path]));
        assert_eq!(ctrl.records.db_stats.total_games, 1);
        assert_eq!(ctrl.records.db_stats.total_editions, 2);

        // Open edition 1, verify commentary, switch to edition 0
        ctrl.dispatch(UserAction::OpenDbGame {
            game_id: gid,
            edition_id: 1,
        });
        assert_eq!(ctrl.records.active_db_game, Some((gid, 1)));
        assert_eq!(ctrl.records.active_editions.len(), 2);
        assert!(ctrl.game.tree.node(ctrl.game.tree.root).note.contains("名家注解"));
        ctrl.dispatch(UserAction::SwitchDbEdition(0));
        assert_eq!(ctrl.records.active_db_game, Some((gid, 0)));

        // Export SGF
        let out_sgf = dir.join("exported.sgf");
        ctrl.dispatch(UserAction::ExportDbGameSgf {
            game_id: gid,
            edition_id: 1,
            path: out_sgf.clone(),
        });
        assert!(std::fs::read_to_string(&out_sgf).unwrap().contains("名家注解"));

        // Save current game, trash, restore, purge
        ctrl.dispatch(UserAction::SaveCurrentToDb {
            collection_name: None,
            label: Some("local".into()),
        });
        ctrl.dispatch(UserAction::TrashDbGame(gid));
        assert_eq!(ctrl.records.db_trash.len(), 1);
        ctrl.dispatch(UserAction::RestoreDbGame(gid));
        assert_eq!(ctrl.records.db_trash.len(), 0);
        ctrl.dispatch(UserAction::PurgeDbGame(gid));
        assert_eq!(ctrl.records.db_stats.total_games, 0);

        drop(ctrl);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn phase3_translation_controller_lifecycle() {
        let dir = temp_dir("p3_tr");
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.records.dir_override = Some(dir.clone());
        let lang = ctrl.config.general.parsed_lang();

        // Import a commented SGF and open it.
        let sgf = "(;GM[1]FF[4]CA[UTF-8]SZ[19]EV[TestCup]C[Root comment];B[pd]C[Opening move])";
        let sgf_path = dir.join("commented.sgf");
        std::fs::write(&sgf_path, sgf).unwrap();
        ctrl.dispatch(UserAction::ImportPathsToDb(vec![sgf_path]));
        assert_eq!(ctrl.records.db_items.len(), 1);
        let gid = ctrl.records.db_items[0].meta.game_id;

        ctrl.dispatch(UserAction::OpenDbGame {
            game_id: gid,
            edition_id: 0,
        });
        assert_eq!(ctrl.records.active_db_game, Some((gid, 0)));
        assert!(ctrl.records.active_translation.is_none());
        assert_eq!(
            ctrl.records.translation_view_mode,
            kata_db::TranslationViewMode::Original
        );

        // Save a cached translation into the DB for active UI locale.
        let (_, cur_hash) = kata_db::collect_translatable_units(&ctrl.game.tree);
        let mut comments = std::collections::BTreeMap::new();
        comments.insert(String::new(), "根评注译文".to_string());
        comments.insert("0".to_string(), "开局一手译文".to_string());
        let cached = kata_db::GameTranslation {
            edition_id: 0,
            target_lang_id: kata_db::lang_to_id(lang),
            source_content_hash: cur_hash,
            model_name: "mock-llm".to_string(),
            updated_ms: 1,
            game_name: None,
            event: Some("测试杯".to_string()),
            game_comment: None,
            node_comments: comments,
        };
        ctrl.records
            .db
            .as_ref()
            .unwrap()
            .put_game_translation(gid, &cached)
            .unwrap();

        // Re-opening auto-loads the cached translation without LLM calls.
        ctrl.dispatch(UserAction::OpenDbGame {
            game_id: gid,
            edition_id: 0,
        });
        assert!(ctrl.records.active_translation.is_some());
        assert_eq!(
            ctrl.current_node_translated_comment(),
            Some("开局一手译文")
        );
        ctrl.dispatch(UserAction::JumpToNode(ctrl.game.tree.root));
        assert_eq!(
            ctrl.current_node_translated_comment(),
            Some("根评注译文")
        );

        // View mode toggle works.
        ctrl.dispatch(UserAction::SetTranslationViewMode(
            kata_db::TranslationViewMode::Translated,
        ));
        assert_eq!(
            ctrl.records.translation_view_mode,
            kata_db::TranslationViewMode::Translated
        );

        // Export translated SGF preserves moves and includes translation.
        let out_tr = dir.join("translated.sgf");
        ctrl.dispatch(UserAction::ExportTranslatedSgf(out_tr.clone()));
        let exported = std::fs::read_to_string(&out_tr).unwrap();
        assert!(exported.contains("根评注译文"));
        assert!(exported.contains("开局一手译文"));
        assert!(exported.contains("测试杯"));

        // TranslateCurrentGame with cached hit preserves explicit Translated mode (P2-26) without queuing a job.
        ctrl.dispatch(UserAction::TranslateCurrentGame);
        assert!(ctrl.records.pending_translation_job.is_none());
        assert!(!ctrl.records.translating);
        assert_eq!(
            ctrl.records.translation_view_mode,
            kata_db::TranslationViewMode::Translated
        );

        // Simulate uncached translation job (delete cached entry first, enable backend).
        ctrl.records.active_translation = None;
        ctrl.records.db.as_ref().unwrap().overwrite_edition_sgf(
            gid,
            0,
            "(;GM[1]FF[4]CA[UTF-8]SZ[19]C[New note];B[pd])".to_string(),
        ).unwrap();
        ctrl.dispatch(UserAction::OpenDbGame {
            game_id: gid,
            edition_id: 0,
        });
        assert!(ctrl.records.active_translation.is_none());
        ctrl.config.coach.backend = kata_core::CoachBackend::OpenAiCompat;
        ctrl.dispatch(UserAction::TranslateCurrentGame);
        assert!(ctrl.records.translating);
        let job = ctrl.records.pending_translation_job.take().unwrap();
        let stale_epoch = job.epoch.wrapping_sub(1);
        let stale_gen = job.game_gen.wrapping_sub(1);
        let dummy_tr = cached.clone();
        // Stale epoch & stale game_gen must be ignored.
        ctrl.on_translation_finished(
            stale_epoch,
            job.game_gen,
            Some(gid),
            lang,
            Ok((dummy_tr.clone(), kata_db::TranslationStats::default())),
        );
        assert!(ctrl.records.translating);
        assert!(ctrl.records.active_translation.is_none());
        ctrl.on_translation_finished(
            job.epoch,
            stale_gen,
            Some(gid),
            lang,
            Ok((dummy_tr, kata_db::TranslationStats::default())),
        );
        assert!(ctrl.records.translating);
        assert!(ctrl.records.active_translation.is_none());

        // NewGame cancels in-flight translation and clears state.
        let cancel_flag = std::sync::Arc::clone(&job.cancel);
        let epoch_before_new = ctrl.records.translation_epoch;
        ctrl.dispatch(UserAction::NewGame(crate::actions::NewGameParams {
            board_size: kata_core::BoardSize::square(19),
            komi: 6.5,
            handicap: 0,
            ruleset: kata_core::Ruleset::Japanese,
            black_type: kata_core::PlayerType::Human,
            black_subtype: String::new(),
            white_type: kata_core::PlayerType::Human,
            white_subtype: String::new(),
            black_name: None,
            white_name: None,
        }));
        assert!(cancel_flag.load(std::sync::atomic::Ordering::Acquire));
        assert!(ctrl.records.translation_epoch != epoch_before_new);
        assert!(!ctrl.records.translating);
        assert!(ctrl.records.active_translation.is_none());
        assert_eq!(
            ctrl.records.translation_view_mode,
            kata_db::TranslationViewMode::Original
        );

        drop(ctrl);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn phase3_review_regressions_p0_1_p1_2_p1_3_p2_26() {
        let dir = temp_dir("p3_rev_regs");
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.records.dir_override = Some(dir.clone());
        let lang = ctrl.config.general.parsed_lang();

        let sgf = "(;GM[1]FF[4]CA[UTF-8]SZ[19]C[Root];B[pd]C[Move one])";
        let sgf_path = dir.join("reg.sgf");
        std::fs::write(&sgf_path, sgf).unwrap();
        ctrl.dispatch(UserAction::ImportPathsToDb(vec![sgf_path]));
        let gid = ctrl.records.db_items[0].meta.game_id;
        ctrl.dispatch(UserAction::OpenDbGame {
            game_id: gid,
            edition_id: 0,
        });

        let (_, cur_hash) = kata_db::collect_translatable_units(&ctrl.game.tree);
        let mut comments = std::collections::BTreeMap::new();
        comments.insert(String::new(), "根译".to_string());
        comments.insert("0".to_string(), "一手译".to_string());
        let tr = kata_db::GameTranslation {
            edition_id: 0,
            target_lang_id: kata_db::lang_to_id(lang),
            source_content_hash: cur_hash,
            model_name: "mock".to_string(),
            updated_ms: 1,
            game_name: None,
            event: None,
            game_comment: None,
            node_comments: comments,
        };
        ctrl.records
            .db
            .as_ref()
            .unwrap()
            .put_game_translation(gid, &tr)
            .unwrap();

        // P2-26: preserve explicit Translated view mode on cache hit and completion.
        ctrl.dispatch(UserAction::SetTranslationViewMode(
            kata_db::TranslationViewMode::Translated,
        ));
        ctrl.dispatch(UserAction::TranslateCurrentGame);
        assert_eq!(
            ctrl.records.translation_view_mode,
            kata_db::TranslationViewMode::Translated
        );

        // P0-1: SetNote invalidates stale translation immediately.
        ctrl.dispatch(UserAction::SetNote("Edited comment".into()));
        assert!(!ctrl.active_translation_is_fresh());
        assert!(ctrl.records.active_translation.is_none());
        assert!(ctrl.current_node_translated_comment().is_none());

        // P0-1: stale translation injected directly is blocked from display and export.
        ctrl.records.active_translation = Some(tr.clone());
        assert!(ctrl.current_node_translated_comment().is_none());
        let stale_out = dir.join("stale.sgf");
        ctrl.dispatch(UserAction::ExportTranslatedSgf(stale_out.clone()));
        assert!(!stale_out.exists());
        assert!(ctrl.records.active_translation.is_none());

        // P0-1: in-flight completion with stale source_content_hash is rejected.
        ctrl.config.coach.backend = kata_core::CoachBackend::OpenAiCompat;
        ctrl.dispatch(UserAction::TranslateCurrentGame);
        let job = ctrl.records.pending_translation_job.take().unwrap();
        ctrl.on_translation_finished(
            job.epoch,
            job.game_gen,
            Some(gid),
            lang,
            Ok((tr.clone(), kata_db::TranslationStats::default())),
        );
        assert!(!ctrl.records.translating);
        assert!(ctrl.records.active_translation.is_none());

        // P1-3: error status uses localized tr:failed instead of raw error string.
        ctrl.dispatch(UserAction::TranslateCurrentGame);
        let job2 = ctrl.records.pending_translation_job.take().unwrap();
        ctrl.on_translation_finished(
            job2.epoch,
            job2.game_gen,
            Some(gid),
            lang,
            Err("raw English HTTP 500 secret".into()),
        );
        assert_eq!(ctrl.status_message, crate::i18n::tr_ui(lang, "tr:failed"));
        assert_eq!(
            ctrl.records.last_error.as_deref(),
            Some("raw English HTTP 500 secret")
        );

        // P1-2: TrashDbGame cancels in-flight translation and clears state.
        ctrl.dispatch(UserAction::TranslateCurrentGame);
        let job3 = ctrl.records.pending_translation_job.take().unwrap();
        let cancel3 = std::sync::Arc::clone(&job3.cancel);
        ctrl.dispatch(UserAction::TrashDbGame(gid));
        assert!(cancel3.load(std::sync::atomic::Ordering::Acquire));
        assert!(!ctrl.records.translating);
        assert!(ctrl.records.active_translation.is_none());

        drop(ctrl);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn phase4_l2_backfill_hydration_and_db_coach_roundtrip() {
        let dir = temp_dir("p4_l2_coach");
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.records.dir_override = Some(dir.clone());

        let sgf = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[Shin Jinseo]PW[Ke Jie];B[pd];W[dd])";
        let sgf_path = dir.join("p4.sgf");
        std::fs::write(&sgf_path, sgf).unwrap();
        ctrl.dispatch(UserAction::ImportPathsToDb(vec![sgf_path]));
        let gid = ctrl.records.db_items[0].meta.game_id;
        ctrl.dispatch(UserAction::OpenDbGame {
            game_id: gid,
            edition_id: 0,
        });

        // Populate root analysis on all mainline nodes, then backfill L2.
        let nodes = kata_db::collect_mainline_nodes(&ctrl.game.tree);
        for (i, &nid) in nodes.iter().enumerate() {
            let n = ctrl.game.tree.node_mut(nid);
            n.analysis.root = Some(kata_core::RootInfo {
                current_player: if i % 2 == 0 { "B" } else { "W" }.into(),
                winrate: 0.50 + (i as f64) * 0.03,
                score_lead: (i as f64) * 0.8,
                score_stdev: 14.0,
                visits: 120,
                ..kata_core::RootInfo::default()
            });
            n.analysis.completed = true;
        }
        assert!(ctrl.try_backfill_active_db_l2_eval());
        // Duplicate call at same rev/visits is a no-op.
        assert!(!ctrl.try_backfill_active_db_l2_eval());

        // Re-opening hydrates analysis immediately with zero GPU wait.
        ctrl.dispatch(UserAction::OpenDbGame {
            game_id: gid,
            edition_id: 0,
        });
        let rnodes = kata_db::collect_mainline_nodes(&ctrl.game.tree);
        assert!(ctrl.game.tree.node(rnodes[0]).analysis.exists());
        assert!(ctrl.game.tree.node(rnodes[2]).analysis.exists());
        assert!((ctrl.game.tree.node(rnodes[2]).analysis.score().unwrap() - 1.6).abs() < 1e-4);

        // Save Coach cache to `games_ext[EXT_COACH]` and read it back.
        let sig = kata_core::mainline_sig(&ctrl.game.tree);
        let coach_file = kata_ai::CoachRecordFile::new(&sig);
        ctrl.write_coach_sidecar(&coach_file);
        assert!(
            ctrl.records
                .db
                .as_ref()
                .unwrap()
                .get_game_meta(gid)
                .unwrap()
                .unwrap()
                .has_coach()
        );
        let loaded = ctrl.read_active_coach_sidecar().expect("db coach loaded");
        assert_eq!(loaded.sg, sig);

        // P1-1: trial move extending mainline must NOT pollute DB L2 archive.
        let orig_sig = kata_core::mainline_sig(&ctrl.game.tree);
        let child = ctrl
            .game
            .tree
            .play_child(ctrl.game.current, kata_core::Move::play(kata_core::Color::Black, 15, 15));
        ctrl.game.tree.node_mut(child).analysis.root = Some(kata_core::RootInfo {
            current_player: "W".into(),
            winrate: 0.12,
            score_lead: -18.0,
            score_stdev: 22.0,
            visits: 500,
            ..kata_core::RootInfo::default()
        });
        ctrl.tree_analysis_rev = ctrl.tree_analysis_rev.wrapping_add(1);
        assert!(!ctrl.try_backfill_active_db_l2_eval());
        assert_eq!(
            ctrl.records
                .db
                .as_ref()
                .unwrap()
                .get_game_ai_eval(gid)
                .unwrap()
                .unwrap()
                .mainline_sig,
            orig_sig
        );

        // TrashDbGame clears last_l2_backfilled and db_edition_sig.
        ctrl.dispatch(UserAction::TrashDbGame(gid));
        assert!(ctrl.records.last_l2_backfilled.is_none());
        assert!(ctrl.records.db_edition_sig.is_none());

        drop(ctrl);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn phase5_db_dojo_and_player_analytics_controller() {
        let dir = temp_dir("p5_ui");
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.records.dir_override = Some(dir.clone());
        let db = ctrl.records_db().unwrap();

        // Seed 2 DB dojo problems and exercise filter + open + SRS rate.
        let pid = db.create_or_get_dojo_pack("Classic", true).unwrap();
        let d1 = db
            .ingest_dojo_problem(
                pid,
                kata_core::DojoProblem {
                    id: "p1".into(),
                    title: "Corner Tsumego".into(),
                    topic: kata_core::DojoTopic::LifeDeath,
                    rank_label: "3d".into(),
                    board_size: kata_core::BoardSize::square(9),
                    first_player: kata_core::Color::Black,
                    komi: 0.0,
                    roi: None,
                    setup_stones: vec![kata_core::Move::play(kata_core::Color::Black, 2, 2)],
                    solution_tree_sgf: "(;GM[1]SZ[9];B[cd]C[【正解】])".into(),
                    source_note: String::new(),
                    source_game_gen: None,
                    lesson_brief: None,
                    srs: kata_core::SrsCard::default(),
                },
                true,
            )
            .unwrap()
            .unwrap();
        ctrl.dispatch(UserAction::SetDojoUseDb(true));
        assert!(ctrl.dojo.use_db_source);
        assert_eq!(ctrl.dojo.db_total_all, 1);
        assert_eq!(ctrl.dojo.db_page_items.len(), 1);
        ctrl.dispatch(UserAction::OpenDbDojoProblem(d1));
        assert_eq!(ctrl.dojo.active_db_dojo_id, Some(d1));
        assert!(ctrl.dojo.active_db_ai_judge_only);
        ctrl.dispatch(UserAction::RateDojoProblem(kata_core::ReviewRating::Good));
        assert_eq!(
            db.get_dojo_problem(d1).unwrap().unwrap().problem.srs.reps,
            1
        );

        // Seed games for Shin (1) vs Ke (28) and verify H2H, openings, trend, profile, calibrate.
        for (date, re, ds) in [
            ("2019-01-10", "B+R", ";B[pd];W[dp];B[pp];W[dd]"),
            ("2024-02-20", "W+1.5", ";B[pd];W[dp];B[qp];W[dd]"),
        ] {
            let s = format!("(;GM[1]FF[4]SZ[19]PB[Shin Jinseo]PW[Ke Jie]DT[{date}]RE[{re}]{ds})");
            let t = kata_core::parse_sgf(&s).unwrap();
            db.ingest_game(
                kata_db::PreparedGame::from_tree(&t, s.as_bytes(), s.clone(), kata_db::GameSource::ImportFile, "g".into()),
                None,
            )
            .unwrap();
        }
        ctrl.dispatch(UserAction::SelectDbPlayer(Some(1)));
        ctrl.dispatch(UserAction::CompareDbPlayer(Some(28)));
        assert_eq!(ctrl.records.db_player_h2h.as_ref().unwrap().total_games, 2);
        assert!(!ctrl.records.db_player_openings.is_empty());
        assert_eq!(ctrl.records.db_player_trend.len(), 2);
        assert_eq!(ctrl.records.db_player_game_stats.as_ref().unwrap().games, 2);

        // Era filter narrows to 2020+ (only 2024 game).
        ctrl.dispatch(UserAction::SetDbPlayerStyleFilters {
            filter_white: None,
            era: 1,
            std19_only: true,
        });
        assert_eq!(ctrl.records.db_player_h2h.as_ref().unwrap().total_games, 1);
        ctrl.dispatch(UserAction::CalibrateDbStyleBaseline);

        // Opening filter narrows DB game list; switching player clears stale filters (P1-5).
        let op = ctrl.records.db_player_openings[0].opening_code;
        ctrl.dispatch(UserAction::SetDbFilterOpening(Some(op)));
        assert!(ctrl.records.db_items.iter().all(|it| it.meta.opening_code == op));
        ctrl.records.db_filter_collection = Some(999);
        ctrl.records.db_filter_board = Some(9);
        ctrl.records.db_filter_commented = true;
        ctrl.records.db_query_text = "stale-query".into();
        ctrl.dispatch(UserAction::SelectDbPlayer(Some(28)));
        assert!(!ctrl.records.db_player_recent_games.is_empty());
        ctrl.dispatch(UserAction::FilterDbByPlayer(Some(28)));
        assert_eq!(ctrl.records.db_filter_opening, None);
        assert_eq!(ctrl.records.db_filter_collection, None);
        assert_eq!(ctrl.records.db_filter_board, None);
        assert!(!ctrl.records.db_filter_commented);
        assert!(ctrl.records.db_query_text.is_empty());
        assert!(!ctrl.records.db_items.is_empty());

        // Empty due review path sets status cleanly without opening a problem.
        ctrl.dojo.active_db_dojo_id = None;
        ctrl.dispatch(UserAction::StartDueDbDojoReview);
        assert_eq!(ctrl.dojo.active_db_dojo_id, None);
        assert!(
            ctrl.status_message.contains("待复习") || ctrl.status_message.contains("No due"),
            "unexpected empty-due status: {:?}",
            ctrl.status_message
        );

        // Async dojo DB import queues DojoPaths job instead of blocking UI thread (P0-1).
        ctrl.records.db_async_import = true;
        ctrl.dispatch(UserAction::ImportPathsToDbDojo(vec![dir.join("dummy.zip")]));
        assert!(ctrl.records.db_importing);
        let job = ctrl.records.pending_db_import_job.take().expect("dojo job queued");
        assert!(matches!(job.kind, DbImportJobKind::DojoPaths(_)));
        ctrl.on_db_import_finished(
            job.epoch,
            Some(kata_db::ImportReport {
                inserted: 5,
                dedup_raw: 1,
                ..kata_db::ImportReport::default()
            }),
            false,
            true,
            None,
        );
        assert!(!ctrl.records.db_importing);
        assert!(ctrl.dojo.use_db_source);

        drop(ctrl);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn phase6_l2_backfill_queue_and_stop_hygiene() {
        use std::sync::{Arc, Mutex};
        let dir = temp_dir("p6_bf");
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.records.dir_override = Some(dir.clone());
        let db = ctrl.records_db().unwrap();

        let sgf = "(;GM[1]FF[4]SZ[19]PB[Shin Jinseo]PW[Ke Jie]DT[2024-03-01]RE[B+R];B[pd];W[dp];B[pp];W[dd])";
        let t = kata_core::parse_sgf(sgf).unwrap();
        let kata_db::IngestOutcome::Inserted(gid) = db
            .ingest_game(
                kata_db::PreparedGame::from_tree(&t, sgf.as_bytes(), sgf.into(), kata_db::GameSource::ImportFile, "g1".into()),
                None,
            )
            .unwrap()
        else {
            panic!("expected insert");
        };

        let events: Arc<Mutex<Vec<kata_engine::EngineEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let ev_sink = Arc::clone(&events);
        let mock = crate::controller::tests::TestEngine::new(
            Arc::new(move |ev| ev_sink.lock().unwrap().push(ev)),
            Arc::new(|_| None),
        );
        ctrl.engine = Some(mock.clone());
        ctrl.engine_status = kata_engine::EngineStatus::Ready;
        ctrl.game.tree.node_mut(ctrl.game.tree.root).note = "untouched".into();

        ctrl.dispatch(UserAction::StartDbL2Backfill {
            player_id: Some(1),
            limit: 5,
            visits: 15,
        });
        assert!(ctrl.records.l2_backfill.active);
        assert_eq!(ctrl.records.l2_backfill.total_games, 1);
        assert!(mock.requests().iter().all(|r| r.priority < kata_core::PRIORITY_GAME_ANALYSIS));

        // Drive every dispatched query to completion with a valid RootInfo.
        let mut answered = 0usize;
        while ctrl.records.l2_backfill.active && answered < 32 {
            let pending: Vec<_> = ctrl
                .records
                .l2_backfill
                .pending_queries
                .keys()
                .cloned()
                .collect();
            if pending.is_empty() {
                break;
            }
            for qid in pending {
                let resp = kata_core::AnalysisResponse {
                    id: qid.0.clone(),
                    root_info: Some(kata_core::RootInfo {
                        current_player: "B".into(),
                        winrate: 0.55,
                        score_lead: 1.0,
                        score_stdev: 10.0,
                        visits: 15,
                        ..kata_core::RootInfo::default()
                    }),
                    move_infos: Vec::new(),
                    ownership: Some(vec![0.5; 361]),
                    ..kata_core::AnalysisResponse::default()
                };
                assert!(ctrl.on_l2_backfill_result(&qid, &resp, false));
                answered += 1;
            }
        }
        assert!(!ctrl.records.l2_backfill.active);
        assert_eq!(ctrl.records.l2_backfill.completed_games, 1);
        assert!(db.get_game_ai_eval(gid).unwrap().is_some());
        assert!((db.get_game_meta(gid).unwrap().unwrap().flags & kata_db::FLAG_AI_ANALYZED) != 0);
        // Active board tree is never mutated by background DB backfill.
        assert_eq!(ctrl.game.tree.node(ctrl.game.tree.root).note, "untouched");
        assert!(ctrl.game.tree.node(ctrl.game.tree.root).analysis.root.is_none());

        // Start a second run against a fresh unanalyzed game and verify Stop + EngineError clean up.
        let sgf2 = "(;GM[1]FF[4]SZ[19]PB[Shin Jinseo]PW[Ke Jie]DT[2024-04-01]RE[W+R];B[pd];W[dp];B[qp];W[dd])";
        let t2 = kata_core::parse_sgf(sgf2).unwrap();
        db.ingest_game(
            kata_db::PreparedGame::from_tree(&t2, sgf2.as_bytes(), sgf2.into(), kata_db::GameSource::ImportFile, "g2".into()),
            None,
        )
        .unwrap();
        ctrl.dispatch(UserAction::StartDbL2Backfill {
            player_id: Some(1),
            limit: 5,
            visits: 15,
        });
        assert!(ctrl.records.l2_backfill.active);
        let stopped_qids: Vec<_> = ctrl
            .records
            .l2_backfill
            .pending_queries
            .keys()
            .cloned()
            .collect();
        ctrl.dispatch(UserAction::StopDbL2Backfill);
        assert!(!ctrl.records.l2_backfill.active);
        assert!(ctrl.records.l2_backfill.pending_queries.is_empty());

        // P0-4: late backfill event after Stop is swallowed by dead_queries and
        // never falls through into handle_engine_event -> on_analysis_result.
        let late_qid = stopped_qids[0].clone();
        ctrl.handle_engine_event(kata_engine::EngineEvent::AnalysisResult {
            query_id: late_qid,
            node_id: ctrl.game.tree.root,
            generation: 0,
            response: Box::new(kata_core::AnalysisResponse {
                id: "late".into(),
                root_info: Some(kata_core::RootInfo {
                    current_player: "B".into(),
                    winrate: 0.99,
                    score_lead: 50.0,
                    score_stdev: 5.0,
                    visits: 99,
                    ..kata_core::RootInfo::default()
                }),
                ..kata_core::AnalysisResponse::default()
            }),
            partial: false,
            refine_move: None,
            find_alternatives: false,
            region_of_interest: None,
            ai_request_id: None,
        });
        assert!(ctrl.game.tree.node(ctrl.game.tree.root).analysis.root.is_none());

        // P0-3: QueriesRemaining(0) reconciles silently cleared engine queue instead of hanging.
        ctrl.dispatch(UserAction::StartDbL2Backfill {
            player_id: Some(1),
            limit: 5,
            visits: 15,
        });
        assert!(ctrl.records.l2_backfill.active);
        ctrl.handle_engine_event(kata_engine::EngineEvent::QueriesRemaining(0));
        assert!(!ctrl.records.l2_backfill.active);
        assert_eq!(ctrl.records.l2_backfill.failed_games, 1);

        // EngineError also stops active backfill cleanly with interrupted status (P1-9).
        ctrl.dispatch(UserAction::StartDbL2Backfill {
            player_id: Some(1),
            limit: 5,
            visits: 15,
        });
        assert!(ctrl.records.l2_backfill.active);
        ctrl.handle_engine_event(kata_engine::EngineEvent::EngineError {
            message: "boom".into(),
            code: None,
            engine_type: "mock".into(),
            allow_recovery: false,
        });
        assert!(!ctrl.records.l2_backfill.active);
        assert!(
            ctrl.status_message.contains("中断") || ctrl.status_message.contains("interrupted"),
            "unexpected EngineError backfill status: {}",
            ctrl.status_message
        );

        drop(ctrl);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn phase6_l2_backfill_async_io_load_finalize_and_stale_epoch() {
        use std::sync::{Arc, Mutex};
        let dir = temp_dir("p6_bf_async");
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.records.dir_override = Some(dir.clone());
        ctrl.records.db_async_l2_io = true;
        let db = ctrl.records_db().unwrap();

        let sgf = "(;GM[1]FF[4]SZ[19]PB[Shin Jinseo]PW[Ke Jie]DT[2024-03-01]RE[B+R];B[pd];W[dp];B[pp];W[dd])";
        let t = kata_core::parse_sgf(sgf).unwrap();
        let kata_db::IngestOutcome::Inserted(gid) = db
            .ingest_game(
                kata_db::PreparedGame::from_tree(
                    &t,
                    sgf.as_bytes(),
                    sgf.into(),
                    kata_db::GameSource::ImportFile,
                    "g_async".into(),
                ),
                None,
            )
            .unwrap()
        else {
            panic!("expected insert");
        };

        let events: Arc<Mutex<Vec<kata_engine::EngineEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let ev_sink = Arc::clone(&events);
        let mock = crate::controller::tests::TestEngine::new(
            Arc::new(move |ev| ev_sink.lock().unwrap().push(ev)),
            Arc::new(|_| None),
        );
        ctrl.engine = Some(mock);
        ctrl.engine_status = kata_engine::EngineStatus::Ready;

        ctrl.dispatch(UserAction::StartDbL2Backfill {
            player_id: Some(1),
            limit: 5,
            visits: 15,
        });
        assert!(ctrl.records.l2_backfill.active);
        assert!(ctrl.records.l2_backfill.loading_game);
        let (ep, load_db, load_gid) = ctrl
            .records
            .l2_backfill
            .pending_load_job
            .take()
            .expect("expected async load job");
        assert_eq!(load_gid, gid);

        // Stale epoch load callback is ignored.
        ctrl.on_l2_game_loaded(ep.wrapping_sub(1), load_gid, None);
        assert!(ctrl.records.l2_backfill.loading_game);
        assert_eq!(ctrl.records.l2_backfill.failed_games, 0);

        let loaded = load_l2_backfill_game(&load_db, load_gid);
        assert!(loaded.is_some());
        ctrl.on_l2_game_loaded(ep, load_gid, loaded);
        assert!(!ctrl.records.l2_backfill.loading_game);

        let mut answered = 0usize;
        while !ctrl.records.l2_backfill.pending_queries.is_empty() && answered < 32 {
            let pending: Vec<_> = ctrl
                .records
                .l2_backfill
                .pending_queries
                .keys()
                .cloned()
                .collect();
            for qid in pending {
                let resp = kata_core::AnalysisResponse {
                    id: qid.0.clone(),
                    root_info: Some(kata_core::RootInfo {
                        current_player: "B".into(),
                        winrate: 0.56,
                        score_lead: 1.5,
                        score_stdev: 9.0,
                        visits: 15,
                        ..kata_core::RootInfo::default()
                    }),
                    move_infos: Vec::new(),
                    ownership: Some(vec![0.5; 361]),
                    ..kata_core::AnalysisResponse::default()
                };
                assert!(ctrl.on_l2_backfill_result(&qid, &resp, false));
                answered += 1;
            }
        }
        assert!(ctrl.records.l2_backfill.active);
        assert_eq!(ctrl.records.l2_backfill.finalizing_count, 1);
        let jobs = std::mem::take(&mut ctrl.records.l2_backfill.pending_finalize_jobs);
        assert_eq!(jobs.len(), 1);
        let (f_ep, f_db, f_gid, f_ed, f_tree) = jobs.into_iter().next().unwrap();

        // Stale epoch finalize callback is ignored.
        ctrl.on_l2_game_finalized(f_ep.wrapping_sub(1), f_gid, false);
        assert!(ctrl.records.l2_backfill.active);
        assert_eq!(ctrl.records.l2_backfill.finalizing_count, 1);
        assert_eq!(ctrl.records.l2_backfill.failed_games, 0);

        let ok = finalize_l2_backfill_game(&f_db, f_gid, f_ed, &f_tree);
        assert!(ok);
        ctrl.on_l2_game_finalized(f_ep, f_gid, ok);
        assert!(!ctrl.records.l2_backfill.active);
        assert_eq!(ctrl.records.l2_backfill.completed_games, 1);
        assert_eq!(ctrl.records.l2_backfill.finalizing_count, 0);
        assert!(db.get_game_ai_eval(gid).unwrap().is_some());

        drop(ctrl);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn external_db_location_switch_missing_guard_and_import_to_default() {
        let root = temp_dir("ext_db_loc");
        let default_root = root.join("default_root");
        std::fs::create_dir_all(&default_root).unwrap();
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.records.dir_override = Some(default_root.clone());

        // Seed default DB with one local game.
        {
            let db = ctrl.records_db().unwrap();
            let uc = db
                .create_or_get_collection("LocalBook", kata_db::CollectionKind::UserFolder)
                .unwrap();
            let sgf = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[LocalBlack]PW[LocalWhite];B[pd];W[dd])";
            let tree = kata_core::parse_sgf(sgf).unwrap();
            db.ingest_game(
                kata_db::PreparedGame::from_tree(
                    &tree,
                    sgf.as_bytes(),
                    sgf.into(),
                    kata_db::GameSource::ImportFile,
                    "local.sgf".into(),
                ),
                Some(uc),
            )
            .unwrap();
            db.persist().unwrap();
        }

        // Seed external DB #1 with one external game and one dojo problem.
        let ext1 = root.join("ext_db_1");
        {
            let db = kata_db::GoDatabase::open(&ext1).unwrap();
            let ec = db
                .create_or_get_collection("ExtPack", kata_db::CollectionKind::Book)
                .unwrap();
            let sgf = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[ExtOneB]PW[ExtOneW];B[cp];W[ep];B[eq])";
            let tree = kata_core::parse_sgf(sgf).unwrap();
            db.ingest_game(
                kata_db::PreparedGame::from_tree(
                    &tree,
                    sgf.as_bytes(),
                    sgf.into(),
                    kata_db::GameSource::ImportFile,
                    "ext1.sgf".into(),
                ),
                Some(ec),
            )
            .unwrap();
            let pid = db.create_or_get_dojo_pack("ExtDojo", false).unwrap();
            db.ingest_dojo_problem(
                pid,
                kata_core::DojoProblem {
                    id: "ed1".into(),
                    title: "Ext Problem".into(),
                    topic: kata_core::DojoTopic::LifeDeath,
                    rank_label: "2d".into(),
                    board_size: kata_core::BoardSize::square(9),
                    first_player: kata_core::Color::Black,
                    komi: 0.0,
                    roi: None,
                    setup_stones: vec![kata_core::Move::play(kata_core::Color::Black, 2, 2)],
                    solution_tree_sgf: "(;GM[1]SZ[9];B[cd]C[【正解】])".into(),
                    source_note: String::new(),
                    source_game_gen: None,
                    lesson_brief: None,
                    srs: kata_core::SrsCard::default(),
                },
                false,
            )
            .unwrap();
            db.compact().unwrap();
        }

        // Use external DB #1 in place — remembers path & recent list.
        ctrl.dispatch(UserAction::SelectExternalDbSource(ext1.clone()));
        assert!(ctrl.records.pending_db_source.is_some());
        ctrl.dispatch(UserAction::OpenDbDirInPlace(ext1.clone()));
        assert!(ctrl.records.pending_db_source.is_none());
        assert_eq!(ctrl.config.records.db_dir, ext1.to_string_lossy());
        assert_eq!(ctrl.config.records.recent_db_dirs.len(), 1);
        assert!(ctrl.records.db_path_missing.is_none());
        assert_eq!(ctrl.records.db_stats.total_games, 1);
        assert_eq!(ctrl.records.db_items[0].meta.pb_raw, "ExtOneB");

        // Deleting external DB #1 triggers missing-path guard without creating an empty dir.
        ctrl.records.db = None;
        std::fs::remove_dir_all(&ext1).unwrap();
        assert!(!ext1.exists());
        ctrl.refresh_db();
        assert!(!ext1.exists(), "must never silently recreate missing custom db_dir");
        assert_eq!(ctrl.records.db_path_missing.as_deref(), Some(ext1.as_path()));
        assert!(ctrl.records.db_items.is_empty());

        // Resetting restores default DB and its original local game.
        ctrl.dispatch(UserAction::ResetDbToDefaultDir);
        assert!(ctrl.config.records.db_dir.is_empty());
        assert!(ctrl.records.db_path_missing.is_none());
        assert_eq!(ctrl.records.db_stats.total_games, 1);
        assert_eq!(ctrl.records.db_items[0].meta.pb_raw, "LocalBlack");

        // Importing external DB #2 into default merges both games, clears db_dir, and shows delete hint.
        let ext2 = root.join("ext_db_2");
        {
            let db = kata_db::GoDatabase::open(&ext2).unwrap();
            let ec = db
                .create_or_get_collection("ExtPack2", kata_db::CollectionKind::Book)
                .unwrap();
            let sgf = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[ExtTwoB]PW[ExtTwoW];B[qp];W[dp];B[oq])";
            let tree = kata_core::parse_sgf(sgf).unwrap();
            db.ingest_game(
                kata_db::PreparedGame::from_tree(
                    &tree,
                    sgf.as_bytes(),
                    sgf.into(),
                    kata_db::GameSource::ImportFile,
                    "ext2.sgf".into(),
                ),
                Some(ec),
            )
            .unwrap();
            db.compact().unwrap();
        }
        ctrl.dispatch(UserAction::ImportExternalDbToDefault(ext2.clone()));
        assert!(ctrl.config.records.db_dir.is_empty());
        assert_eq!(ctrl.records.db_stats.total_games, 2);
        assert!(ext2.is_dir(), "import must not delete source automatically");
        let notice = ctrl
            .records
            .db_location_notice
            .as_deref()
            .expect("delete hint notice set");
        assert!(
            notice.contains("安全删除") || notice.contains("safely deleted"),
            "unexpected notice: {notice}"
        );

        // Cloud-sync path detector sanity checks.
        assert!(is_cloud_sync_path(std::path::Path::new(
            "/Users/me/Library/Mobile Documents/com~apple~CloudDocs/lanke_db"
        )));
        assert!(is_cloud_sync_path(std::path::Path::new("/home/u/Dropbox/go_db")));
        assert!(is_cloud_sync_path(std::path::Path::new("C:\\Users\\me\\OneDrive\\db")));
        assert!(is_cloud_sync_path(std::path::Path::new("/home/u/坚果云/lanke_db")));
        assert!(!is_cloud_sync_path(std::path::Path::new("/Users/me/GoData/lanke_db")));

        drop(ctrl);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn save_comment_at_current_persists_to_db_edition_and_sets_user_edited_flag() {
        let root = temp_dir("db_comment_wb");
        std::fs::create_dir_all(&root).unwrap();
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.records.dir_override = Some(root.clone());

        let (gid, ed_id) = {
            let db = ctrl.records_db().unwrap();
            let sgf = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[B]PW[W];B[pd];W[dd])";
            let tree = kata_core::parse_sgf(sgf).unwrap();
            let outcome = db
                .ingest_game(
                    kata_db::PreparedGame::from_tree(
                        &tree,
                        sgf.as_bytes(),
                        sgf.into(),
                        kata_db::GameSource::ImportFile,
                        "wb.sgf".into(),
                    ),
                    None,
                )
                .unwrap();
            let (gid, ed_id) = match outcome {
                kata_db::IngestOutcome::Inserted(gid) => (gid, 0),
                kata_db::IngestOutcome::NewEdition(gid, ed) => (gid, ed),
                kata_db::IngestOutcome::DedupRaw(gid)
                | kata_db::IngestOutcome::DedupMetaMerged(gid)
                | kata_db::IngestOutcome::UpgradedPartial(gid) => (gid, 0),
            };
            db.persist().unwrap();
            (gid, ed_id)
        };

        assert!(ctrl.open_db_game(gid, ed_id));
        ctrl.save_comment_at_current("批次2数据库写回测试".into());

        let db = ctrl.records_db().unwrap();
        let meta = db.get_game_meta(gid).unwrap().unwrap();
        assert_ne!(
            meta.flags & kata_db::FLAG_USER_EDITED,
            0,
            "FLAG_USER_EDITED must be set after comment write-back"
        );
        let ed = db.get_game_edition(gid, ed_id).unwrap().unwrap();
        let text = String::from_utf8_lossy(&ed.utf8_sgf);
        assert!(
            text.contains("批次2数据库写回测试"),
            "expected saved comment in edition SGF, got: {text}"
        );

        drop(db);
        drop(ctrl);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cross_filter_persistent_selection_and_batch_export_games_collections_joseki() {
        let root = std::env::temp_dir().join(format!(
            "lanke-batch-exp-ui-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.records.dir_override = Some(root.clone());
        let db = ctrl.records_db().unwrap();
        let c1 = db
            .create_or_get_collection("CollOne", kata_db::CollectionKind::UserFolder)
            .unwrap();
        let c2 = db
            .create_or_get_collection("CollTwo", kata_db::CollectionKind::UserFolder)
            .unwrap();
        let s1 = "(;GM[1]FF[4]SZ[19]PB[FilterAlpha]PW[Beta]DT[2025-01-01];B[pd];W[dd])";
        let s2 = "(;GM[1]FF[4]SZ[19]PB[FilterGamma]PW[Delta]DT[2025-01-02];B[qd];W[dp])";
        let kata_db::IngestOutcome::Inserted(g1) = db
            .ingest_game(
                kata_db::PreparedGame::from_tree(
                    &kata_core::parse_sgf(s1).unwrap(),
                    s1.as_bytes(),
                    s1.into(),
                    kata_db::GameSource::ImportFile,
                    "a.sgf".into(),
                ),
                Some(c1),
            )
            .unwrap()
        else {
            panic!("expected Inserted");
        };
        let kata_db::IngestOutcome::Inserted(g2) = db
            .ingest_game(
                kata_db::PreparedGame::from_tree(
                    &kata_core::parse_sgf(s2).unwrap(),
                    s2.as_bytes(),
                    s2.into(),
                    kata_db::GameSource::ImportFile,
                    "b.sgf".into(),
                ),
                Some(c2),
            )
            .unwrap()
        else {
            panic!("expected Inserted");
        };
        drop(db);

        // Select under Filter A (`FilterAlpha`).
        ctrl.records.db_query_text = "FilterAlpha".into();
        ctrl.dispatch(UserAction::SelectAllFilteredDbGames { only_trashed: false });
        assert!(ctrl.records.selected_db_game_ids.contains(&g1));
        assert_eq!(ctrl.records.selected_db_game_ids.len(), 1);

        // Switch to Filter B (`FilterGamma`) and select more — g1 MUST remain selected!
        ctrl.records.db_query_text = "FilterGamma".into();
        ctrl.records.db_page = 1;
        ctrl.dispatch(UserAction::RefreshDb);
        ctrl.dispatch(UserAction::SelectAllFilteredDbGames { only_trashed: false });
        assert!(ctrl.records.selected_db_game_ids.contains(&g1));
        assert!(ctrl.records.selected_db_game_ids.contains(&g2));
        assert_eq!(ctrl.records.selected_db_game_ids.len(), 2);

        // Batch export games to ZIP and dir.
        let ids: Vec<u64> = ctrl.records.selected_db_game_ids.iter().copied().collect();
        let out_dir = root.join("exported_games");
        ctrl.dispatch(UserAction::BatchExportDbGames {
            game_ids: ids.clone(),
            path: out_dir.clone(),
            as_zip: false,
        });
        assert_eq!(std::fs::read_dir(&out_dir).unwrap().count(), 2);

        let out_zip = root.join("exported_games.zip");
        ctrl.dispatch(UserAction::BatchExportDbGames {
            game_ids: ids,
            path: out_zip.clone(),
            as_zip: true,
        });
        assert!(out_zip.is_file());

        // Multi-collection selection & export.
        ctrl.dispatch(UserAction::ToggleDbCollectionSelection(c1));
        ctrl.dispatch(UserAction::ToggleDbCollectionSelection(c2));
        let cdir = root.join("exported_colls");
        ctrl.dispatch(UserAction::BatchExportDbCollections {
            collection_ids: ctrl
                .records
                .selected_db_collection_ids
                .iter()
                .copied()
                .collect(),
            path: cdir.clone(),
            as_zip: false,
        });
        assert_eq!(std::fs::read_dir(&cdir).unwrap().count(), 2);

        // Joseki catalog multi-select & export.
        let cat = ctrl.joseki.index.opening_catalog(ctrl.game.tree.board_size);
        assert!(cat.len() >= 2);
        let k0 = crate::controller::joseki::joseki_catalog_key(&cat[0]);
        let k1 = crate::controller::joseki::joseki_catalog_key(&cat[1]);
        ctrl.dispatch(UserAction::SelectJosekiCatalogKeys {
            keys: vec![k0],
            selected: true,
        });
        ctrl.dispatch(UserAction::SelectJosekiCatalogKeys {
            keys: vec![k1],
            selected: true,
        });
        assert_eq!(ctrl.joseki.selected_catalog_keys.len(), 2);
        let jdir = root.join("exported_joseki");
        ctrl.dispatch(UserAction::BatchExportJosekiCatalog {
            keys: ctrl.joseki.selected_catalog_keys.iter().cloned().collect(),
            path: jdir.clone(),
            as_zip: false,
        });
        assert_eq!(std::fs::read_dir(&jdir).unwrap().count(), 2);

        drop(ctrl);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn refresh_db_trash_pagination_loads_second_page() {
        let root = std::env::temp_dir().join(format!(
            "lanke-trash-pager-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.records.dir_override = Some(root.clone());
        let db = ctrl.records_db().unwrap();
        for i in 0..55u32 {
            let col = b'a' + (i % 19) as u8;
            let row = b'b' + (i / 19) as u8;
            let m3 = format!("{}{}", col as char, row as char);
            let sgf = format!(
                "(;GM[1]FF[4]SZ[19]PB[P{i}]PW[W{i}]DT[2025-01-{:02}];B[aa];W[ba];B[{m3}])",
                (i % 28) + 1
            );
            let tree = kata_core::parse_sgf(&sgf).unwrap();
            let pg = kata_db::PreparedGame::from_tree(
                &tree,
                sgf.as_bytes(),
                sgf.clone(),
                kata_db::GameSource::ImportFile,
                format!("g{i}.sgf"),
            );
            let kata_db::IngestOutcome::Inserted(gid) = db.ingest_game(pg, None).unwrap() else {
                panic!("expected Inserted for game {i}");
            };
            db.trash_game(gid).unwrap();
        }
        ctrl.refresh_db();
        assert_eq!(ctrl.records.db_trash_total, 55);
        assert_eq!(ctrl.records.db_trash.len(), 50);

        ctrl.records.db_trash_page = 1;
        ctrl.dispatch(UserAction::RefreshDbTrash);
        assert_eq!(ctrl.records.db_trash_total, 55);
        assert_eq!(ctrl.records.db_trash.len(), 5);

        drop(ctrl);
        let _ = std::fs::remove_dir_all(&root);
    }
}
