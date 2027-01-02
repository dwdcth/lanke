//! Dual-curve score & winrate graph over the moves:
//! `目数` blue + `胜率` green + `点损` gold (M9-38) drawn simultaneously,
//! dynamic axis ranges rounded to 5/10-point steps (M9-37), textured
//! gradient background with a layered grid (M10-14), vertical cursor +
//! drag-scrub navigation and a collapsible panel header (M10-21).
//!
//! Dual-curve score & winrate rendering helpers:
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372).

use cpui::{Color, ColorStop, FillRule, Font, GradientShape, Path as VectorPath, Rect, Sizing, StrokeStyle, Ui};
use kata_core::{Lang, NodeId};

use crate::actions::UserAction;
use crate::controller::AppController;
use crate::cpui_compat::pill_button;
use crate::i18n::tr_key;
use crate::view_model::GraphViewModel;
use crate::views::controls::studio::{
    PANEL_GRAPH, collapse_chevron, panel_open, panel_option, save_panel_state,
};

type GraphCacheKey = (u64, NodeId, u64, u64, bool, bool);

/// UI-local state for the graph card.
pub struct GraphState {
    /// Toggle pills (any combination can be on).
    pub show_score: bool,
    pub show_winrate: bool,
    /// M9-38: per-move point loss curve (upstream `show_pointloss`).
    pub show_pointloss: bool,
    /// Hovered sample index for crosshair readout pill.
    pub hover_idx: Option<usize>,
    /// Memoized graph view model + aligned pointloss vector.
    cached: Option<(GraphCacheKey, std::sync::Arc<GraphViewModel>, std::sync::Arc<Vec<f64>>)>,
}

impl GraphState {
    pub fn new() -> Self {
        Self {
            show_score: true,
            show_winrate: true,
            show_pointloss: false,
            hover_idx: None,
            cached: None,
        }
    }

    pub fn view_model_for(
        &mut self,
        ctrl: &AppController,
    ) -> (std::sync::Arc<GraphViewModel>, std::sync::Arc<Vec<f64>>) {
        let key = (
            ctrl.game.game_gen,
            ctrl.game.current,
            ctrl.tree_view_rev,
            ctrl.tree_analysis_rev,
            ctrl.guess.active,
            ctrl.config.ui_state.winrate_perspective_current,
        );
        if let Some((ck, vm, pl)) = &self.cached
            && *ck == key
        {
            return (std::sync::Arc::clone(vm), std::sync::Arc::clone(pl));
        }
        let vm = std::sync::Arc::new(GraphViewModel::build(ctrl));
        let pl = std::sync::Arc::new(
            vm.points
                .iter()
                .map(|pt| {
                    ctrl.game
                        .tree
                        .points_lost(pt.node)
                        .map(|v| v.max(0.0))
                        .unwrap_or(f64::NAN)
                })
                .collect(),
        );
        self.cached = Some((key, std::sync::Arc::clone(&vm), std::sync::Arc::clone(&pl)));
        (vm, pl)
    }
}

impl Default for GraphState {
    fn default() -> Self {
        Self::new()
    }
}

const SCORE_BLUE: Color = Color::hex(0x2F6FED);
const WINRATE_GREEN: Color = Color::hex(0x21A366);
/// Upstream `Theme.POINTLOSS_COLOR` (yellow) tuned for both light/dark
/// themes; markers use the upstream dark-yellow `POINTLOSS_MARKER_COLOR`.
const POINTLOSS_GOLD: Color = Color::hex(0xD4A017);
const POINTLOSS_MARKER: Color = Color::hex(0x8A7508);

const BLUNDER_RING: Color = Color::hex(0xE03131);
const MISTAKE_RING: Color = Color::hex(0xF59E0B);
const INACCURACY_RING: Color = Color::hex(0x8B5CF6);
const STONE_BLACK_CORE: Color = Color::hex(0x18181B);
const STONE_WHITE_CORE: Color = Color::hex(0xF8FAFC);

/// Reserved strip on the right of the plot for the score axis labels
/// (`B+scale` / `Jigo` / `W+scale`). Shared by the painter and the pointer
/// hit-testing so clicks land on the curve position they see.
const RIGHT_GUTTER: f32 = 34.0;
/// Symmetric padding around the plot area.
const PAD: f32 = 6.0;

