//! Game report dialog (P0-7): correct (non-inverted) mistake bucket order,
//! All / Opening / Midgame / Endgame depth tabs via
//! `kata_ai::depth_filter_from_fractions`, `AI Top1 / Top5 / Complexity`
//! stats and the active language. M7-10: the player cards carry the game
//! names (PB/PW), player type / AI strategy and a rank estimate.

use cpui::Ui;

use crate::app::AppUiState;
use crate::controller::AppController;
use crate::i18n::{tr_key, tr_ui};

use super::DLG_REPORT;

/// Depth tab: 0 = all, 1 = opening, 2 = midgame, 3 = endgame.
#[derive(Debug, Clone, Default)]
pub struct ReportState {
    pub depth_tab: usize,
    /// Mistake list side filter: 0 = all, 1 = black, 2 = white.
    pub side_filter: usize,
    cached_key: Option<(u64, u64, u64, usize)>,
    cached_data: Option<(
        kata_ai::GameReport,
        Vec<kata_ai::AnnotatedMove>,
        kata_ai::SkillRadar,
        kata_ai::SkillRadar,
    )>,
}

pub fn report_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    ui.dialog(DLG_REPORT)
        .title(tr_key(lang, "analysis:report"))
        .children(|ui| {
            // Depth filter -> cached by (game_gen, tree_view_rev, tree_analysis_rev, depth_tab)
            // so hover animations do not rescan the whole game tree every frame.
            let cache_key = (
                ctrl.game.game_gen,
                ctrl.tree_view_rev,
                ctrl.tree_analysis_rev,
                state.modals.report.depth_tab,
            );
            if state.modals.report.cached_key != Some(cache_key)
                || state.modals.report.cached_data.is_none()
            {
                let size = ctrl.game.tree.board_size;
                let depth_filter = match state.modals.report.depth_tab {
                    1 => Some(kata_ai::depth_filter_from_fractions(size, 0.0, 0.14)),
                    2 => Some(kata_ai::depth_filter_from_fractions(size, 0.14, 0.4)),
                    3 => Some(kata_ai::depth_filter_from_fractions(size, 0.4, 10.0)),
                    _ => None,
                };
                let report = kata_ai::generate_game_report(
                    &ctrl.game,
                    &ctrl.config.trainer.eval_thresholds,
                    depth_filter,
                );
                let annotations = kata_ai::annotate_game(
                    &ctrl.game.tree,
                    &kata_ai::AnnotationThresholds::default(),
                );
                let radar_b =
                    kata_ai::compute_skill_radar(&report, kata_core::Color::Black, &annotations);
                let radar_w =
                    kata_ai::compute_skill_radar(&report, kata_core::Color::White, &annotations);
                state.modals.report.cached_key = Some(cache_key);
                state.modals.report.cached_data = Some((report, annotations, radar_b, radar_w));
            }
            let Some((report, annotations, radar_b, radar_w)) =
                state.modals.report.cached_data.clone()
            else {
                return;
            };
            let thresholds = &report.thresholds;
            // M9-19: tier dots follow the trainer eval palette so the
            // red-green colourblind theme recolors them too.
            let colourblind = ctrl.config.trainer.theme == "theme:red-green-colourblind";
            ui.column().w_fill().gap(8).children(|ui| {
                let body_max_h = super::dialog_scroll_max_h(ui, 470.0, 210.0);
                ui.scroll().w_fill().max_h(body_max_h).gap(8).children(|ui| {
                    ui.row().gap(12).w_fill().children(|ui| {
                        report_player_card(ui, ctrl, &report.black, kata_core::Color::Black);
                        report_player_card(ui, ctrl, &report.white, kata_core::Color::White);
                    });
                    // Depth tabs: 全部 / 布局 / 中盘 / 官子.
                    let mut tab = state.modals.report.depth_tab;
                    let changed = ui.segmented(&mut tab).small().w_fill().children(|group| {
                        group.item(0, tr_key(lang, "Entire Game"));
                        group.item(1, tr_key(lang, "Opening"));
                        group.item(2, tr_key(lang, "Midgame"));
                        group.item(3, tr_key(lang, "Endgame"));
                    });
                    if changed {
                        state.modals.report.depth_tab = tab;
                    }
                    // Phase A: 5-axis skill radar summary (always full game).
                    let t = ui.theme();
                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                        ui.text(tr_ui(lang, "radar:title")).selectable()
                            .text_sm()
                            .font_semibold();
                        ui.text(format!("({})", tr_key(lang, "Entire Game"))).selectable()
                            .text_size(11.0)
                            .muted();
                    });
                    ui.container(
                        cpui::Style::column()
                            .w_fill()
                            .p(8)
                            .gap(3)
                            .bg(t.muted)
                            .rounded(t.radius),
                    )
                    .children(|ui| {
                        let axes = [
                            ("radar:opening", radar_b.opening, radar_w.opening),
                            ("radar:fighting", radar_b.fighting, radar_w.fighting),
                            ("radar:whole_board", radar_b.whole_board, radar_w.whole_board),
                            ("radar:endgame", radar_b.endgame, radar_w.endgame),
                            ("radar:stability", radar_b.stability, radar_w.stability),
                        ];
                        for (key, b, w) in axes {
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                ui.text(tr_ui(lang, key)).selectable().text_sm().w(110.0);
                                ui.text(format!(
                                    "{} {:5.1}",
                                    tr_key(lang, "short color B"),
                                    b
                                )).selectable()
                                .text_sm()
                                .mono()
                                .w(90.0);
                                ui.text(format!(
                                    "{} {:5.1}",
                                    tr_key(lang, "short color W"),
                                    w
                                )).selectable()
                                .text_sm()
                                .mono()
                                .w(90.0);
                            });
                        }
                    });
                    ui.text(tr_ui(lang, "mistakes_by_loss")).selectable()
                        .text_sm()
                        .font_semibold();
                    ui.column().gap(3).children(|ui| {
                        // `mistake_buckets` ASCEND in severity ([0] = best …
                        // [n-1] = worst): display rows worst-first by reading the
                        // bucket at `len - 1 - i`, so `≥ 12.0` blunders and
                        // `< 0.5` good moves align with their real counts (P0-7).
                        for i in 0..thresholds.len() {
                            let bucket = thresholds.len() - 1 - i;
                            let black = report
                                .black
                                .mistake_buckets
                                .get(bucket)
                                .copied()
                                .unwrap_or(0);
                            let white = report
                                .white
                                .mistake_buckets
                                .get(bucket)
                                .copied()
                                .unwrap_or(0);
                            let label = if i == 0 {
                                format!("≥ {:.1} {}", thresholds[0], tr_ui(lang, "pts_unit"))
                            } else {
                                format!("{:.1}–{:.1}", thresholds[i], thresholds[i - 1])
                            };
                            let dot_color = crate::theme::eval_class_color_themed(i, colourblind);
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                ui.canvas(10, 10).pointer_events_none().paint(move |p| {
                                    p.circle((5.0, 5.0), 3.4, 1.6, dot_color);
                                });
                                ui.text(label).selectable()
                                    .text_sm()
                                    .w(if lang.is_cjk() { 150.0 } else { 170.0 });
                                ui.text(format!("{} {black}", tr_key(lang, "short color B"))).selectable()
                                    .text_sm()
                                    .w(70.0);
                                ui.text(format!("{} {white}", tr_key(lang, "short color W"))).selectable()
                                    .text_sm()
                                    .w(70.0);
                            });
                        }
                    });
                    // Clickable mistakes list (up to 20, filtered by side) linking jump -> Dojo.
                    let side_filter = state.modals.report.side_filter;
                    let mut top_blunders: Vec<(kata_core::NodeId, usize, kata_core::Color, f64, String)> =
                        annotations
                            .iter()
                            .filter_map(|a| {
                                if side_filter == 1 && a.player != kata_core::Color::Black {
                                    return None;
                                }
                                if side_filter == 2 && a.player != kata_core::Color::White {
                                    return None;
                                }
                                let pl = a.points_lost?;
                                if pl < 1.5 {
                                    return None;
                                }
                                let gtp = ctrl
                                    .game
                                    .tree
                                    .node(a.node_id)
                                    .primary_move()
                                    .map(|m| m.to_gtp())
                                    .unwrap_or_default();
                                Some((a.node_id, a.depth, a.player, pl, gtp))
                            })
                            .collect();
                    top_blunders.sort_by(|a, b| b.3.total_cmp(&a.3));
                    top_blunders.truncate(20);
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text(tr_ui(lang, "report:top_blunders"))
                            .selectable()
                            .text_sm()
                            .font_semibold();
                        ui.spacer();
                        let mut sf = state.modals.report.side_filter;
                        if ui.segmented(&mut sf).small().children(|g| {
                            g.item(0, tr_ui(lang, "report:side_all"));
                            g.item(1, tr_key(lang, "short color B"));
                            g.item(2, tr_key(lang, "short color W"));
                        }) {
                            state.modals.report.side_filter = sf;
                        }
                    });
                    if !top_blunders.is_empty() {
                        ui.column().w_fill().gap(4).children(|ui| {
                            for (nid, depth, player, pl, gtp) in top_blunders {
                                let side = if player == kata_core::Color::Black {
                                    tr_key(lang, "short color B")
                                } else {
                                    tr_key(lang, "short color W")
                                };
                                ui.key(format!("rpt-blunder-{}", nid.0), |ui| {
                                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                                        ui.text(format!("#{depth} · {side} {gtp}"))
                                            .selectable()
                                            .text_sm()
                                            .mono()
                                            .w(110.0);
                                        ui.text(format!("-{pl:.1} {}", tr_ui(lang, "pts_unit")))
                                            .selectable()
                                            .text_sm()
                                            .text_color(t.danger);
                                        ui.spacer();
                                        if ui
                                            .button(tr_ui(lang, "report:jump_node"))
                                            .small()
                                            .ghost()
                                            .clicked()
                                        {
                                            ctrl.dispatch(crate::actions::UserAction::JumpToNode(nid));
                                            ui.close_dialog(DLG_REPORT);
                                        }
                                        if ui
                                            .button(tr_ui(lang, "dojo:extract_mistake"))
                                            .small()
                                            .clicked()
                                        {
                                            ctrl.dispatch(crate::actions::UserAction::JumpToNode(nid));
                                            ctrl.dispatch(
                                                crate::actions::UserAction::ExtractCurrentMistakeToDojo,
                                            );
                                            ui.close_dialog(DLG_REPORT);
                                        }
                                    });
                                });
                            }
                        });
                    }
                });
                ui.column().w_fill().gap(6).children(|ui| {
                    ui.flow().w_fill().gap(6).items_center().children(|ui| {
                        if ui
                            .button(tr_ui(lang, "coach:explain_summary"))
                            .icon(cpui::IconName::Sparkle)
                            .small()
                            .clicked()
                        {
                            ctrl.dispatch(crate::actions::UserAction::ExplainGameSummary);
                            ui.close_dialog(DLG_REPORT);
                            state.modals.request(super::ModalId::CoachPanel);
                        }
                        if ui
                            .button(tr_ui(lang, "report:collect_mistakes"))
                            .icon(cpui::IconName::PlusCircle)
                            .small()
                            .clicked()
                        {
                            ctrl.dispatch(crate::actions::UserAction::ExtractAllMistakesToDojo);
                            ui.close_dialog(DLG_REPORT);
                            state.modals.dojo.topic_filter = 6;
                            state.modals.request(super::ModalId::Dojo);
                        }
                        if ui
                            .button(tr_ui(lang, "battle_card:open"))
                            .icon(cpui::IconName::FileText)
                            .small()
                            .clicked()
                        {
                            ui.close_dialog(DLG_REPORT);
                            state.modals.request(super::ModalId::BattleCard);
                        }
                    });
                    ui.row().w_fill().justify_end().children(|ui| {
                        if ui.button(tr_ui(lang, "close")).primary().clicked() {
                            ui.close_dialog(DLG_REPORT);
                        }
                    });
                });
            });
        });
}

