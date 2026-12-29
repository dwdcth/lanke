//! Local `RecordLibrary` controller integration (ZERO `cpui`).

use kata_core::{
    AppMode, Game, RecordEntry, RecordLibrary, patch_comment_at_node, write_file_atomic,
    write_sgf_preserving_encoding,
};
use std::path::PathBuf;
use std::sync::Arc;

use crate::controller::AppController;

#[derive(Debug)]
pub enum DbImportJobKind {
    Paths(Vec<PathBuf>),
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

#[derive(Debug, Default)]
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
        let cfg = kata_db::StyleQueryConfig::default();
        self.records.db_selected_profile = self
            .records
            .db_selected_player
            .and_then(|pid| db.player_style_profile(pid, &cfg).ok());
        self.records.db_compare_profile = self
            .records
            .db_compare_player
            .and_then(|pid| db.player_style_profile(pid, &cfg).ok());
    }

    pub(crate) fn refresh_db_players(&mut self) {
        let Ok(db) = self.records_db() else { return };
        self.records.db_players = db.list_players(&self.records.db_player_query, 150);
        let cfg = kata_db::StyleQueryConfig::default();
        self.records.db_selected_profile = self
            .records
            .db_selected_player
            .and_then(|pid| db.player_style_profile(pid, &cfg).ok());
        self.records.db_compare_profile = self
            .records
            .db_compare_player
            .and_then(|pid| db.player_style_profile(pid, &cfg).ok());
    }

    pub(crate) fn select_db_player(&mut self, player_id: Option<u32>) {
        self.records.db_selected_player = player_id;
        let Ok(db) = self.records_db() else {
            self.records.db_selected_profile = None;
            return;
        };
        let cfg = kata_db::StyleQueryConfig::default();
        self.records.db_selected_profile =
            player_id.and_then(|pid| db.player_style_profile(pid, &cfg).ok());
    }

    pub(crate) fn compare_db_player(&mut self, player_id: Option<u32>) {
        self.records.db_compare_player = player_id;
        let Ok(db) = self.records_db() else {
            self.records.db_compare_profile = None;
            return;
        };
        let cfg = kata_db::StyleQueryConfig::default();
        self.records.db_compare_profile =
            player_id.and_then(|pid| db.player_style_profile(pid, &cfg).ok());
    }

    pub(crate) fn filter_db_by_player(&mut self, player_id: Option<u32>) {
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
            Ok(game) => {
                let sig = (kata_core::mainline_sig(&game.tree), game.tree.nodes.len());
                self.start_game(game, None, AppMode::Analyze);
                self.records.active_name = None;
                self.records.active_db_game = Some((game_id, edition_id));
                self.records.active_editions = editions;
                self.records.loaded_sig = Some(sig);
                self.records.last_error = None;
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
        self.on_db_import_finished(self.records.db_import_epoch, Some(total), false, None);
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
                self.on_db_import_finished(self.records.db_import_epoch, Some(rep), true, None);
            }
            Err(e) => {
                self.on_db_import_finished(
                    self.records.db_import_epoch,
                    None,
                    true,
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
        error: Option<String>,
    ) {
        if epoch != self.records.db_import_epoch {
            return;
        }
        self.records.db_importing = false;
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
        self.refresh_db();
        self.set_status_bi(format!("已彻底删除：#{game_id}"), format!("Purged: #{game_id}"));
    }

    pub(crate) fn empty_db_trash(&mut self) {
        let Ok(db) = self.records_db() else { return };
        match db.empty_trash() {
            Ok(n) => {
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
}
