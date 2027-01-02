//! Go Strength Assessment right sheet (`DLG_ASSESSMENT`, 780px wide):
//! - Tab 0: Mode A Adaptive CAT Exam (Dojo + continuous choice items)
//! - Tab 1: Mode B Batch Real-Game / FoxWQ L2 Checkup
//! - Tab 2: Mode C Dynamic Ladder Placement Match
//! - Tab 3: Assessment Report, 5-axis Radar, Coach Diagnosis, Growth Curve & PNG Certificate.

use std::path::Path;

use cpui::{
    ButtonVariant, Color, Context, FillRule, Font, IconName, Offscreen, Path as VectorPath, Rect,
    StrokeStyle, Style, Ui,
};
use kata_core::{AssessmentRecord, Lang, format_go_rank, kyu_to_glicko_rating};

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::badge_pill;
use crate::i18n::tr_ui;
use crate::theme::build_theme;

use super::{DLG_ASSESSMENT, ModalId};

/// Unconditionally polled save-file dialog key for exporting the assessment certificate PNG.
pub const FD_EXPORT_ASSESSMENT_CARD: &str = "export-assessment-card";

#[derive(Debug, Clone)]
pub struct AssessmentDraft {
    pub tab: usize,
    pub exam_start_kyu: f64,
    pub exam_len: usize,
    pub placement_board: u8,
    pub placement_games: u8,
    pub placement_start_kyu: f64,
    pub last_export_status: String,
}

impl Default for AssessmentDraft {
    fn default() -> Self {
        Self {
            tab: 0,
            exam_start_kyu: 8.0,
            exam_len: 12,
            placement_board: 19,
            placement_games: 3,
            placement_start_kyu: 5.0,
            last_export_status: String::new(),
        }
    }
}

pub fn assessment_sheet(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    let t = ui.theme();
    ui.sheet(DLG_ASSESSMENT)
        .side(cpui::Side::Right)
        .size(780.0)
        .title(tr_ui(lang, "assess:title"))
        .children(|ui| {
            ui.column().w_fill().h_fill().gap(10).children(|ui| {
                let mut tab = state.modals.assessment.tab;
                let (tab_changed, hdr_resp) = ui.row().w_fill().children_with_response(|ui| {
                    ui.segmented(&mut tab).small().w_fill().children(|g| {
                        g.item(0, tr_ui(lang, "assess:tab_exam"));
                        g.item(1, tr_ui(lang, "assess:tab_checkup"));
                        g.item(2, tr_ui(lang, "assess:tab_placement"));
                        g.item(3, tr_ui(lang, "assess:tab_report"));
                    })
                });
                crate::views::onboarding::anchor(state, "assessment_header", hdr_resp.rect());
                if tab_changed {
                    state.modals.assessment.tab = tab;
                    if tab == 1 && ctrl.records.db_items.is_empty() {
                        ctrl.dispatch(UserAction::RefreshDb);
                    }
                }

                ui.scroll().w_fill().h_fill().gap(10).children(|ui| match state.modals.assessment.tab {
                    0 => render_exam_tab(ui, ctrl, state, lang),
                    1 => render_checkup_tab(ui, ctrl, state, lang),
                    2 => render_placement_tab(ui, ctrl, state, lang),
                    _ => render_report_tab(ui, ctrl, state, lang),
                });

                if !state.modals.assessment.last_export_status.is_empty() {
                    ui.text(state.modals.assessment.last_export_status.clone())
                        .selectable()
                        .text_sm()
                        .text_color(t.accent);
                }

                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "close")).clicked() {
                        ui.close_dialog(DLG_ASSESSMENT);
                    }
                });
            });
        });
}