/// Declare the graph card: collapsible header (title + curve pills + chevron,
/// M10-21) and the interactive canvas below it (skips building when collapsed).
pub fn declare_cached(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut GraphState) {
    let lang = ctrl.config.general.parsed_lang();
    if let Some(b) = panel_option(ctrl, PANEL_GRAPH, "score") {
        state.show_score = b;
    }
    if let Some(b) = panel_option(ctrl, PANEL_GRAPH, "winrate") {
        state.show_winrate = b;
    }
    if let Some(b) = panel_option(ctrl, PANEL_GRAPH, "points") {
        state.show_pointloss = b;
    }
    let open = panel_open(ctrl, PANEL_GRAPH);
    if !open {
        let title = tr_key(lang, "closedlabel:scoregraph");
        ui.row().w_fill().justify_between().children(|ui| {
            let hdr_r = ui.text(title.clone()).selectable().text_sm().muted().response();
            crate::views::onboarding::tip(ui, &hdr_r, ctrl, "studio_graph", "");
            if collapse_chevron(ui, false, &title) {
                save_panel_state(
                    ctrl,
                    PANEL_GRAPH,
                    true,
                    &[
                        ("score", state.show_score),
                        ("winrate", state.show_winrate),
                        ("points", state.show_pointloss),
                    ],
                );
            }
        });
        return;
    }
    let (vm, pointloss) = state.view_model_for(ctrl);
    declare_with_data(ui, ctrl, &vm, &pointloss, state);
}

fn declare_with_data(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    vm: &GraphViewModel,
    pointloss: &[f64],
    state: &mut GraphState,
) {
    let lang = ctrl.config.general.parsed_lang();
    if let Some(b) = panel_option(ctrl, PANEL_GRAPH, "score") {
        state.show_score = b;
    }
    if let Some(b) = panel_option(ctrl, PANEL_GRAPH, "winrate") {
        state.show_winrate = b;
    }
    if let Some(b) = panel_option(ctrl, PANEL_GRAPH, "points") {
        state.show_pointloss = b;
    }
    let open = panel_open(ctrl, PANEL_GRAPH);

    // P1-4: share AnnotationThresholds with board/coach annotate_game so graph rings
    // match move severity annotations 1-to-1 (including winrate collapse blunders).
    let ann = kata_ai::AnnotationThresholds::default();

    let title = tr_key(lang, "closedlabel:scoregraph");
    ui.column().w_fill().gap(4).children(|ui| {
        let mut pill_hit: Option<u8> = None;
        let mut toggle_panel = false;
        ui.row().w_fill().justify_between().children(|ui| {
            let hdr_r = if open {
                ui.text(title.clone())
                    .selectable()
                    .text_sm()
                    .font_semibold()
                    .response()
            } else {
                ui.text(title.clone()).selectable().text_sm().muted().response()
            };
            crate::views::onboarding::tip(ui, &hdr_r, ctrl, "studio_graph", "");
            if open {
                ui.row().gap(4).children(|ui| {
                    let score_label = tr_key(lang, "tab:score");
                    if pill_button(ui, &score_label, state.show_score, &score_label) {
                        pill_hit = Some(0);
                    }
                    let wr_label = tr_key(lang, "tab:winrate");
                    if pill_button(ui, &wr_label, state.show_winrate, &wr_label) {
                        pill_hit = Some(1);
                    }
                    // M9-38: point loss curve toggle (upstream "points").
                    let pl_label = tr_key(lang, "tab:points");
                    if pill_button(ui, &pl_label, state.show_pointloss, &pl_label) {
                        pill_hit = Some(2);
                    }
                });
            }
            if collapse_chevron(ui, open, &title) {
                toggle_panel = true;
            }
        });
        match pill_hit {
            Some(0) => state.show_score = !state.show_score,
            Some(1) => state.show_winrate = !state.show_winrate,
            Some(_) => state.show_pointloss = !state.show_pointloss,
            None => {}
        }
        if pill_hit.is_some() || toggle_panel {
            save_panel_state(
                ctrl,
                PANEL_GRAPH,
                if toggle_panel { !open } else { open },
                &[
                    ("score", state.show_score),
                    ("winrate", state.show_winrate),
                    ("points", state.show_pointloss),
                ],
            );
        }
        if !open {
            return;
        }
        let canvas = ui
            .canvas(Sizing::FILL, 128)
            .track_pointer()
            .paint(|p| paint_graph(vm, pointloss, &ann, state, lang, p));
        let rect = canvas.rect();
        state.hover_idx = if canvas.hovered() {
            ui.pointer()
                .and_then(|(px, _)| index_at_x(vm, px - rect.x, rect.w))
        } else {
            None
        };
        // Click or drag jumps to the move under the pointer (drag-scrub).
        let pointer_down = canvas.hovered() && ui.input().down;
        if (canvas.clicked() || pointer_down)
            && let Some((px, _py)) = ui.pointer()
        {
            let local_x = px - rect.x;
            if let Some(node) = node_at_x(vm, local_x, rect.w)
                && node != ctrl.game.current
            {
                ctrl.dispatch(UserAction::JumpToNode(node));
            }
        }
    });
}

