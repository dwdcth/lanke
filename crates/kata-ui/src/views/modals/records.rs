//! Local game-record library sheet (`ui.sheet` right drawer, 640px wide).
//!
//! Uses a virtualized `ui.table` with deferred action collection outside the
//! `.show(...)` closure and stable `ui.key(...)` wrapping per row. Allows
//! clearing note fields (no `!draft.is_empty()` guard).

use cpui::{ButtonVariant, IconName, Style, TableColumn, Ui};
use kata_core::i18n::{FmtArg, tr_format};

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::{badge_pill, table_badge_pill};
use crate::i18n::tr_ui;

use super::DLG_RECORDS;

/// File-dialog key for multi-file record import (polled unconditionally in `app.rs`).
pub const FD_RECORDS_IMPORT: &str = "records-import";
/// File-dialog key for migrating the records library folder.
pub const FD_RECORDS_MIGRATE: &str = "records-migrate";
/// File-dialog key for importing files/ZIP archives into `GoDatabase`.
pub const FD_DB_IMPORT: &str = "db-import";
/// File-dialog key for importing a folder of SGFs into `GoDatabase`.
pub const FD_DB_IMPORT_FOLDER: &str = "db-import-folder";
/// File-dialog key for exporting a collection as `.zip`.
pub const FD_DB_EXPORT_COLL_ZIP: &str = "db-export-coll-zip";
/// File-dialog key for selecting an external `fjall` database folder.
pub const FD_DB_OPEN_FOLDER: &str = "db-open-folder";
/// File-dialog key for selecting an external `fjall` database `.zip` archive.
pub const FD_DB_OPEN_ZIP: &str = "db-open-zip";
/// File-dialog key for exporting a game edition as `.sgf`.
pub const FD_DB_EXPORT_SGF: &str = "db-export-sgf";

/// UI draft state for the records library drawer.
#[derive(Debug, Clone, Default)]
pub struct RecordsDraft {
    pub search: String,
    pub save_name: String,
    pub editing_name: Option<String>,
    pub rename_draft: String,
    pub note_draft: String,
    pub black_draft: String,
    pub white_draft: String,
    /// 0 = local library (`GoDatabase` / legacy fallback), 1 = trash, 2 = FoxWQ, 3 = collections, 4 = players.
    pub tab: usize,
    pub fox_query: String,
    pub fox_opponent: String,
    pub fox_full_history: bool,
    pub fox_page: usize,
    pub fox_page_size: usize,
    pub selected_library: Option<usize>,
    pub selected_fox: Option<usize>,
    pub editing_db_id: Option<u64>,
    pub db_event_draft: String,
    pub pending_export: Option<(u64, u16)>,
    pub search_dirty_since: Option<std::time::Instant>,
    pub confirm_purge_db_id: Option<u64>,
    pub confirm_empty_db_trash: bool,
    pub player_search: String,
    pub bind_alias_draft: String,
    pub selected_player_row: Option<usize>,
    pub selected_player_recent_row: Option<usize>,
    pub player_search_dirty_since: Option<std::time::Instant>,
    pub show_db_manager: bool,
    pub shelf_filter: String,
    pub shelf_sort_by_name: bool,
    pub new_coll_name: String,
    pub renaming_coll_id: Option<u32>,
    pub rename_coll_draft: String,
    pub pending_export_coll_id: Option<u32>,
    pub l2_backfill_batch: usize,
    pub l2_backfill_visits: u32,
}

impl RecordsDraft {
    pub fn fox_page_size_effective(&self) -> usize {
        if self.fox_page_size == 0 {
            50
        } else {
            self.fox_page_size
        }
    }

    pub fn reset(&mut self) {
        self.editing_name = None;
        self.editing_db_id = None;
        self.db_event_draft.clear();
        self.rename_draft.clear();
        self.note_draft.clear();
        self.black_draft.clear();
        self.white_draft.clear();
        self.fox_page = 0;
        self.selected_library = None;
        self.selected_fox = None;
        self.search_dirty_since = None;
        self.confirm_purge_db_id = None;
        self.confirm_empty_db_trash = false;
        self.player_search.clear();
        self.bind_alias_draft.clear();
        self.selected_player_row = None;
        self.selected_player_recent_row = None;
        self.player_search_dirty_since = None;
        self.show_db_manager = false;
        self.shelf_filter.clear();
        self.tab = 0;
    }
}

fn adaptive_table_h(rows: usize, row_h: f32, avail_h: f32, min_h: f32) -> f32 {
    let max_h = avail_h.max(min_h);
    ((rows as f32) * row_h + 38.0).clamp(min_h, max_h)
}

struct PagerSpec<'a> {
    page: usize,
    page_size: usize,
    total: usize,
    capped: bool,
    show_size_pills: bool,
    key_prefix: &'a str,
}

/// Shared compact pagination bar (`« ‹ Page X/Y · Total N › »` + `25/50/100` pills).
/// Returns `(Some(new_page), None)` or `(None, Some(new_page_size))` when clicked.
fn render_pagination_bar(
    ui: &mut Ui<'_>,
    lang: kata_core::Lang,
    spec: PagerSpec<'_>,
) -> (Option<usize>, Option<usize>) {
    let PagerSpec {
        page,
        page_size,
        total,
        capped,
        show_size_pills,
        key_prefix,
    } = spec;
    let ps = page_size.max(1);
    let pages = total.div_ceil(ps).max(1);
    let cur = page.min(pages - 1);
    let total_str = if capped {
        format!("{total}+")
    } else {
        total.to_string()
    };
    let info = tr_format(
        lang,
        "records:page_info",
        &[
            ("page", FmtArg::Int((cur + 1) as i64)),
            ("pages", FmtArg::Int(pages as i64)),
            ("total", FmtArg::Text(total_str)),
        ],
    );
    let mut new_page: Option<usize> = None;
    let mut new_size: Option<usize> = None;
    ui.key(format!("{key_prefix}-pager"), |ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(info).text_sm().mono().muted().truncate();
            ui.spacer();
            if show_size_pills {
                for sz in [25usize, 50, 100] {
                    let active = ps == sz;
                    if ui
                        .button(sz.to_string())
                        .small()
                        .variant(if active {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Ghost
                        })
                        .tooltip(
                            tr_ui(lang, "records:page_size_tip")
                                .replace("{n}", &sz.to_string()),
                        )
                        .clicked()
                        && !active
                    {
                        new_size = Some(sz);
                    }
                }
            }
            if ui
                .button("«")
                .small()
                .ghost()
                .disabled(cur == 0)
                .tooltip(tr_ui(lang, "records:page_first"))
                .clicked()
            {
                new_page = Some(0);
            }
            if ui
                .button("‹")
                .small()
                .ghost()
                .disabled(cur == 0)
                .tooltip(tr_ui(lang, "records:page_prev"))
                .clicked()
            {
                new_page = Some(cur.saturating_sub(1));
            }
            if ui
                .button("›")
                .small()
                .ghost()
                .disabled(cur + 1 >= pages && !capped)
                .tooltip(tr_ui(lang, "records:page_next"))
                .clicked()
            {
                new_page = Some(cur + 1);
            }
            if ui
                .button("»")
                .small()
                .ghost()
                .disabled(cur + 1 >= pages || capped)
                .tooltip(tr_ui(lang, "records:page_last"))
                .clicked()
            {
                new_page = Some(pages.saturating_sub(1));
            }
        });
    });
    (new_page, new_size)
}

fn format_file_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

pub fn records_sheet(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    let t = ui.theme();
    ui.sheet(DLG_RECORDS)
        .side(cpui::Side::Right)
        .size(760.0)
        .title(tr_ui(lang, "records:title"))
        .children(|ui| {
            ui.column().w_fill().h_fill().gap(8).children(|ui| {
                // Toolbar: search + import ZIP/files + switch DB + coach + refresh.
                let is_importing = ctrl.records.db_importing;
                let is_busy =
                    is_importing || ctrl.records.db_location_busy || ctrl.records.db_opening;
                let mut extra_banners_h: f32 = 0.0;
                if ctrl.records.db_opening {
                    extra_banners_h += 40.0;
                }
                if is_importing {
                    extra_banners_h += 40.0;
                }
                if ctrl.records.db_location_busy {
                    extra_banners_h += 40.0;
                }
                if ctrl.records.db_path_missing.is_some() {
                    extra_banners_h += 95.0;
                }
                if ctrl.records.db_location_notice.is_some() {
                    extra_banners_h += 50.0;
                }
                if ctrl.records.pending_db_source.is_some() {
                    extra_banners_h += 110.0;
                }
                if state.modals.records.show_db_manager {
                    extra_banners_h += 140.0;
                }
                if ctrl.records.last_import_report.is_some() {
                    extra_banners_h += 65.0;
                }
                if ctrl.records.bundled_seed_available {
                    extra_banners_h += 50.0;
                }
                if ctrl.records.active_editions.len() > 1 && ctrl.records.active_db_game.is_some() {
                    extra_banners_h += 36.0;
                }
                if state.modals.records.tab == 0
                    && !ctrl.records.entries.is_empty()
                    && !ctrl.records.legacy_migrated_done
                {
                    extra_banners_h += 44.0;
                }
                if ctrl.records.last_error.is_some() {
                    extra_banners_h += 36.0;
                }
                if state.modals.records.tab == 2 {
                    extra_banners_h += 24.0; // fox:disclaimer
                    if ctrl.fox.last_error.is_some() {
                        extra_banners_h += 36.0;
                    }
                    if ctrl.fox.downloading {
                        extra_banners_h += 32.0;
                    }
                }
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    let prev_search = state.modals.records.search.clone();
                    let submitted = ui
                        .text_input(&mut state.modals.records.search)
                        .w_fill()
                        .placeholder(tr_ui(lang, "records:search_hint"))
                        .submitted();
                    if state.modals.records.search != prev_search {
                        state.modals.records.search_dirty_since = Some(std::time::Instant::now());
                        state.modals.records.selected_library = None;
                    }
                    let search_clicked = ui
                        .button("")
                        .icon(IconName::Search)
                        .small()
                        .ghost()
                        .tooltip(tr_ui(lang, "records:search_tip"))
                        .clicked();
                    let debounce_elapsed = state
                        .modals
                        .records
                        .search_dirty_since
                        .is_some_and(|t0| t0.elapsed() >= std::time::Duration::from_millis(300));
                    if submitted || search_clicked || debounce_elapsed {
                        state.modals.records.search_dirty_since = None;
                        if submitted || search_clicked {
                            state.modals.records.tab = 0;
                        }
                        ctrl.records.db_query_text = state.modals.records.search.clone();
                        ctrl.records.db_page = 0;
                        state.modals.records.selected_library = None;
                        ctrl.dispatch(UserAction::RefreshDb);
                    }
                    if ui
                        .button(tr_ui(lang, "records:db_import_zip"))
                        .icon(IconName::FolderOpen)
                        .small()
                        .disabled(is_busy)
                        .tooltip(tr_ui(lang, "records:db_import_zip_tip"))
                        .clicked()
                    {
                        state.file.db_import_request = true;
                    }
                    if ui
                        .button("")
                        .icon(IconName::FolderOpen)
                        .small()
                        .ghost()
                        .disabled(is_busy)
                        .tooltip(crate::i18n::tr_bi(lang, "导入棋谱文件夹", "Import SGF folder"))
                        .clicked()
                    {
                        state.file.db_import_folder_request = true;
                    }
                    if ui
                        .button("")
                        .icon(IconName::Layers)
                        .small()
                        .ghost()
                        .disabled(is_busy)
                        .tooltip(crate::i18n::tr_bi(lang, "压缩整理棋谱库", "Compact database"))
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::CompactDb);
                    }
                    let mgr_btn = ui
                        .button(tr_ui(lang, "records:db_manage_btn"))
                        .icon(IconName::ArrowLeftRight)
                        .small()
                        .tooltip(tr_ui(lang, "records:db_manage_tip"));
                    let mgr_clicked = if state.modals.records.show_db_manager {
                        mgr_btn.primary().clicked()
                    } else {
                        mgr_btn.clicked()
                    };
                    if mgr_clicked {
                        state.modals.records.show_db_manager =
                            !state.modals.records.show_db_manager;
                    }
                    if ui
                        .button(tr_ui(lang, "coach:batch_start"))
                        .icon(IconName::Sparkle)
                        .small()
                        .tooltip(tr_ui(lang, "coach:batch_start_tip"))
                        .clicked()
                    {
                        ui.close_dialog(DLG_RECORDS);
                        ctrl.dispatch(UserAction::RequestBatchCoach);
                    }
                    if ui
                        .button(tr_ui(lang, "records:refresh"))
                        .icon(IconName::Refresh)
                        .small()
                        .disabled(is_busy)
                        .tooltip(tr_ui(lang, "records:refresh_tip"))
                        .clicked()
                    {
                        state.modals.records.search_dirty_since = None;
                        ctrl.records.db_query_text = state.modals.records.search.clone();
                        ctrl.dispatch(UserAction::RefreshRecords);
                    }
                });

                // Background DB open / import / location switch indicator.
                if ctrl.records.db_opening {
                    ui.row()
                        .w_fill()
                        .px(8)
                        .py(6)
                        .gap(8)
                        .items_center()
                        .bg(t.muted)
                        .border(1, t.border)
                        .rounded(t.radius_sm)
                        .children(|ui| {
                            ui.spinner();
                            ui.text(tr_ui(lang, "records:db_location_busy"))
                                .text_sm()
                                .muted();
                        });
                }
                if is_importing {
                    ui.row()
                        .w_fill()
                        .px(8)
                        .py(6)
                        .gap(8)
                        .items_center()
                        .bg(t.muted)
                        .border(1, t.border)
                        .rounded(t.radius_sm)
                        .children(|ui| {
                            ui.spinner();
                            ui.text(tr_ui(lang, "records:db_importing"))
                                .text_sm()
                                .muted();
                        });
                }
                if ctrl.records.db_location_busy {
                    ui.row()
                        .w_fill()
                        .px(8)
                        .py(6)
                        .gap(8)
                        .items_center()
                        .bg(t.muted)
                        .border(1, t.border)
                        .rounded(t.radius_sm)
                        .children(|ui| {
                            ui.spinner();
                            ui.text(tr_ui(lang, "records:db_location_busy"))
                                .text_sm()
                                .muted();
                        });
                }

                // Missing custom DB path banner (never silently creates an empty DB).
                if let Some(missing_path) = ctrl.records.db_path_missing.clone() {
                    let msg = tr_format(
                        lang,
                        "records:db_missing_banner",
                        &[("path", FmtArg::Text(missing_path.display().to_string()))],
                    );
                    ui.container(
                        Style::column()
                            .w_fill()
                            .px(10)
                            .py(8)
                            .gap(6)
                            .bg(t.danger.alpha(0.12))
                            .border(1, t.danger.alpha(0.45))
                            .rounded(t.radius_sm),
                    )
                    .children(|ui| {
                        ui.text(msg)
                            .selectable()
                            .text_sm()
                            .text_color(t.foreground);
                        ui.flow().w_fill().gap(6).items_center().children(|ui| {
                            if ui
                                .button(tr_ui(lang, "records:db_relocate_btn"))
                                .small()
                                .primary()
                                .disabled(is_busy)
                                .clicked()
                            {
                                state.file.db_open_folder_request = true;
                            }
                            if ui
                                .button(tr_ui(lang, "records:db_reset_default_btn"))
                                .small()
                                .disabled(is_busy)
                                .clicked()
                            {
                                ctrl.dispatch(UserAction::ResetDbToDefaultDir);
                            }
                        });
                    });
                }

                // Dismissible DB location notice (e.g. safe-to-delete source hint or cloud-sync warning).
                if let Some(notice) = ctrl.records.db_location_notice.clone() {
                    ui.container(
                        Style::row()
                            .w_fill()
                            .px(10)
                            .py(8)
                            .gap(8)
                            .items_center()
                            .bg(t.accent.alpha(0.12))
                            .border(1, t.accent.alpha(0.45))
                            .rounded(t.radius_sm),
                    )
                    .children(|ui| {
                        ui.text(notice)
                            .selectable()
                            .text_sm()
                            .text_color(t.foreground);
                        ui.spacer();
                        if ui
                            .button(tr_ui(lang, "records:db_dismiss"))
                            .small()
                            .ghost()
                            .clicked()
                        {
                            ctrl.records.db_location_notice = None;
                        }
                    });
                }

                // Pending external DB choice card: use in place vs import to default dir.
                if let Some(pending) = ctrl.records.pending_db_source.clone() {
                    let title = tr_format(
                        lang,
                        "records:db_pending_title",
                        &[("path", FmtArg::Text(pending.path.display().to_string()))],
                    );
                    let in_place_key = if pending.is_zip {
                        "records:db_extract_open_btn"
                    } else {
                        "records:db_use_in_place_btn"
                    };
                    let mut chosen: Option<UserAction> = None;
                    ui.container(
                        Style::column()
                            .w_fill()
                            .px(10)
                            .py(8)
                            .gap(6)
                            .bg(t.muted)
                            .border(1, t.accent.alpha(0.6))
                            .rounded(t.radius_sm),
                    )
                    .children(|ui| {
                        ui.text(title)
                            .selectable()
                            .text_sm()
                            .text_color(t.foreground);
                        if pending.is_cloud_sync {
                            ui.text(tr_ui(lang, "records:db_cloud_sync_warn"))
                                .selectable()
                                .text_sm()
                                .text_color(t.danger);
                        }
                        ui.flow().w_fill().gap(6).items_center().children(|ui| {
                            if ui
                                .button(tr_ui(lang, in_place_key))
                                .small()
                                .primary()
                                .disabled(is_busy)
                                .clicked()
                            {
                                chosen =
                                    Some(UserAction::OpenDbDirInPlace(pending.path.clone()));
                            }
                            if ui
                                .button(tr_ui(lang, "records:db_import_default_btn"))
                                .small()
                                .disabled(is_busy)
                                .clicked()
                            {
                                chosen = Some(UserAction::ImportExternalDbToDefault(
                                    pending.path.clone(),
                                ));
                            }
                            if ui
                                .button(tr_ui(lang, "cancel"))
                                .small()
                                .ghost()
                                .clicked()
                            {
                                chosen = Some(UserAction::CancelExternalDbSource);
                            }
                        });
                    });
                    if let Some(act) = chosen {
                        ctrl.dispatch(act);
                    }
                }

                // Collapsible external/default DB location manager panel.
                if state.modals.records.show_db_manager {
                    let cur_dir = ctrl.records_db_dir();
                    let is_default = ctrl.is_using_default_db_dir();
                    let cur_label = tr_format(
                        lang,
                        "records:db_current_path",
                        &[("path", FmtArg::Text(cur_dir.display().to_string()))],
                    );
                    let recent = ctrl.config.records.recent_db_dirs.clone();
                    let mut open_recent: Option<std::path::PathBuf> = None;
                    let mut do_reset = false;
                    ui.container(
                        Style::column()
                            .w_fill()
                            .px(10)
                            .py(8)
                            .gap(6)
                            .bg(t.muted)
                            .border(1, t.border)
                            .rounded(t.radius_sm),
                    )
                    .children(|ui| {
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            ui.text(cur_label).selectable().text_sm().truncate();
                            if is_default {
                                badge_pill(
                                    ui,
                                    &tr_ui(lang, "records:db_default_tag"),
                                    t.accent,
                                    t.foreground,
                                );
                            }
                        });
                        ui.flow().w_fill().gap(6).items_center().children(|ui| {
                            if ui
                                .button(tr_ui(lang, "records:db_open_folder_btn"))
                                .icon(IconName::FolderOpen)
                                .small()
                                .disabled(is_busy)
                                .clicked()
                            {
                                state.file.db_open_folder_request = true;
                            }
                            if ui
                                .button(tr_ui(lang, "records:db_open_zip_btn"))
                                .icon(IconName::Download)
                                .small()
                                .disabled(is_busy)
                                .clicked()
                            {
                                state.file.db_open_zip_request = true;
                            }
                            if ui
                                .button(tr_ui(lang, "records:db_reset_default_btn"))
                                .small()
                                .disabled(is_default || is_busy)
                                .clicked()
                            {
                                do_reset = true;
                            }
                        });
                        if !recent.is_empty() {
                            ui.flow().w_fill().gap(6).items_center().children(|ui| {
                                ui.text(tr_ui(lang, "records:db_recent_title"))
                                    .text_sm()
                                    .muted();
                                for r in &recent {
                                    let p = std::path::PathBuf::from(r);
                                    let label = p
                                        .file_name()
                                        .and_then(|s| s.to_str())
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or(r.as_str())
                                        .to_string();
                                    let active = !is_default && cur_dir == p;
                                    ui.key(format!("rec-dir-{r}"), |ui| {
                                        let btn = ui.button(label).small();
                                        let clicked = if active {
                                            btn.primary().disabled(is_busy).clicked()
                                        } else {
                                            btn.ghost().disabled(is_busy).clicked()
                                        };
                                        if clicked && !active {
                                            open_recent = Some(p);
                                        }
                                    });
                                }
                            });
                        }
                    });
                    if do_reset {
                        ctrl.dispatch(UserAction::ResetDbToDefaultDir);
                    } else if let Some(p) = open_recent {
                        ctrl.dispatch(UserAction::OpenDbDirInPlace(p));
                    }
                }

                // Dismissible import summary bar.
                if let Some(rep) = ctrl.records.last_import_report.clone() {
                    let dedup = rep.dedup_raw + rep.dedup_meta_merged;
                    let skipped = rep.skipped_junk + rep.skipped_broken;
                    let summary = tr_format(
                        lang,
                        "records:db_import_summary",
                        &[
                            ("inserted", FmtArg::Int(rep.inserted as i64)),
                            ("dup", FmtArg::Int(dedup as i64)),
                            ("ed", FmtArg::Int(rep.new_editions as i64)),
                            ("up", FmtArg::Int(rep.upgraded_partial as i64)),
                            ("skip", FmtArg::Int(skipped as i64)),
                        ],
                    );
                    ui.container(
                        Style::column()
                            .w_fill()
                            .px(8)
                            .py(6)
                            .gap(4)
                            .bg(t.muted)
                            .border(1, t.border)
                            .rounded(t.radius_sm),
                    )
                    .children(|ui| {
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            ui.text(summary).selectable().text_sm().truncate();
                            ui.spacer();
                            if ui
                                .button(tr_ui(lang, "records:db_dismiss"))
                                .small()
                                .ghost()
                                .clicked()
                            {
                                ctrl.records.last_import_report = None;
                            }
                        });
                        for err in rep.errors.iter().take(3) {
                            ui.text(err.clone())
                                .selectable()
                                .text_sm()
                                .text_color(t.danger)
                                .truncate();
                        }
                    });
                }

                // Bundled DB merge offer banner when an existing non-empty local DB
                // prevented automatic first-launch seeding.
                if ctrl.records.bundled_seed_available {
                    let banner_txt = tr_format(
                        lang,
                        "records:db_bundled_banner",
                        &[(
                            "n",
                            FmtArg::Int(ctrl.records.db_stats.total_games as i64),
                        )],
                    );
                    ui.container(
                        Style::row()
                            .w_fill()
                            .px(10)
                            .py(8)
                            .gap(8)
                            .items_center()
                            .bg(t.accent.alpha(0.12))
                            .border(1, t.accent.alpha(0.45))
                            .rounded(t.radius_sm),
                    )
                    .children(|ui| {
                        ui.text(banner_txt)
                            .selectable()
                            .text_sm()
                            .text_color(t.foreground)
                            .truncate();
                        ui.spacer();
                        if ui
                            .button(tr_ui(lang, "records:db_bundled_merge_btn"))
                            .small()
                            .primary()
                            .disabled(is_importing)
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::MergeBundledSeedDb);
                        }
                    });
                }

                // Segmented view switch: Library (0) | Trash (1) | FoxWQ (2) | Collections (3).
                let mut tab = state.modals.records.tab;
                let db_active = ctrl
                    .records
                    .db_stats
                    .total_games
                    .saturating_sub(ctrl.records.db_stats.trashed_games) as usize;
                let total_lib_count = if db_active > 0 {
                    db_active
                } else {
                    ctrl.records.entries.len()
                };
                let lib_label = format!(
                    "{} ({})",
                    tr_ui(lang, "records:tab_library"),
                    total_lib_count
                );
                let db_trash_count = ctrl
                    .records
                    .db_trash
                    .len()
                    .max(ctrl.records.db_stats.trashed_games as usize);
                let trash_label = format!(
                    "{} ({})",
                    tr_ui(lang, "records:tab_trash"),
                    db_trash_count + ctrl.records.trash_entries.len()
                );
                let fox_label = format!(
                    "{} ({})",
                    tr_ui(lang, "fox:tab"),
                    ctrl.fox.results.len()
                );
                let coll_label = format!(
                    "{} ({})",
                    tr_ui(lang, "records:db_tab_collections"),
                    ctrl.records.db_collections.len()
                );
                let players_label = format!(
                    "{} ({})",
                    tr_ui(lang, "records:db_tab_players"),
                    ctrl.records.db_stats.total_players
                );
                let (switched, tabs_resp) = ui.row().w_fill().children_with_response(|ui| {
                    ui.segmented(&mut tab).small().w_fill().children(|g| {
                        g.item(0, lib_label);
                        g.item(3, coll_label);
                        g.item(4, players_label);
                        g.item(1, trash_label);
                        g.item(2, fox_label);
                    })
                });
                crate::views::onboarding::anchor(state, "records_tabs", tabs_resp.rect());
                if switched {
                    state.modals.records.tab = tab;
                    state.modals.records.selected_library = None;
                    state.modals.records.player_search_dirty_since = None;
                    state.modals.records.confirm_purge_db_id = None;
                    state.modals.records.confirm_empty_db_trash = false;
                    if tab == 4 && ctrl.records.db_players.is_empty() {
                        ctrl.dispatch(UserAction::RefreshDbPlayers);
                    }
                }

                // Inline edition switcher when the active DB game has multiple editions.
                if ctrl.records.active_editions.len() > 1
                    && let Some((_gid, active_ed)) = ctrl.records.active_db_game
                {
                    let editions = ctrl.records.active_editions.clone();
                    let mut switch_to: Option<u16> = None;
                    ui.flow().w_fill().gap(6).items_center().children(|ui| {
                        ui.text(tr_ui(lang, "records:db_edition_switch")).text_sm().muted();
                        for ed in &editions {
                            let is_cur = ed.edition_id == active_ed;
                            let lbl = format!(
                                "#{} {} ({}C/{}B)",
                                ed.edition_id, ed.source_label, ed.comment_count, ed.branch_count
                            );
                            ui.key(format!("ed-sw-{}", ed.edition_id), |ui| {
                                let btn = ui
                                    .button(lbl)
                                    .small()
                                    .tooltip(tr_ui(lang, "records:db_edition_tip"));
                                let clicked = if is_cur { btn.primary().clicked() } else { btn.clicked() };
                                if clicked && !is_cur {
                                    switch_to = Some(ed.edition_id);
                                }
                            });
                        }
                    });
                    if let Some(ed_id) = switch_to {
                        ctrl.dispatch(UserAction::SwitchDbEdition(ed_id));
                    }
                }

                let (_, win_h) = ui.window_size();
                let both_trashes =
                    !ctrl.records.db_trash.is_empty() && !ctrl.records.trash_entries.is_empty();
                let use_flex = match state.modals.records.tab {
                    0 => {
                        state.modals.records.editing_db_id.is_none()
                            && state.modals.records.editing_name.is_none()
                            && (win_h - 490.0 - extra_banners_h) >= 180.0
                    }
                    4 => (win_h - 440.0 - extra_banners_h) >= 180.0,
                    2 => (win_h - 420.0 - extra_banners_h) >= 180.0,
                    1 => !both_trashes && (win_h - 330.0 - extra_banners_h) >= 180.0,
                    _ => false,
                };
                if use_flex {
                    ui.column().w_fill().h_fill().gap(8).children(|ui| {
                        records_tab_body(ui, ctrl, state, lang, true);
                    });
                } else {
                    ui.scroll().w_fill().h_fill().gap(8).children(|ui| {
                        records_tab_body(ui, ctrl, state, lang, false);
                    });
                }

                // Pinned close footer outside scroll.
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "close")).clicked() {
                        state.modals.records.reset();
                        ui.close_dialog(DLG_RECORDS);
                    }
                });
            });
        });
    if ui.dialog_dismissed(DLG_RECORDS) {
        state.modals.records.search_dirty_since = None;
        state.modals.records.player_search_dirty_since = None;
    }
}

