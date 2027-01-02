//! Glicko-2 rating, original campaigns (让子关/十番棋/擂台升降赛), and
//! AI self-play presets right sheet (`DLG_RATING`, 760px wide).

use cpui::{Color, Font, IconName, Path, StrokeStyle, Style, Ui};
use kata_core::{
    Color as GoColor, builtin_campaigns, format_go_rank_en, format_go_rank_zh,
};

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::badge_pill;
use crate::i18n::tr_ui;

use super::{DLG_RATING, ModalId};

#[derive(Debug, Clone, Default)]
pub struct RatingDraft {
    pub opponent_name: String,
    pub opponent_rating: f64,
    pub campaign_tab: usize,
    /// 0 = Black, 1 = White (used to credit the right side's 5-axis radar).
    pub player_color_idx: usize,
    pub cached_est_key: Option<(u64, u64, usize)>,
    pub cached_est_rank: String,
}

impl RatingDraft {
    pub fn reset(&mut self) {
        if self.opponent_name.is_empty() {
            self.opponent_name = "AI 切磋对手".into();
        }
        if self.opponent_rating <= 0.0 {
            self.opponent_rating = 1500.0;
        }
    }
}

pub fn rating_sheet(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    ui.sheet(DLG_RATING)
        .side(cpui::Side::Right)
        .size(760.0)
        .title(tr_ui(lang, "rating:title"))
        .children(|ui| {
            let t = ui.theme();
            let presets = builtin_campaigns();
            let rank_zh = format_go_rank_zh(ctrl.rating.profile.glicko.rating);
            let rank_en = format_go_rank_en(ctrl.rating.profile.glicko.rating);
            let avg_radar = ctrl.rating.profile.average_radar(20);
            let est_fallback = if avg_radar.is_none() {
                let key = (
                    ctrl.game.game_gen,
                    ctrl.tree_analysis_rev,
                    ctrl.game.tree.nodes.len(),
                );
                if state.modals.rating.cached_est_key != Some(key) {
                    let report = kata_ai::generate_game_report(
                        &ctrl.game,
                        &ctrl.config.trainer.eval_thresholds,
                        None,
                    );
                    let anns = state.annotations_for(ctrl);
                    state.modals.rating.cached_est_rank =
                        kata_ai::compute_skill_radar(&report, GoColor::Black, &anns)
                            .estimated_rank_label;
                    state.modals.rating.cached_est_key = Some(key);
                }
                state.modals.rating.cached_est_rank.clone()
            } else {
                String::new()
            };
            ui.column().w_fill().h_fill().gap(10).children(|ui| {
                ui.scroll().w_fill().h_fill().gap(10).children(|ui| {
                    // Dual-track strength comparison cards.
                    let (_, header_resp) = ui.row().w_fill().gap(10).children_with_response(|ui| {
                        ui.container(
                            Style::column()
                                .w_fill()
                                .p(10)
                                .gap(4)
                                .bg(t.muted)
                                .border(1, t.border)
                                .rounded(t.radius),
                        )
                        .children(|ui| {
                            ui.text(tr_ui(lang, "rating:track_match")).selectable()
                                .text_size(11.0)
                                .muted();
                            ui.row().w_fill().gap(6).items_center().children(|ui| {
                                ui.text(format!("{rank_zh} ({rank_en})")).selectable()
                                    .text_size(18.0)
                                    .font_semibold();
                                badge_pill(
                                    ui,
                                    &format!(
                                        "{:.0} ± {:.0}",
                                        ctrl.rating.profile.glicko.rating,
                                        ctrl.rating.profile.glicko.rd
                                    ),
                                    t.accent,
                                    t.foreground,
                                );
                            });
                            ui.text(format!(
                                "{} {} / {} {} / {} {}",
                                tr_ui(lang, "rating:wins"),
                                ctrl.rating.profile.wins,
                                tr_ui(lang, "rating:losses"),
                                ctrl.rating.profile.losses,
                                tr_ui(lang, "rating:draws"),
                                ctrl.rating.profile.draws,
                            )).selectable()
                            .text_sm()
                            .mono()
                            .muted();
                        });

                        ui.container(
                            Style::column()
                                .w_fill()
                                .p(10)
                                .gap(4)
                                .bg(t.muted)
                                .border(1, t.border)
                                .rounded(t.radius),
                        )
                        .children(|ui| {
                            ui.text(tr_ui(lang, "rating:track_accuracy")).selectable()
                                .text_size(11.0)
                                .muted();
                            let est_label = avg_radar
                                .as_ref()
                                .map(|r| r.estimated_rank_label.clone())
                                .unwrap_or_else(|| est_fallback.clone());
                            ui.text(est_label).selectable().text_size(18.0).font_semibold();
                            if let Some(r) = &avg_radar {
                                ui.text(format!(
                                    "{} {:.0} · {} {:.0} · {} {:.0}",
                                    tr_ui(lang, "radar:opening"),
                                    r.opening,
                                    tr_ui(lang, "radar:fighting"),
                                    r.fighting,
                                    tr_ui(lang, "radar:endgame"),
                                    r.endgame
                                )).selectable()
                                .text_size(11.0)
                                .mono()
                                .muted();
                            } else {
                                ui.text(tr_ui(lang, "rating:no_radar_history")).selectable()
                                    .text_sm()
                                    .muted();
                            }
                        });
                    });
                    crate::views::onboarding::anchor(state, "rating_header", header_resp.rect());

                    // Glicko-2 rating trend curve.
                    let points: Vec<f64> = ctrl
                        .rating
                        .profile
                        .history
                        .iter()
                        .rev()
                        .take(30)
                        .map(|h| h.rating_after)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect();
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
                        ui.row().w_fill().items_center().children(|ui| {
                            ui.text(tr_ui(lang, "rating:trend_title")).selectable()
                                .text_sm()
                                .font_semibold();
                            ui.spacer();
                            ui.text(format!(
                                "{} {}",
                                ctrl.rating.profile.games_played,
                                tr_ui(lang, "rating:games_unit")
                            )).selectable()
                            .text_size(11.0)
                            .mono()
                            .muted();
                        });
                        paint_rating_curve(ui, &points, t.accent, t.border, t.muted_foreground, lang);
                    });

                    // Quick rated game recording.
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
                        ui.text(tr_ui(lang, "rating:record_game")).selectable()
                            .text_sm()
                            .font_semibold();
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            let mut c_idx = state.modals.rating.player_color_idx;
                            let changed = ui.segmented(&mut c_idx).small().children(|g| {
                                g.item(0, tr_ui(lang, "dojo:color_black"));
                                g.item(1, tr_ui(lang, "dojo:color_white"));
                            });
                            if changed {
                                state.modals.rating.player_color_idx = c_idx;
                            }
                            let recorded_color = if state.modals.rating.player_color_idx == 1 {
                                GoColor::White
                            } else {
                                GoColor::Black
                            };
                            ui.text_input(&mut state.modals.rating.opponent_name)
                                .w(130.0)
                                .placeholder(tr_ui(lang, "rating:opponent_placeholder"));
                            let mut opp_r = state.modals.rating.opponent_rating as f32;
                            ui.number_input(&mut opp_r, 100.0..=3500.0).w(96.0);
                            state.modals.rating.opponent_rating = opp_r as f64;
                            ui.spacer();
                            if ui
                                .button(tr_ui(lang, "rating:record_win"))
                                .small()
                                .primary()
                                .clicked()
                            {
                                ctrl.dispatch(UserAction::RecordRatedGame {
                                    player_color: recorded_color,
                                    score: 1.0,
                                    opponent_name: state.modals.rating.opponent_name.clone(),
                                    opponent_rating: state.modals.rating.opponent_rating,
                                });
                            }
                            if ui
                                .button(tr_ui(lang, "rating:record_draw"))
                                .small()
                                .clicked()
                            {
                                ctrl.dispatch(UserAction::RecordRatedGame {
                                    player_color: recorded_color,
                                    score: 0.5,
                                    opponent_name: state.modals.rating.opponent_name.clone(),
                                    opponent_rating: state.modals.rating.opponent_rating,
                                });
                            }
                            if ui
                                .button(tr_ui(lang, "rating:record_loss"))
                                .small()
                                .clicked()
                            {
                                ctrl.dispatch(UserAction::RecordRatedGame {
                                    player_color: recorded_color,
                                    score: 0.0,
                                    opponent_name: state.modals.rating.opponent_name.clone(),
                                    opponent_rating: state.modals.rating.opponent_rating,
                                });
                            }
                        });
                    });

                    // Original challenge campaigns (让子关 / 十番棋 / 擂台升降赛).
                    let mut tab = state.modals.rating.campaign_tab;
                    let changed = ui.segmented(&mut tab).small().w_fill().children(|g| {
                        for (i, p) in presets.iter().enumerate() {
                            g.item(i, p.kind.label(lang));
                        }
                    });
                    if changed {
                        state.modals.rating.campaign_tab = tab;
                    }
                    if let Some(preset) = presets.get(state.modals.rating.campaign_tab) {
                        let st = ctrl
                            .rating
                            .profile
                            .campaigns
                            .get(&preset.id)
                            .cloned()
                            .unwrap_or_default();
                        let stage_idx = st.stage_index.min(preset.stages.len().saturating_sub(1));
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
                                ui.text(preset.title_zh.clone()).selectable()
                                    .text_sm()
                                    .font_semibold();
                                if st.completed {
                                    badge_pill(
                                        ui,
                                        &tr_ui(lang, "rating:completed"),
                                        t.success,
                                        t.foreground,
                                    );
                                }
                                ui.spacer();
                                if ui
                                    .button(tr_ui(lang, "rating:start_stage"))
                                    .icon(IconName::Play)
                                    .small()
                                    .primary()
                                    .clicked()
                                {
                                    ctrl.dispatch(UserAction::StartCampaignStage {
                                        campaign_id: preset.id.clone(),
                                    });
                                    ui.close_dialog(DLG_RATING);
                                }
                            });
                            ui.text(preset.description_zh.clone()).selectable().text_size(11.0).muted();
                            if let Some(stage) = preset.stages.get(stage_idx) {
                                ui.text(format!(
                                    "{} ({}/{}) · {} · W{} / L{} / D{} (需 {} 胜)",
                                    stage.title_zh,
                                    stage_idx + 1,
                                    preset.stages.len(),
                                    stage.opponent_name_zh,
                                    st.stage_wins,
                                    st.stage_losses,
                                    st.stage_draws,
                                    stage.wins_needed
                                )).selectable()
                                .text_sm()
                                .mono();
                            }
                            if !ctrl.rating.profile.badges.is_empty() {
                                ui.flow().gap(6).children(|ui| {
                                    for badge in &ctrl.rating.profile.badges {
                                        badge_pill(ui, badge, t.warning, t.foreground);
                                    }
                                });
                            }
                        });
                    }

                    // AI Self-play reference presets (Z16).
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
                        ui.text(tr_ui(lang, "rating:selfplay_title")).selectable()
                            .text_sm()
                            .font_semibold();
                        ui.row().w_fill().gap(8).children(|ui| {
                            if ui
                                .button(tr_ui(lang, "rating:preset_pro"))
                                .icon(IconName::Cpu)
                                .small()
                                .clicked()
                            {
                                ctrl.dispatch(UserAction::StartSelfplayPreset("pro_modern".into()));
                                ui.close_dialog(DLG_RATING);
                            }
                            if ui
                                .button(tr_ui(lang, "rating:preset_classical"))
                                .icon(IconName::Sparkle)
                                .small()
                                .clicked()
                            {
                                ctrl.dispatch(UserAction::StartSelfplayPreset(
                                    "classical_vs_modern".into(),
                                ));
                                ui.close_dialog(DLG_RATING);
                            }
                        });
                    });

                    if let Some(err) = ctrl.rating.last_error.clone() {
                        ui.text(err).selectable().text_sm().text_color(t.danger);
                    }
                });

                // Pinned footer.
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui
                        .button(tr_ui(lang, "coach:explain_summary"))
                        .icon(IconName::Sparkle)
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::ExplainGameSummary);
                        ui.close_dialog(DLG_RATING);
                        state.modals.request(ModalId::CoachPanel);
                    }
                    if ui
                        .button(tr_ui(lang, "assess:title"))
                        .icon(IconName::Award)
                        .clicked()
                    {
                        ui.close_dialog(DLG_RATING);
                        state.modals.request(ModalId::Assessment);
                    }
                    if ui
                        .button(tr_ui(lang, "battle_card:open"))
                        .icon(IconName::FileText)
                        .clicked()
                    {
                        ui.close_dialog(DLG_RATING);
                        state.modals.request(ModalId::BattleCard);
                    }
                    if ui.button(tr_ui(lang, "close")).primary().clicked() {
                        ui.close_dialog(DLG_RATING);
                    }
                });
            });
        });
}

