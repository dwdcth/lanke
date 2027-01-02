//! Battle Card right sheet (`DLG_BATTLE_CARD`, 720px wide) with pure-CPU
//! vector 5-axis pentagon radar chart (`cpui::Path`) and headless PNG export.

use std::path::Path;

use cpui::{
    Color, Context, FillRule, Font, IconName, Offscreen, Path as VectorPath, StrokeStyle, Style, Ui,
};
use kata_core::Lang;

use crate::app::AppUiState;
use crate::controller::{AppController, BattleCardSnapshot};
use crate::cpui_compat::badge_pill;
use crate::i18n::tr_ui;
use crate::theme::build_theme;

use super::DLG_BATTLE_CARD;

/// Unconditionally polled save-file dialog key for exporting the battle card PNG.
pub const FD_EXPORT_BATTLE_CARD: &str = "export-battle-card";

#[derive(Debug, Clone, Default)]
pub struct BattleCardCache {
    pub key: Option<(u64, u64, u64)>,
    pub snapshot: Option<BattleCardSnapshot>,
}

pub fn battle_card_sheet(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    let t = ui.theme();
    ui.sheet(DLG_BATTLE_CARD)
        .side(cpui::Side::Right)
        .size(720.0)
        .title(tr_ui(lang, "battle_card:title"))
        .children(|ui| {
            let cache_key = (ctrl.game.game_gen, ctrl.tree_view_rev, ctrl.tree_analysis_rev);
            if state.modals.battle_card_cache.key != Some(cache_key)
                || state.modals.battle_card_cache.snapshot.is_none()
            {
                state.modals.battle_card_cache.snapshot = Some(ctrl.build_battle_card_snapshot());
                state.modals.battle_card_cache.key = Some(cache_key);
            }
            let Some(snap) = state.modals.battle_card_cache.snapshot.clone() else {
                return;
            };
            ui.column().w_fill().h_fill().gap(10).children(|ui| {
                ui.scroll().w_fill().h_fill().gap(10).children(|ui| {
                    render_battle_card_body(ui, &snap, lang);
                    if !ctrl.rating.last_battle_card_status.is_empty() {
                        ui.text(ctrl.rating.last_battle_card_status.clone()).selectable()
                            .text_sm()
                            .text_color(t.accent);
                    }
                });
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui
                        .button(tr_ui(lang, "coach:explain_summary"))
                        .icon(IconName::Sparkle)
                        .clicked()
                    {
                        ctrl.dispatch(crate::actions::UserAction::ExplainGameSummary);
                        ui.close_dialog(DLG_BATTLE_CARD);
                        state.modals.request(super::ModalId::CoachPanel);
                    }
                    if ui
                        .button(tr_ui(lang, "battle_card:export_png"))
                        .icon(IconName::Download)
                        .primary()
                        .clicked()
                    {
                        state.file.export_battle_card_request = true;
                    }
                    if ui.button(tr_ui(lang, "close")).clicked() {
                        ui.close_dialog(DLG_BATTLE_CARD);
                    }
                });
            });
        });
}