fn render_exam_tab(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    lang: Lang,
) {
    let t = ui.theme();
    ui.container(
        Style::column()
            .w_fill()
            .p(14)
            .gap(10)
            .bg(t.muted)
            .border(1, t.border)
            .rounded(t.radius_lg),
    )
    .children(|ui| {
        ui.text(tr_ui(lang, "assess:exam_heading"))
            .selectable()
            .text_size(15.0)
            .font_semibold();
        ui.text(tr_ui(lang, "assess:exam_desc"))
            .selectable()
            .text_sm()
            .muted();

        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text(tr_ui(lang, "assess:start_rank")).text_sm().w(96.0);
            ui.flow().w_fill().gap(6).children(|ui| {
                for (kyu, lbl) in [(18.0, "18K"), (10.0, "10K"), (3.0, "3K"), (-1.0, "2D")] {
                    let active = (state.modals.assessment.exam_start_kyu - kyu).abs() < 0.1;
                    if ui
                        .button(lbl)
                        .small()
                        .variant(if active {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Ghost
                        })
                        .clicked()
                    {
                        state.modals.assessment.exam_start_kyu = kyu;
                    }
                }
            });
        });

        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text(tr_ui(lang, "assess:question_count")).text_sm().w(96.0);
            ui.flow().w_fill().gap(6).children(|ui| {
                for n in [8usize, 12] {
                    let active = state.modals.assessment.exam_len == n;
                    if ui
                        .button(format!("{n}"))
                        .small()
                        .variant(if active {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Ghost
                        })
                        .clicked()
                    {
                        state.modals.assessment.exam_len = n;
                    }
                }
            });
        });

        ui.row().w_fill().gap(8).justify_end().children(|ui| {
            if ctrl.assessment.board_exam_active
                && ui
                    .button(tr_ui(lang, "assess:exit_exam"))
                    .small()
                    .clicked()
            {
                ctrl.dispatch(UserAction::ExitAssessmentExam);
            }
            if ui
                .button(tr_ui(lang, "assess:start_exam_btn"))
                .icon(IconName::Sparkle)
                .primary()
                .clicked()
            {
                let start_kyu = state.modals.assessment.exam_start_kyu;
                let question_count = state.modals.assessment.exam_len;
                ui.close_dialog(DLG_ASSESSMENT);
                ctrl.dispatch(UserAction::StartAdaptiveAssessment {
                    start_kyu,
                    question_count,
                });
            }
        });
    });
}

