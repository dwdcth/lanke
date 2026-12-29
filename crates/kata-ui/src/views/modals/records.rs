//! Local game-record library sheet (`ui.sheet` right drawer, 640px wide).
//!
//! Uses a virtualized `ui.table` with deferred action collection outside the
//! `.show(...)` closure and stable `ui.key(...)` wrapping per row. Allows
//! clearing note fields (no `!draft.is_empty()` guard).

use cpui::{ButtonVariant, IconName, Style, TableColumn, Ui};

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
    /// 0 = local library, 1 = trash, 2 = FoxWQ public game search.
    pub tab: usize,
    pub fox_query: String,
    pub fox_opponent: String,
    pub fox_full_history: bool,
    pub selected_library: Option<usize>,
    pub selected_fox: Option<usize>,
}

impl RecordsDraft {
    pub fn reset(&mut self) {
        self.editing_name = None;
        self.rename_draft.clear();
        self.note_draft.clear();
        self.black_draft.clear();
        self.white_draft.clear();
        self.selected_library = None;
        self.tab = 0;
    }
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
            ui.column().w_fill().h_fill().gap(10).children(|ui| {
                ui.scroll().w_fill().h_fill().gap(10).children(|ui| {
                // Toolbar: search + save current + import + refresh.
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.text_input(&mut state.modals.records.search)
                        .w_fill()
                        .placeholder(tr_ui(lang, "records:search_hint"));
                    if ui
                        .button(tr_ui(lang, "records:import"))
                        .icon(IconName::FolderOpen)
                        .small()
                        .clicked()
                    {
                        state.file.import_records_request = true;
                    }
                    if ui
                        .button(tr_ui(lang, "records:migrate"))
                        .icon(IconName::ArrowLeftRight)
                        .small()
                        .clicked()
                    {
                        state.file.migrate_records_request = true;
                    }
                    if ui
                        .button(tr_ui(lang, "coach:batch_start"))
                        .icon(IconName::Sparkle)
                        .small()
                        .clicked()
                    {
                        ui.close_dialog(DLG_RECORDS);
                        ctrl.dispatch(UserAction::RequestBatchCoach);
                    }
                    if ui
                        .button(tr_ui(lang, "records:refresh"))
                        .icon(IconName::Refresh)
                        .small()
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::RefreshRecords);
                    }
                });

                // Segmented view switch: Library vs Trash vs FoxWQ Search.
                let mut tab = state.modals.records.tab;
                let lib_label = format!(
                    "{} ({})",
                    tr_ui(lang, "records:tab_library"),
                    ctrl.records.entries.len()
                );
                let trash_label = format!(
                    "{} ({})",
                    tr_ui(lang, "records:tab_trash"),
                    ctrl.records.trash_entries.len()
                );
                let fox_label = format!(
                    "{} ({})",
                    tr_ui(lang, "fox:tab"),
                    ctrl.fox.results.len()
                );
                let switched = ui.segmented(&mut tab).small().w_fill().children(|g| {
                    g.item(0, lib_label);
                    g.item(1, trash_label);
                    g.item(2, fox_label);
                });
                if switched {
                    state.modals.records.tab = tab;
                }