fn records_tab_body(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    lang: kata_core::Lang,
    flex_table: bool,
) {
    let t = ui.theme();
    let is_importing = ctrl.records.db_importing;
                if state.modals.records.tab == 4 {
                    db_players_tab(ui, ctrl, state, lang, flex_table);
                } else if state.modals.records.tab == 3 {
                    db_collections_tab(ui, ctrl, state, lang);
                } else if state.modals.records.tab == 2 {
                    fox_records_tab(ui, ctrl, state, lang, flex_table);
                } else if state.modals.records.tab == 1 {
                    if !ctrl.records.db_trash.is_empty() {
                        db_trash_section(ui, ctrl, state, lang, flex_table);
                    }
                    if ctrl.records.db_trash.is_empty() || !ctrl.records.trash_entries.is_empty() {
                    if let Some(err) = ctrl.records.last_error.clone() {
                        ui.container(
                            Style::row()
                                .w_fill()
                                .px(8)
                                .py(6)
                                .bg(t.danger.alpha(0.12))
                                .border(1, t.danger.alpha(0.4))
                                .rounded(t.radius_sm),
                        )
                        .children(|ui| {
                            ui.text(err).selectable().text_sm().text_color(t.danger).truncate();
                        });
                    }
                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                        ui.text(format!(
                            "{} ({})",
                            tr_ui(lang, "records:tab_trash"),
                            ctrl.records.trash_entries.len()
                        )).selectable()
                        .text_sm()
                        .muted();
                        ui.spacer();
                        if ui
                            .button(tr_ui(lang, "records:refresh"))
                            .icon(IconName::Refresh)
                            .small()
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::RefreshRecords);
                        }
                        if ui
                            .button(tr_ui(lang, "records:trash_empty_all"))
                            .icon(IconName::Trash)
                            .small()
                            .variant(ButtonVariant::Danger)
                            .disabled(ctrl.records.trash_entries.is_empty())
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::EmptyRecordsTrash);
                        }
                    });
                    let trash = &ctrl.records.trash_entries;
                    let mut pending_restore: Option<String> = None;
                    let mut pending_purge: Option<String> = None;
                    if trash.is_empty() {
                        let empty_style = if flex_table {
                            Style::column().w_fill().h_fill().min_h(160.0)
                        } else {
                            Style::column().w_fill().h(180)
                        };
                        ui.container(
                            empty_style
                                .items_center()
                                .justify_center()
                                .gap(6)
                                .bg(t.muted)
                                .border(1, t.border)
                                .rounded(t.radius),
                        )
                        .children(|ui| {
                            ui.icon(IconName::Trash)
                                .size(28)
                                .text_color(t.muted_foreground);
                            ui.text(tr_ui(lang, "records:trash_empty")).selectable()
                                .text_sm()
                                .muted();
                        });
                    } else {
                        let col_name = tr_ui(lang, "records:col_name");
                        let col_size = tr_ui(lang, "records:col_size");
                        let col_tags = tr_ui(lang, "records:col_tags");
                        let col_ops = tr_ui(lang, "records:col_ops");
                        let restore_label = tr_ui(lang, "records:trash_restore");
                        let purge_label = tr_ui(lang, "records:trash_purge");
                        let badge_review = tr_ui(lang, "records:badge_review");
                        let badge_coach = tr_ui(lang, "records:badge_coach");
                        let columns = [
                            TableColumn::new(&col_name),
                            TableColumn::new(&col_size).w(88.0),
                            TableColumn::new(&col_tags).w(128.0),
                            TableColumn::new(&col_ops).w(160.0),
                        ];
                        let row_h = 34.0;
                        let tbl = ui.table(&columns, trash.len()).row_height(row_h);
                        let tbl = if flex_table {
                            tbl.h_fill()
                        } else {
                            let h = adaptive_table_h(trash.len(), row_h, 240.0, 140.0);
                            tbl.h(h)
                        };
                        tbl.show(|row, idx| {
                                let item = &trash[idx];
                                row.cell(|ui| {
                                    ui.key(format!("tr-name-{}", item.name), |ui| {
                                        ui.text(item.name.clone()).text_sm().mono().truncate();
                                    });
                                });
                                row.text(format_file_size(item.size_bytes))
                                    .text_sm()
                                    .mono()
                                    .muted();
                                row.cell(|ui| {
                                    ui.row().gap(4).items_center().children(|ui| {
                                        if item.has_review {
                                            badge_pill(ui, &badge_review, t.success, t.foreground);
                                        }
                                        if item.has_coach {
                                            badge_pill(ui, &badge_coach, t.accent, t.foreground);
                                        }
                                    });
                                });
                                row.cell(|ui| {
                                    ui.key(format!("tr-ops-{}", item.name), |ui| {
                                        ui.row().gap(4).items_center().children(|ui| {
                                            if ui
                                                .button(&restore_label)
                                                .small()
                                                .primary()
                                                .clicked()
                                            {
                                                pending_restore = Some(item.name.clone());
                                            }
                                            if ui
                                                .button(&purge_label)
                                                .small()
                                                .variant(ButtonVariant::Danger)
                                                .clicked()
                                            {
                                                pending_purge = Some(item.name.clone());
                                            }
                                        });
                                    });
                                });
                            });
                    }
                    if let Some(name) = pending_restore {
                        ctrl.dispatch(UserAction::RestoreTrashedRecord(name));
                    }
                    if let Some(name) = pending_purge {
                        ctrl.dispatch(UserAction::PurgeTrashedRecord(name));
                    }
                    }
                } else {
                // Save current game into GoDatabase (plus legacy fallback banner when legacy files exist).
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    let save_sub = ui
                        .text_input(&mut state.modals.records.save_name)
                        .w_fill()
                        .mono()
                        .placeholder(tr_ui(lang, "records:save_name_hint"))
                        .submitted();
                    let save_clicked = ui
                        .button(tr_ui(lang, "records:save_current"))
                        .icon(IconName::Save)
                        .small()
                        .primary()
                        .tooltip(tr_ui(lang, "records:save_current_tip"))
                        .clicked();
                    if save_sub || save_clicked {
                        let requested = state.modals.records.save_name.trim().to_string();
                        ctrl.dispatch(UserAction::SaveCurrentToDb {
                            collection_name: None,
                            label: (!requested.is_empty()).then_some(requested),
                        });
                    }
                });

                // Filter pills & stats bar for GoDatabase
                let db_filter_active = ctrl.records.db_filter_collection.is_some()
                    || ctrl.records.db_filter_player.is_some()
                    || ctrl.records.db_filter_opening.is_some()
                    || ctrl.records.db_filter_commented
                    || ctrl.records.db_filter_ai
                    || ctrl.records.db_filter_coach
                    || ctrl.records.db_filter_variations
                    || ctrl.records.db_filter_i18n
                    || ctrl.records.db_filter_result != kata_db::GameResultFilter::All
                    || ctrl.records.db_filter_era != 0
                    || ctrl.records.db_filter_board.is_some();
                let show_db_table = !ctrl.records.db_items.is_empty()
                    || ctrl.records.entries.is_empty()
                    || db_filter_active
                    || !ctrl.records.db_query_text.is_empty();

                if !ctrl.records.entries.is_empty() && !ctrl.records.legacy_migrated_done {
                    ui.row()
                        .w_fill()
                        .px(8)
                        .py(6)
                        .gap(8)
                        .items_center()
                        .bg(t.muted)
                        .border(1, t.border)
                        .rounded(t.radius_sm)
                        .children(|ui| {
                            ui.text(format!(
                                "{} ({})",
                                tr_ui(lang, "records:db_migrate_legacy"),
                                ctrl.records.entries.len()
                            ))
                            .text_sm()
                            .truncate();
                            ui.spacer();
                            if ui
                                .button(tr_ui(lang, "records:db_migrate_btn"))
                                .small()
                                .primary()
                                .disabled(is_importing)
                                .clicked()
                            {
                                ctrl.dispatch(UserAction::MigrateLegacyRecordsToDb);
                            }
                        });
                }

                if show_db_table {
                    let mut filter_changed = false;
                    let mut clear_player_filter = false;
                    let (_, filter_resp) = ui.flow().w_fill().gap(4).items_center().children_with_response(|ui| {
                        let all_active = !ctrl.records.db_filter_commented
                            && !ctrl.records.db_filter_ai
                            && !ctrl.records.db_filter_coach
                            && !ctrl.records.db_filter_variations
                            && !ctrl.records.db_filter_i18n
                            && ctrl.records.db_filter_result == kata_db::GameResultFilter::All
                            && ctrl.records.db_filter_era == 0
                            && ctrl.records.db_filter_board.is_none()
                            && ctrl.records.db_filter_collection.is_none()
                            && ctrl.records.db_filter_player.is_none()
                            && ctrl.records.db_filter_opening.is_none();
                        if ui
                            .button(tr_ui(lang, "records:db_filter_all"))
                            .small()
                            .variant(if all_active { ButtonVariant::Primary } else { ButtonVariant::Ghost })
                            .tooltip(tr_ui(lang, "records:db_filter_all_tip"))
                            .clicked()
                        {
                            ctrl.records.db_filter_commented = false;
                            ctrl.records.db_filter_ai = false;
                            ctrl.records.db_filter_coach = false;
                            ctrl.records.db_filter_variations = false;
                            ctrl.records.db_filter_i18n = false;
                            ctrl.records.db_filter_result = kata_db::GameResultFilter::All;
                            ctrl.records.db_filter_era = 0;
                            ctrl.records.db_filter_board = None;
                            ctrl.records.db_filter_collection = None;
                            ctrl.records.db_filter_player = None;
                            ctrl.records.db_filter_opening = None;
                            filter_changed = true;
                        }
                        if let Some(op) = ctrl.records.db_filter_opening {
                            let op_name = kata_db::opening_i18n_key(op)
                                .map(|k| tr_ui(lang, k))
                                .unwrap_or_else(|| format!("#{op}"));
                            if ui
                                .button(format!("{op_name} ×"))
                                .small()
                                .variant(ButtonVariant::Primary)
                                .tooltip(tr_ui(lang, "records:db_filter_opening_clear"))
                                .clicked()
                            {
                                ctrl.records.db_filter_opening = None;
                                filter_changed = true;
                            }
                        }
                        if let Some(pid) = ctrl.records.db_filter_player {
                            let pname = ctrl
                                .records
                                .db
                                .as_ref()
                                .and_then(|db| db.get_player(pid))
                                .map(|e| e.resolve_name(lang).to_string())
                                .unwrap_or_else(|| format!("#{pid}"));
                            if ui
                                .button(format!("{pname} ×"))
                                .small()
                                .variant(ButtonVariant::Primary)
                                .tooltip(tr_ui(lang, "records:db_filter_player_clear"))
                                .clicked()
                            {
                                clear_player_filter = true;
                            }
                        }
                        if let Some(cid) = ctrl.records.db_filter_collection {
                            let cname = ctrl
                                .records
                                .db_collections
                                .iter()
                                .find(|c| c.id == cid)
                                .map(|c| resolve_collection_display(&c.name, c.kind, lang).title)
                                .unwrap_or_else(|| format!("#{cid}"));
                            if ui
                                .button(format!("{cname} ×"))
                                .small()
                                .variant(ButtonVariant::Primary)
                                .tooltip(tr_ui(lang, "records:db_filter_collection_clear"))
                                .clicked()
                            {
                                ctrl.records.db_filter_collection = None;
                                filter_changed = true;
                            }
                        }
                        if ui
                            .button(tr_ui(lang, "records:db_filter_commented"))
                            .small()
                            .variant(if ctrl.records.db_filter_commented { ButtonVariant::Primary } else { ButtonVariant::Ghost })
                            .tooltip(tr_ui(lang, "records:db_filter_commented_tip"))
                            .clicked()
                        {
                            ctrl.records.db_filter_commented = !ctrl.records.db_filter_commented;
                            filter_changed = true;
                        }
                        if ui
                            .button(tr_ui(lang, "records:db_filter_variations"))
                            .small()
                            .variant(if ctrl.records.db_filter_variations { ButtonVariant::Primary } else { ButtonVariant::Ghost })
                            .tooltip(tr_ui(lang, "records:db_filter_variations_tip"))
                            .clicked()
                        {
                            ctrl.records.db_filter_variations = !ctrl.records.db_filter_variations;
                            filter_changed = true;
                        }
                        if ui
                            .button(tr_ui(lang, "records:db_filter_ai"))
                            .small()
                            .variant(if ctrl.records.db_filter_ai { ButtonVariant::Primary } else { ButtonVariant::Ghost })
                            .tooltip(tr_ui(lang, "records:db_filter_ai_tip"))
                            .clicked()
                        {
                            ctrl.records.db_filter_ai = !ctrl.records.db_filter_ai;
                            filter_changed = true;
                        }
                        if ui
                            .button(tr_ui(lang, "records:db_filter_coach"))
                            .small()
                            .variant(if ctrl.records.db_filter_coach { ButtonVariant::Primary } else { ButtonVariant::Ghost })
                            .tooltip(tr_ui(lang, "records:db_filter_coach_tip"))
                            .clicked()
                        {
                            ctrl.records.db_filter_coach = !ctrl.records.db_filter_coach;
                            filter_changed = true;
                        }
                        if ui
                            .button(tr_ui(lang, "records:db_filter_i18n"))
                            .small()
                            .variant(if ctrl.records.db_filter_i18n { ButtonVariant::Primary } else { ButtonVariant::Ghost })
                            .tooltip(tr_ui(lang, "records:db_filter_i18n_tip"))
                            .clicked()
                        {
                            ctrl.records.db_filter_i18n = !ctrl.records.db_filter_i18n;
                            filter_changed = true;
                        }
                        for (sz, lbl) in [(19u8, "19×19"), (13u8, "13×13"), (9u8, "9×9")] {
                            let active = ctrl.records.db_filter_board == Some(sz);
                            if ui
                                .button(lbl)
                                .small()
                                .variant(if active { ButtonVariant::Primary } else { ButtonVariant::Ghost })
                                .tooltip(
                                    tr_ui(lang, "records:db_filter_board_tip")
                                        .replace("{size}", &sz.to_string()),
                                )
                                .clicked()
                            {
                                ctrl.records.db_filter_board = if active { None } else { Some(sz) };
                                filter_changed = true;
                            }
                        }
                    });
                    crate::views::onboarding::anchor(state, "records_search", filter_resp.rect());
                    // Second filter row: result, era, sort direction, and compact DB stats.
                    ui.flow().w_fill().gap(6).items_center().children(|ui| {
                        let mut res_idx = match ctrl.records.db_filter_result {
                            kata_db::GameResultFilter::All => 0usize,
                            kata_db::GameResultFilter::BlackWin => 1,
                            kata_db::GameResultFilter::WhiteWin => 2,
                            kata_db::GameResultFilter::Jigo => 3,
                            kata_db::GameResultFilter::Resign => 4,
                            kata_db::GameResultFilter::Counted => 5,
                        };
                        if ui.segmented(&mut res_idx).small().children(|g| {
                            g.item(0, tr_ui(lang, "records:db_result_all"));
                            g.item(1, tr_ui(lang, "records:db_result_black"));
                            g.item(2, tr_ui(lang, "records:db_result_white"));
                            g.item(3, tr_ui(lang, "records:db_result_jigo"));
                            g.item(4, tr_ui(lang, "records:db_result_resign"));
                            g.item(5, tr_ui(lang, "records:db_result_counted"));
                        }) {
                            ctrl.records.db_filter_result = match res_idx {
                                1 => kata_db::GameResultFilter::BlackWin,
                                2 => kata_db::GameResultFilter::WhiteWin,
                                3 => kata_db::GameResultFilter::Jigo,
                                4 => kata_db::GameResultFilter::Resign,
                                5 => kata_db::GameResultFilter::Counted,
                                _ => kata_db::GameResultFilter::All,
                            };
                            filter_changed = true;
                        }
                        let mut era_idx = usize::from(ctrl.records.db_filter_era);
                        if ui.segmented(&mut era_idx).small().children(|g| {
                            g.item(0, tr_ui(lang, "style:era_all"));
                            g.item(1, tr_ui(lang, "style:era_2020"));
                            g.item(2, tr_ui(lang, "style:era_2010s"));
                            g.item(3, tr_ui(lang, "style:era_2000s"));
                            g.item(4, tr_ui(lang, "style:era_pre2000"));
                        }) {
                            ctrl.records.db_filter_era = era_idx as u8;
                            filter_changed = true;
                        }
                        let sort_lbl = if ctrl.records.db_sort_asc {
                            tr_ui(lang, "records:db_sort_oldest")
                        } else {
                            tr_ui(lang, "records:db_sort_newest")
                        };
                        if ui
                            .button(sort_lbl)
                            .small()
                            .ghost()
                            .tooltip(tr_ui(lang, "records:db_sort_tip"))
                            .clicked()
                        {
                            ctrl.records.db_sort_asc = !ctrl.records.db_sort_asc;
                            filter_changed = true;
                        }
                        ui.spacer();
                        let st = &ctrl.records.db_stats;
                        ui.text(format!(
                            "{} / {} · {:.1} MiB",
                            st.total_games,
                            st.total_editions,
                            st.disk_bytes as f64 / (1024.0 * 1024.0)
                        ))
                        .text_sm()
                        .mono()
                        .muted()
                        .tooltip(tr_ui(lang, "records:db_stats_tip"));
                    });
                    if clear_player_filter {
                        ctrl.records.db_filter_player = None;
                        filter_changed = true;
                    }
                    if filter_changed {
                        ctrl.records.db_page = 0;
                        state.modals.records.selected_library = None;
                        ctrl.dispatch(UserAction::RefreshDb);
                    }
                    if let Some(err) = ctrl.records.last_error.clone() {
                        ui.container(
                            Style::row()
                                .w_fill()
                                .px(8)
                                .py(6)
                                .bg(t.danger.alpha(0.12))
                                .border(1, t.danger.alpha(0.4))
                                .rounded(t.radius_sm),
                        )
                        .children(|ui| {
                            ui.text(err).selectable().text_sm().text_color(t.danger).truncate();
                        });
                    }
                    db_games_table(ui, ctrl, state, lang, flex_table);
                    db_meta_editor(ui, ctrl, state, lang);
                } else {
                if let Some(err) = ctrl.records.last_error.clone() {
                    ui.container(
                        Style::row()
                            .w_fill()
                            .px(8)
                            .py(6)
                            .bg(t.danger.alpha(0.12))
                            .border(1, t.danger.alpha(0.4))
                            .rounded(t.radius_sm),
                    )
                    .children(|ui| {
                        ui.text(err).selectable().text_sm().text_color(t.danger).truncate();
                    });
                }

                // Filter entries by search query.
                let query = state.modals.records.search.trim().to_lowercase();
                let filtered: Vec<kata_core::RecordEntry> = ctrl
                    .records
                    .entries
                    .iter()
                    .filter(|e| {
                        if query.is_empty() {
                            return true;
                        }
                        e.name.to_lowercase().contains(&query)
                            || e.black.to_lowercase().contains(&query)
                            || e.white.to_lowercase().contains(&query)
                            || e.note.to_lowercase().contains(&query)
                    })
                    .cloned()
                    .collect();

                let mut pending_open: Option<String> = None;
                let mut pending_edit: Option<kata_core::RecordEntry> = None;
                let mut pending_delete: Option<String> = None;

                if filtered.is_empty() {
                    let empty_style = if flex_table {
                        Style::column().w_fill().h_fill().min_h(160.0)
                    } else {
                        Style::column().w_fill().h(180)
                    };
                    ui.container(
                        empty_style
                            .items_center()
                            .justify_center()
                            .gap(6)
                            .bg(t.muted)
                            .border(1, t.border)
                            .rounded(t.radius),
                    )
                    .children(|ui| {
                        ui.icon(IconName::FolderOpen)
                            .size(28)
                            .text_color(t.muted_foreground);
                        ui.text(tr_ui(lang, "records:empty")).selectable().text_sm().muted();
                    });
                } else {
                    let col_name = tr_ui(lang, "records:col_name");
                    let col_players = tr_ui(lang, "records:col_players");
                    let col_note = tr_ui(lang, "records:col_note");
                    let col_tags = tr_ui(lang, "records:col_tags");
                    let col_ops = tr_ui(lang, "records:col_ops");
                    let columns = [
                        TableColumn::new("").w(30.0),
                        TableColumn::new(&col_name).w(176.0),
                        TableColumn::new(&col_players).w(128.0),
                        TableColumn::new(&col_note),
                        TableColumn::new(&col_tags).w(148.0),
                        TableColumn::new(&col_ops).w(96.0),
                    ];
                    let row_h = 34.0;
                    let (_, win_h) = ui.window_size();
                    let active_name = ctrl.records.active_name.clone();
                    let tip_open = tr_ui(lang, "records:open");
                    let tip_edit = tr_ui(lang, "records:edit");
                    let tip_trash = tr_ui(lang, "records:delete");
                    let badge_review = tr_ui(lang, "records:badge_review");
                    let badge_coach = tr_ui(lang, "records:badge_coach");
                    let mut pending_toggle_leg: Option<(String, bool)> = None;
                    let leg_sel_set = &ctrl.records.selected_legacy_names;
                    let visible_leg_names: Vec<String> = filtered.iter().map(|e| e.name.clone()).collect();

                    let mut selected = state
                        .modals
                        .records
                        .selected_library
                        .filter(|&i| i < filtered.len());
                    let tbl = ui
                        .table(&columns, filtered.len())
                        .row_height(row_h)
                        .selected(&mut selected);
                    let tbl = if flex_table {
                        tbl.h_fill()
                    } else {
                        let table_h = adaptive_table_h(
                            filtered.len(),
                            row_h,
                            (win_h - 520.0).clamp(180.0, 340.0),
                            150.0,
                        );
                        tbl.h(table_h)
                    };
                    let table_resp = tbl
                        .show(|row, idx| {
                            let entry = &filtered[idx];
                            let is_active = active_name.as_deref() == Some(entry.name.as_str());
                            let players = match (entry.black.trim(), entry.white.trim()) {
                                ("", "") => "-".to_string(),
                                (b, w) => format!("{b} / {w}"),
                            };
                            row.cell(|ui| {
                                let is_checked = leg_sel_set.contains(&entry.name);
                                let mut checked = is_checked;
                                ui.key(format!("leg-chk-{}", entry.name), |ui| {
                                    ui.checkbox(&mut checked, "");
                                });
                                if checked != is_checked {
                                    pending_toggle_leg = Some((entry.name.clone(), checked));
                                }
                            });
                            row.cell(|ui| {
                                ui.key(format!("rec-name-{}", entry.name), |ui| {
                                    let label = ui.text(entry.name.clone()).text_sm().mono().truncate();
                                    if is_active {
                                        label.text_color(t.accent).font_semibold();
                                    }
                                });
                            });
                            row.text(players).text_sm().truncate();
                            row.text(entry.note.clone()).text_sm().muted().truncate();
                            row.cell(|ui| {
                                ui.row().gap(4).items_center().children(|ui| {
                                    if entry.has_review {
                                        table_badge_pill(ui, &badge_review, t.success, t.foreground);
                                    }
                                    if entry.has_coach {
                                        let label = match entry.coach_version {
                                            Some(v) => format!("{badge_coach} v{v}"),
                                            None => badge_coach.clone(),
                                        };
                                        table_badge_pill(ui, &label, t.accent, t.foreground);
                                    }
                                });
                            });
                            row.cell(|ui| {
                                ui.key(format!("rec-ops-{}", entry.name), |ui| {
                                    ui.row().gap(2).items_center().children(|ui| {
                                        if ui
                                            .button("")
                                            .icon(IconName::FolderOpen)
                                            .small()
                                            .ghost()
                                            .tooltip(&tip_open)
                                            .clicked()
                                        {
                                            pending_open = Some(entry.name.clone());
                                        }
                                        if ui
                                            .button("")
                                            .icon(IconName::Edit)
                                            .small()
                                            .ghost()
                                            .tooltip(&tip_edit)
                                            .clicked()
                                        {
                                            pending_edit = Some(entry.clone());
                                        }
                                        if ui
                                            .button("")
                                            .icon(IconName::Trash)
                                            .small()
                                            .ghost()
                                            .tooltip(&tip_trash)
                                            .clicked()
                                        {
                                            pending_delete = Some(entry.name.clone());
                                        }
                                    });
                                });
                            });
                        });
                    state.modals.records.selected_library = selected;
                    if let Some((nm, sel)) = pending_toggle_leg {
                        ctrl.dispatch(UserAction::SelectLegacyRecordNames {
                            names: vec![nm],
                            selected: sel,
                        });
                    }
                    if pending_open.is_none()
                        && pending_edit.is_none()
                        && pending_delete.is_none()
                        && let Some(idx) = table_resp.activated()
                        && let Some(entry) = filtered.get(idx)
                    {
                        pending_open = Some(entry.name.clone());
                    }
                    let l_sel = ctrl.records.selected_legacy_names.len();
                    ui.flow().w_fill().gap(4).items_center().children(|ui| {
                        ui.text(tr_format(
                            lang,
                            "batch:selected_items",
                            &[("count", FmtArg::Int(l_sel as i64))],
                        ))
                        .text_size(11.5)
                        .mono()
                        .muted();
                        if ui.button(tr_ui(lang, "batch:add_visible")).small().ghost().clicked() {
                            ctrl.dispatch(UserAction::SelectLegacyRecordNames {
                                names: visible_leg_names.clone(),
                                selected: true,
                            });
                        }
                        if l_sel > 0 && ui.button(tr_ui(lang, "batch:clear")).small().ghost().clicked() {
                            ctrl.dispatch(UserAction::ClearLegacyRecordSelection);
                        }
                        ui.spacer();
                        if ui
                            .button(tr_format(
                                lang,
                                "batch:export_zip_n",
                                &[("count", FmtArg::Int(l_sel as i64))],
                            ))
                            .icon(IconName::Download)
                            .small()
                            .disabled(l_sel == 0)
                            .clicked()
                        {
                            let names: Vec<String> = ctrl.records.selected_legacy_names.iter().cloned().collect();
                            state.file.batch_export_zip_request = Some((
                                crate::app::BatchExportKind::LegacyRecords(names),
                                format!("lanke_records_{l_sel}.zip"),
                            ));
                        }
                        if ui
                            .button(tr_ui(lang, "batch:export_folder"))
                            .icon(IconName::FolderOpen)
                            .small()
                            .disabled(l_sel == 0)
                            .clicked()
                        {
                            let names: Vec<String> = ctrl.records.selected_legacy_names.iter().cloned().collect();
                            state.file.batch_export_dir_request = Some(crate::app::BatchExportKind::LegacyRecords(names));
                        }
                    });
                }

                // Deferred actions executed outside `table.show(...)`.
                if let Some(name) = pending_open {
                    ctrl.dispatch(UserAction::OpenRecord(name));
                    ui.close_dialog(DLG_RECORDS);
                }
                if let Some(entry) = pending_edit {
                    let draft = &mut state.modals.records;
                    draft.editing_name = Some(entry.name);
                    draft.rename_draft = draft.editing_name.clone().unwrap_or_default();
                    draft.note_draft = entry.note;
                    draft.black_draft = entry.black;
                    draft.white_draft = entry.white;
                }
                if let Some(name) = pending_delete {
                    if state.modals.records.editing_name.as_deref() == Some(name.as_str()) {
                        state.modals.records.reset();
                    }
                    ctrl.dispatch(UserAction::DeleteRecord(name));
                }

                // Inline metadata editor card (rename / players / clearable note).
                if let Some(original_name) = state.modals.records.editing_name.clone() {
                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(10)
                            .gap(6)
                            .bg(t.muted)
                            .border(1, t.border)
                            .rounded(t.radius),
                    )
                    .children(|ui| {
                        ui.text(format!(
                            "{}: {original_name}",
                            tr_ui(lang, "records:edit")
                        )).selectable()
                        .text_sm()
                        .font_semibold()
                        .truncate();
                        let mut submit_edit = false;
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            ui.text(tr_ui(lang, "records:col_name")).selectable()
                                .text_sm()
                                .w(68.0);
                            submit_edit |= ui
                                .text_input(&mut state.modals.records.rename_draft)
                                .w_fill()
                                .mono()
                                .submitted();
                        });
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            ui.text(tr_ui(lang, "records:col_players")).selectable()
                                .text_sm()
                                .w(68.0);
                            submit_edit |= ui
                                .text_input(&mut state.modals.records.black_draft)
                                .w_fill()
                                .placeholder(tr_ui(lang, "black_player"))
                                .submitted();
                            submit_edit |= ui
                                .text_input(&mut state.modals.records.white_draft)
                                .w_fill()
                                .placeholder(tr_ui(lang, "white_player"))
                                .submitted();
                        });
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            ui.text(tr_ui(lang, "records:col_note")).selectable()
                                .text_sm()
                                .w(68.0);
                            submit_edit |= ui
                                .text_input(&mut state.modals.records.note_draft)
                                .w_fill()
                                .submitted();
                        });
                        ui.row().w_fill().gap(8).justify_end().children(|ui| {
                            if ui.button(tr_ui(lang, "cancel")).small().clicked() {
                                state.modals.records.reset();
                            }
                            if submit_edit || ui.button(tr_ui(lang, "save")).small().primary().clicked() {
                                let draft = state.modals.records.clone();
                                let trimmed_new = draft.rename_draft.trim().to_string();
                                // Note & players allow clearing to empty (no `!is_empty()` guard).
                                ctrl.dispatch(UserAction::SetRecordNote {
                                    name: original_name.clone(),
                                    note: draft.note_draft,
                                });
                                ctrl.dispatch(UserAction::SetRecordPlayers {
                                    name: original_name.clone(),
                                    black: draft.black_draft.trim().to_string(),
                                    white: draft.white_draft.trim().to_string(),
                                });
                                if !trimmed_new.is_empty() && trimmed_new != original_name {
                                    ctrl.dispatch(UserAction::RenameRecord {
                                        old_name: original_name,
                                        new_name: trimmed_new,
                                    });
                                }
                                state.modals.records.reset();
                            }
                        });
                    });
                }
                }
                }
}