fn render_checkup_tab(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    lang: Lang,
) {
    let t = ui.theme();
    ui.container(
        Style::column()
            .w_fill()
            .p(12)
            .gap(8)
            .bg(t.muted)
            .border(1, t.border)
            .rounded(t.radius_lg),
    )
    .children(|ui| {
        ui.text(tr_ui(lang, "assess:checkup_heading"))
            .selectable()
            .text_size(15.0)
            .font_semibold();
        ui.text(tr_ui(lang, "assess:checkup_desc"))
            .selectable()
            .text_sm()
            .muted();

        let mut submit_checkup = false;
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            submit_checkup |= ui
                .text_input(&mut ctrl.assessment.checkup_player_hint)
                .w_fill()
                .placeholder(tr_ui(lang, "assess:player_hint_placeholder"))
                .submitted();
            for v in [30u32, 50] {
                let active = ctrl.assessment.checkup_visits == v
                    || (ctrl.assessment.checkup_visits == 0 && v == 30);
                if ui
                    .button(format!("{v}v"))
                    .small()
                    .variant(if active {
                        ButtonVariant::Primary
                    } else {
                        ButtonVariant::Ghost
                    })
                    .clicked()
                {
                    ctrl.assessment.checkup_visits = v;
                }
            }
            if ui
                .button(tr_ui(lang, "assess:fox_shortcut"))
                .icon(IconName::Globe)
                .small()
                .ghost()
                .clicked()
            {
                state.modals.records.tab = 2;
                ui.close_dialog(DLG_ASSESSMENT);
                state.modals.request(ModalId::Records);
            }
        });

        if ctrl.assessment.scan.active {
            let done = ctrl.assessment.scan.completed_games;
            let total = ctrl.assessment.scan.total_games.max(1);
            ui.row()
                .w_fill()
                .p(8)
                .gap(8)
                .items_center()
                .bg(t.accent.alpha(0.10))
                .border(1, t.accent.alpha(0.4))
                .rounded(t.radius_sm)
                .children(|ui| {
                    ui.spinner();
                    ui.text(format!(
                        "{} {done}/{total}",
                        tr_ui(lang, "assess:scan_running")
                    ))
                    .text_sm()
                    .mono();
                    ui.spacer();
                    if ui
                        .button(tr_ui(lang, "assess:scan_stop"))
                        .small()
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::StopAssessmentScan);
                    }
                });
        }

        let items = ctrl.records.db_items.iter().take(20).cloned().collect::<Vec<_>>();
        let selected = ctrl.assessment.selected_checkup_ids.clone();
        let mut toggle_id: Option<u64> = None;
        if items.is_empty() {
            ui.text(tr_ui(lang, "records:empty")).text_sm().muted();
        } else {
            ui.column().w_fill().gap(4).children(|ui| {
                for it in &items {
                    let gid = it.meta.game_id;
                    let is_sel = selected.contains(&gid);
                    let lbl = format!(
                        "#{} {} vs {} ({})",
                        gid,
                        it.meta.pb_raw,
                        it.meta.pw_raw,
                        if it.meta.is_ai_analyzed() { "AI" } else { "-" }
                    );
                    ui.key(format!("chk-g-{gid}"), |ui| {
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            let mut checked = is_sel;
                            ui.checkbox(&mut checked, "");
                            if checked != is_sel {
                                toggle_id = Some(gid);
                            }
                            ui.text(lbl).text_sm().truncate();
                        });
                    });
                }
            });
        }
        if let Some(gid) = toggle_id {
            ctrl.dispatch(UserAction::ToggleAssessmentCheckupGame(gid));
        }

        ui.row().w_fill().gap(8).items_center().justify_end().children(|ui| {
            let chk_n = ctrl.assessment.selected_checkup_ids.len();
            ui.text(format!("{chk_n}/10"))
                .text_sm()
                .mono()
                .muted();
            if ui
                .button(tr_ui(lang, "batch:export_zip"))
                .icon(IconName::Download)
                .small()
                .ghost()
                .disabled(chk_n == 0)
                .clicked()
            {
                let ids = ctrl.assessment.selected_checkup_ids.clone();
                state.file.batch_export_zip_request = Some((
                    crate::app::BatchExportKind::DbGames(ids),
                    format!("lanke_checkup_{chk_n}.zip"),
                ));
            }
            if ui
                .button(tr_ui(lang, "batch:folder_short"))
                .icon(IconName::FolderOpen)
                .small()
                .ghost()
                .disabled(chk_n == 0)
                .clicked()
            {
                let ids = ctrl.assessment.selected_checkup_ids.clone();
                state.file.batch_export_dir_request = Some(crate::app::BatchExportKind::DbGames(ids));
            }
            let start_clicked = ui
                .button(tr_ui(lang, "assess:start_checkup_btn"))
                .icon(IconName::Sparkle)
                .primary()
                .disabled(
                    ctrl.assessment.scan.active || ctrl.assessment.selected_checkup_ids.is_empty(),
                )
                .clicked();
            if (submit_checkup || start_clicked)
                && !ctrl.assessment.scan.active
                && !ctrl.assessment.selected_checkup_ids.is_empty()
            {
                let ids = ctrl.assessment.selected_checkup_ids.clone();
                let hint = ctrl.assessment.checkup_player_hint.clone();
                let visits = if ctrl.assessment.checkup_visits == 0 {
                    30
                } else {
                    ctrl.assessment.checkup_visits
                };
                ctrl.dispatch(UserAction::StartBatchGameCheckup {
                    game_ids: ids,
                    player_name_hint: hint,
                    visits,
                });
            }
        });
    });
}

