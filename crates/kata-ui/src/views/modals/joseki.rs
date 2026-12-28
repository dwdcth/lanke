//! Joseki Dictionary & Drill right sheet (`DLG_JOSEKI`, 700px wide).

use cpui::{IconName, Style, Ui};
use kata_core::{JosekiCategory, Move};

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::badge_pill;
use crate::i18n::tr_ui;

use super::DLG_JOSEKI;

/// Unconditionally polled file-dialog key for importing external joseki SGFs.
pub const FD_JOSEKI_IMPORT: &str = "joseki-import";

#[derive(Debug, Clone, Default)]
pub struct JosekiDraft {
    pub selected_family: String,
}

pub fn joseki_sheet(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    let t = ui.theme();
    ui.sheet(DLG_JOSEKI)
        .side(cpui::Side::Right)
        .size(700.0)
        .title(tr_ui(lang, "joseki:title"))
        .children(|ui| {
            ui.column().w_fill().h_fill().gap(10).children(|ui| {
                ui.scroll().w_fill().h_fill().gap(10).children(|ui| {
                    // Toolbar: import SGF + refresh.
                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                        ui.text(format!(
                            "{}: {}",
                            tr_ui(lang, "joseki:entries"),
                            ctrl.joseki.index.entry_count()
                        ))
                        .text_sm()
                        .mono()
                        .muted();
                        ui.spacer();
                        if ui
                            .button(tr_ui(lang, "joseki:download_kjd"))
                            .icon(IconName::Download)
                            .small()
                            .primary()
                            .disabled(ctrl.joseki.downloading_pack)
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::DownloadJosekiPack("kogo-joseki".into()));
                        }
                        if ui
                            .button(tr_ui(lang, "joseki:ai_health"))
                            .icon(IconName::Sparkle)
                            .small()
                            .disabled(ctrl.joseki.health_checking)
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::AnalyzeJosekiBranches);
                        }
                        if ui
                            .button(tr_ui(lang, "joseki:import"))
                            .icon(IconName::FolderOpen)
                            .small()
                            .clicked()
                        {
                            state.file.joseki_import_request = true;
                        }
                        if ui
                            .button(tr_ui(lang, "records:refresh"))
                            .icon(IconName::Refresh)
                            .small()
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::RefreshJoseki);
                        }
                    });

                    // Attribution & non-commercial resource pack notice (KJD / CC0).
                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(8)
                            .gap(4)
                            .bg(t.muted)
                            .border(1, t.border)
                            .rounded(t.radius),
                    )
                    .children(|ui| {
                        ui.text(tr_ui(lang, "joseki:packs_title"))
                            .text_sm()
                            .font_semibold();
                        for (idx, pack) in ctrl.joseki.index.packs.iter().enumerate() {
                            ui.key(format!("joseki-pack-{idx}-{}", pack.name), |ui| {
                                ui.row().w_fill().gap(6).items_center().children(|ui| {
                                    ui.text(pack.name.clone()).text_sm().font_medium();
                                    ui.spacer();
                                    ui.text(pack.license.clone())
                                        .text_size(11.0)
                                        .muted()
                                        .truncate();
                                });
                            });
                        }
                        ui.text(tr_ui(lang, "joseki:kjd_notice"))
                            .text_size(11.0)
                            .text_color(t.warning);
                    });

                    if let Some(status) = ctrl.joseki.pack_status.clone() {
                        ui.text(status).text_sm().text_color(t.accent);
                    }
                    if let Some(err) = ctrl.joseki.last_error.clone() {
                        ui.text(err).text_sm().text_color(t.danger);
                    }

                    // Drill controls.
                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(8)
                            .gap(6)
                            .bg(t.muted)
                            .border(1, t.border)
                            .rounded(t.radius),
                    )
                    .children(|ui| {
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            ui.text(tr_ui(lang, "joseki:drill_title"))
                                .text_sm()
                                .font_semibold();
                            ui.spacer();
                            let families = ctrl.joseki.index.families();
                            if !families.is_empty() {
                                let mut opts: Vec<(String, String)> =
                                    vec![(String::new(), tr_ui(lang, "joseki:drill_any"))];
                                for f in families {
                                    opts.push((f.clone(), f));
                                }
                                ui.select(&mut state.modals.joseki.selected_family, &opts)
                                    .w(180.0);
                            }
                            if ctrl.joseki.drill.is_some() {
                                if ui
                                    .button(tr_ui(lang, "joseki:drill_stop"))
                                    .small()
                                    .clicked()
                                {
                                    ctrl.dispatch(UserAction::StopJosekiDrill);
                                }
                            } else if ui
                                .button(tr_ui(lang, "joseki:drill_start"))
                                .small()
                                .primary()
                                .clicked()
                            {
                                let fam = state.modals.joseki.selected_family.trim().to_string();
                                ctrl.dispatch(UserAction::StartJosekiDrill(
                                    (!fam.is_empty()).then_some(fam),
                                ));
                            }
                        });
                        if let Some(drill) = &ctrl.joseki.drill {
                            ui.text(format!(
                                "{}: {} / {} · {}: {}",
                                tr_ui(lang, "joseki:drill_progress"),
                                drill.step_index,
                                drill.sequence.len(),
                                tr_ui(lang, "joseki:drill_mistakes"),
                                drill.mistakes
                            ))
                            .text_sm()
                            .mono();
                        }
                        if !ctrl.joseki.drill_feedback.is_empty() {
                            ui.text(ctrl.joseki.drill_feedback.clone()).text_sm();
                        }
                    });

                    // Live matched corners & branches.
                    ui.text(tr_ui(lang, "joseki:matches_title"))
                        .text_sm()
                        .font_semibold();
                    let matches = ctrl.joseki.matches.clone();
                    if matches.is_empty() {
                        ui.text(tr_ui(lang, "joseki:empty")).text_sm().muted();
                    } else {
                        for m in matches {
                            ui.key(format!("jos-q-{}", m.quadrant.label_zh()), |ui| {
                                ui.container(
                                    Style::column()
                                        .w_fill()
                                        .p(8)
                                        .gap(6)
                                        .bg(t.surface)
                                        .border(1, t.border)
                                        .rounded(t.radius),
                                )
                                .children(|ui| {
                                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                                        badge_pill(
                                            ui,
                                            m.quadrant.label_zh(),
                                            t.accent,
                                            t.foreground,
                                        );
                                        ui.text(m.family.clone())
                                            .text_sm()
                                            .font_semibold()
                                            .truncate();
                                    });
                                    if !m.comment.is_empty() {
                                        ui.text(m.comment.clone()).text_sm().muted().truncate();
                                    }
                                    for (bi, b) in m.branches.iter().enumerate() {
                                        let Some(coord) = b.board_coord else {
                                            continue;
                                        };
                                        let gtp = Move::play(b.color, coord.x, coord.y).to_gtp();
                                        let badge_col = match b.category {
                                            JosekiCategory::Standard => t.success,
                                            JosekiCategory::AiModern => t.accent,
                                            JosekiCategory::Variation => t.warning,
                                            JosekiCategory::Trick => t.danger,
                                        };
                                        ui.key(format!("jos-b-{}-{bi}", gtp), |ui| {
                                            ui.row()
                                                .w_fill()
                                                .gap(6)
                                                .items_center()
                                                .children(|ui| {
                                                    if ui
                                                        .button(gtp.clone())
                                                        .small()
                                                        .clicked()
                                                    {
                                                        ctrl.dispatch(
                                                            UserAction::PlayJosekiBranch(coord),
                                                        );
                                                    }
                                                    badge_pill(
                                                        ui,
                                                        b.category.label_zh(),
                                                        badge_col,
                                                        t.foreground,
                                                    );
                                                    ui.text(b.label.clone())
                                                        .text_sm()
                                                        .truncate();
                                                    if ctrl.config.joseki.show_ai_delta
                                                        && let Some(&delta) =
                                                            ctrl.joseki.live_deltas.get(&coord)
                                                    {
                                                        ui.spacer();
                                                        let dcol = if delta >= -0.5 {
                                                            t.success
                                                        } else if delta >= -2.0 {
                                                            t.warning
                                                        } else {
                                                            t.danger
                                                        };
                                                        ui.text(format!("AI {delta:+.1}"))
                                                            .text_sm()
                                                            .mono()
                                                            .text_color(dcol);
                                                    } else if let Some(lead) = b.cached_score_lead {
                                                        ui.spacer();
                                                        ui.text(format!("{lead:+.1}"))
                                                            .text_sm()
                                                            .mono()
                                                            .muted();
                                                    }
                                                });
                                        });
                                    }
                                });
                            });
                        }
                    }
                });

                // Pinned footer outside scroll.
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "close")).clicked() {
                        ui.close_dialog(DLG_JOSEKI);
                    }
                });
            });
        });
}