fn db_games_table(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    lang: kata_core::Lang,
    flex_table: bool,
) {
    let t = ui.theme();
    let items = &ctrl.records.db_items;
    if items.is_empty() {
        let empty_style = if flex_table {
            Style::column().w_fill().h_fill().min_h(160.0)
        } else {
            Style::column().w_fill().h(180)
        };
        ui.container(
            empty_style
                .items_center()
                .justify_center()
                .gap(6)
                .bg(t.muted)
                .border(1, t.border)
                .rounded(t.radius),
        )
        .children(|ui| {
            ui.icon(IconName::FolderOpen)
                .size(28)
                .text_color(t.muted_foreground);
            ui.text(tr_ui(lang, "records:empty")).selectable().text_sm().muted();
        });
        return;
    }

    let col_players = tr_ui(lang, "records:col_players");
    let col_note = tr_ui(lang, "records:col_note");
    let col_date = tr_ui(lang, "records:db_col_date");
    let col_tags = tr_ui(lang, "records:col_tags");
    let col_ops = tr_ui(lang, "records:col_ops");
    let columns = [
        TableColumn::new("").w(30.0),
        TableColumn::new(&col_players).w(158.0),
        TableColumn::new(&col_note),
        TableColumn::new(&col_date).w(86.0),
        TableColumn::new(&col_tags).w(176.0),
        TableColumn::new(&col_ops).w(144.0),
    ];
    let row_h = 34.0;
    let (_, win_h) = ui.window_size();
    let active_pair = ctrl.records.active_db_game;
    let badge_comment = tr_ui(lang, "records:db_badge_comment");
    let badge_edition = tr_ui(lang, "records:db_badge_editions");
    let tip_open = tr_ui(lang, "records:open");
    let tip_edit = tr_ui(lang, "records:edit");
    let tip_export = tr_ui(lang, "records:db_export");
    let tip_trash = tr_ui(lang, "records:delete");

    let mut pending_open: Option<(u64, u16)> = None;
    let mut pending_edit: Option<kata_db::GameMeta> = None;
    let mut pending_export: Option<(u64, u16)> = None;
    let mut pending_trash: Option<u64> = None;
    let mut pending_toggle_sel: Option<u64> = None;
    let sel_set = &ctrl.records.selected_db_game_ids;
    let page_ids: Vec<u64> = items.iter().map(|it| it.meta.game_id).collect();

    let mut selected = state
        .modals
        .records
        .selected_library
        .filter(|&i| i < items.len());
    let tbl = ui
        .table(&columns, items.len())
        .row_height(row_h)
        .selected(&mut selected);
    let tbl = if flex_table {
        tbl.h_fill()
    } else {
        let avail_h = (win_h - 520.0).clamp(180.0, 340.0);
        tbl.h(adaptive_table_h(items.len(), row_h, avail_h, 150.0))
    };
    let table_resp = tbl
        .show(|row, idx| {
            let item = &items[idx];
            let m = &item.meta;
            let is_active = active_pair.is_some_and(|(id, _)| id == m.game_id);
            let players = match (m.pb_raw.trim(), m.pw_raw.trim()) {
                ("", "") => format!("#{}", m.game_id),
                (b, w) => format!("{b} / {w}"),
            };
            let base_title = if !m.event.is_empty() {
                m.event.clone()
            } else if !m.game_name.is_empty() {
                m.game_name.clone()
            } else {
                format!("{}×{} · {}", m.board_x, m.board_y, m.move_count)
            };
            let title = if let Some(op_key) = kata_db::opening_i18n_key(m.opening_code) {
                format!("[{}] {base_title}", tr_ui(lang, op_key))
            } else {
                base_title
            };
            let date_str = if m.played_date > 0 {
                let y = m.played_date / 10_000;
                let mo = (m.played_date / 100) % 100;
                let d = m.played_date % 100;
                format!("{y:04}-{mo:02}-{d:02}")
            } else {
                "-".to_string()
            };
            row.cell(|ui| {
                let is_checked = sel_set.contains(&m.game_id);
                let mut checked = is_checked;
                ui.key(format!("db-chk-{}", m.game_id), |ui| {
                    ui.checkbox(&mut checked, "");
                });
                if checked != is_checked {
                    pending_toggle_sel = Some(m.game_id);
                }
            });
            row.cell(|ui| {
                ui.key(format!("db-p-{}", m.game_id), |ui| {
                    let lbl = ui.text(players).text_sm().truncate();
                    if is_active {
                        lbl.text_color(t.accent).font_semibold();
                    }
                });
            });
            row.text(title).text_sm().muted().truncate();
            row.text(date_str).text_sm().mono().muted();
            row.cell(|ui| {
                // P1-3: cap rendered pills to 3 (priority order) + "+N" overflow badge
                // so multi-edition + AI + coach + comment + tr never clip in any locale.
                let mut badges: Vec<(String, cpui::Color)> = Vec::with_capacity(5);
                if m.edition_count > 1 {
                    badges.push((format!("{badge_edition}×{}", m.edition_count), t.accent));
                }
                if m.is_ai_analyzed() {
                    badges.push(("AI".to_string(), t.warning));
                }
                if m.has_coach() {
                    badges.push((tr_ui(lang, "records:db_badge_coach"), t.success));
                }
                if m.has_comments() {
                    badges.push((badge_comment.clone(), t.success));
                }
                if m.has_i18n() {
                    badges.push((tr_ui(lang, "records:db_badge_tr"), t.accent));
                }
                ui.row().gap(3).items_center().children(|ui| {
                    if badges.len() <= 3 {
                        for (label, col) in &badges {
                            table_badge_pill(ui, label, *col, t.foreground);
                        }
                    } else {
                        for (label, col) in &badges[..2] {
                            table_badge_pill(ui, label, *col, t.foreground);
                        }
                        let rest = format!("+{}", badges.len() - 2);
                        table_badge_pill(ui, &rest, t.muted_foreground, t.foreground);
                    }
                });
            });
            row.cell(|ui| {
                ui.key(format!("db-op-{}", m.game_id), |ui| {
                    ui.row().gap(2).items_center().children(|ui| {
                        if ui.button("").icon(IconName::FolderOpen).small().ghost().tooltip(&tip_open).clicked() {
                            pending_open = Some((m.game_id, item.edition_id));
                        }
                        if ui.button("").icon(IconName::Edit).small().ghost().tooltip(&tip_edit).clicked() {
                            pending_edit = Some(m.clone());
                        }
                        if ui.button("").icon(IconName::Download).small().ghost().tooltip(&tip_export).clicked() {
                            pending_export = Some((m.game_id, item.edition_id));
                        }
                        if ui.button("").icon(IconName::Trash).small().ghost().tooltip(&tip_trash).clicked() {
                            pending_trash = Some(m.game_id);
                        }
                    });
                });
            });
        });
    state.modals.records.selected_library = selected;
    if pending_open.is_none()
        && pending_edit.is_none()
        && pending_export.is_none()
        && pending_trash.is_none()
        && pending_toggle_sel.is_none()
        && let Some(idx) = table_resp.activated()
        && let Some(item) = items.get(idx)
    {
        pending_open = Some((item.meta.game_id, item.edition_id));
    }
    if let Some(gid) = pending_toggle_sel {
        ctrl.dispatch(UserAction::ToggleDbGameSelection(gid));
    }
    if let Some((gid, ed)) = pending_open {
        ctrl.dispatch(UserAction::OpenDbGame {
            game_id: gid,
            edition_id: ed,
        });
        ui.close_dialog(DLG_RECORDS);
    }
    if let Some(m) = pending_edit {
        let draft = &mut state.modals.records;
        draft.editing_db_id = Some(m.game_id);
        draft.note_draft = m.game_name;
        draft.black_draft = m.pb_raw;
        draft.white_draft = m.pw_raw;
        draft.db_event_draft = m.event;
    }
    if let Some(pair) = pending_export {
        state.file.db_export_request = Some(pair);
    }
    if let Some(gid) = pending_trash {
        if state.modals.records.editing_db_id == Some(gid) {
            state.modals.records.editing_db_id = None;
        }
        ctrl.dispatch(UserAction::TrashDbGame(gid));
    }
    // Persistent cross-filter multi-select & batch export bar (below table so row 0 y stays fixed).
    let sel_total = ctrl.records.selected_db_game_ids.len();
    ui.flow().w_fill().gap(4).items_center().children(|ui| {
        ui.text(tr_format(
            lang,
            "batch:selected_games",
            &[("count", FmtArg::Int(sel_total as i64))],
        ))
        .text_size(11.5)
        .mono()
        .muted();
        if ui.button(tr_ui(lang, "batch:select_page")).small().ghost().clicked() {
            ctrl.dispatch(UserAction::SelectDbGameIds {
                ids: page_ids.clone(),
                selected: true,
            });
        }
        if ui.button(tr_ui(lang, "batch:add_filtered")).small().ghost().clicked() {
            ctrl.dispatch(UserAction::SelectAllFilteredDbGames { only_trashed: false });
        }
        if sel_total > 0 {
            if ui.button(tr_ui(lang, "batch:unselect_page")).small().ghost().clicked() {
                ctrl.dispatch(UserAction::SelectDbGameIds {
                    ids: page_ids.clone(),
                    selected: false,
                });
            }
            if ui.button(tr_ui(lang, "batch:clear")).small().ghost().clicked() {
                ctrl.dispatch(UserAction::ClearDbGameSelection);
            }
        }
        ui.spacer();
        if ui
            .button(tr_format(
                lang,
                "batch:export_zip_n",
                &[("count", FmtArg::Int(sel_total as i64))],
            ))
            .icon(IconName::Download)
            .small()
            .variant(if sel_total > 0 { ButtonVariant::Primary } else { ButtonVariant::Secondary })
            .disabled(sel_total == 0)
            .clicked()
        {
            let ids: Vec<u64> = ctrl.records.selected_db_game_ids.iter().copied().collect();
            state.file.batch_export_zip_request = Some((
                crate::app::BatchExportKind::DbGames(ids),
                format!("lanke_games_{sel_total}.zip"),
            ));
        }
        if ui
            .button(tr_ui(lang, "batch:export_folder"))
            .icon(IconName::FolderOpen)
            .small()
            .disabled(sel_total == 0)
            .clicked()
        {
            let ids: Vec<u64> = ctrl.records.selected_db_game_ids.iter().copied().collect();
            state.file.batch_export_dir_request = Some(crate::app::BatchExportKind::DbGames(ids));
        }
    });
    let (new_page, new_size) = render_pagination_bar(
        ui,
        lang,
        PagerSpec {
            page: ctrl.records.db_page,
            page_size: ctrl.records.db_page_size,
            total: ctrl.records.db_total_matching,
            capped: ctrl.records.db_total_capped,
            show_size_pills: true,
            key_prefix: "db-games",
        },
    );
    if let Some(sz) = new_size {
        ctrl.records.db_page_size = sz;
        ctrl.records.db_page = 0;
        state.modals.records.selected_library = None;
        ctrl.dispatch(UserAction::RefreshDb);
    } else if let Some(p) = new_page {
        ctrl.records.db_page = p;
        state.modals.records.selected_library = None;
        ctrl.dispatch(UserAction::RefreshDb);
    }
}