fn render_battle_card_body(ui: &mut Ui<'_>, snap: &BattleCardSnapshot, lang: Lang) {
    let t = ui.theme();
    // Header card: title, players, ruleset, result.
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
            ui.text(snap.title.clone()).selectable().text_size(16.0).font_semibold();
            ui.spacer();
            badge_pill(ui, &snap.result_label, t.accent, t.foreground);
        });
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text(format!("{} (B)  vs  {} (W)", snap.black_name, snap.white_name)).selectable()
                .text_sm()
                .font_medium()
                .truncate();
            ui.spacer();
            ui.text(format!(
                "{} · {} {}",
                snap.ruleset_label,
                snap.move_count,
                tr_ui(lang, "battle_card:moves_unit")
            )).selectable()
            .text_size(11.0)
            .mono()
            .muted();
        });
    });

    // Pure-CPU vector 5-axis pentagon radar chart + right summary metrics.
    ui.row().w_fill().gap(10).children(|ui| {
        ui.container(
            Style::column()
                .w(310.0)
                .p(10)
                .gap(4)
                .bg(t.surface)
                .border(1, t.border)
                .rounded(t.radius),
        )
        .children(|ui| {
            ui.text(tr_ui(lang, "radar:title")).selectable().text_sm().font_semibold();
            let labels = [
                tr_ui(lang, "radar:opening"),
                tr_ui(lang, "radar:fighting"),
                tr_ui(lang, "radar:whole_board"),
                tr_ui(lang, "radar:endgame"),
                tr_ui(lang, "radar:stability"),
            ];
            let b_vals = [
                snap.black_radar.opening,
                snap.black_radar.fighting,
                snap.black_radar.whole_board,
                snap.black_radar.endgame,
                snap.black_radar.stability,
            ];
            let w_vals = [
                snap.white_radar.opening,
                snap.white_radar.fighting,
                snap.white_radar.whole_board,
                snap.white_radar.endgame,
                snap.white_radar.stability,
            ];
            paint_radar_pentagon(
                ui,
                labels,
                b_vals,
                w_vals,
                t.accent,
                t.warning,
                t.border,
                t.foreground,
            );
            ui.row().w_fill().gap(10).justify_center().children(|ui| {
                ui.text(format!("■ {}", tr_ui(lang, "dojo:color_black"))).selectable()
                    .text_size(11.0)
                    .text_color(t.accent);
                ui.text(format!("■ {}", tr_ui(lang, "dojo:color_white"))).selectable()
                    .text_size(11.0)
                    .text_color(t.warning);
            });
        });

        ui.column().w_fill().gap(8).children(|ui| {
            // Dual-track strength summary.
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
                ui.text(format!(
                    "{} ({:.0} ± {:.0})",
                    snap.glicko_rank_zh, snap.glicko_rating, snap.glicko_rd
                )).selectable()
                .text_sm()
                .font_semibold();
                ui.text(format!(
                    "{}: {}",
                    tr_ui(lang, "rating:track_accuracy"),
                    snap.estimated_rank_zh
                )).selectable()
                .text_sm()
                .muted();
            });

            // Annotation counts (!! / ! / ?! / ? / ??).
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
                ui.text(tr_ui(lang, "battle_card:annotations")).selectable()
                    .text_sm()
                    .font_semibold();
                ui.flow().gap(6).children(|ui| {
                    badge_pill(
                        ui,
                        &format!("!! {}", snap.brilliant_count),
                        t.accent,
                        t.foreground,
                    );
                    badge_pill(ui, &format!("! {}", snap.good_count), t.success, t.foreground);
                    badge_pill(
                        ui,
                        &format!("?! {}", snap.inaccuracy_count),
                        t.warning,
                        t.foreground,
                    );
                    badge_pill(
                        ui,
                        &format!("? {}", snap.mistake_count),
                        t.warning,
                        t.foreground,
                    );
                    badge_pill(
                        ui,
                        &format!("?? {}", snap.blunder_count),
                        t.danger,
                        t.foreground,
                    );
                });
            });

            if !snap.badges.is_empty() {
                ui.flow().gap(6).children(|ui| {
                    for badge in &snap.badges {
                        badge_pill(ui, badge, t.warning, t.foreground);
                    }
                });
            }
        });
    });

    // Mini score-lead curve.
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
        ui.text(tr_ui(lang, "battle_card:score_curve")).selectable()
            .text_sm()
            .font_semibold();
        paint_score_curve(ui, &snap.score_series, t.accent, t.border, t.muted_foreground);
    });
}