                if state.modals.records.tab == 2 {
                    fox_records_tab(ui, ctrl, state, lang);
                } else if state.modals.records.tab == 1 {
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
                    let trash = ctrl.records.trash_entries.clone();
                    let mut pending_restore: Option<String> = None;
                    let mut pending_purge: Option<String> = None;
                    if trash.is_empty() {
                        ui.container(
                            Style::column()
                                .w_fill()
                                .h(180)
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
                        let table_h = ((trash.len() as f32) * row_h + 36.0).clamp(160.0, 420.0);
                        ui.table(&columns, trash.len())
                            .h(table_h)
                            .row_height(row_h)
                            .show(|row, idx| {
                                let item = &trash[idx];
                                row.cell(|ui| {
                                    ui.key(format!("tr-name-{}", item.name), |ui| {
                                        ui.text(item.name.clone()).selectable().text_sm().mono().truncate();
                                    });
                                });
                                row.text(format_file_size(item.size_bytes)).selectable()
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
                } else {
                // Save current game into the local library.
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.text_input(&mut state.modals.records.save_name)
                        .w_fill()
                        .mono()
                        .placeholder(tr_ui(lang, "records:save_name_hint"));
                    if ui
                        .button(tr_ui(lang, "records:save_current"))
                        .icon(IconName::Save)
                        .small()
                        .primary()
                        .clicked()
                    {
                        let requested = state.modals.records.save_name.trim().to_string();
                        ctrl.dispatch(UserAction::SaveCurrentToRecords(
                            (!requested.is_empty()).then_some(requested),
                        ));
                    }
                });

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
                    ui.container(
                        Style::column()
                            .w_fill()
                            .h(180)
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
                        TableColumn::new(&col_name).w(176.0),
                        TableColumn::new(&col_players).w(128.0),
                        TableColumn::new(&col_note),
                        TableColumn::new(&col_tags).w(148.0),
                        TableColumn::new(&col_ops).w(96.0),
                    ];
                    let row_h = 34.0;
                    let table_h = ((filtered.len() as f32) * row_h + 36.0).clamp(180.0, 420.0);
                    let active_name = ctrl.records.active_name.clone();
                    let tip_open = tr_ui(lang, "records:open");
                    let tip_edit = tr_ui(lang, "records:edit");
                    let tip_trash = tr_ui(lang, "records:delete");
                    let badge_review = tr_ui(lang, "records:badge_review");
                    let badge_coach = tr_ui(lang, "records:badge_coach");

                    let mut selected = state
                        .modals
                        .records
                        .selected_library
                        .filter(|&i| i < filtered.len());
                    let table_resp = ui
                        .table(&columns, filtered.len())
                        .h(table_h)
                        .row_height(row_h)
                        .selected(&mut selected)
                        .show(|row, idx| {
                            let entry = &filtered[idx];
                            let is_active = active_name.as_deref() == Some(entry.name.as_str());
                            let players = match (entry.black.trim(), entry.white.trim()) {
                                ("", "") => "-".to_string(),
                                (b, w) => format!("{b} / {w}"),
                            };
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
                    if pending_open.is_none()
                        && pending_edit.is_none()
                        && pending_delete.is_none()
                        && let Some(idx) = table_resp.activated()
                        && let Some(entry) = filtered.get(idx)
                    {
                        pending_open = Some(entry.name.clone());
                    }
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
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            ui.text(tr_ui(lang, "records:col_name")).selectable()
                                .text_sm()
                                .w(68.0);
                            ui.text_input(&mut state.modals.records.rename_draft)
                                .w_fill()
                                .mono();
                        });
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            ui.text(tr_ui(lang, "records:col_players")).selectable()
                                .text_sm()
                                .w(68.0);
                            ui.text_input(&mut state.modals.records.black_draft)
                                .w_fill()
                                .placeholder(tr_ui(lang, "black_player"));
                            ui.text_input(&mut state.modals.records.white_draft)
                                .w_fill()
                                .placeholder(tr_ui(lang, "white_player"));
                        });
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            ui.text(tr_ui(lang, "records:col_note")).selectable()
                                .text_sm()
                                .w(68.0);
                            ui.text_input(&mut state.modals.records.note_draft)
                                .w_fill();
                        });
                        ui.row().w_fill().gap(8).justify_end().children(|ui| {
                            if ui.button(tr_ui(lang, "cancel")).small().clicked() {
                                state.modals.records.reset();
                            }
                            if ui.button(tr_ui(lang, "save")).small().primary().clicked() {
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
                });

                // Pinned close footer outside scroll.
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "close")).clicked() {
                        state.modals.records.reset();
                        ui.close_dialog(DLG_RECORDS);
                    }
                });
            });
        });
}

fn fox_records_tab(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    lang: kata_core::Lang,
) {
    let t = ui.theme();
    // Search input row.
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text_input(&mut state.modals.records.fox_query)
            .w_fill()
            .placeholder(tr_ui(lang, "fox:query_hint"));
        ui.text_input(&mut state.modals.records.fox_opponent)
            .w(150.0)
            .placeholder(tr_ui(lang, "fox:opponent_hint"));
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
        } else if ui
            .button(tr_ui(lang, "fox:search"))
            .icon(IconName::Search)
            .small()
            .primary()
            .clicked()
        {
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

    // P2-19: build downloaded chessid set once per frame instead of scanning per row.
    let downloaded_ids: std::collections::HashSet<&str> = ctrl
        .records
        .entries
        .iter()
        .filter_map(|e| {
            let stem = e.name.strip_suffix(".sgf")?;
            stem.rsplit_once('_').map(|(_, id)| id)
        })
        .collect();
    let is_downloading = ctrl.fox.downloading;
    let ogs_blocked = ctrl.is_ogs_analysis_blocked();
    let entries = &ctrl.fox.results;
    let selected = &ctrl.fox.selected_ids;
    let mut toggle_id: Option<String> = None;
    let mut download_one: Option<(String, bool)> = None;

    if entries.is_empty() {
        ui.container(
            Style::column()
                .w_fill()
                .h(180)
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
        let table_h = ((entries.len() as f32) * row_h + 36.0).clamp(180.0, 380.0);
        let mut fox_selected = state
            .modals
            .records
            .selected_fox
            .filter(|&i| i < entries.len());
        let table_resp = ui
            .table(&columns, entries.len())
            .h(table_h)
            .row_height(row_h)
            .selected(&mut fox_selected)
            .show(|row, idx| {
                let item = &entries[idx];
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
            && let Some(item) = entries.get(idx)
        {
            download_one = Some((item.chessid.clone(), true));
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