fn db_meta_editor(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    lang: kata_core::Lang,
) {
    let Some(gid) = state.modals.records.editing_db_id else {
        return;
    };
    let t = ui.theme();
    ui.container(
        Style::column()
            .w_fill()
            .p(10)
            .gap(6)
            .bg(t.muted)
            .border(1, t.border)
            .rounded(t.radius),
    )
    .children(|ui| {
        ui.text(format!("{} #{gid}", tr_ui(lang, "records:edit")))
            .text_sm()
            .font_semibold();
        let mut submit_meta = false;
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(tr_ui(lang, "records:col_players")).text_sm().w(68.0);
            submit_meta |= ui
                .text_input(&mut state.modals.records.black_draft)
                .w_fill()
                .placeholder(tr_ui(lang, "black_player"))
                .submitted();
            submit_meta |= ui
                .text_input(&mut state.modals.records.white_draft)
                .w_fill()
                .placeholder(tr_ui(lang, "white_player"))
                .submitted();
        });
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(tr_ui(lang, "records:db_col_event")).text_sm().w(68.0);
            submit_meta |= ui
                .text_input(&mut state.modals.records.db_event_draft)
                .w_fill()
                .submitted();
        });
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(tr_ui(lang, "records:col_note")).text_sm().w(68.0);
            submit_meta |= ui
                .text_input(&mut state.modals.records.note_draft)
                .w_fill()
                .submitted();
        });
        ui.row().w_fill().gap(8).justify_end().children(|ui| {
            if ui.button(tr_ui(lang, "cancel")).small().clicked() {
                state.modals.records.editing_db_id = None;
            }
            if submit_meta || ui.button(tr_ui(lang, "save")).small().primary().clicked() {
                let d = state.modals.records.clone();
                ctrl.dispatch(UserAction::UpdateDbGameMeta {
                    game_id: gid,
                    game_name: d.note_draft,
                    pb: d.black_draft.trim().to_string(),
                    pw: d.white_draft.trim().to_string(),
                    event: d.db_event_draft.trim().to_string(),
                });
                state.modals.records.editing_db_id = None;
            }
        });
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShelfGroup {
    Pro,
    Ai,
    Study,
    Personal,
}

impl ShelfGroup {
    const ALL: [ShelfGroup; 4] = [
        ShelfGroup::Pro,
        ShelfGroup::Ai,
        ShelfGroup::Study,
        ShelfGroup::Personal,
    ];

    fn header_key(self) -> &'static str {
        match self {
            ShelfGroup::Pro => "shelf:group_pro",
            ShelfGroup::Ai => "shelf:group_ai",
            ShelfGroup::Study => "shelf:group_study",
            ShelfGroup::Personal => "shelf:group_personal",
        }
    }

    fn accent_rgb(self) -> u32 {
        match self {
            ShelfGroup::Pro => 0x2563EB,
            ShelfGroup::Ai => 0x7C3AED,
            ShelfGroup::Study => 0x059669,
            ShelfGroup::Personal => 0xD97706,
        }
    }
}

#[derive(Debug, Clone)]
struct CollectionDisplay {
    title: String,
    subtitle: String,
    group: ShelfGroup,
    icon: IconName,
    accent_rgb: u32,
}