/// Shared pointer-x → sample-index mapping used by both click/scrub and hover readout.
fn index_at_x(vm: &GraphViewModel, local_x: f32, width: f32) -> Option<usize> {
    if vm.points.is_empty() || width <= 0.0 {
        return None;
    }
    let usable = (width - PAD * 2.0 - RIGHT_GUTTER).max(1.0);
    let t = ((local_x - PAD) / usable).clamp(0.0, 1.0);
    let idx = (t * (vm.points.len() - 1) as f32).round() as usize;
    (idx < vm.points.len()).then_some(idx)
}

/// Map a pointer x position to the nearest graph point.
fn node_at_x(vm: &GraphViewModel, local_x: f32, width: f32) -> Option<NodeId> {
    let idx = index_at_x(vm, local_x, width)?;
    vm.points.get(idx).map(|p| p.node)
}

/// Polyline through the finite samples of one series.
fn draw_series(
    p: &mut cpui::Painter<'_>,
    xs: &[f32],
    values: &[f64],
    to_y: &dyn Fn(f64) -> f32,
    color: Color,
) {
    let mut last: Option<(f32, f32)> = None;
    for (i, v) in values.iter().enumerate() {
        if !v.is_finite() {
            last = None;
            continue;
        }
        let (x, y) = (xs[i], to_y(*v));
        if let Some((lx, ly)) = last {
            p.line((lx, ly), (x, y), 2.0, color);
        }
        last = Some((x, y));
    }
}