fn render_placement_tab(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    lang: Lang,
) {
    let t = ui.theme();
    ui.container(
        Style::column()
            .w_fill()
            .p(14)
            .gap(10)
            .bg(t.muted)
            .border(1, t.border)
            .rounded(t.radius_lg),
    )
    .children(|ui| {
        ui.text(tr_ui(lang, "assess:placement_heading"))
            .selectable()
            .text_size(15.0)
            .font_semibold();
        ui.text(tr_ui(lang, "assess:placement_desc"))
            .selectable()
            .text_sm()
            .muted();

        if let Some(s) = ctrl.assessment.placement.as_ref()
            && ctrl.assessment.placement_active
        {
            let ai_lbl = format_go_rank(lang, kyu_to_glicko_rating(s.current_ai_kyu));
            badge_pill(
                ui,
                &format!(
                    "{} {}/{} · {}",
                    tr_ui(lang, "assess:placement_active_tag"),
                    s.current_round + 1,
                    s.total_games,
                    ai_lbl
                ),
                t.accent,
                t.foreground,
            );
        }

        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text(tr_ui(lang, "assess:board_size")).text_sm().w(96.0);
            ui.flow().w_fill().gap(6).children(|ui| {
                for sz in [9u8, 13, 19] {
                    let active = state.modals.assessment.placement_board == sz;
                    if ui
                        .button(format!("{sz}×{sz}"))
                        .small()
                        .variant(if active {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Ghost
                        })
                        .clicked()
                    {
                        state.modals.assessment.placement_board = sz;
                    }
                }
            });
        });

        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text(tr_ui(lang, "assess:rounds")).text_sm().w(96.0);
            ui.flow().w_fill().gap(6).children(|ui| {
                for g in [1u8, 3] {
                    let active = state.modals.assessment.placement_games == g;
                    if ui
                        .button(format!("{g}"))
                        .small()
                        .variant(if active {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Ghost
                        })
                        .clicked()
                    {
                        state.modals.assessment.placement_games = g;
                    }
                }
            });
        });

        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text(tr_ui(lang, "assess:start_rank")).text_sm().w(96.0);
            ui.flow().w_fill().gap(6).children(|ui| {
                for (kyu, lbl) in [(15.0, "15K"), (8.0, "8K"), (3.0, "3K"), (0.0, "1D"), (-3.0, "4D")]
                {
                    let active = (state.modals.assessment.placement_start_kyu - kyu).abs() < 0.1;
                    if ui
                        .button(lbl)
                        .small()
                        .variant(if active {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Ghost
                        })
                        .clicked()
                    {
                        state.modals.assessment.placement_start_kyu = kyu;
                    }
                }
            });
        });

        ui.row().w_fill().gap(8).justify_end().children(|ui| {
            if ctrl.assessment.placement_active
                && ui
                    .button(tr_ui(lang, "assess:end_placement"))
                    .small()
                    .clicked()
            {
                ctrl.dispatch(UserAction::CancelPlacementMatch);
            }
            if ui
                .button(tr_ui(lang, "assess:start_placement_btn"))
                .icon(IconName::Award)
                .primary()
                .clicked()
            {
                let start_kyu = state.modals.assessment.placement_start_kyu;
                let board_size = state.modals.assessment.placement_board;
                let total_games = state.modals.assessment.placement_games;
                ui.close_dialog(DLG_ASSESSMENT);
                ctrl.dispatch(UserAction::StartPlacementMatch {
                    start_kyu,
                    board_size,
                    total_games,
                });
            }
        });
    });
}