fn format_thousands(n: u64) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let len = bytes.len();
    if len <= 3 {
        return s;
    }
    let mut out = String::with_capacity(len + (len - 1) / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

fn is_builtin_coll_name(trimmed: &str, key: &str) -> bool {
    kata_core::Lang::ALL
        .iter()
        .any(|&l| tr_ui(l, key).eq_ignore_ascii_case(trimmed))
}

fn resolve_collection_display(
    raw_name: &str,
    kind: kata_db::CollectionKind,
    lang: kata_core::Lang,
) -> CollectionDisplay {
    let trimmed = raw_name.trim();
    let lower = trimmed.to_ascii_lowercase();

    let builtin_pack: Option<(&str, ShelfGroup, IconName)> = match lower.as_str() {
        "cwi_games" => Some(("cwi_games", ShelfGroup::Pro, IconName::Award)),
        "yenw_pro_ai" => Some(("yenw_pro_ai", ShelfGroup::Pro, IconName::Sparkle)),
        "lucidtree_pro_23k" => Some(("lucidtree_pro_23k", ShelfGroup::Pro, IconName::Award)),
        "qipu_pro_and_classic" => Some(("qipu_pro_and_classic", ShelfGroup::Pro, IconName::FileText)),
        "foxwq_pro_10k" => Some(("foxwq_pro_10k", ShelfGroup::Pro, IconName::Globe)),
        "alphago_all" => Some(("alphago_all", ShelfGroup::Ai, IconName::Cpu)),
        "alphago_teach_book" => Some(("alphago_teach_book", ShelfGroup::Ai, IconName::Sparkle)),
        "katago_rating_latest" => Some(("katago_rating_latest", ShelfGroup::Ai, IconName::Cpu)),
        "qipu_joseki_classic" => Some(("qipu_joseki_classic", ShelfGroup::Study, IconName::Bookmark)),
        "open_joseki_bundle" => Some(("open_joseki_bundle", ShelfGroup::Study, IconName::Bookmark)),
        "open_classroom_sgf" => Some(("open_classroom_sgf", ShelfGroup::Study, IconName::FileText)),
        "qipu_classroom_annotated" => {
            Some(("qipu_classroom_annotated", ShelfGroup::Study, IconName::FileText))
        }
        "gogameguru_weekly_420" => {
            Some(("gogameguru_weekly_420", ShelfGroup::Study, IconName::Sparkle))
        }
        "pd_kanzufu_and_xxqj" => {
            Some(("pd_kanzufu_and_xxqj", ShelfGroup::Study, IconName::Bookmark))
        }
        "schancel_goproblems_6k" => {
            Some(("schancel_goproblems_6k", ShelfGroup::Study, IconName::Bookmark))
        }
        "wildfox_cn_sgf_utf8" => Some(("wildfox_cn_sgf_utf8", ShelfGroup::Study, IconName::Globe)),
        "qipu_dojo_curated" => Some(("qipu_dojo_curated", ShelfGroup::Study, IconName::Award)),
        _ => None,
    };
    if let Some((slug, group, icon)) = builtin_pack {
        return CollectionDisplay {
            title: tr_ui(lang, &format!("shelf:pack:{slug}:title")),
            subtitle: tr_ui(lang, &format!("shelf:pack:{slug}:desc")),
            group,
            icon,
            accent_rgb: group.accent_rgb(),
        };
    }

    if is_builtin_coll_name(trimmed, "records:db_coll_fox") {
        return CollectionDisplay {
            title: tr_ui(lang, "records:db_coll_fox"),
            subtitle: tr_ui(lang, "shelf:desc_fox"),
            group: ShelfGroup::Personal,
            icon: IconName::Globe,
            accent_rgb: ShelfGroup::Personal.accent_rgb(),
        };
    }
    if is_builtin_coll_name(trimmed, "records:db_coll_local") {
        return CollectionDisplay {
            title: tr_ui(lang, "records:db_coll_local"),
            subtitle: tr_ui(lang, "shelf:desc_local"),
            group: ShelfGroup::Personal,
            icon: IconName::Save,
            accent_rgb: ShelfGroup::Personal.accent_rgb(),
        };
    }
    if is_builtin_coll_name(trimmed, "records:db_coll_migrated") {
        return CollectionDisplay {
            title: tr_ui(lang, "records:db_coll_migrated"),
            subtitle: tr_ui(lang, "shelf:desc_migrated"),
            group: ShelfGroup::Personal,
            icon: IconName::Archive,
            accent_rgb: ShelfGroup::Personal.accent_rgb(),
        };
    }

    let (kind_key, icon) = match kind {
        kata_db::CollectionKind::UserFolder => ("shelf:kind_user_folder", IconName::FolderOpen),
        kata_db::CollectionKind::Book => ("shelf:kind_book", IconName::FileText),
        kata_db::CollectionKind::Folder => ("shelf:kind_folder", IconName::FolderOpen),
        kata_db::CollectionKind::Tag => ("shelf:kind_tag", IconName::Bookmark),
    };
    CollectionDisplay {
        title: raw_name.to_string(),
        subtitle: tr_ui(lang, kind_key),
        group: ShelfGroup::Personal,
        icon,
        accent_rgb: ShelfGroup::Personal.accent_rgb(),
    }
}

fn db_collections_tab(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    lang: kata_core::Lang,
) {
    let t = ui.theme();
    let is_dark = ctrl.config.ui_state.dark_mode;
    let colls = &ctrl.records.db_collections;
    if colls.is_empty() {
        ui.container(
            Style::column()
                .w_fill()
                .min_h(220.0)
                .items_center()
                .justify_center()
                .gap(10)
                .bg(t.muted)
                .border(1, t.border)
                .rounded(t.radius_lg),
        )
        .children(|ui| {
            ui.container(
                Style::row()
                    .size(44, 44)
                    .items_center()
                    .justify_center()
                    .bg(t.accent.alpha(0.12))
                    .rounded(999),
            )
            .children(|ui| {
                ui.icon(IconName::FolderOpen).text_color(t.accent);
            });
            ui.text(tr_ui(lang, "records:empty")).text_sm().muted();
        });
        return;
    }

    let total_shelves = colls.len();
    let total_games: u64 = colls.iter().map(|c| c.game_count).sum();
    let active_coll = ctrl.records.db_filter_collection;
    let mut clear_active = false;

    // Top summary, filter input, and sort control bar.
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text(tr_format(
            lang,
            "shelf:summary",
            &[
                ("shelves", FmtArg::Int(total_shelves as i64)),
                ("games", FmtArg::Text(format_thousands(total_games))),
            ],
        ))
        .text_sm()
        .mono()
        .tabular_nums(true)
        .muted();
        ui.spacer();
        ui.text_input(&mut state.modals.records.shelf_filter)
            .w(170.0)
            .placeholder(tr_ui(lang, "shelf:filter_placeholder"));
        let mut sort_idx = usize::from(state.modals.records.shelf_sort_by_name);
        if ui.segmented(&mut sort_idx).small().children(|g| {
            g.item(0, tr_ui(lang, "shelf:sort_count"));
            g.item(1, tr_ui(lang, "shelf:sort_name"));
        }) {
            state.modals.records.shelf_sort_by_name = sort_idx == 1;
        }
        if active_coll.is_some()
            && ui
                .button(tr_ui(lang, "shelf:clear_filter"))
                .small()
                .ghost()
                .clicked()
        {
            clear_active = true;
        }
    });

    // Collection CRUD row: create new collection & manage currently active collection.
    let mut pending_create: Option<String> = None;
    let mut pending_rename: Option<(u32, String)> = None;
    let mut pending_delete: Option<u32> = None;
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        let create_sub = ui
            .text_input(&mut state.modals.records.new_coll_name)
            .w(150.0)
            .placeholder(crate::i18n::tr_bi(lang, "新建棋谱集名称", "New collection name"))
            .submitted();
        let create_clicked = ui
            .button(crate::i18n::tr_bi(lang, "新建", "Create"))
            .icon(IconName::Plus)
            .small()
            .clicked();
        if create_sub || create_clicked {
            let nm = state.modals.records.new_coll_name.trim().to_string();
            if !nm.is_empty() {
                state.modals.records.new_coll_name.clear();
                pending_create = Some(nm);
            }
        }
        if let Some(cid) = active_coll
            && let Some(cmeta) = colls.iter().find(|c| c.id == cid)
        {
            ui.spacer();
            if state.modals.records.renaming_coll_id == Some(cid) {
                let ren_sub = ui
                    .text_input(&mut state.modals.records.rename_coll_draft)
                    .w(130.0)
                    .submitted();
                let ren_ok = ui.button(tr_ui(lang, "confirm:proceed")).small().primary().clicked();
                if ren_sub || ren_ok {
                    let next_name = state.modals.records.rename_coll_draft.trim().to_string();
                    state.modals.records.renaming_coll_id = None;
                    if !next_name.is_empty() {
                        pending_rename = Some((cid, next_name));
                    }
                }
                if ui.button(tr_ui(lang, "cancel")).small().ghost().clicked() {
                    state.modals.records.renaming_coll_id = None;
                }
            } else {
                if ui
                    .button(crate::i18n::tr_bi(lang, "重命名", "Rename"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    state.modals.records.renaming_coll_id = Some(cid);
                    state.modals.records.rename_coll_draft = cmeta.name.clone();
                }
                if ui
                    .button(tr_ui(lang, "batch:export_zip"))
                    .icon(IconName::Download)
                    .small()
                    .ghost()
                    .clicked()
                {
                    state.file.db_export_coll_zip_request = Some((cid, cmeta.name.clone()));
                }
                if ui
                    .button(tr_ui(lang, "records:db_confirm_delete"))
                    .icon(IconName::Trash)
                    .small()
                    .variant(ButtonVariant::Danger)
                    .clicked()
                {
                    pending_delete = Some(cid);
                }
            }
        }
    });

    if let Some(nm) = pending_create {
        ctrl.dispatch(UserAction::CreateDbCollection(nm));
    }
    if let Some((cid, next_name)) = pending_rename {
        ctrl.dispatch(UserAction::RenameDbCollection { id: cid, name: next_name });
    }
    if let Some(cid) = pending_delete {
        ctrl.dispatch(UserAction::DeleteDbCollection(cid));
    }

    if clear_active {
        ctrl.records.db_filter_collection = None;
        ctrl.records.db_page = 0;
        ctrl.dispatch(UserAction::RefreshDb);
        return;
    }

    let colls = &ctrl.records.db_collections;

    let q = state.modals.records.shelf_filter.trim().to_lowercase();
    let sort_by_name = state.modals.records.shelf_sort_by_name;
    let mut entries: Vec<(u32, String, u64, CollectionDisplay)> = colls
        .iter()
        .filter_map(|c| {
            let disp = resolve_collection_display(&c.name, c.kind, lang);
            if !q.is_empty()
                && !disp.title.to_lowercase().contains(&q)
                && !disp.subtitle.to_lowercase().contains(&q)
                && !c.name.to_lowercase().contains(&q)
            {
                return None;
            }
            Some((c.id, c.name.clone(), c.game_count, disp))
        })
        .collect();

    if entries.is_empty() {
        ui.container(
            Style::column()
                .w_fill()
                .min_h(160.0)
                .items_center()
                .justify_center()
                .gap(6)
                .bg(t.muted)
                .border(1, t.border)
                .rounded(t.radius),
        )
        .children(|ui| {
            ui.text(tr_ui(lang, "shelf:empty_filter"))
                .text_sm()
                .muted();
        });
        return;
    }

    let mut picked: Option<u32> = None;
    let mut pending_toggle_colls: Vec<u32> = Vec::new();
    for group in ShelfGroup::ALL {
        let mut group_items: Vec<&(u32, String, u64, CollectionDisplay)> = entries
            .iter()
            .filter(|(_, _, _, d)| d.group == group)
            .collect();
        if group_items.is_empty() {
            continue;
        }
        if sort_by_name {
            group_items.sort_by(|a, b| a.3.title.cmp(&b.3.title).then_with(|| b.2.cmp(&a.2)));
        } else {
            group_items.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.3.title.cmp(&b.3.title)));
        }
        let g_games: u64 = group_items.iter().map(|it| it.2).sum();
        let group_color = cpui::Color::hex(group.accent_rgb());

        ui.column().w_fill().gap(5).children(|ui| {
            // Section header: 3px accent bar + title + muted summary count.
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.container(Style::row().w(3).h(13).bg(group_color).rounded(2))
                    .children(|_| {});
                ui.text(tr_ui(lang, group.header_key()))
                    .text_sm()
                    .font_semibold()
                    .text_color(t.foreground);
                ui.text(tr_format(
                    lang,
                    "shelf:group_meta",
                    &[
                        ("shelves", FmtArg::Int(group_items.len() as i64)),
                        ("games", FmtArg::Text(format_thousands(g_games))),
                    ],
                ))
                .text_size(11.5)
                .mono()
                .tabular_nums(true)
                .muted();
            });

            // Equal-width 2-column card grid (never put `.selectable()` inside clickable cards).
            ui.grid_cols(2).gap(8).w_fill().children(|ui| {
                for (cid, raw_name, count, disp) in group_items {
                    ui.key(format!("coll-{cid}"), |ui| {
                        let active = active_coll == Some(*cid);
                        let cat_col = cpui::Color::hex(disp.accent_rgb);
                        let card_bg = if active {
                            cat_col.alpha(if is_dark { 0.20 } else { 0.10 })
                        } else {
                            t.surface
                        };
                        let hover_bg = cat_col.alpha(if is_dark { 0.12 } else { 0.05 });
                        let border_col = if active { cat_col } else { t.border };
                        let border_w = if active { 1.5 } else { 1.0 };
                        let pill_bg = if active { cat_col } else { t.muted };
                        let pill_fg = if active {
                            cpui::Color::hex(0xFFFFFF)
                        } else {
                            t.muted_foreground
                        };
                        let count_text = tr_format(
                            lang,
                            "shelf:games_unit",
                            &[("n", FmtArg::Text(format_thousands(*count)))],
                        );
                        let card = ui
                            .container(
                                Style::column()
                                    .w_fill()
                                    .px(11)
                                    .py(7)
                                    .gap(2)
                                    .bg(card_bg)
                                    .border(border_w, border_col)
                                    .rounded(t.radius),
                            )
                            .hover(|s| s.border(1, cat_col.alpha(0.75)).bg(hover_bg))
                            .active(|s| s.bg(t.muted));
                        let mut picked_coll_toggle: Option<u32> = None;
                        let is_coll_sel = ctrl.records.selected_db_collection_ids.contains(cid);
                        let (_, resp) = card.children_with_response(|ui| {
                            ui.row().w_fill().gap(9).items_center().children(|ui| {
                                ui.key(format!("coll-sel-{cid}"), |ui| {
                                    let mut chk = is_coll_sel;
                                    ui.checkbox(&mut chk, "");
                                    if chk != is_coll_sel {
                                        picked_coll_toggle = Some(*cid);
                                    }
                                });
                                ui.container(
                                    Style::row()
                                        .size(30, 30)
                                        .items_center()
                                        .justify_center()
                                        .bg(cat_col.alpha(0.14))
                                        .rounded(7),
                                )
                                .children(|ui| {
                                    ui.icon(disp.icon).text_color(cat_col);
                                });
                                ui.column().w_fill().gap(2).children(|ui| {
                                    ui.text(disp.title.clone())
                                        .text_sm()
                                        .font_semibold()
                                        .text_color(t.foreground)
                                        .truncate();
                                    ui.text(disp.subtitle.clone())
                                        .text_size(11.0)
                                        .muted()
                                        .truncate();
                                });
                                ui.container(
                                    Style::row()
                                        .px(8)
                                        .py(3)
                                        .bg(pill_bg)
                                        .rounded(999),
                                )
                                .children(|ui| {
                                    ui.text(count_text.clone())
                                        .text_size(11.0)
                                        .mono()
                                        .tabular_nums(true)
                                        .font_semibold()
                                        .text_color(pill_fg);
                                });
                            });
                        });
                        let tooltip_text = if disp.title != *raw_name {
                            format!(
                                "{}\n{}\n{} · {raw_name}",
                                disp.title, disp.subtitle, count_text
                            )
                        } else {
                            format!("{}\n{}\n{}", disp.title, disp.subtitle, count_text)
                        };
                        ui.tooltip(&resp, tooltip_text);
                        if resp.hovered() {
                            ui.set_cursor(cpui::CursorIcon::Pointer);
                        }
                        if let Some(tcid) = picked_coll_toggle {
                            pending_toggle_colls.push(tcid);
                        } else if resp.clicked() {
                            picked = Some(*cid);
                        }
                    });
                }
            });
        });
    }
    entries.clear();

    for tcid in pending_toggle_colls {
        ctrl.dispatch(UserAction::ToggleDbCollectionSelection(tcid));
    }

    let cs_n = ctrl.records.selected_db_collection_ids.len();
    ui.flow().w_fill().gap(4).items_center().children(|ui| {
        ui.text(tr_format(
            lang,
            "batch:selected_collections",
            &[("count", FmtArg::Int(cs_n as i64))],
        ))
        .text_size(11.5)
        .mono()
        .muted();
        if ui.button(tr_ui(lang, "batch:select_all")).small().ghost().clicked() {
            for c in &ctrl.records.db_collections {
                ctrl.records.selected_db_collection_ids.insert(c.id);
            }
        }
        if cs_n > 0 && ui.button(tr_ui(lang, "batch:clear")).small().ghost().clicked() {
            ctrl.dispatch(UserAction::ClearDbCollectionSelection);
        }
        ui.spacer();
        if ui
            .button(tr_format(
                lang,
                "batch:export_zip_n",
                &[("count", FmtArg::Int(cs_n as i64))],
            ))
            .icon(IconName::Download)
            .small()
            .variant(if cs_n > 0 { ButtonVariant::Primary } else { ButtonVariant::Secondary })
            .disabled(cs_n == 0)
            .clicked()
        {
            let cids: Vec<u32> = ctrl.records.selected_db_collection_ids.iter().copied().collect();
            state.file.batch_export_zip_request = Some((
                crate::app::BatchExportKind::DbCollections(cids),
                format!("lanke_collections_{cs_n}.zip"),
            ));
        }
        if ui
            .button(tr_ui(lang, "batch:export_folder"))
            .icon(IconName::FolderOpen)
            .small()
            .disabled(cs_n == 0)
            .clicked()
        {
            let cids: Vec<u32> = ctrl.records.selected_db_collection_ids.iter().copied().collect();
            state.file.batch_export_dir_request = Some(crate::app::BatchExportKind::DbCollections(cids));
        }
    });

    if let Some(cid) = picked {
        ctrl.records.db_filter_collection = Some(cid);
        ctrl.records.db_page = 0;
        state.modals.records.tab = 0;
        state.modals.records.selected_library = None;
        ctrl.dispatch(UserAction::RefreshDb);
    }
}