fn paint_graph(
    vm: &GraphViewModel,
    pointloss: &[f64],
    ann: &kata_ai::AnnotationThresholds,
    state: &GraphState,
    lang: Lang,
    p: &mut cpui::Painter<'_>,
) {
    let t = p.theme();
    let (surface_col, fg_col, muted_fg, muted, grid_color) =
        (t.surface, t.foreground, t.muted_foreground, t.muted, t.border);
    let (w, h) = p.size();
    // M10-14: subtle paper-like background — a vertical surface→muted
    // gradient stands in for upstream `graph_bg.png`, drawn on the CPU.
    p.fill_gradient(
        Rect::new(0.0, 0.0, w, h),
        t.radius,
        GradientShape::Linear(90.0),
        &[ColorStop::new(surface_col, 0.0), ColorStop::new(muted, 1.0)],
    );
    let pad = PAD;
    let right_gutter = RIGHT_GUTTER;
    let usable_w = (w - pad * 2.0 - right_gutter).max(1.0);
    let usable_h = (h - pad * 2.0).max(1.0);
    let plot_right = w - pad - right_gutter;

    // M9-37: dynamic axis ranges from the actual data, rounded up to the
    // upstream granularity (score 5 / winrate 10) with a ±15 minimum
    // (upstream graph.py:130-144).
    let mut score_max_abs = 0.0f64;
    let mut wr_max_abs = 0.0f64;
    for pt in &vm.points {
        if pt.score_black.is_finite() {
            score_max_abs = score_max_abs.max(pt.score_black.abs());
        }
        if pt.winrate_black.is_finite() {
            wr_max_abs = wr_max_abs.max(((pt.winrate_black - 0.5) * 100.0).abs());
        }
    }
    let mut pl_max = 0.0f64;
    for pl in pointloss {
        if pl.is_finite() {
            pl_max = pl_max.max(*pl);
        }
    }
    let score_scale = (score_max_abs / 5.0).ceil().max(3.0) * 5.0;
    let wr_scale = (wr_max_abs / 10.0).ceil().max(2.0) * 10.0;
    let pl_scale = (pl_max / 5.0).ceil().max(1.0) * 5.0;

    // Adaptive score mapping: linear up to ±25 pts, smooth asinh compression
    // beyond ±25 pts so dragon-death swings never crush ±3 pt opening detail.
    // `0.0` stays strictly locked to the horizontal 50% / Jigo midline.
    let use_asinh = score_scale > 25.0;
    let asinh_denom = (score_scale / 12.0).asinh().max(1e-6);
    let score_to_y = |v: f64| -> f32 {
        let norm = if use_asinh {
            ((v / 12.0).asinh() / asinh_denom) * 0.5
        } else {
            v / (2.0 * score_scale)
        };
        pad + (0.5 - (norm as f32).clamp(-0.5, 0.5)) * usable_h
    };
    // Winrate is centered on 50% and scaled like upstream (graph.py:118-120).
    let wr_to_y = |v: f64| -> f32 {
        let pct = (v - 0.5) * 100.0;
        pad + (0.5 - ((pct / (2.0 * wr_scale)) as f32).clamp(-0.5, 0.5)) * usable_h
    };
    // Point loss grows up from the bottom of the plot (graph.py:156-160).
    let pl_to_y =
        |v: f64| -> f32 { pad + (1.0 - ((v / pl_scale) as f32).clamp(0.0, 1.0)) * usable_h };
    let x_of = |i: usize| -> f32 {
        if vm.points.len() <= 1 {
            pad
        } else {
            pad + i as f32 / (vm.points.len() - 1) as f32 * usable_w
        }
    };

    // M10-14: layered grid — faint eighth lines, clearer quarter lines and a
    // solid 50%/Jigo midline for depth.
    let mid = pad + usable_h * 0.5;
    for (frac, width, alpha) in [
        (0.25f32, 0.75f32, 0.55f32),
        (0.75, 0.75, 0.55),
        (0.125, 0.5, 0.28),
        (0.375, 0.5, 0.28),
        (0.625, 0.5, 0.28),
        (0.875, 0.5, 0.28),
    ] {
        let y = pad + usable_h * frac;
        p.line((pad, y), (plot_right, y), width, grid_color.alpha(alpha));
    }
    let mut mid_path = VectorPath::new();
    mid_path.move_to(pad, mid);
    mid_path.line_to(plot_right, mid);
    p.stroke_path(
        &mid_path,
        StrokeStyle::new(1.0).dash(&[4.0, 3.0], 0.0),
        grid_color,
    );
    // Dotted vertical time grid every 10 moves once the game is long enough.
    if vm.points.len() > 30 {
        let mut vgrid = VectorPath::new();
        let mut i = 10;
        while i < vm.points.len().saturating_sub(1) {
            let x = x_of(i);
            vgrid.move_to(x, pad);
            vgrid.line_to(x, h - pad);
            i += 10;
        }
        p.stroke_path(
            &vgrid,
            StrokeStyle::new(0.8).dash(&[3.0, 3.0], 0.0),
            grid_color.alpha(0.30),
        );
    }

    // Resolve perspective and axis text metadata before curves (used by curve
    // transforms, axis labels, and hover readout pill).
    let wr_top = 50.0 + wr_scale;
    let wr_bottom = 50.0 - wr_scale;
    let invert = vm.winrate_perspective_current && vm.next_player == kata_core::Color::White;
    let b_short = kata_core::tr(lang, "short color B");
    let w_short = kata_core::tr(lang, "short color W");
    let (top_side, bot_side) = if invert {
        (w_short.as_str(), b_short.as_str())
    } else {
        (b_short.as_str(), w_short.as_str())
    };
    let jigo = kata_core::tr(lang, "Jigo");

    // Draw the enabled curves.
    let xs: Vec<f32> = (0..vm.points.len()).map(x_of).collect();
    let score_of = |pt: &crate::view_model::GraphPoint| {
        if invert { -pt.score_black } else { pt.score_black }
    };
    let wr_of = |pt: &crate::view_model::GraphPoint| {
        if invert { 1.0 - pt.winrate_black } else { pt.winrate_black }
    };
    if state.show_score {
        // Subtle ±0.5σ confidence band along score curve when score_stdev is finite.
        let mut seg_upper: Vec<(f32, f32)> = Vec::new();
        let mut seg_lower: Vec<(f32, f32)> = Vec::new();
        let flush_band = |p: &mut cpui::Painter<'_>, up: &mut Vec<(f32, f32)>, lo: &mut Vec<(f32, f32)>| {
            if up.len() >= 2 {
                let mut band = VectorPath::new();
                band.move_to(up[0].0, up[0].1);
                for &(x, y) in &up[1..] {
                    band.line_to(x, y);
                }
                for &(x, y) in lo.iter().rev() {
                    band.line_to(x, y);
                }
                band.close();
                p.fill_path(&band, FillRule::NonZero, SCORE_BLUE.alpha(0.11));
            }
            up.clear();
            lo.clear();
        };
        for (i, pt) in vm.points.iter().enumerate() {
            let s = score_of(pt);
            if s.is_finite() && pt.score_stdev.is_finite() && pt.score_stdev > 0.0 {
                let half = pt.score_stdev * 0.5;
                seg_upper.push((xs[i], score_to_y(s + half)));
                seg_lower.push((xs[i], score_to_y(s - half)));
            } else {
                flush_band(p, &mut seg_upper, &mut seg_lower);
            }
        }
        flush_band(p, &mut seg_upper, &mut seg_lower);

        let vals: Vec<f64> = vm.points.iter().map(score_of).collect();
        draw_series(p, &xs, &vals, &score_to_y, SCORE_BLUE);
    }
    if state.show_winrate {
        let vals: Vec<f64> = vm.points.iter().map(wr_of).collect();
        draw_series(p, &xs, &vals, &wr_to_y, WINRATE_GREEN);
    }
    if state.show_pointloss {
        draw_series(p, &xs, pointloss, &pl_to_y, POINTLOSS_GOLD);
    }

    // Mistake / Blunder rings anchored on the curve with inner stone color core.
    if state.show_score || state.show_winrate {
        for (i, pt) in vm.points.iter().enumerate() {
            let Some(color) = pt.played_color else {
                continue;
            };
            let pl = pointloss.get(i).copied().unwrap_or(f64::NAN);
            let wr_drop = if i > 0
                && vm.points[i - 1].winrate_black.is_finite()
                && pt.winrate_black.is_finite()
            {
                let sign = match color {
                    kata_core::Color::Black => 1.0,
                    kata_core::Color::White => -1.0,
                };
                (sign * (vm.points[i - 1].winrate_black - pt.winrate_black)).max(0.0)
            } else {
                0.0
            };
            let is_blunder = (pl.is_finite() && pl >= ann.blunder_points_lost)
                || wr_drop >= ann.blunder_winrate_drop;
            let is_mistake = pl.is_finite() && pl >= ann.mistake_points_lost;
            let is_inaccuracy = pl.is_finite() && pl >= ann.inaccuracy_points_lost;
            if !is_blunder && !is_mistake && !is_inaccuracy {
                continue;
            }
            let anchor_y = if state.show_score && pt.score_black.is_finite() {
                score_to_y(score_of(pt))
            } else if state.show_winrate && pt.winrate_black.is_finite() {
                wr_to_y(wr_of(pt))
            } else {
                continue;
            };
            let x = xs[i];
            let (ring_col, ring_r, ring_w, core_r) = if is_blunder {
                (BLUNDER_RING, 4.6, 2.0, 2.2)
            } else if is_mistake {
                (MISTAKE_RING, 3.8, 1.6, 2.2)
            } else {
                (INACCURACY_RING, 3.0, 1.2, 1.6)
            };
            let core_col = match color {
                kata_core::Color::Black => STONE_BLACK_CORE,
                kata_core::Color::White => STONE_WHITE_CORE,
            };
            p.rounded(
                Rect::new(x - core_r, anchor_y - core_r, core_r * 2.0, core_r * 2.0),
                core_r,
                core_col,
            );
            if color == kata_core::Color::White {
                p.circle((x, anchor_y), core_r, 0.7, STONE_BLACK_CORE.alpha(0.65));
            }
            p.circle((x, anchor_y), ring_r, ring_w, ring_col);
        }
    }

    // Current move: vertical cursor + dots on the enabled curves.
    if let Some((idx, point)) = vm
        .points
        .iter()
        .enumerate()
        .find(|(_, point)| point.is_current)
    {
        let x = x_of(idx);
        p.line((x, pad), (x, h - pad), 1.0, Color::hex(0xE8590C).alpha(0.9));
        if state.show_score && point.score_black.is_finite() {
            p.circle((x, score_to_y(score_of(point))), 3.6, 2.0, SCORE_BLUE);
        }
        if state.show_winrate && point.winrate_black.is_finite() {
            p.circle((x, wr_to_y(wr_of(point))), 3.6, 2.0, WINRATE_GREEN);
        }
        if state.show_pointloss && pointloss.get(idx).is_some_and(|pl| pl.is_finite()) {
            p.circle((x, pl_to_y(pointloss[idx])), 3.6, 2.0, POINTLOSS_GOLD);
        }
    }

    // Hover crosshair vertical line (drawn beneath axis labels).
    let hover = state
        .hover_idx
        .and_then(|hi| vm.points.get(hi).map(|hpt| (hi, hpt, xs[hi])));
    if let Some((_, _, hx)) = hover {
        let mut ch = VectorPath::new();
        ch.move_to(hx, pad);
        ch.line_to(hx, h - pad);
        p.stroke_path(
            &ch,
            StrokeStyle::new(1.0).dash(&[3.0, 2.0], 0.0),
            muted_fg.alpha(0.65),
        );
    }

    // Dynamic axis labels drawn above curves, confidence band, rings, and cursors
    // with compact translucent backdrops so text always stays legible.
    let font = Font::ui(9.0);
    let draw_axis_label =
        |p: &mut cpui::Painter<'_>, x: f32, y: f32, text: &str, color: Color| {
            let tw = p.measure(font, text);
            p.rounded(
                Rect::new(x - 2.0, y - 1.0, tw + 4.0, 12.0),
                3.0,
                surface_col.alpha(0.84),
            );
            p.text(font, (x, y), text, color);
        };
    let wr_top_str = format!("{wr_top:.0}%");
    let wr_bottom_str = format!("{wr_bottom:.0}%");
    draw_axis_label(p, pad + 2.0, pad, &wr_top_str, muted_fg);
    draw_axis_label(p, pad + 2.0, mid - 10.0, "50%", muted_fg);
    draw_axis_label(p, pad + 2.0, h - pad - 10.0, &wr_bottom_str, muted_fg);
    if state.show_pointloss {
        // M9-38: "-scale / 0" markers, dynamically offset past the widest
        // winrate tick so e.g. "100%" never collides with "-5".
        let wr_col_w = p
            .measure(font, &wr_top_str)
            .max(p.measure(font, &wr_bottom_str));
        let pl_x = (pad + 2.0 + wr_col_w + 6.0).max(pad + 26.0);
        draw_axis_label(p, pl_x, pad, &format!("-{:.0}", pl_scale), POINTLOSS_MARKER);
        draw_axis_label(p, pl_x, h - pad - 10.0, "0", POINTLOSS_MARKER);
    }
    let lx = w - pad - right_gutter + 2.0;
    draw_axis_label(
        p,
        lx,
        pad,
        &format!("{top_side}+{:.0}", score_scale),
        muted_fg,
    );
    draw_axis_label(p, lx, mid - 10.0, &jigo, muted_fg);
    draw_axis_label(
        p,
        lx,
        h - pad - 10.0,
        &format!("{bot_side}+{:.0}", score_scale),
        muted_fg,
    );

    // Hover floating readout pill rendered on top of everything.
    if let Some((hi, hpt, hx)) = hover {
        let s_val = score_of(hpt);
        let w_val = wr_of(hpt);
        let mut readout = format!("#{}", hpt.move_number);
        if s_val.is_finite() {
            readout.push_str(&format!(" · {}{s_val:+.1}", top_side));
        }
        if w_val.is_finite() {
            readout.push_str(&format!(" · {:.0}%", w_val * 100.0));
        }
        if let Some(&pl) = pointloss.get(hi)
            && pl.is_finite()
            && pl >= ann.inaccuracy_points_lost
        {
            readout.push_str(&format!(" Δ-{pl:.1}"));
        }
        let rfont = Font::ui(9.0);
        let pill_w = p.measure(rfont, &readout) + 10.0;
        let pill_h = 15.0;
        let pill_x =
            (hx - pill_w * 0.5).clamp(pad + 30.0, (plot_right - pill_w - 2.0).max(pad + 30.0));
        p.rounded(
            Rect::new(pill_x - 1.0, pad, pill_w + 2.0, pill_h + 2.0),
            5.0,
            grid_color,
        );
        p.rounded(
            Rect::new(pill_x, pad + 1.0, pill_w, pill_h),
            4.0,
            surface_col.alpha(0.95),
        );
        p.text(rfont, (pill_x + 5.0, pad + 3.0), &readout, fg_col);
    }
}
