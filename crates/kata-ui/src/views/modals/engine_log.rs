//! Visual engine event log right sheet (`ui.sheet`, 640px wide).

use cpui::{ButtonVariant, IconName, Style, Ui};

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::{AppController, EngineLogCategory};
use crate::cpui_compat::badge_pill;
use crate::i18n::tr_ui;

use super::DLG_ENGINE_LOG;

#[derive(Debug, Clone, Default)]
pub struct EngineLogDraft {
    /// 0 = all, 1 = eval & play, 2 = warning & error.
    pub filter: usize,
    pub search: String,
}

pub fn engine_log_sheet(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    ui.sheet(DLG_ENGINE_LOG)
        .side(cpui::Side::Right)
        .size(640.0)
        .title(tr_ui(lang, "engine_log:title"))
        .children(|ui| {
            let t = ui.theme();
            ui.column().w_fill().h_fill().gap(8).children(|ui| {
                // Controls row: filter segmented + count + copy + clear.
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    let mut filter = state.modals.engine_log.filter;
                    let f_all = tr_ui(lang, "engine_log:filter_all");
                    let f_eval = tr_ui(lang, "engine_log:filter_eval");
                    let f_warn = tr_ui(lang, "engine_log:filter_warn");
                    let changed = ui.segmented(&mut filter).small().children(|g| {
                        g.item(0, f_all);
                        g.item(1, f_eval);
                        g.item(2, f_warn);
                    });
                    if changed {
                        state.modals.engine_log.filter = filter;
                    }
                    ui.spacer();
                    if ui
                        .button(tr_ui(lang, "engine_log:copy"))
                        .icon(IconName::Copy)
                        .small()
                        .clicked()
                    {
                        ui.copy_text(ctrl.engine_log.export_text());
                        ctrl.set_status_pub(tr_ui(lang, "engine_log:copied"));
                    }
                    if ui
                        .button(tr_ui(lang, "engine_log:clear"))
                        .icon(IconName::Trash)
                        .small()
                        .variant(ButtonVariant::Danger)
                        .disabled(ctrl.engine_log.entries.is_empty())
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::ClearEngineLogs);
                    }
                });

                // Search + Dev raw toggle row.
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.text_input(&mut state.modals.engine_log.search)
                        .w_fill()
                        .placeholder(tr_ui(lang, "engine_log:search_hint"));
                    let mut show_raw = ctrl.engine_log.show_raw;
                    ui.checkbox(&mut show_raw, tr_ui(lang, "engine_log:raw_toggle"));
                    if show_raw != ctrl.engine_log.show_raw {
                        ctrl.dispatch(UserAction::ToggleRawEngineLogs);
                    }
                });

                let query = state.modals.engine_log.search.trim().to_lowercase();
                let filter = state.modals.engine_log.filter;
                let item_indices: Vec<usize> = ctrl
                    .engine_log
                    .entries
                    .iter()
                    .enumerate()
                    .rev()
                    .filter_map(|(idx, e)| {
                        let cat_ok = match filter {
                            1 => matches!(
                                e.category,
                                EngineLogCategory::Analysis | EngineLogCategory::Play
                            ),
                            2 => matches!(
                                e.category,
                                EngineLogCategory::Warning | EngineLogCategory::Error
                            ),
                            _ => true,
                        };
                        if !cat_ok {
                            return None;
                        }
                        if !query.is_empty()
                            && !e.summary.to_lowercase().contains(&query)
                            && !e
                                .detail
                                .as_deref()
                                .is_some_and(|d| d.to_lowercase().contains(&query))
                        {
                            return None;
                        }
                        Some(idx)
                    })
                    .collect();

                ui.scroll().w_fill().h_fill().gap(4).children(|ui| {
                    if item_indices.is_empty() {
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
                            ui.icon(IconName::Terminal)
                                .size(28)
                                .text_color(t.muted_foreground);
                            ui.text(tr_ui(lang, "engine_log:empty"))
                                .selectable()
                                .text_sm()
                                .muted();
                        });
                    } else {
                        for idx in item_indices {
                            let entry = &ctrl.engine_log.entries[idx];
                            let badge_color = match entry.category {
                                EngineLogCategory::Info | EngineLogCategory::Raw => {
                                    t.muted_foreground
                                }
                                EngineLogCategory::Analysis => t.accent,
                                EngineLogCategory::Play => t.success,
                                EngineLogCategory::Warning => t.warning,
                                EngineLogCategory::Error => t.danger,
                            };
                            ui.key(format!("elog-{}", entry.seq), |ui| {
                                ui.container(
                                    Style::column()
                                        .w_fill()
                                        .px(8)
                                        .py(5)
                                        .gap(2)
                                        .bg(t.muted)
                                        .border(1, t.border)
                                        .rounded(t.radius_sm),
                                )
                                .children(|ui| {
                                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                                        ui.text(entry.timestamp.as_str())
                                            .selectable()
                                            .text_size(11.0)
                                            .mono()
                                            .muted();
                                        badge_pill(
                                            ui,
                                            entry.category.tag(),
                                            badge_color,
                                            t.foreground,
                                        );
                                        ui.text(entry.summary.as_str())
                                            .selectable()
                                            .text_size(12.0)
                                            .mono();
                                    });
                                    if let Some(detail) = entry.detail.as_deref() {
                                        ui.text(detail)
                                            .selectable()
                                            .text_size(11.0)
                                            .mono()
                                            .muted();
                                    }
                                });
                            });
                        }
                    }
                });

                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "close")).clicked() {
                        ui.close_dialog(DLG_ENGINE_LOG);
                    }
                });
            });
        });
}