fn db_players_tab(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    lang: kata_core::Lang,
    flex_table: bool,
) {
    let t = ui.theme();
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        let prev = state.modals.records.player_search.clone();
        let submitted = ui
            .text_input(&mut state.modals.records.player_search)
            .w_fill()
            .placeholder(tr_ui(lang, "records:db_player_search"))
            .submitted();
        if state.modals.records.player_search != prev {
            state.modals.records.player_search_dirty_since = Some(std::time::Instant::now());
            state.modals.records.selected_player_row = None;
        }
        let search_btn = ui
            .button("")
            .icon(IconName::Search)
            .small()
            .ghost()
            .tooltip(tr_ui(lang, "records:search_tip"))
            .clicked();
        let elapsed = state
            .modals
            .records
            .player_search_dirty_since
            .is_some_and(|t0| t0.elapsed() >= std::time::Duration::from_millis(250));
        if submitted || search_btn || elapsed {
            state.modals.records.player_search_dirty_since = None;
            ctrl.records.db_player_query = state.modals.records.player_search.clone();
            ctrl.records.db_player_page = 0;
            ctrl.dispatch(UserAction::RefreshDbPlayers);
        }
        if ctrl.records.db_compare_player.is_some()
            && ui
                .button(tr_ui(lang, "records:db_player_clear_compare"))
                .small()
                .ghost()
                .clicked()
        {
            ctrl.dispatch(UserAction::CompareDbPlayer(None));
        }
    });

    // Directory filters: Region, Min Games, Sort.
    let mut dir_filter_changed = false;
    ui.flow().w_fill().gap(4).items_center().children(|ui| {
        for (code, lbl_opt) in [
            ("", Some(tr_ui(lang, "records:player_region_all"))),
            ("CN", None),
            ("JP", None),
            ("KR", None),
            ("TW", None),
            ("AI", None),
            ("OTHER", Some(tr_ui(lang, "records:player_region_other"))),
        ] {
            let lbl = lbl_opt.unwrap_or_else(|| code.to_string());
            let active = ctrl.records.db_player_region == code;
            if ui
                .button(lbl)
                .small()
                .variant(if active {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Ghost
                })
                .tooltip(tr_ui(lang, "records:player_region_tip"))
                .clicked()
                && !active
            {
                ctrl.records.db_player_region = code.to_string();
                dir_filter_changed = true;
            }
        }
        ui.spacer();
        for (min_g, lbl) in [
            (0u32, tr_ui(lang, "records:player_min_all")),
            (10, "≥10".into()),
            (50, "≥50".into()),
            (200, "≥200".into()),
        ] {
            let active = ctrl.records.db_player_min_games == min_g;
            if ui
                .button(lbl)
                .small()
                .variant(if active {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Ghost
                })
                .tooltip(tr_ui(lang, "records:player_min_tip"))
                .clicked()
                && !active
            {
                ctrl.records.db_player_min_games = min_g;
                dir_filter_changed = true;
            }
        }
        let mut sort_idx = match ctrl.records.db_player_sort {
            kata_db::PlayerSort::GamesDesc => 0usize,
            kata_db::PlayerSort::NameAsc => 1,
        };
        if ui.segmented(&mut sort_idx).small().children(|g| {
            g.item(0, tr_ui(lang, "records:player_sort_games"));
            g.item(1, tr_ui(lang, "records:player_sort_name"));
        }) {
            ctrl.records.db_player_sort = if sort_idx == 1 {
                kata_db::PlayerSort::NameAsc
            } else {
                kata_db::PlayerSort::GamesDesc
            };
            dir_filter_changed = true;
        }
    });
    if dir_filter_changed {
        ctrl.records.db_player_page = 0;
        state.modals.records.selected_player_row = None;
        ctrl.dispatch(UserAction::RefreshDbPlayers);
    }

    // Style filters (Color, Era) + one-click Welford baseline calibration.
    ui.flow().w_fill().gap(6).items_center().children(|ui| {
        let mut color_idx = match ctrl.records.db_player_filter_white {
            Some(false) => 1usize,
            Some(true) => 2,
            None => 0,
        };
        if ui.segmented(&mut color_idx).small().children(|g| {
            g.item(0, tr_ui(lang, "style:filter_all"));
            g.item(1, tr_ui(lang, "style:filter_black"));
            g.item(2, tr_ui(lang, "style:filter_white"));
        }) {
            let next_w = match color_idx {
                1 => Some(false),
                2 => Some(true),
                _ => None,
            };
            ctrl.dispatch(UserAction::SetDbPlayerStyleFilters {
                filter_white: next_w,
                era: ctrl.records.db_player_era,
                std19_only: ctrl.records.db_player_std19_only,
            });
        }
        let mut era_idx = usize::from(ctrl.records.db_player_era);
        if ui.segmented(&mut era_idx).small().children(|g| {
            g.item(0, tr_ui(lang, "style:era_all"));
            g.item(1, tr_ui(lang, "style:era_2020"));
            g.item(2, tr_ui(lang, "style:era_2010s"));
            g.item(3, tr_ui(lang, "style:era_2000s"));
            g.item(4, tr_ui(lang, "style:era_pre2000"));
        }) {
            ctrl.dispatch(UserAction::SetDbPlayerStyleFilters {
                filter_white: ctrl.records.db_player_filter_white,
                era: era_idx as u8,
                std19_only: ctrl.records.db_player_std19_only,
            });
        }
        let mut std19 = ctrl.records.db_player_std19_only;
        ui.switch(&mut std19, crate::i18n::tr_bi(lang, "仅19路", "19×19"));
        if std19 != ctrl.records.db_player_std19_only {
            ctrl.dispatch(UserAction::SetDbPlayerStyleFilters {
                filter_white: ctrl.records.db_player_filter_white,
                era: ctrl.records.db_player_era,
                std19_only: std19,
            });
        }
        ui.spacer();
        if ui
            .button(tr_ui(lang, "style:calibrate_btn"))
            .icon(IconName::Refresh)
            .small()
            .ghost()
            .tooltip(tr_ui(lang, "style:calibrate_tip"))
            .clicked()
        {
            ctrl.dispatch(UserAction::CalibrateDbStyleBaseline);
        }
    });

    let players = &ctrl.records.db_players;
    let sel_pid = ctrl.records.db_selected_player;
    let cmp_pid = ctrl.records.db_compare_player;
    let mut pending_select: Option<u32> = None;
    let mut pending_compare: Option<u32> = None;
    let mut pending_filter: Option<u32> = None;

    if players.is_empty() {
        let empty_style = if flex_table {
            Style::column().w_fill().h_fill().min_h(160.0)
        } else {
            Style::column().w_fill().h(140)
        };
        ui.container(
            empty_style
                .items_center()
                .justify_center()
                .gap(6)
                .bg(t.muted)
                .border(1, t.border)
                .rounded(t.radius),
        )
        .children(|ui| {
            ui.text(tr_ui(lang, "records:empty")).text_sm().muted();
        });
    } else {
        let col_name = tr_ui(lang, "records:db_tab_players");
        let col_country = tr_ui(lang, "records:db_col_country");
        let col_games = tr_ui(lang, "records:db_col_games");
        let col_ops = tr_ui(lang, "records:col_ops");
        let cmp_lbl = tr_ui(lang, "records:db_player_compare");
        let games_lbl = tr_ui(lang, "records:db_player_filter_games");
        let columns = [
            TableColumn::new(&col_name),
            TableColumn::new(&col_country).w(72.0),
            TableColumn::new(&col_games).w(60.0),
            TableColumn::new(&col_ops).w(170.0),
        ];
        let row_h = 34.0;
        let (_, win_h) = ui.window_size();
        let mut selected = state
            .modals
            .records
            .selected_player_row
            .filter(|&i| i < players.len());
        let tbl = ui
            .table(&columns, players.len())
            .row_height(row_h)
            .selected(&mut selected);
        let tbl = if flex_table && ctrl.records.db_selected_player.is_none() {
            tbl.h_fill()
        } else if flex_table {
            // Keep the table in the exact same parent `ui.column()` container
            // when a player detail card opens so `ui.table` never changes `Id`
            // mid-double-click.
            let table_h = adaptive_table_h(
                players.len(),
                row_h,
                (win_h * 0.25).clamp(150.0, 220.0),
                140.0,
            );
            tbl.h(table_h)
        } else {
            let avail_h = if ctrl.records.db_selected_player.is_none() {
                (win_h - 520.0).clamp(180.0, 340.0)
            } else {
                (win_h * 0.25).clamp(160.0, 260.0)
            };
            let table_h = adaptive_table_h(players.len(), row_h, avail_h, 150.0);
            tbl.h(table_h)
        };
        let table_resp = tbl
            .show(|row, idx| {
                let entry = &players[idx];
                let pid = entry.entity.player_id;
                let is_sel = sel_pid == Some(pid);
                let is_cmp = cmp_pid == Some(pid);
                row.cell(|ui| {
                    ui.key(format!("pl-name-{pid}"), |ui| {
                        let lbl = ui.text(entry.entity.resolve_name(lang)).text_sm().truncate();
                        if is_sel {
                            lbl.text_color(t.accent).font_semibold();
                        }
                    });
                });
                row.text(if entry.entity.country.is_empty() {
                    "-"
                } else {
                    entry.entity.country.as_str()
                })
                .text_sm()
                .mono()
                .muted();
                row.text(entry.game_count.to_string()).text_sm().mono();
                row.cell(|ui| {
                    ui.key(format!("pl-op-{pid}"), |ui| {
                        ui.row().gap(4).items_center().children(|ui| {
                            let cbtn = ui
                                .button(&cmp_lbl)
                                .small()
                                .tooltip(tr_ui(lang, "records:player_compare_tip"));
                            let c_clicked = if is_cmp {
                                cbtn.primary().clicked()
                            } else {
                                cbtn.ghost().clicked()
                            };
                            if c_clicked {
                                pending_compare = Some(pid);
                            }
                            if ui
                                .button(&games_lbl)
                                .small()
                                .ghost()
                                .tooltip(tr_ui(lang, "records:player_games_tip"))
                                .clicked()
                            {
                                pending_filter = Some(pid);
                            }
                        });
                    });
                });
            });
        state.modals.records.selected_player_row = selected;
        if pending_compare.is_none() && pending_filter.is_none() {
            if let Some(idx) = table_resp.activated()
                && let Some(entry) = players.get(idx)
            {
                pending_filter = Some(entry.entity.player_id);
            } else if let Some(idx) = selected
                && let Some(entry) = players.get(idx)
                && sel_pid != Some(entry.entity.player_id)
            {
                pending_select = Some(entry.entity.player_id);
            }
        }
    }

    if let Some(pid) = pending_select {
        state.modals.records.selected_player_recent_row = None;
        ctrl.dispatch(UserAction::SelectDbPlayer(Some(pid)));
    }
    if let Some(pid) = pending_compare {
        let next = if cmp_pid == Some(pid) { None } else { Some(pid) };
        ctrl.dispatch(UserAction::CompareDbPlayer(next));
    }
    if let Some(pid) = pending_filter {
        state.modals.records.search.clear();
        state.modals.records.search_dirty_since = None;
        state.modals.records.tab = 0;
        state.modals.records.selected_library = None;
        ctrl.dispatch(UserAction::FilterDbByPlayer(Some(pid)));
    }

    let (pl_new_page, pl_new_size) = render_pagination_bar(
        ui,
        lang,
        PagerSpec {
            page: ctrl.records.db_player_page,
            page_size: ctrl.records.db_player_page_size,
            total: ctrl.records.db_player_total_matching,
            capped: false,
            show_size_pills: true,
            key_prefix: "db-players",
        },
    );
    if let Some(sz) = pl_new_size {
        ctrl.records.db_player_page_size = sz;
        ctrl.records.db_player_page = 0;
        state.modals.records.selected_player_row = None;
        ctrl.dispatch(UserAction::RefreshDbPlayers);
    } else if let Some(p) = pl_new_page {
        ctrl.records.db_player_page = p;
        state.modals.records.selected_player_row = None;
        ctrl.dispatch(UserAction::RefreshDbPlayers);
    }

    // Selected player 6-axis style radar card + alias binding.
    if ctrl.records.db_selected_profile.is_some() {
        let total_player_games = ctrl
            .records
            .db_selected_profile
            .as_ref()
            .map(|prof| {
                ctrl.records
                    .db_players
                    .iter()
                    .find(|e| e.entity.player_id == prof.player_id)
                    .map(|e| e.game_count)
                    .unwrap_or_else(|| u64::from(prof.games_scanned))
            })
            .unwrap_or(0);
        if flex_table {
            ui.scroll().w_fill().h_fill().gap(8).children(|ui| {
                db_selected_player_card(ui, ctrl, state, lang, total_player_games);
            });
        } else {
            db_selected_player_card(ui, ctrl, state, lang, total_player_games);
        }
    }
}