#[allow(clippy::too_many_arguments)]
fn paint_radar_pentagon(
    ui: &mut Ui<'_>,
    labels: [String; 5],
    black_vals: [f64; 5],
    white_vals: [f64; 5],
    black_col: Color,
    white_col: Color,
    grid_col: Color,
    text_col: Color,
) {
    ui.canvas(286, 224).pointer_events_none().paint(move |p| {
        let (w, h) = p.size();
        let cx = w * 0.5;
        let cy = h * 0.52;
        let radius = 72.0_f32;
        let vertex = |i: usize, scale: f32| -> (f32, f32) {
            let angle = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::TAU / 5.0;
            (cx + radius * scale * angle.cos(), cy + radius * scale * angle.sin())
        };

        // Concentric pentagon grid rings.
        for ring in [0.25_f32, 0.5, 0.75, 1.0] {
            let mut poly = VectorPath::new();
            for i in 0..5 {
                let (x, y) = vertex(i, ring);
                if i == 0 {
                    poly.move_to(x, y);
                } else {
                    poly.line_to(x, y);
                }
            }
            poly.close();
            p.stroke_path(&poly, StrokeStyle::new(1.0), grid_col);
        }
        // Radial axes + labels.
        let font = Font::ui(11.0);
        for (i, label) in labels.iter().enumerate() {
            let (ax, ay) = vertex(i, 1.0);
            p.line((cx, cy), (ax, ay), 1.0, grid_col);
            let (lx, ly) = vertex(i, 1.24);
            let tw = p.measure(font, label);
            p.text(font, (lx - tw * 0.5, ly - 7.0), label, text_col);
        }

        let draw_series = |p: &mut cpui::Painter<'_>, vals: [f64; 5], color: Color, fill_alpha: f32| {
            let mut poly = VectorPath::new();
            for (i, &val) in vals.iter().enumerate() {
                let s = (val / 100.0).clamp(0.05, 1.0) as f32;
                let (x, y) = vertex(i, s);
                if i == 0 {
                    poly.move_to(x, y);
                } else {
                    poly.line_to(x, y);
                }
            }
            poly.close();
            p.fill_path(&poly, FillRule::NonZero, color.alpha(fill_alpha));
            p.stroke_path(&poly, StrokeStyle::new(2.0), color);
        };
        draw_series(p, white_vals, white_col, 0.14);
        draw_series(p, black_vals, black_col, 0.24);
    });
}

fn paint_score_curve(
    ui: &mut Ui<'_>,
    series: &[f64],
    line_col: Color,
    grid_col: Color,
    text_col: Color,
) {
    let pts = series.to_vec();
    ui.canvas(650, 92).pointer_events_none().paint(move |p| {
        let (w, h) = p.size();
        let mid_y = h * 0.5;
        p.line((8.0, mid_y), (w - 8.0, mid_y), 1.0, grid_col);
        if pts.len() < 2 {
            let font = Font::ui(11.0);
            p.text(font, (16.0, mid_y - 7.0), "—", text_col);
            return;
        }
        let max_abs = pts
            .iter()
            .map(|v| v.abs())
            .fold(10.0_f64, f64::max)
            .min(40.0);
        let mut path = VectorPath::new();
        for (i, &v) in pts.iter().enumerate() {
            let x = 8.0 + (w - 16.0) * (i as f32 / (pts.len() - 1) as f32);
            let y = mid_y - ((v / max_abs).clamp(-1.0, 1.0) as f32) * (h * 0.42);
            if i == 0 {
                path.move_to(x, y);
            } else {
                path.line_to(x, y);
            }
        }
        p.stroke_path(&path, StrokeStyle::new(2.0), line_col);
    });
}

struct ExportCardApp {
    snap: BattleCardSnapshot,
    lang: Lang,
}

impl cpui::App for ExportCardApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        ui.container(Style::column().w_fill().h_fill().p(16).gap(10).bg(t.background))
            .children(|ui| {
                render_battle_card_body(ui, &self.snap, self.lang);
            });
    }
}

/// Render `snap` headlessly via pure-CPU `cpui::Offscreen` and atomically write a PNG.
pub fn export_battle_card_png(
    snap: &BattleCardSnapshot,
    path: &Path,
    lang: Lang,
    dark: bool,
) -> Result<(), String> {
    if path.as_os_str().is_empty() || path.is_dir() {
        return Err("无效的战报卡输出路径".into());
    }
    let width = 880u32;
    let height = 560u32;
    let mut target = Offscreen::new(width as f32, height as f32, 1.0)
        .map_err(|e| format!("无法初始化离屏渲染器: {e:?}"))?;
    let mut ctx = Context::new(build_theme(dark, 0x0D9488));
    let mut app = ExportCardApp {
        snap: snap.clone(),
        lang,
    };
    // Two layout passes ensure fonts & flex measurements settle cleanly.
    for _ in 0..2 {
        ctx.frame(&mut target, &mut app);
    }
    let snapshot = target.snapshot();
    // CPUI Offscreen returns packed 0xAARRGGBB pixels; write opaque RGBA8 card.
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
    kata_core::write_file_atomic(path, &png_bytes).map_err(|e| format!("保存战报卡失败: {e}"))
}