fn render_report_tab(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    lang: Lang,
) {
    let t = ui.theme();
    let active_rec = ctrl
        .assessment
        .latest_report
        .clone()
        .or_else(|| ctrl.rating.profile.assessments.last().cloned());
    let Some(rec) = active_rec else {
        ui.container(
            Style::column()
                .w_fill()
                .h(200)
                .items_center()
                .justify_center()
                .gap(8)
                .bg(t.muted)
                .border(1, t.border)
                .rounded(t.radius_lg),
        )
        .children(|ui| {
            ui.icon(IconName::Award)
                .size(32)
                .text_color(t.muted_foreground);
            ui.text(tr_ui(lang, "assess:no_report")).text_sm().muted();
        });
        return;
    };

    render_assessment_report_body(ui, &rec, &ctrl.rating.profile.player_name, lang);

    // Action row.
    ui.flow().w_fill().gap(6).items_center().children(|ui| {
        if ui
            .button(if rec.synced_to_glicko {
                tr_ui(lang, "assess:synced_glicko")
            } else {
                tr_ui(lang, "assess:sync_glicko")
            })
            .small()
            .primary()
            .disabled(rec.synced_to_glicko)
            .clicked()
        {
            ctrl.dispatch(UserAction::SyncAssessmentToGlicko);
        }
        if !ctrl.assessment.wrong_dojo_problems.is_empty()
            && ui
                .button(format!(
                    "{} ({})",
                    tr_ui(lang, "assess:add_wrong_dojo"),
                    ctrl.assessment.wrong_dojo_problems.len()
                ))
                .small()
                .disabled(ctrl.assessment.wrong_imported_to_dojo)
                .clicked()
        {
            ctrl.dispatch(UserAction::AddAssessmentWrongToDojo);
        }
        if ui
            .button(tr_ui(lang, "assess:coach_diag_btn"))
            .icon(IconName::Sparkle)
            .small()
            .disabled(ctrl.assessment.coach_diag_running)
            .clicked()
        {
            ctrl.dispatch(UserAction::RequestAssessmentCoachDiagnosis);
        }
        if ui
            .button(tr_ui(lang, "assess:export_png"))
            .icon(IconName::Download)
            .small()
            .clicked()
        {
            state.file.export_assessment_card_request = true;
        }
    });

    // Coach diagnostic card.
    let diag_text = if !ctrl.assessment.coach_diag_text.is_empty() {
        ctrl.assessment.coach_diag_text.clone()
    } else {
        rec.coach_summary.clone().unwrap_or_default()
    };
    if !diag_text.is_empty() || ctrl.assessment.coach_diag_running {
        ui.container(
            Style::column()
                .w_fill()
                .p(10)
                .gap(6)
                .bg(t.surface)
                .border(1, t.border)
                .rounded(t.radius),
        )
        .children(|ui| {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.text(tr_ui(lang, "assess:coach_diag_title"))
                    .text_sm()
                    .font_semibold();
                if ctrl.assessment.coach_diag_running {
                    ui.spinner();
                }
            });
            ui.text(diag_text).selectable().text_sm();
        });
    }

    // Historical growth curve + clickable past assessments.
    let history = ctrl.rating.profile.assessments.clone();
    if !history.is_empty() {
        ui.container(
            Style::column()
                .w_fill()
                .p(10)
                .gap(6)
                .bg(t.surface)
                .border(1, t.border)
                .rounded(t.radius),
        )
        .children(|ui| {
            ui.text(tr_ui(lang, "assess:growth_title"))
                .text_sm()
                .font_semibold();
            paint_growth_curve(ui, &history, t.accent, t.border, t.muted_foreground);
            let mut pick_id: Option<String> = None;
            ui.flow().w_fill().gap(6).children(|ui| {
                for a in history.iter().rev().take(8) {
                    let is_cur = a.id == rec.id;
                    let lbl = format!(
                        "{} · {:.0}",
                        if is_zh(lang) {
                            &a.estimated_rank_zh
                        } else {
                            &a.estimated_rank_en
                        },
                        a.rating
                    );
                    ui.key(format!("hist-a-{}", a.id), |ui| {
                        if ui
                            .button(lbl)
                            .small()
                            .variant(if is_cur {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Ghost
                            })
                            .clicked()
                            && !is_cur
                        {
                            pick_id = Some(a.id.clone());
                        }
                    });
                }
            });
            if let Some(id) = pick_id {
                ctrl.dispatch(UserAction::SelectAssessmentReport(id));
            }
        });
    }
}