fn db_selected_player_card(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    lang: kata_core::Lang,
    total_player_games: u64,
) {
        let Some(prof) = ctrl.records.db_selected_profile.clone() else {
            return;
        };
        let prof = &prof;
        let t = ui.theme();
        let name = ctrl
            .records
            .db
            .as_ref()
            .and_then(|db| db.get_player(prof.player_id))
            .map(|e| e.resolve_name(lang).to_string())
            .unwrap_or_else(|| format!("#{}", prof.player_id));
        let cmp_name = ctrl.records.db_compare_player.and_then(|cid| {
            ctrl.records
                .db
                .as_ref()
                .and_then(|db| db.get_player(cid))
                .map(|e| e.resolve_name(lang).to_string())
        });
        // Frozen design-contract axis order: territory, aggression, sharpness, modern, flexibility, ko.
        let primary_vals = [
            prof.territory,
            prof.aggression,
            prof.sharpness.unwrap_or(50.0),
            prof.modern_opening,
            prof.flexibility,
            prof.ko_tenacity,
        ];
        let cmp_profile = ctrl.records.db_compare_profile.as_ref();
        let cmp_vals = cmp_profile.map(|c| {
            [
                c.territory,
                c.aggression,
                c.sharpness.unwrap_or(50.0),
                c.modern_opening,
                c.flexibility,
                c.ko_tenacity,
            ]
        });
        let sim_text = cmp_profile.map(|c| {
            let mut sum_diff = 0.0_f32;
            let mut axes = 0usize;
            let both_sharp = prof.sharpness.is_some() && c.sharpness.is_some();
            for (i, (a, b)) in primary_vals
                .iter()
                .zip([
                    c.territory,
                    c.aggression,
                    c.sharpness.unwrap_or(50.0),
                    c.modern_opening,
                    c.flexibility,
                    c.ko_tenacity,
                ])
                .enumerate()
            {
                if i == super::style_radar::AXIS_SHARPNESS && !both_sharp {
                    continue;
                }
                sum_diff += (a - b).abs();
                axes += 1;
            }
            let pct = if axes > 0 {
                (100.0 - sum_diff / axes as f32).clamp(0.0, 100.0).round() as i64
            } else {
                100
            };
            tr_format(
                lang,
                "style:compare_similarity",
                &[
                    ("pct", FmtArg::Int(pct)),
                    ("axes", FmtArg::Int(axes as i64)),
                ],
            )
        });
        let labels = [
            tr_ui(lang, "style:axis_territory"),
            tr_ui(lang, "style:axis_aggression"),
            tr_ui(lang, "style:axis_sharpness"),
            tr_ui(lang, "style:axis_modern"),
            tr_ui(lang, "style:axis_flexibility"),
            tr_ui(lang, "style:axis_ko"),
        ];
        let summary = tr_format(
            lang,
            "style:games_summary",
            &[
                ("games", FmtArg::Int(i64::from(prof.games_scanned))),
                ("valid", FmtArg::Int(i64::from(prof.valid_games))),
                ("w", FmtArg::Int(i64::from(prof.wins))),
                ("l", FmtArg::Int(i64::from(prof.losses))),
                ("d", FmtArg::Int(i64::from(prof.draws))),
            ],
        );

        let view_games_lbl = tr_format(
            lang,
            "records:db_player_view_games",
            &[("n", FmtArg::Int(total_player_games as i64))],
        );
        let mut pending_view_all: Option<u32> = None;
        let mut pending_open_recent: Option<(u64, u16)> = None;

        ui.container(
            Style::column()
                .w_fill()
                .p(10)
                .gap(8)
                .bg(t.muted)
                .border(1, t.border)
                .rounded(t.radius),
        )
        .children(|ui| {
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                let header = match cmp_name {
                    Some(cn) => tr_format(
                        lang,
                        "style:radar_title_vs",
                        &[
                            ("a", FmtArg::Text(name.clone())),
                            ("b", FmtArg::Text(cn)),
                        ],
                    ),
                    None => format!("{} — {name}", tr_ui(lang, "style:radar_title")),
                };
                ui.text(header).selectable().text_sm().font_semibold().truncate();
                ui.spacer();
                if ui
                    .button(tr_ui(lang, "records:player_collapse_detail"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    state.modals.records.selected_player_row = None;
                    ctrl.dispatch(UserAction::SelectDbPlayer(None));
                }
                if ui.button(&view_games_lbl).small().primary().clicked() {
                    pending_view_all = Some(prof.player_id);
                }
                if ctrl.records.l2_backfill.active {
                    ui.spinner();
                    let run_lbl = tr_format(
                        lang,
                        "style:l2_backfill_running",
                        &[
                            (
                                "done",
                                FmtArg::Int(ctrl.records.l2_backfill.completed_games as i64),
                            ),
                            (
                                "total",
                                FmtArg::Int(ctrl.records.l2_backfill.total_games as i64),
                            ),
                        ],
                    );
                    ui.text(run_lbl).text_sm().mono().muted();
                    if ui
                        .button(tr_ui(lang, "style:l2_backfill_stop"))
                        .small()
                        .ghost()
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::StopDbL2Backfill);
                    }
                } else {
                    if prof.sharpness.is_none() {
                        badge_pill(ui, &tr_ui(lang, "style:l2_pending"), t.warning, t.foreground);
                    }
                    let batch_val = if state.modals.records.l2_backfill_batch == 0 {
                        20
                    } else {
                        state.modals.records.l2_backfill_batch
                    };
                    let visits_val = if state.modals.records.l2_backfill_visits == 0 {
                        50
                    } else {
                        state.modals.records.l2_backfill_visits
                    };
                    let mut b_idx = match batch_val {
                        5 => 0,
                        50 => 2,
                        100 => 3,
                        _ => 1,
                    };
                    if ui.segmented(&mut b_idx).small().children(|g| {
                        g.item(0, "5");
                        g.item(1, "20");
                        g.item(2, "50");
                        g.item(3, "100");
                    }) {
                        state.modals.records.l2_backfill_batch = match b_idx {
                            0 => 5,
                            2 => 50,
                            3 => 100,
                            _ => 20,
                        };
                    }
                    let mut v_idx = match visits_val {
                        100 => 1,
                        200 => 2,
                        400 => 3,
                        _ => 0,
                    };
                    if ui.segmented(&mut v_idx).small().children(|g| {
                        g.item(0, "50v");
                        g.item(1, "100v");
                        g.item(2, "200v");
                        g.item(3, "400v");
                    }) {
                        state.modals.records.l2_backfill_visits = match v_idx {
                            1 => 100,
                            2 => 200,
                            3 => 400,
                            _ => 50,
                        };
                    }
                    let eff_batch = if state.modals.records.l2_backfill_batch == 0 {
                        20
                    } else {
                        state.modals.records.l2_backfill_batch
                    };
                    let eff_visits = if state.modals.records.l2_backfill_visits == 0 {
                        50
                    } else {
                        state.modals.records.l2_backfill_visits
                    };
                    let bf_lbl = tr_format(
                        lang,
                        "style:l2_backfill_btn",
                        &[("n", FmtArg::Int(eff_batch as i64))],
                    );
                    if ui.button(bf_lbl).small().ghost().clicked() {
                        ctrl.dispatch(UserAction::StartDbL2Backfill {
                            player_id: Some(prof.player_id),
                            limit: eff_batch,
                            visits: eff_visits,
                        });
                    }
                }
            });
            ui.row().w_fill().gap(12).items_center().children(|ui| {
                super::style_radar::paint_style_radar_hexagon(
                    ui,
                    labels,
                    primary_vals,
                    cmp_vals,
                    t.accent,
                    t.warning,
                    t.muted_foreground.alpha(0.45),
                    t.foreground,
                    t.muted,
                    prof.sharpness.is_none(),
                );
                ui.column().w_fill().gap(6).children(|ui| {
                    ui.text(summary).selectable().text_sm().mono();
                    if let Some(st) = sim_text {
                        ui.text(st).selectable().text_sm().muted();
                    }
                    if !prof.tags.is_empty() {
                        ui.flow().w_fill().gap(4).children(|ui| {
                            for tag in &prof.tags {
                                ui.key(format!("style-tag-{tag:?}"), |ui| {
                                    badge_pill(
                                        ui,
                                        &tr_ui(lang, tag.i18n_key()),
                                        t.accent,
                                        t.foreground,
                                    );
                                });
                            }
                        });
                    } else if prof.valid_games < 5 {
                        ui.text(tr_ui(lang, "style:low_confidence"))
                            .selectable()
                            .text_sm()
                            .muted();
                    }
                    if let Some(ent) = ctrl
                        .records
                        .db_players
                        .iter()
                        .find(|e| e.entity.player_id == prof.player_id)
                        .map(|e| e.entity.custom_aliases.clone())
                        && !ent.is_empty()
                    {
                        let mut remove_alias: Option<String> = None;
                        ui.flow().w_fill().gap(4).items_center().children(|ui| {
                            for alias in &ent {
                                ui.key(format!("rm-alias-{}-{alias}", prof.player_id), |ui| {
                                    if ui
                                        .button(format!("{alias} ×"))
                                        .small()
                                        .ghost()
                                        .tooltip(crate::i18n::tr_bi(
                                            lang,
                                            "点击移除自定义别名",
                                            "Click to remove custom alias",
                                        ))
                                        .clicked()
                                    {
                                        remove_alias = Some(alias.clone());
                                    }
                                });
                            }
                        });
                        if let Some(alias) = remove_alias {
                            ctrl.dispatch(UserAction::RemoveDbPlayerAlias {
                                player_id: prof.player_id,
                                alias,
                            });
                        }
                    }
                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                        let bind_sub = ui
                            .text_input(&mut state.modals.records.bind_alias_draft)
                            .w_fill()
                            .placeholder(tr_ui(lang, "records:db_bind_alias_hint"))
                            .submitted();
                        let bind_clicked = ui
                            .button(tr_ui(lang, "records:db_bind_alias"))
                            .small()
                            .primary()
                            .clicked();
                        if bind_sub || bind_clicked {
                            let alias = state.modals.records.bind_alias_draft.trim().to_string();
                            if !alias.is_empty() {
                                state.modals.records.bind_alias_draft.clear();
                                ctrl.dispatch(UserAction::BindDbPlayerAlias {
                                    alias,
                                    player_id: prof.player_id,
                                });
                            }
                        }
                    });
                });
            });

            // Phase 5: L2 3-stage ACPL strip (shown once KataGo data exists).
            if prof.opening_acpl.is_some()
                || prof.middlegame_acpl.is_some()
                || prof.endgame_acpl.is_some()
            {
                let fmt_acpl = |v: Option<f32>| {
                    v.map_or("-".to_string(), |x| format!("{x:.2}"))
                };
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.text(tr_ui(lang, "style:acpl_title"))
                        .text_sm()
                        .font_semibold();
                    ui.text(format!(
                        "{}: {} · {}: {} · {}: {}",
                        tr_ui(lang, "style:acpl_open"),
                        fmt_acpl(prof.opening_acpl),
                        tr_ui(lang, "style:acpl_mid"),
                        fmt_acpl(prof.middlegame_acpl),
                        tr_ui(lang, "style:acpl_end"),
                        fmt_acpl(prof.endgame_acpl),
                    ))
                    .selectable()
                    .text_sm()
                    .mono();
                });
            }

            // Phase 6: Deep L2 stats (AI top-1 match, estimated rank band, comeback/blown, solidity).
            if let Some(l2) = ctrl.records.db_player_l2_deep.as_ref()
                && l2.ai_games > 0
            {
                ui.flow().w_fill().gap(8).items_center().children(|ui| {
                    if let Some(top1) = l2.top1_match_rate {
                        ui.text(format!(
                            "{} {:.0}%",
                            tr_ui(lang, "style:l2_top1"),
                            top1 * 100.0
                        ))
                        .selectable()
                        .text_sm()
                        .mono()
                        .muted();
                    }
                    if let Some(rank) = l2.estimated_rank_band.as_deref() {
                        ui.text(format!("{} {rank}", tr_ui(lang, "style:l2_est_rank")))
                            .selectable()
                            .text_sm()
                            .mono()
                            .muted();
                    }
                    if l2.deep_deficit_games > 0 || l2.big_lead_games > 0 {
                        ui.text(format!(
                            "{} {}/{}",
                            tr_ui(lang, "style:l2_comeback"),
                            l2.comeback_wins,
                            l2.blown_leads
                        ))
                        .selectable()
                        .text_sm()
                        .mono()
                        .muted();
                    }
                    if let Some(sol) = l2.territory_solidity {
                        ui.text(format!(
                            "{} {sol:.0}%",
                            tr_ui(lang, "style:l2_solidity")
                        ))
                        .selectable()
                        .text_sm()
                        .mono()
                        .muted();
                    }
                });
            }

            // Phase 5: Game-length & win-method profile strip.
            if let Some(gs) = ctrl.records.db_player_game_stats.as_ref()
                && gs.games > 0
            {
                ui.flow().w_fill().gap(8).items_center().children(|ui| {
                    ui.text(format!(
                        "{} {}/{}",
                        tr_ui(lang, "style:profile_resign"),
                        gs.resign_wins,
                        gs.resign_losses
                    ))
                    .selectable()
                    .text_sm()
                    .mono()
                    .muted();
                    ui.text(format!(
                        "{} {}/{}",
                        tr_ui(lang, "style:profile_counted"),
                        gs.counted_wins,
                        gs.counted_losses
                    ))
                    .selectable()
                    .text_sm()
                    .mono()
                    .muted();
                    ui.text(format!(
                        "{} {}/{}",
                        tr_ui(lang, "style:profile_close"),
                        gs.close_wins,
                        gs.close_losses
                    ))
                    .selectable()
                    .text_sm()
                    .mono()
                    .muted();
                    if gs.avg_moves > 0.0 {
                        ui.text(format!(
                            "{} {:.0}",
                            tr_ui(lang, "style:profile_avg_moves"),
                            gs.avg_moves
                        ))
                        .selectable()
                        .text_sm()
                        .mono()
                        .muted();
                    }
                });
            }

            // Phase 5: Head-to-Head matchup card when comparing two players.
            if let Some(h2h) = ctrl.records.db_player_h2h.as_ref()
                && h2h.total_games > 0
            {
                let rec_str = tr_format(
                    lang,
                    "style:h2h_record",
                    &[
                        ("a", FmtArg::Int(i64::from(h2h.a_wins))),
                        ("b", FmtArg::Int(i64::from(h2h.b_wins))),
                        ("d", FmtArg::Int(i64::from(h2h.draws))),
                    ],
                );
                let split_str = tr_format(
                    lang,
                    "style:h2h_splits",
                    &[
                        ("bw", FmtArg::Int(i64::from(h2h.a_as_black_wins))),
                        ("bl", FmtArg::Int(i64::from(h2h.a_as_black_losses))),
                        ("ww", FmtArg::Int(i64::from(h2h.a_as_white_wins))),
                        ("wl", FmtArg::Int(i64::from(h2h.a_as_white_losses))),
                    ],
                );
                ui.container(
                    Style::column()
                        .w_fill()
                        .p(8)
                        .gap(4)
                        .bg(t.surface)
                        .border(1, t.border)
                        .rounded(t.radius_sm),
                )
                .children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text(tr_ui(lang, "style:h2h_title"))
                            .text_sm()
                            .font_semibold();
                        badge_pill(ui, &rec_str, t.accent, t.foreground);
                        ui.text(split_str).selectable().text_sm().mono().muted();
                        ui.spacer();
                        // Recent form pills (latest first).
                        ui.row().gap(2).items_center().children(|ui| {
                            for (i, &(_, _, res)) in h2h.recent_results.iter().take(10).enumerate() {
                                let (ch, col) = match res {
                                    1 => ("W", t.success),
                                    -1 => ("L", t.danger),
                                    0 => ("D", t.muted_foreground),
                                    _ => ("?", t.muted_foreground),
                                };
                                ui.key(format!("h2h-r-{i}"), |ui| {
                                    table_badge_pill(ui, ch, col, t.foreground);
                                });
                            }
                        });
                    });
                });
            }

            // Phase 5: Top 5 openings with click-to-jump into Tab 0 filtered by player + opening.
            if !ctrl.records.db_player_openings.is_empty() {
                let mut jump_opening: Option<u16> = None;
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.text(tr_ui(lang, "style:openings_title"))
                        .text_sm()
                        .font_semibold();
                    ui.flow().w_fill().gap(4).items_center().children(|ui| {
                        for st in ctrl.records.db_player_openings.iter().take(5) {
                            let label = kata_db::opening_i18n_key(st.opening_code)
                                .map(|k| tr_ui(lang, k))
                                .unwrap_or_else(|| format!("#{}", st.opening_code));
                            let decided = st.wins + st.losses;
                            let btn_lbl = if decided > 0 {
                                let wr = ((st.wins as f32 / decided as f32) * 100.0).round() as i32;
                                format!("{label} {} ({wr}%)", st.games)
                            } else {
                                format!("{label} {} (—)", st.games)
                            };
                            ui.key(format!("op-chip-{}", st.opening_code), |ui| {
                                if ui.button(btn_lbl).small().ghost().clicked() {
                                    jump_opening = Some(st.opening_code);
                                }
                            });
                        }
                    });
                });
                if let Some(op_code) = jump_opening {
                    state.modals.records.search.clear();
                    state.modals.records.search_dirty_since = None;
                    state.modals.records.tab = 0;
                    state.modals.records.selected_library = None;
                    ctrl.records.db_filter_collection = None;
                    ctrl.records.db_query_text.clear();
                    ctrl.records.db_filter_player = Some(prof.player_id);
                    ctrl.dispatch(UserAction::SetDbFilterOpening(Some(op_code)));
                }
            }

            // Phase 5: Career trend sparkline (requires >= 2 era buckets).
            if ctrl.records.db_player_trend.len() >= 2 {
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text(tr_ui(lang, "style:trend_title"))
                            .text_sm()
                            .font_semibold();
                        ui.text(format!("■ {}", tr_ui(lang, "stats:winrate")))
                            .text_size(10.0)
                            .text_color(t.accent);
                        ui.text(format!("■ {}", tr_ui(lang, "style:axis_modern")))
                            .text_size(10.0)
                            .text_color(t.warning);
                        ui.text(format!("■ {}", tr_ui(lang, "style:axis_aggression")))
                            .text_size(10.0)
                            .text_color(t.danger);
                    });
                    super::style_radar::paint_career_trend_chart(
                        ui,
                        ctrl.records.db_player_trend.clone(),
                        t.accent,
                        t.warning,
                        t.danger,
                        t.muted_foreground.alpha(0.45),
                        t.foreground,
                        t.surface,
                    );
                });
            }

            // Inline Recent Games list (kept BELOW the Career Trend sparkline).
            let recent = &ctrl.records.db_player_recent_games;
            let mut pending_toggle_recent: Option<u64> = None;
            let mut pending_select_all_player = false;
            if !recent.is_empty() {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.text(tr_ui(lang, "records:db_player_recent_games"))
                        .text_sm()
                        .font_semibold();
                    if ui
                        .button(tr_ui(lang, "batch:select_player_games"))
                        .small()
                        .ghost()
                        .clicked()
                    {
                        pending_select_all_player = true;
                    }
                    let psel = ctrl.records.selected_db_game_ids.len();
                    if psel > 0 {
                        if ui
                            .button(tr_format(
                                lang,
                                "batch:export_zip_n",
                                &[("count", FmtArg::Int(psel as i64))],
                            ))
                            .icon(IconName::Download)
                            .small()
                            .clicked()
                        {
                            let ids: Vec<u64> = ctrl.records.selected_db_game_ids.iter().copied().collect();
                            state.file.batch_export_zip_request = Some((
                                crate::app::BatchExportKind::DbGames(ids),
                                format!("lanke_player_games_{psel}.zip"),
                            ));
                        }
                        if ui
                            .button(tr_ui(lang, "batch:folder_short"))
                            .icon(IconName::FolderOpen)
                            .small()
                            .clicked()
                        {
                            let ids: Vec<u64> = ctrl.records.selected_db_game_ids.iter().copied().collect();
                            state.file.batch_export_dir_request = Some(crate::app::BatchExportKind::DbGames(ids));
                        }
                    }
                    ui.spacer();
                    if total_player_games > recent.len() as u64
                        && ui.button(&view_games_lbl).small().ghost().clicked()
                    {
                        pending_view_all = Some(prof.player_id);
                    }
                });
                let col_date = tr_ui(lang, "records:db_col_date");
                let col_match = tr_ui(lang, "records:col_players");
                let col_res = tr_ui(lang, "records:col_tags");
                let col_ev = tr_ui(lang, "records:col_note");
                let tip_open = tr_ui(lang, "records:open");
                let cols = [
                    TableColumn::new("").w(30.0),
                    TableColumn::new(&col_date).w(86.0),
                    TableColumn::new(&col_match),
                    TableColumn::new(&col_res).w(72.0),
                    TableColumn::new(&col_ev).w(120.0),
                    TableColumn::new("").w(44.0),
                ];
                let row_h = 30.0;
                let tbl_h = ((recent.len() as f32) * row_h + 32.0).clamp(92.0, 220.0);
                let mut recent_sel = state
                    .modals
                    .records
                    .selected_player_recent_row
                    .filter(|&i| i < recent.len());
                let sel_set_recent = &ctrl.records.selected_db_game_ids;
                let recent_resp = ui
                    .table(&cols, recent.len())
                    .h(tbl_h)
                    .row_height(row_h)
                    .selected(&mut recent_sel)
                    .show(|row, idx| {
                        let item = &recent[idx];
                        let m = &item.meta;
                        row.cell(|ui| {
                            let is_checked = sel_set_recent.contains(&m.game_id);
                            let mut checked = is_checked;
                            ui.key(format!("pl-rg-chk-{}", m.game_id), |ui| {
                                ui.checkbox(&mut checked, "");
                            });
                            if checked != is_checked {
                                pending_toggle_recent = Some(m.game_id);
                            }
                        });
                        let date_str = if m.played_date > 0 {
                            let y = m.played_date / 10_000;
                            let mo = (m.played_date / 100) % 100;
                            let d = m.played_date % 100;
                            format!("{y:04}-{mo:02}-{d:02}")
                        } else {
                            "-".to_string()
                        };
                        let matchup = match (m.pb_raw.trim(), m.pw_raw.trim()) {
                            ("", "") => format!("#{}", m.game_id),
                            (b, w) => format!("{b} vs {w}"),
                        };
                        let res = if m.result_raw.trim().is_empty() {
                            "-"
                        } else {
                            m.result_raw.trim()
                        };
                        let ev = if !m.event.trim().is_empty() {
                            m.event.trim()
                        } else if !m.game_name.trim().is_empty() {
                            m.game_name.trim()
                        } else {
                            "-"
                        };
                        row.text(date_str).text_sm().mono().muted();
                        row.text(matchup).text_sm().truncate();
                        row.text(res).text_sm().mono();
                        row.text(ev).text_sm().muted().truncate();
                        row.cell(|ui| {
                            ui.key(format!("pl-rg-{}", m.game_id), |ui| {
                                if ui
                                    .button("")
                                    .icon(IconName::FolderOpen)
                                    .small()
                                    .ghost()
                                    .tooltip(&tip_open)
                                    .clicked()
                                {
                                    pending_open_recent = Some((m.game_id, item.edition_id));
                                }
                            });
                        });
                    });
                state.modals.records.selected_player_recent_row = recent_sel;
                if pending_open_recent.is_none()
                    && pending_toggle_recent.is_none()
                    && let Some(idx) = recent_resp.activated()
                    && let Some(item) = recent.get(idx)
                {
                    pending_open_recent = Some((item.meta.game_id, item.edition_id));
                }
            }
            if pending_select_all_player {
                ctrl.dispatch(UserAction::SelectPlayerFilteredDbGames(prof.player_id));
            }
            if let Some(gid) = pending_toggle_recent {
                ctrl.dispatch(UserAction::ToggleDbGameSelection(gid));
            }
        });

        if let Some((game_id, edition_id)) = pending_open_recent {
            ctrl.dispatch(UserAction::OpenDbGame {
                game_id,
                edition_id,
            });
            ui.close_dialog(DLG_RECORDS);
        } else if let Some(pid) = pending_view_all {
            state.modals.records.search.clear();
            state.modals.records.search_dirty_since = None;
            state.modals.records.tab = 0;
            state.modals.records.selected_library = None;
            ctrl.dispatch(UserAction::FilterDbByPlayer(Some(pid)));
        }
}

