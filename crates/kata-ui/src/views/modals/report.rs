//! Game report dialog (P0-7): correct (non-inverted) mistake bucket order,
//! All / Opening / Midgame / Endgame depth tabs via
//! `kata_ai::depth_filter_from_fractions`, `AI Top1 / Top5 / Complexity`
//! stats and the active language.

use cpui::Ui;

use crate::app::AppUiState;
use crate::controller::AppController;
use crate::i18n::tr;

use super::DLG_REPORT;

/// Depth tab: 0 = all, 1 = opening, 2 = midgame, 3 = endgame.
#[derive(Debug, Clone, Copy, Default)]
pub struct ReportState {
    pub depth_tab: usize,
}

pub fn report_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    let zh = matches!(lang, kata_core::Lang::ZhCn);
    ui.dialog(DLG_REPORT)
        .title(tr(lang, "对局报告", "Game report"))
        .children(|ui| {
            // Depth filter -> the report is regenerated per tab.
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
            let thresholds = &report.thresholds;
            ui.column().gap(8).w_fill().max_h(520.0).children(|ui| {
                ui.row().gap(12).w_fill().children(|ui| {
                    report_player_card(ui, ctrl, &report.black, kata_core::Color::Black);
                    report_player_card(ui, ctrl, &report.white, kata_core::Color::White);
                });
                // Depth tabs: 全部 / 布局 / 中盘 / 收官.
                let mut tab = state.modals.report.depth_tab;
                let changed = ui.segmented(&mut tab).small().w_fill().children(|group| {
                    group.item(0, tr(lang, "全部", "All"));
                    group.item(1, tr(lang, "布局", "Opening"));
                    group.item(2, tr(lang, "中盘", "Midgame"));
                    group.item(3, tr(lang, "收官", "Endgame"));
                });
                if changed {
                    state.modals.report.depth_tab = tab;
                }
                ui.text(tr(lang, "失误分布（按损失点数分级）", "Mistakes by point loss"))
                    .text_sm()
                    .font_semibold();
                ui.column().gap(3).children(|ui| {
                    // `mistake_buckets` ASCEND in severity ([0] = best …
                    // [n-1] = worst): display rows worst-first by reading the
                    // bucket at `len - 1 - i`, so `≥ 12.0` blunders and
                    // `< 0.5` good moves align with their real counts (P0-7).
                    for i in 0..thresholds.len() {
                        let bucket = thresholds.len() - 1 - i;
                        let black = report.black.mistake_buckets.get(bucket).copied().unwrap_or(0);
                        let white = report.white.mistake_buckets.get(bucket).copied().unwrap_or(0);
                        let label = if i == 0 {
                            format!("≥ {:.1} {}", thresholds[0], tr(lang, "目", "pts"))
                        } else {
                            format!("{:.1}–{:.1}", thresholds[i], thresholds[i - 1])
                        };
                        let dot_color = crate::theme::eval_class_color(i);
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            ui.canvas(10, 10).pointer_events_none().paint(move |p| {
                                p.circle((5.0, 5.0), 3.4, 1.6, dot_color);
                            });
                            ui.text(label).text_sm().w(if zh { 150.0 } else { 170.0 });
                            ui.text(format!("{} {black}", tr(lang, "黑", "B")))
                                .text_sm()
                                .w(70.0);
                            ui.text(format!("{} {white}", tr(lang, "白", "W")))
                                .text_sm()
                                .w(70.0);
                        });
                    }
                });
                ui.row().gap(8).w_fill().justify_end().children(|ui| {
                    if ui.button(tr(lang, "关闭", "Close")).primary().clicked() {
                        ui.close_dialog(DLG_REPORT);
                    }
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
    let label = if color == kata_core::Color::Black {
        tr(lang, "黑方", "Black")
    } else {
        tr(lang, "白方", "White")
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
        ui.text(label).font_semibold();
        crate::cpui_compat::stat_card(
            ui,
            &tr(lang, "准确率", "Accuracy"),
            &stats
                .accuracy
                .map(|a| format!("{a:.1}%"))
                .unwrap_or_else(|| "-".into()),
        );
        crate::cpui_compat::stat_card(
            ui,
            &tr(lang, "估计段位", "Est. rank"),
            &stats
                .estimated_rank
                .map(|r| kata_ai::format_rank_label(r, lang))
                .unwrap_or_else(|| "-".into()),
        );
        crate::cpui_compat::stat_card(
            ui,
            &tr(lang, "着数", "Moves"),
            &stats.num_moves.to_string(),
        );
        crate::cpui_compat::stat_card(
            ui,
            &tr(lang, "平均损失", "Mean loss"),
            &format!("{:.2}", stats.mean_point_loss),
        );
        // AI Top1 / Top5 match rates + complexity (P0-7).
        let moves = stats.num_moves.max(1);
        crate::cpui_compat::stat_card(
            ui,
            &tr(lang, "AI Top1 一致", "AI Top1"),
            &format!("{:.1}%", stats.top_move_matches as f64 * 100.0 / moves as f64),
        );
        crate::cpui_compat::stat_card(
            ui,
            &tr(lang, "AI Top5 一致", "AI Top5"),
            &format!("{:.1}%", stats.ai_top5_matches as f64 * 100.0 / moves as f64),
        );
        crate::cpui_compat::stat_card(
            ui,
            &tr(lang, "复杂度", "Complexity"),
            &format!("{:.3}", stats.complexity.max(0.0)),
        );
    });
}