fn is_zh(lang: Lang) -> bool {
    matches!(lang, Lang::ZhCn | Lang::ZhTw)
}

fn render_assessment_report_body(
    ui: &mut Ui<'_>,
    rec: &AssessmentRecord,
    player_name: &str,
    lang: Lang,
) {
    let t = ui.theme();
    let zh = is_zh(lang);
    let rank = if zh {
        &rec.estimated_rank_zh
    } else {
        &rec.estimated_rank_en
    };
    let band = if zh { &rec.band_zh } else { &rec.band_en };
    let mode_lbl = rec.mode.label(lang);
    let conf_lbl = rec.confidence.label(lang);

    // Hero card.
    ui.container(
        Style::column()
            .w_fill()
            .p(12)
            .gap(6)
            .bg(t.muted)
            .border(1, t.border)
            .rounded(t.radius_lg),
    )
    .children(|ui| {
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text(tr_ui(lang, "assess:cert_title"))
                .text_sm()
                .font_semibold();
            ui.spacer();
            badge_pill(ui, mode_lbl, t.accent, t.foreground);
            badge_pill(ui, conf_lbl, t.success, t.foreground);
        });
        ui.row().w_fill().gap(10).items_center().children(|ui| {
            ui.text(rank.clone()).selectable().text_size(26.0).font_bold();
            ui.column().gap(2).children(|ui| {
                ui.text(format!(
                    "{player_name} · {band} · {:.0} ± {:.0}",
                    rec.rating, rec.rd
                ))
                .selectable()
                .text_sm()
                .mono()
                .muted();
                let mut metrics = format!("{} {}", tr_ui(lang, "assess:samples"), rec.sample_count);
                if let Some(a) = rec.avg_acpl {
                    metrics.push_str(&format!(" · ACPL {a:.2}"));
                }
                if let Some(top1) = rec.top1_rate {
                    metrics.push_str(&format!(" · Top-1 {:.1}%", top1 * 100.0));
                }
                if let Some(bl) = rec.blunders_per_100 {
                    metrics.push_str(&format!(" · B/100 {bl:.1}"));
                }
                ui.text(metrics).selectable().text_sm().mono().muted();
            });
        });
    });

    // 5-axis radar + progress breakdown.
    ui.row().w_fill().gap(10).items_center().children(|ui| {
        paint_assessment_radar(ui, rec, lang, t.accent, t.border, t.foreground, t.muted_foreground);
        ui.column().w_fill().gap(6).children(|ui| {
            for (lbl, val) in [
                (tr_ui(lang, "radar:opening"), rec.radar.opening),
                (tr_ui(lang, "radar:fighting"), rec.radar.fighting),
                (tr_ui(lang, "radar:whole_board"), rec.radar.whole_board),
                (tr_ui(lang, "radar:endgame"), rec.radar.endgame),
                (tr_ui(lang, "radar:stability"), rec.radar.stability),
            ] {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.text(lbl).text_sm().w(62.0);
                    ui.progress((val / 100.0).clamp(0.0, 1.0)).w_fill();
                    ui.text(format!("{val:.0}")).text_sm().mono().w(28.0);
                });
            }
            if !rec.weaknesses.is_empty() {
                ui.flow().w_fill().gap(4).items_center().children(|ui| {
                    ui.text(tr_ui(lang, "assess:weaknesses"))
                        .text_sm()
                        .muted();
                    for w in &rec.weaknesses {
                        badge_pill(
                            ui,
                            if zh { w.label_zh() } else { w.label_en() },
                            t.warning,
                            t.foreground,
                        );
                    }
                });
            }
        });
    });
}

