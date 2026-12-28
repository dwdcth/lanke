//! Local game-record library sheet (`ui.sheet` right drawer, 640px wide).
//!
//! Uses a virtualized `ui.table` with deferred action collection outside the
//! `.show(...)` closure and stable `ui.key(...)` wrapping per row. Allows
//! clearing note fields (no `!draft.is_empty()` guard).

use cpui::{ButtonVariant, IconName, Style, TableColumn, Ui};

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::badge_pill;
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
    pub show_trash: bool,
}

impl RecordsDraft {
    pub fn reset(&mut self) {
        self.editing_name = None;
        self.rename_draft.clear();
        self.note_draft.clear();
        self.black_draft.clear();
        self.white_draft.clear();
        self.show_trash = false;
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
                        .button(tr_ui(lang, "records:refresh"))
                        .icon(IconName::Refresh)
                        .small()
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::RefreshRecords);
                    }
                });

                // Segmented view switch: Library vs Trash.
                let mut tab = usize::from(state.modals.records.show_trash);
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
                let switched = ui.segmented(&mut tab).small().w_fill().children(|g| {
                    g.item(0, lib_label);
                    g.item(1, trash_label);
                });
                if switched {
                    state.modals.records.show_trash = tab == 1;
                }

                if state.modals.records.show_trash {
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
                            ui.text(err).text_sm().text_color(t.danger).truncate();
                        });
                    }
                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                        ui.text(format!(
                            "{} ({})",
                            tr_ui(lang, "records:tab_trash"),
                            ctrl.records.trash_entries.len()
                        ))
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
                            ui.text(tr_ui(lang, "records:trash_empty"))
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
                        ui.text(err).text_sm().text_color(t.danger).truncate();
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
                        ui.text(tr_ui(lang, "records:empty")).text_sm().muted();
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

                    ui.table(&columns, filtered.len())
                        .h(table_h)
                        .row_height(row_h)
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
                                        badge_pill(ui, &badge_review, t.success, t.foreground);
                                    }
                                    if entry.has_coach {
                                        let label = match entry.coach_version {
                                            Some(v) => format!("{badge_coach} v{v}"),
                                            None => badge_coach.clone(),
                                        };
                                        badge_pill(ui, &label, t.accent, t.foreground);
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
                        ))
                        .text_sm()
                        .font_semibold()
                        .truncate();
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            ui.text(tr_ui(lang, "records:col_name"))
                                .text_sm()
                                .w(68.0);
                            ui.text_input(&mut state.modals.records.rename_draft)
                                .w_fill()
                                .mono();
                        });
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            ui.text(tr_ui(lang, "records:col_players"))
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
                            ui.text(tr_ui(lang, "records:col_note"))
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