fn db_trash_section(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    lang: kata_core::Lang,
    flex_table: bool,
) {
    let confirm_empty = state.modals.records.confirm_empty_db_trash;
    let confirm_purge_id = state.modals.records.confirm_purge_db_id;
    let confirm_lbl = tr_ui(lang, "records:db_confirm_delete");
    let cancel_lbl = tr_ui(lang, "cancel");
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text(format!(
            "{} ({})",
            tr_ui(lang, "records:tab_trash"),
            ctrl.records.db_trash_total
        ))
        .text_sm()
        .muted();
        ui.spacer();
        if confirm_empty {
            if ui.button(&cancel_lbl).small().ghost().clicked() {
                state.modals.records.confirm_empty_db_trash = false;
            }
            if ui
                .button(&confirm_lbl)
                .icon(IconName::Trash)
                .small()
                .variant(ButtonVariant::Danger)
                .clicked()
            {
                state.modals.records.confirm_empty_db_trash = false;
                state.modals.records.confirm_purge_db_id = None;
                ctrl.dispatch(UserAction::EmptyDbTrash);
            }
        } else if ui
            .button(tr_ui(lang, "records:trash_empty_all"))
            .icon(IconName::Trash)
            .small()
            .variant(ButtonVariant::Danger)
            .clicked()
        {
            state.modals.records.confirm_empty_db_trash = true;
            state.modals.records.confirm_purge_db_id = None;
        }
    });
    let trash = &ctrl.records.db_trash;
    let mut pending_restore: Option<u64> = None;
    let mut pending_purge_click: Option<u64> = None;
    let mut pending_purge_exec: Option<u64> = None;
    let mut pending_toggle_trash: Option<u64> = None;
    let trash_sel_set = &ctrl.records.selected_db_game_ids;
    let trash_page_ids: Vec<u64> = trash.iter().map(|it| it.meta.game_id).collect();
    let restore_lbl = tr_ui(lang, "records:trash_restore");
    let purge_lbl = tr_ui(lang, "records:trash_purge");
    let col_id = tr_ui(lang, "records:db_col_id");
    let col_players = tr_ui(lang, "records:col_players");
    let col_ops = tr_ui(lang, "records:col_ops");
    let columns = [
        TableColumn::new("").w(30.0),
        TableColumn::new(&col_id).w(68.0),
        TableColumn::new(&col_players),
        TableColumn::new(&col_ops).w(170.0),
    ];
    let tbl = ui.table(&columns, trash.len()).row_height(34.0);
    let tbl = if flex_table {
        tbl.h_fill()
    } else {
        let h = adaptive_table_h(trash.len(), 34.0, 240.0, 140.0);
        tbl.h(h)
    };
    tbl.show(|row, idx| {
            let m = &trash[idx].meta;
            let is_confirming = confirm_purge_id == Some(m.game_id);
            row.cell(|ui| {
                let is_checked = trash_sel_set.contains(&m.game_id);
                let mut checked = is_checked;
                ui.key(format!("tr-chk-{}", m.game_id), |ui| {
                    ui.checkbox(&mut checked, "");
                });
                if checked != is_checked {
                    pending_toggle_trash = Some(m.game_id);
                }
            });
            row.text(format!("#{}", m.game_id)).text_sm().mono().muted();
            row.text(format!("{} / {}", m.pb_raw, m.pw_raw)).text_sm().truncate();
            row.cell(|ui| {
                ui.key(format!("db-tr-{}", m.game_id), |ui| {
                    ui.row().gap(4).items_center().children(|ui| {
                        if ui.button(&restore_lbl).small().primary().clicked() {
                            pending_restore = Some(m.game_id);
                        }
                        if is_confirming {
                            if ui
                                .button(&confirm_lbl)
                                .small()
                                .variant(ButtonVariant::Danger)
                                .clicked()
                            {
                                pending_purge_exec = Some(m.game_id);
                            }
                        } else if ui
                            .button(&purge_lbl)
                            .small()
                            .variant(ButtonVariant::Danger)
                            .clicked()
                        {
                            pending_purge_click = Some(m.game_id);
                        }
                    });
                });
            });
        });
    if let Some(id) = pending_restore {
        if state.modals.records.confirm_purge_db_id == Some(id) {
            state.modals.records.confirm_purge_db_id = None;
        }
        ctrl.dispatch(UserAction::RestoreDbGame(id));
    }
    if let Some(id) = pending_purge_click {
        state.modals.records.confirm_purge_db_id = Some(id);
        state.modals.records.confirm_empty_db_trash = false;
    }
    if let Some(id) = pending_purge_exec {
        state.modals.records.confirm_purge_db_id = None;
        ctrl.dispatch(UserAction::PurgeDbGame(id));
    }
    if let Some(gid) = pending_toggle_trash {
        ctrl.dispatch(UserAction::ToggleDbGameSelection(gid));
    }
    let tr_sel_n = ctrl.records.selected_db_game_ids.len();
    ui.flow().w_fill().gap(4).items_center().children(|ui| {
        ui.text(tr_format(
            lang,
            "batch:selected_games",
            &[("count", FmtArg::Int(tr_sel_n as i64))],
        ))
        .text_size(11.5)
        .mono()
        .muted();
        if ui.button(tr_ui(lang, "batch:select_page")).small().ghost().clicked() {
            ctrl.dispatch(UserAction::SelectDbGameIds {
                ids: trash_page_ids.clone(),
                selected: true,
            });
        }
        if ui.button(tr_ui(lang, "batch:add_trash")).small().ghost().clicked() {
            ctrl.dispatch(UserAction::SelectAllFilteredDbGames { only_trashed: true });
        }
        if tr_sel_n > 0 && ui.button(tr_ui(lang, "batch:clear")).small().ghost().clicked() {
            ctrl.dispatch(UserAction::ClearDbGameSelection);
        }
        ui.spacer();
        if ui
            .button(tr_format(
                lang,
                "batch:export_zip_n",
                &[("count", FmtArg::Int(tr_sel_n as i64))],
            ))
            .icon(IconName::Download)
            .small()
            .disabled(tr_sel_n == 0)
            .clicked()
        {
            let ids: Vec<u64> = ctrl.records.selected_db_game_ids.iter().copied().collect();
            state.file.batch_export_zip_request = Some((
                crate::app::BatchExportKind::DbGames(ids),
                format!("lanke_trash_{tr_sel_n}.zip"),
            ));
        }
        if ui
            .button(tr_ui(lang, "batch:export_folder"))
            .icon(IconName::FolderOpen)
            .small()
            .disabled(tr_sel_n == 0)
            .clicked()
        {
            let ids: Vec<u64> = ctrl.records.selected_db_game_ids.iter().copied().collect();
            state.file.batch_export_dir_request = Some(crate::app::BatchExportKind::DbGames(ids));
        }
    });
    let (tr_new_page, _) = render_pagination_bar(
        ui,
        lang,
        PagerSpec {
            page: ctrl.records.db_trash_page,
            page_size: 50,
            total: ctrl.records.db_trash_total,
            capped: false,
            show_size_pills: false,
            key_prefix: "db-trash",
        },
    );
    if let Some(p) = tr_new_page {
        ctrl.records.db_trash_page = p;
        ctrl.dispatch(UserAction::RefreshDbTrash);
    }
}

fn fox_records_tab(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    lang: kata_core::Lang,
    flex_table: bool,
) {
    let t = ui.theme();
    // Search input row.
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        let q_sub = ui
            .text_input(&mut state.modals.records.fox_query)
            .w_fill()
            .placeholder(tr_ui(lang, "fox:query_hint"))
            .submitted();
        let opp_sub = ui
            .text_input(&mut state.modals.records.fox_opponent)
            .w(150.0)
            .placeholder(tr_ui(lang, "fox:opponent_hint"))
            .submitted();
        let mut start_search = false;
        if ctrl.fox.searching {
            if ui
                .button(tr_ui(lang, "fox:stop"))
                .icon(IconName::Stop)
                .small()
                .variant(ButtonVariant::Danger)
                .clicked()
            {
                ctrl.dispatch(UserAction::FoxCancelSearch);
            }
        } else {
            let search_clicked = ui
                .button(tr_ui(lang, "fox:search"))
                .icon(IconName::Search)
                .small()
                .primary()
                .tooltip(tr_ui(lang, "fox:search_tip"))
                .clicked();
            start_search = q_sub || opp_sub || search_clicked;
        }
        if start_search {
            state.modals.records.fox_page = 0;
            state.modals.records.selected_fox = None;
            let q = state.modals.records.fox_query.clone();
            let opp = state.modals.records.fox_opponent.clone();
            let full = state.modals.records.fox_full_history;
            ctrl.dispatch(UserAction::FoxStartSearch {
                query: q,
                opponent: opp,
                full_history: full,
            });
        }
    });

    // Mode switch + user profile summary.
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        let mut mode = usize::from(state.modals.records.fox_full_history);
        let m_latest = tr_ui(lang, "fox:mode_latest");
        let m_history = tr_ui(lang, "fox:mode_history");
        let changed = ui.segmented(&mut mode).small().children(|g| {
            g.item(0, m_latest);
            g.item(1, m_history);
        });
        if changed {
            state.modals.records.fox_full_history = mode == 1;
        }
        if ctrl.fox.searching {
            ui.spinner();
        }
        if let Some(user) = &ctrl.fox.user {
            let rank = kata_engine::format_fox_rank(user.dan);
            let label = if rank.is_empty() {
                format!("{} · {}", user.username, user.uid)
            } else {
                format!(
                    "{} ({rank}) · {}W/{}L",
                    user.username, user.total_win, user.total_loss
                )
            };
            badge_pill(ui, &label, t.accent, t.foreground);
        } else if !ctrl.fox.search_status.is_empty() {
            ui.text(ctrl.fox.search_status.clone())
                .selectable()
                .text_size(11.0)
                .muted()
                .truncate();
        }
    });

    // Batch download toolbar.
    let sel_count = ctrl.fox.selected_ids.len();
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        if ui
            .button(tr_ui(lang, "fox:select_all"))
            .small()
            .ghost()
            .disabled(ctrl.fox.results.is_empty())
            .clicked()
        {
            ctrl.dispatch(UserAction::FoxSelectAllFiltered(true));
        }
        if ui
            .button(tr_ui(lang, "fox:clear_sel"))
            .small()
            .ghost()
            .disabled(sel_count == 0)
            .clicked()
        {
            ctrl.dispatch(UserAction::FoxSelectAllFiltered(false));
        }
        ui.spacer();
        if ctrl.fox.downloading {
            let progress = tr_ui(lang, "fox:dl_progress")
                .replace("{done}", &ctrl.fox.download_done.to_string())
                .replace("{total}", &ctrl.fox.download_total.to_string())
                .replace("{skip}", &ctrl.fox.download_skipped.to_string())
                .replace("{err}", &ctrl.fox.download_failed.to_string());
            badge_pill(ui, &progress, t.warning, t.foreground);
            if ui
                .button(tr_ui(lang, "fox:stop"))
                .small()
                .variant(ButtonVariant::Danger)
                .clicked()
            {
                ctrl.dispatch(UserAction::FoxCancelDownload);
            }
        } else {
            let dl_label = format!("{} ({sel_count})", tr_ui(lang, "fox:download_sel"));
            let fox_dl_ids: Vec<String> = ctrl
                .fox
                .selected_ids
                .iter()
                .filter(|id| ctrl.fox.downloaded_chessids.contains(*id))
                .cloned()
                .collect();
            let fox_dl_n = fox_dl_ids.len();
            if fox_dl_n > 0 {
                if ui
                    .button(crate::i18n::tr_bi(
                        lang,
                        &format!("导出已下载 ZIP ({fox_dl_n})"),
                        &format!("Export ZIP ({fox_dl_n})"),
                    ))
                    .icon(IconName::Download)
                    .small()
                    .ghost()
                    .clicked()
                {
                    state.file.batch_export_zip_request = Some((
                        crate::app::BatchExportKind::FoxDownloaded(fox_dl_ids.clone()),
                        format!("lanke_fox_{fox_dl_n}.zip"),
                    ));
                }
                if ui
                    .button(crate::i18n::tr_bi(lang, "文件夹", "Folder"))
                    .icon(IconName::FolderOpen)
                    .small()
                    .ghost()
                    .clicked()
                {
                    state.file.batch_export_dir_request =
                        Some(crate::app::BatchExportKind::FoxDownloaded(fox_dl_ids));
                }
            }
            if ui
                .button(dl_label)
                .icon(IconName::Download)
                .small()
                .primary()
                .disabled(sel_count == 0)
                .clicked()
            {
                ctrl.dispatch(UserAction::FoxDownloadSelected);
            }
        }
    });

    if let Some(err) = ctrl.fox.last_error.clone() {
        ui.container(
            Style::row()
                .w_fill()
                .px(8)
                .py(6)
                .bg(t.danger.alpha(0.12))
                .border(1, t.danger.alpha(0.45))
                .rounded(t.radius_sm),
        )
        .children(|ui| {
            ui.text(err).selectable().text_sm().text_color(t.danger);
        });
    }

    // O(1) lookup against the kata-db SYS_FOX_CHESSID index (no legacy file scan).
    let downloaded_ids = &ctrl.fox.downloaded_chessids;
    let is_downloading = ctrl.fox.downloading;
    let ogs_blocked = ctrl.is_ogs_analysis_blocked();
    let entries = &ctrl.fox.results;
    let selected = &ctrl.fox.selected_ids;
    let mut toggle_id: Option<String> = None;
    let mut download_one: Option<(String, bool)> = None;

    if entries.is_empty() {
        let empty_style = if flex_table {
            Style::column().w_fill().h_fill().min_h(160.0)
        } else {
            Style::column().w_fill().h(180)
        };
        ui.container(
            empty_style
                .items_center()
                .justify_center()
                .gap(6)
                .bg(t.muted)
                .border(1, t.border)
                .rounded(t.radius),
        )
        .children(|ui| {
            ui.icon(IconName::Globe)
                .size(28)
                .text_color(t.muted_foreground);
            ui.text(tr_ui(lang, "fox:empty"))
                .selectable()
                .text_sm()
                .muted();
        });
    } else {
        let total = entries.len();
        let page_size = state.modals.records.fox_page_size_effective();
        let pages = total.div_ceil(page_size).max(1);
        let page = state.modals.records.fox_page.min(pages - 1);
        state.modals.records.fox_page = page;
        let start = page.saturating_mul(page_size);
        let end = (start + page_size).min(total);
        let page_entries = &entries[start..end];

        let col_players = tr_ui(lang, "fox:col_players");
        let col_result = tr_ui(lang, "fox:col_result");
        let col_moves = tr_ui(lang, "fox:col_moves");
        let col_date = tr_ui(lang, "fox:col_date");
        let col_ops = tr_ui(lang, "fox:col_ops");
        let save_lbl = tr_ui(lang, "fox:download_one");
        let review_lbl = tr_ui(lang, "fox:open_review");
        let saved_lbl = tr_ui(lang, "fox:downloaded_badge");
        let columns = [
            TableColumn::new("").w(34.0),
            TableColumn::new(&col_players),
            TableColumn::new(&col_result).w(72.0),
            TableColumn::new(&col_moves).w(52.0),
            TableColumn::new(&col_date).w(92.0),
            TableColumn::new(&col_ops).w(150.0),
        ];
        let row_h = 34.0;
        let (_, win_h) = ui.window_size();
        let mut fox_selected = state
            .modals
            .records
            .selected_fox
            .filter(|&i| i < page_entries.len());
        let tbl = ui
            .table(&columns, page_entries.len())
            .row_height(row_h)
            .selected(&mut fox_selected);
        let tbl = if flex_table {
            tbl.h_fill()
        } else {
            let table_h = adaptive_table_h(
                page_entries.len(),
                row_h,
                (win_h - 520.0).clamp(180.0, 340.0),
                150.0,
            );
            tbl.h(table_h)
        };
        let table_resp = tbl
            .show(|row, idx| {
                let item = &page_entries[idx];
                let is_sel = selected.contains(&item.chessid);
                let is_saved = downloaded_ids.contains(item.chessid.as_str());
                row.cell(|ui| {
                    ui.key(format!("fox-sel-{}", item.chessid), |ui| {
                        let mut checked = is_sel;
                        ui.checkbox(&mut checked, "");
                        if checked != is_sel {
                            toggle_id = Some(item.chessid.clone());
                        }
                    });
                });
                let pair = if item.white_name.is_empty() {
                    item.title.clone()
                } else {
                    format!("{} vs {}", item.black_name, item.white_name)
                };
                row.text(pair).text_sm().truncate();
                row.text(if item.result_text.is_empty() {
                    "-".to_string()
                } else {
                    item.result_text.clone()
                })
                .text_sm()
                .mono();
                row.text(if item.move_count == 0 {
                    "-".to_string()
                } else {
                    item.move_count.to_string()
                })
                .text_sm()
                .mono()
                .muted();
                let date_short: String = item.end_time.chars().take(10).collect();
                row.text(if date_short.is_empty() {
                    "-".to_string()
                } else {
                    date_short
                })
                .text_size(11.0)
                .mono()
                .muted();
                row.cell(|ui| {
                    ui.key(format!("fox-row-{}", item.chessid), |ui| {
                        ui.row().gap(4).items_center().children(|ui| {
                            if is_saved {
                                table_badge_pill(ui, &saved_lbl, t.success, t.foreground);
                            } else if ui
                                .button(&save_lbl)
                                .small()
                                .ghost()
                                .disabled(is_downloading)
                                .clicked()
                            {
                                download_one = Some((item.chessid.clone(), false));
                            }
                            if ui
                                .button(&review_lbl)
                                .small()
                                .primary()
                                .disabled(is_downloading)
                                .clicked()
                            {
                                download_one = Some((item.chessid.clone(), true));
                            }
                        });
                    });
                });
            });
        state.modals.records.selected_fox = fox_selected;
        if download_one.is_none()
            && toggle_id.is_none()
            && !is_downloading
            && let Some(idx) = table_resp.activated()
            && let Some(item) = page_entries.get(idx)
        {
            download_one = Some((item.chessid.clone(), true));
        }

        let (fox_new_page, fox_new_size) = render_pagination_bar(
            ui,
            lang,
            PagerSpec {
                page,
                page_size,
                total,
                capped: false,
                show_size_pills: true,
                key_prefix: "fox-games",
            },
        );
        if let Some(sz) = fox_new_size {
            state.modals.records.fox_page_size = sz;
            state.modals.records.fox_page = 0;
            state.modals.records.selected_fox = None;
        } else if let Some(p) = fox_new_page {
            state.modals.records.fox_page = p;
            state.modals.records.selected_fox = None;
        }
    }

    if let Some(id) = toggle_id {
        ctrl.dispatch(UserAction::FoxToggleSelect(id));
    }
    if let Some((chessid, open_after)) = download_one {
        ctrl.dispatch(UserAction::FoxDownloadSingle {
            chessid,
            open_after,
        });
        if open_after && !ogs_blocked {
            ui.close_dialog(DLG_RECORDS);
        }
    }

    ui.text(tr_ui(lang, "fox:disclaimer"))
        .selectable()
        .text_size(11.0)
        .muted();
}

#[cfg(test)]
mod tests {
    use super::*;
    use kata_core::Lang;
    use kata_db::CollectionKind;

    #[test]
    fn collection_display_localizes_slugs_and_personal_shelves_without_clobbering_custom() {
        let slugs = [
            "alphago_all",
            "alphago_teach_book",
            "cwi_games",
            "foxwq_pro_10k",
            "katago_rating_latest",
            "lucidtree_pro_23k",
            "open_classroom_sgf",
            "open_joseki_bundle",
            "qipu_classroom_annotated",
            "qipu_joseki_classic",
            "qipu_pro_and_classic",
            "yenw_pro_ai",
        ];
        for slug in slugs {
            let zh = resolve_collection_display(slug, CollectionKind::Book, Lang::ZhCn);
            let tw = resolve_collection_display(slug, CollectionKind::Book, Lang::ZhTw);
            let en = resolve_collection_display(slug, CollectionKind::Book, Lang::En);
            let jp = resolve_collection_display(slug, CollectionKind::Book, Lang::Jp);
            assert_ne!(zh.title, slug, "zh-CN must localize {slug}");
            assert_ne!(en.title, slug, "en must localize {slug}");
            assert!(!tw.title.is_empty() && !jp.title.is_empty());
            assert!(!zh.subtitle.is_empty() && !en.subtitle.is_empty());
        }

        // Stored Chinese built-in personal shelf names dynamically translate to active locale.
        let fox_en = resolve_collection_display("野狐围棋", CollectionKind::Book, Lang::En);
        assert_eq!(fox_en.title, "FoxWQ");
        assert_eq!(fox_en.group, ShelfGroup::Personal);
        let mig_en =
            resolve_collection_display("本地棋谱迁移", CollectionKind::Folder, Lang::En);
        assert_eq!(mig_en.title, tr_ui(Lang::En, "records:db_coll_migrated"));
        let mig_jp =
            resolve_collection_display("本地棋谱迁移", CollectionKind::Folder, Lang::Jp);
        assert_eq!(mig_jp.title, tr_ui(Lang::Jp, "records:db_coll_migrated"));

        // Custom user shelf names stay verbatim.
        let custom =
            resolve_collection_display("我的2026赛事精选", CollectionKind::UserFolder, Lang::En);
        assert_eq!(custom.title, "我的2026赛事精选");
        assert_eq!(custom.subtitle, tr_ui(Lang::En, "shelf:kind_user_folder"));
        assert_eq!(format_thousands(94585), "94,585");
        assert_eq!(format_thousands(118), "118");
    }
}
