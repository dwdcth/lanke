//! Local `RecordLibrary` controller integration (ZERO `cpui`).

use kata_core::{
    AppMode, Game, RecordEntry, RecordLibrary, patch_comment_at_node, write_file_atomic,
    write_sgf_preserving_encoding,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::controller::AppController;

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

#[derive(Debug)]
pub struct PendingDbImportJob {
    pub epoch: u64,
    pub db: Arc<kata_db::GoDatabase>,
    pub kind: DbImportJobKind,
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
    pub db_player_filter_white: Option<bool>,
    /// `0=All, 1=2020+, 2=2010s, 3=2000s, 4=<2000`
    pub db_player_era: u8,
    pub db_player_std19_only: bool,
    pub db_player_h2h: Option<kata_db::HeadToHeadReport>,
    pub db_player_openings: Vec<kata_db::OpeningStat>,
    pub db_player_trend: Vec<kata_db::CareerBucket>,
    pub db_player_game_stats: Option<kata_db::PlayerGameProfileStats>,
}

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
            db_player_filter_white: None,
            db_player_era: 0,
            db_player_std19_only: true,
            db_player_h2h: None,
            db_player_openings: Vec::new(),
            db_player_trend: Vec::new(),
            db_player_game_stats: None,
        }
    }
}

impl AppController {
    /// Resolve the active records root without touching `~/.katrain` when
    /// tests inject `dir_override`.
    pub fn records_library(&self) -> RecordLibrary {
        if let Some(dir) = &self.records.dir_override {
            return RecordLibrary::new(dir.clone());
        }
        let configured = self.config.records.dir.trim();
        if !configured.is_empty() {
            return RecordLibrary::new(PathBuf::from(configured));
        }
        RecordLibrary::new(kata_engine::local::katrain_data_dir().join("records"))
    }

    pub fn records_db_dir(&self) -> PathBuf {
        if let Some(dir) = &self.records.dir_override {
            return dir.join("lanke_db");
        }
        kata_engine::local::katrain_data_dir().join("db")
    }

    pub fn records_db(&mut self) -> Result<Arc<kata_db::GoDatabase>, String> {
        if let Some(db) = &self.records.db {
            return Ok(Arc::clone(db));
        }
        let dir = self.records_db_dir();
        let db = kata_db::GoDatabase::open(&dir).map_err(|e| e.to_string())?;
        let arc = Arc::new(db);
        self.records.db = Some(Arc::clone(&arc));
        Ok(arc)
    }

    pub(crate) fn refresh_db(&mut self) {
        let db = match self.records_db() {
            Ok(d) => d,
            Err(e) => {
                self.records.last_error = Some(e);
                return;
            }
        };
        let query = kata_db::GameQuery {
            text: self.records.db_query_text.clone(),
            collection_id: self.records.db_filter_collection,
            player_id: self.records.db_filter_player,
            opening_code: self.records.db_filter_opening,
            only_commented: self.records.db_filter_commented,
            board_size: self.records.db_filter_board,
            limit: 500,
            ..kata_db::GameQuery::default()
        };
        let trash_q = kata_db::GameQuery {
            only_trashed: true,
            limit: 500,
            ..kata_db::GameQuery::default()
        };
        match db.list_games(&query) {
            Ok(items) => self.records.db_items = items,
            Err(e) => self.records.last_error = Some(e.to_string()),
        }
        if let Ok(trash) = db.list_games(&trash_q) {
            self.records.db_trash = trash;
        }
        self.records.db_collections = db.list_collections();
        self.records.legacy_migrated_done = db.is_legacy_migrated();
        if let Ok(stats) = db.stats() {
            self.records.db_stats = stats;
        }
        self.records.db_players = db.list_players(&self.records.db_player_query, 150);
        self.refresh_player_analytics();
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
        } else {
            self.records.db_player_h2h = None;
            self.records.db_player_openings.clear();
            self.records.db_player_trend.clear();
            self.records.db_player_game_stats = None;
        }
    }

    pub(crate) fn refresh_db_players(&mut self) {
        let Ok(db) = self.records_db() else { return };
        self.records.db_players = db.list_players(&self.records.db_player_query, 150);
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
        let Ok(db) = self.records_db() else { return };
        match db.calibrate_style_baseline() {
            Ok(_) => {
                if let Err(e) = db.persist() {
                    self.records.last_error = Some(e.to_string());
                }
                self.refresh_player_analytics();
                self.set_status_bi(
                    "已根据当前棋库校准风格百分位基准",
                    "Calibrated style percentile baseline from database",
                );
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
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
        if self.records.db_filter_player != player_id {
            self.records.db_filter_opening = None;
        }
        self.records.db_filter_player = player_id;
        self.refresh_db();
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
        self.refresh_db();
        let lang = self.config.general.parsed_lang();
        let msg = crate::i18n::tr_ui(lang, "records:db_alias_bound");
        if migrated > 0 {
            self.set_status(format!("{msg}: {trimmed} -> #{player_id} ({migrated})"));
        } else {
            self.set_status(format!("{msg}: {trimmed} -> #{player_id}"));
        }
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
                self.records.last_error = Some(format!("未找到版本 {game_id}:{edition_id}"));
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
        self.refresh_db();
        self.set_status_bi(format!("已彻底删除：#{game_id}"), format!("Purged: #{game_id}"));
    }

    pub(crate) fn empty_db_trash(&mut self) {
        let Ok(db) = self.records_db() else { return };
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

    pub(crate) fn import_records(&mut self, sources: &[PathBuf]) {
        if sources.is_empty() {
            return;
        }
        let lib = self.records_library();
        match lib.import_files(sources) {
            Ok(imported) => {
                self.records.last_error = None;
                self.refresh_records();
                self.set_status_bi(
                    format!("已导入 {} 份棋谱", imported.len()),
                    format!("Imported {} record(s)", imported.len()),
                );
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("导入棋谱失败: {e}"),
                    format!("Failed to import records: {e}"),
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

        // Opening filter narrows DB game list; switching player clears it (P1-5).
        let op = ctrl.records.db_player_openings[0].opening_code;
        ctrl.dispatch(UserAction::SetDbFilterOpening(Some(op)));
        assert!(ctrl.records.db_items.iter().all(|it| it.meta.opening_code == op));
        ctrl.dispatch(UserAction::FilterDbByPlayer(Some(28)));
        assert_eq!(ctrl.records.db_filter_opening, None);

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
}