fn paint_rating_curve(
    ui: &mut Ui<'_>,
    points: &[f64],
    line_color: Color,
    grid_color: Color,
    text_color: Color,
    lang: kata_core::Lang,
) {
    let pts = points.to_vec();
    let empty_msg = crate::i18n::tr_bi(
        lang,
        "完成对局并点击定级后显示评分趋势曲线",
        "Finish and rate games to view your rating trend",
    );
    ui.canvas(680, 96).pointer_events_none().paint(move |p| {
        let (w, h) = p.size();
        let pad_x = 38.0;
        let pad_y = 12.0;
        let inner_w = (w - pad_x - 12.0).max(1.0);
        let inner_h = (h - pad_y * 2.0).max(1.0);
        for i in 0..=2 {
            let y = pad_y + inner_h * (i as f32 / 2.0);
            p.line((pad_x, y), (w - 12.0, y), 1.0, grid_color);
        }
        if pts.len() < 2 {
            let font = Font::ui(11.0);
            p.text(font, (pad_x + 12.0, h * 0.5 - 7.0), &empty_msg, text_color);
            return;
        }
        let min_r = pts.iter().copied().fold(f64::INFINITY, f64::min) - 30.0;
        let max_r = pts.iter().copied().fold(f64::NEG_INFINITY, f64::max) + 30.0;
        let span = (max_r - min_r).max(60.0);
        let font = Font::ui(10.0);
        p.text(font, (2.0, pad_y - 5.0), format!("{max_r:.0}"), text_color);
        p.text(font, (2.0, h - pad_y - 6.0), format!("{min_r:.0}"), text_color);

        let mut path = Path::new();
        for (i, &r) in pts.iter().enumerate() {
            let x = pad_x + inner_w * (i as f32 / (pts.len() - 1) as f32);
            let t = ((r - min_r) / span) as f32;
            let y = pad_y + inner_h * (1.0 - t);
            if i == 0 {
                path.move_to(x, y);
            } else {
                path.line_to(x, y);
            }
            p.circle((x, y), 2.5, 1.5, line_color);
        }
        p.stroke_path(&path, StrokeStyle::new(2.0), line_color);
    });
}