fn paint_assessment_radar(
    ui: &mut Ui<'_>,
    rec: &AssessmentRecord,
    lang: Lang,
    accent: Color,
    grid_col: Color,
    fg_col: Color,
    muted_col: Color,
) {
    let vals = [
        rec.radar.opening as f32,
        rec.radar.fighting as f32,
        rec.radar.whole_board as f32,
        rec.radar.endgame as f32,
        rec.radar.stability as f32,
    ];
    let labels = [
        tr_ui(lang, "radar:opening"),
        tr_ui(lang, "radar:fighting"),
        tr_ui(lang, "radar:whole_board"),
        tr_ui(lang, "radar:endgame"),
        tr_ui(lang, "radar:stability"),
    ];
    ui.canvas(210.0, 185.0).paint(|p| {
        let (w, h) = p.size();
        let cx = w * 0.5;
        let cy = h * 0.52;
        let max_r = (w.min(h) * 0.34).max(40.0);
        let pt = |i: usize, frac: f32| -> (f32, f32) {
            let ang = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / 5.0;
            (cx + ang.cos() * max_r * frac, cy + ang.sin() * max_r * frac)
        };
        for ring in [0.33f32, 0.66, 1.0] {
            let mut path = VectorPath::new();
            for i in 0..5 {
                let (x, y) = pt(i, ring);
                if i == 0 {
                    path.move_to(x, y);
                } else {
                    path.line_to(x, y);
                }
            }
            path.close();
            p.stroke_path(&path, StrokeStyle::new(1.0), grid_col.alpha(0.7));
        }
        for i in 0..5 {
            let (x, y) = pt(i, 1.0);
            p.line((cx, cy), (x, y), 0.8, grid_col.alpha(0.5));
        }
        let mut poly = VectorPath::new();
        for (i, &v) in vals.iter().enumerate() {
            let (x, y) = pt(i, (v / 100.0).clamp(0.08, 1.0));
            if i == 0 {
                poly.move_to(x, y);
            } else {
                poly.line_to(x, y);
            }
        }
        poly.close();
        p.fill_path(&poly, FillRule::NonZero, accent.alpha(0.22));
        p.stroke_path(&poly, StrokeStyle::new(2.0), accent);

        let font = Font::ui(10.0);
        for (i, lbl) in labels.iter().enumerate() {
            let (lx, ly) = pt(i, 1.24);
            let tw = p.measure(font, lbl);
            p.text(font, (lx - tw * 0.5, ly - 5.0), lbl, if vals[i] < 60.0 { muted_col } else { fg_col });
        }
    });
}

fn paint_growth_curve(
    ui: &mut Ui<'_>,
    records: &[AssessmentRecord],
    line_col: Color,
    grid_col: Color,
    text_col: Color,
) {
    let pts: Vec<(f64, f64)> = records.iter().map(|r| (r.rating, r.rd)).collect();
    ui.canvas(cpui::Sizing::FILL, 108.0).paint(|p| {
        let (w, h) = p.size();
        let pad_l = 42.0;
        let pad_r = 14.0;
        let pad_t = 12.0;
        let pad_b = 14.0;
        let uw = (w - pad_l - pad_r).max(1.0);
        let uh = (h - pad_t - pad_b).max(1.0);
        let min_r = pts
            .iter()
            .map(|(r, rd)| r - rd * 0.5)
            .fold(f64::INFINITY, f64::min)
            .min(1200.0);
        let max_r = pts
            .iter()
            .map(|(r, rd)| r + rd * 0.5)
            .fold(f64::NEG_INFINITY, f64::max)
            .max(min_r + 200.0);
        let span = (max_r - min_r).max(100.0);
        let x_at = |i: usize| {
            if pts.len() <= 1 {
                pad_l + uw * 0.5
            } else {
                pad_l + i as f32 / (pts.len() - 1) as f32 * uw
            }
        };
        let y_at = |v: f64| pad_t + (1.0 - ((v - min_r) / span) as f32).clamp(0.0, 1.0) * uh;
        p.line((pad_l, pad_t), (w - pad_r, pad_t), 0.8, grid_col.alpha(0.5));
        p.line((pad_l, pad_t + uh * 0.5), (w - pad_r, pad_t + uh * 0.5), 0.8, grid_col.alpha(0.4));
        p.line((pad_l, pad_t + uh), (w - pad_r, pad_t + uh), 0.8, grid_col.alpha(0.5));
        let font = Font::ui(9.0);
        p.text(font, (4.0, pad_t - 4.0), format!("{max_r:.0}"), text_col);
        p.text(font, (4.0, pad_t + uh - 6.0), format!("{min_r:.0}"), text_col);

        if pts.len() >= 2 {
            let mut band = VectorPath::new();
            for (i, &(r, rd)) in pts.iter().enumerate() {
                let (x, y) = (x_at(i), y_at(r + rd * 0.5));
                if i == 0 {
                    band.move_to(x, y);
                } else {
                    band.line_to(x, y);
                }
            }
            for (i, &(r, rd)) in pts.iter().enumerate().rev() {
                band.line_to(x_at(i), y_at(r - rd * 0.5));
            }
            band.close();
            p.fill_path(&band, FillRule::NonZero, line_col.alpha(0.14));

            let mut line = VectorPath::new();
            for (i, &(r, _)) in pts.iter().enumerate() {
                let (x, y) = (x_at(i), y_at(r));
                if i == 0 {
                    line.move_to(x, y);
                } else {
                    line.line_to(x, y);
                }
            }
            p.stroke_path(&line, StrokeStyle::new(2.0), line_col);
        }
        for (i, &(r, _)) in pts.iter().enumerate() {
            let (x, y) = (x_at(i), y_at(r));
            p.rounded(Rect::new(x - 3.0, y - 3.0, 6.0, 6.0), 3.0, line_col);
        }
    });
}