fn report_player_card(
    ui: &mut Ui<'_>,
    ctrl: &AppController,
    stats: &kata_ai::PlayerReportStats,
    color: kata_core::Color,
) {
    use cpui::Style;
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    // M7-10: card header carries the player name (PB/PW), the player
    // type / AI strategy and a rank estimate (upstream refreshes
    // `player_infos` from `players_info`, popups.py:1073-1085: sgf_rank
    // for humans, calculated rank for AI).
    let info = ctrl.game.player_info(color);
    let fallback = if color == kata_core::Color::Black {
        tr_ui(lang, "black_player")
    } else {
        tr_ui(lang, "white_player")
    };
    let name = if info.name.is_empty() {
        fallback
    } else {
        info.name.clone()
    };
    let type_label = if info.is_ai() {
        tr_key(lang, "player:ai")
    } else {
        tr_key(lang, "player:human")
    };
    // Subtypes are translation keys ("ai:default", "game:teach", ...).
    let strategy_label = kata_core::tr(lang, &info.subtype);
    let rank = if info.is_human() {
        info.sgf_rank.clone().unwrap_or_else(|| "-".into())
    } else {
        info.calculated_rank
            .or(stats.estimated_rank)
            .map(|r| kata_ai::format_rank_label(r, lang))
            .unwrap_or_else(|| "-".into())
    };
    ui.container(
        Style::column()
            .w_fill()
            .p(8)
            .gap(4)
            .bg(t.muted)
            .rounded(t.radius),
    )
    .children(|ui| {
        ui.text(name).selectable().font_semibold();
        ui.text(format!("{type_label} · {strategy_label} · {rank}")).selectable()
            .text_sm();
        crate::cpui_compat::stat_card(
            ui,
            &tr_ui(lang, "report:hawk_eye"),
            &stats
                .hawk_eye_score
                .map(|s| format!("{s:.1}"))
                .unwrap_or_else(|| "-".into()),
        );
        crate::cpui_compat::stat_card(
            ui,
            &tr_key(lang, "stat:accuracy"),
            &stats
                .accuracy
                .map(|a| format!("{a:.1}%"))
                .unwrap_or_else(|| "-".into()),
        );
        crate::cpui_compat::stat_card(
            ui,
            &tr_key(lang, "estimated strength"),
            &stats
                .estimated_rank
                .map(|r| kata_ai::format_rank_label(r, lang))
                .unwrap_or_else(|| "-".into()),
        );
        crate::cpui_compat::stat_card(
            ui,
            &tr_key(lang, "header:num moves"),
            &stats.num_moves.to_string(),
        );
        crate::cpui_compat::stat_card(
            ui,
            &tr_key(lang, "stat:meanpointloss"),
            &format!("{:.2}", stats.mean_point_loss),
        );
        // AI Top1 / Top5 match rates + complexity (P0-7).
        let moves = stats.num_moves.max(1);
        crate::cpui_compat::stat_card(
            ui,
            &tr_key(lang, "stat:aitopmove"),
            &format!(
                "{:.1}%",
                stats.top_move_matches as f64 * 100.0 / moves as f64
            ),
        );
        crate::cpui_compat::stat_card(
            ui,
            &tr_ui(lang, "report:ai_top3"),
            &format!(
                "{:.1}%",
                stats.ai_top3_matches as f64 * 100.0 / moves as f64
            ),
        );
        crate::cpui_compat::stat_card(
            ui,
            &tr_key(lang, "stat:aitop5"),
            &format!(
                "{:.1}%",
                stats.ai_top5_matches as f64 * 100.0 / moves as f64
            ),
        );
        crate::cpui_compat::stat_card(
            ui,
            &tr_ui(lang, "complexity"),
            &format!("{:.3}", stats.complexity.max(0.0)),
        );
    });
}