struct ExportAssessmentCardApp {
    rec: AssessmentRecord,
    player_name: String,
    lang: Lang,
}

impl cpui::App for ExportAssessmentCardApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        ui.container(Style::column().w_fill().h_fill().p(18).gap(10).bg(t.background))
            .children(|ui| {
                render_assessment_report_body(ui, &self.rec, &self.player_name, self.lang);
                if let Some(summary) = &self.rec.coach_summary
                    && !summary.is_empty()
                {
                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(10)
                            .gap(4)
                            .bg(t.surface)
                            .border(1, t.border)
                            .rounded(t.radius),
                    )
                    .children(|ui| {
                        ui.text(tr_ui(self.lang, "assess:coach_diag_title"))
                            .text_sm()
                            .font_semibold();
                        ui.text(summary.clone()).text_sm();
                    });
                }
            });
    }
}

/// Render an assessment certificate PNG headlessly via pure-CPU `cpui::Offscreen`.
pub fn export_assessment_certificate_png(
    rec: &AssessmentRecord,
    player_name: &str,
    path: &Path,
    lang: Lang,
    dark: bool,
) -> Result<(), String> {
    if path.as_os_str().is_empty() || path.is_dir() {
        return Err("无效的测评证书输出路径".into());
    }
    let width = 760u32;
    let height = 540u32;
    let mut target = Offscreen::new(width as f32, height as f32, 1.0)
        .map_err(|e| format!("无法初始化离屏渲染器: {e:?}"))?;
    let mut ctx = Context::new(build_theme(dark, 0x0D9488));
    let mut app = ExportAssessmentCardApp {
        rec: rec.clone(),
        player_name: player_name.to_string(),
        lang,
    };
    for _ in 0..2 {
        ctx.frame(&mut target, &mut app);
    }
    let snapshot = target.snapshot();
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for &px in &snapshot.pixels {
        rgba.push(((px >> 16) & 0xFF) as u8);
        rgba.push(((px >> 8) & 0xFF) as u8);
        rgba.push((px & 0xFF) as u8);
        rgba.push(0xFF);
    }
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, snapshot.width, snapshot.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("PNG 编码失败: {e}"))?;
        writer
            .write_image_data(&rgba)
            .map_err(|e| format!("PNG 写入失败: {e}"))?;
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }
    kata_core::write_file_atomic(path, &png_bytes).map_err(|e| format!("保存测评证书失败: {e}"))
}
