//! Dual-curve score & winrate graph over the moves (KaTrain graph widget):
//! `目数` blue + `胜率` green + `点损` gold (M9-38) drawn simultaneously,
//! dynamic axis ranges rounded to 5/10-point steps (M9-37), textured
//! gradient background with a layered grid (M10-14), vertical cursor +
//! drag-scrub navigation and a collapsible panel header (M10-21).
//!
//! Upstream-Source: katrain/gui/widgets/graph.py (ScoreGraph.update_graph,
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372).

use cpui::{Color, ColorStop, Font, GradientShape, Rect, Sizing, Ui};
use kata_core::{Lang, NodeId};

use crate::actions::UserAction;
use crate::controller::AppController;
use crate::cpui_compat::pill_button;
use crate::i18n::tr_key;
use crate::view_model::GraphViewModel;
use crate::views::controls::studio::{
    PANEL_GRAPH, collapse_chevron, panel_open, panel_option, save_panel_state,
};

/// UI-local state for the graph card.
pub struct GraphState {
    /// Toggle pills (any combination can be on).
    pub show_score: bool,
    pub show_winrate: bool,
    /// M9-38: per-move point loss curve (upstream `show_pointloss`).
    pub show_pointloss: bool,
}

impl GraphState {
    pub fn new() -> Self {
        Self {
            show_score: true,
            show_winrate: true,
            show_pointloss: false,
        }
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

/// Reserved strip on the right of the plot for the score axis labels
/// (`B+scale` / `Jigo` / `W+scale`). Shared by the painter and the pointer
/// hit-testing so clicks land on the curve position they see.
const RIGHT_GUTTER: f32 = 34.0;
/// Symmetric padding around the plot area.
const PAD: f32 = 6.0;

/// Declare the graph card: collapsible header (title + curve pills + chevron,
/// M10-21) and the interactive canvas below it.
pub fn declare(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    vm: GraphViewModel,
    state: &mut GraphState,
) {
    let lang = ctrl.config.general.parsed_lang();
    // M9-46: pills restore from the persisted panel options each frame.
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

    // M9-38: per-node point loss aligned with `vm.points` (upstream
    // `max(0, n.points_lost)` for nodes that have a move and a value).
    let pointloss: Vec<f64> = vm
        .points
        .iter()
        .map(|pt| {
            ctrl.game
                .tree
                .points_lost(pt.node)
                .map(|pl| pl.max(0.0))
                .unwrap_or(f64::NAN)
        })
        .collect();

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
            .paint(|p| paint_graph(&vm, &pointloss, state, lang, p));
        // Click or drag jumps to the move under the pointer (drag-scrub).
        let pointer_down = canvas.hovered() && ui.input().down;
        if (canvas.clicked() || pointer_down)
            && let Some((px, _py)) = ui.pointer()
        {
            let rect = canvas.rect();
            let local_x = px - rect.x;
            if let Some(node) = node_at_x(&vm, local_x, rect.w)
                && node != ctrl.game.current
            {
                ctrl.dispatch(UserAction::JumpToNode(node));
            }
        }
    });
}

/// Map a pointer x position to the nearest graph point.
fn node_at_x(vm: &GraphViewModel, local_x: f32, width: f32) -> Option<NodeId> {
    if vm.points.is_empty() || width <= 0.0 {
        return None;
    }
    // Same usable span as `x_of` in the painter (the right gutter is labels,
    // not curve): without subtracting it, clicks in the gutter map past the
    // last sample and drag-scrub skews against the drawn curve.
    let usable = (width - PAD * 2.0 - RIGHT_GUTTER).max(1.0);
    let t = ((local_x - PAD) / usable).clamp(0.0, 1.0);
    let idx = (t * (vm.points.len() - 1) as f32).round() as usize;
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
    state: &GraphState,
    lang: Lang,
    p: &mut cpui::Painter<'_>,
) {
    let t = p.theme();
    let (muted_fg, muted, grid_color) = (t.muted_foreground, t.muted, t.border);
    let (w, h) = p.size();
    // M10-14: subtle paper-like background — a vertical surface→muted
    // gradient stands in for upstream `graph_bg.png`, drawn on the CPU.
    p.fill_gradient(
        Rect::new(0.0, 0.0, w, h),
        t.radius,
        GradientShape::Linear(90.0),
        &[ColorStop::new(t.surface, 0.0), ColorStop::new(muted, 1.0)],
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

    // The ±scale labels at the top/bottom edges mean the full plot range is
    // [-scale, +scale]: the normalized position is v / (2 * scale), NOT a
    // clamp of v / scale (which compressed the middle half, hit the edges
    // already at |v| = scale/2 and flat-clipped everything beyond).
    let score_to_y = |v: f64| -> f32 {
        pad + (0.5 - ((v / (2.0 * score_scale)) as f32).clamp(-0.5, 0.5)) * usable_h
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
    p.line((pad, mid), (plot_right, mid), 1.0, grid_color);
    // Dotted vertical time grid every 10 moves once the game is long enough.
    if vm.points.len() > 30 {
        let mut i = 10;
        while i < vm.points.len().saturating_sub(1) {
            let x = x_of(i);
            let mut y = pad;
            while y < h - pad - 3.0 {
                p.line(
                    (x, y),
                    (x, (y + 3.0).min(h - pad)),
                    0.8,
                    grid_color.alpha(0.30),
                );
                y += 6.0;
            }
            i += 10;
        }
    }

    // Dynamic labels: winrate % on the left, score on the right, point loss
    // in a second left column when enabled (upstream draws B+scale / Jigo /
    // W+scale and 50±scale% ticks).
    let font = Font::ui(9.0);
    let wr_top = 50.0 + wr_scale;
    let wr_bottom = 50.0 - wr_scale;
    p.text(font, (pad + 2.0, pad), format!("{wr_top:.0}%"), muted_fg);
    p.text(font, (pad + 2.0, mid - 10.0), "50%", muted_fg);
    p.text(
        font,
        (pad + 2.0, h - pad - 10.0),
        format!("{wr_bottom:.0}%"),
        muted_fg,
    );
    let lx = w - pad - right_gutter + 2.0;
    let invert = vm.winrate_perspective_current && vm.next_player == kata_core::Color::White;
    let b_short = kata_core::tr(lang, "short color B");
    let w_short = kata_core::tr(lang, "short color W");
    let (top_side, bot_side) = if invert {
        (w_short, b_short)
    } else {
        (b_short, w_short)
    };
    let jigo = kata_core::tr(lang, "Jigo");
    p.text(
        font,
        (lx, pad),
        format!("{top_side}+{:.0}", score_scale),
        muted_fg,
    );
    p.text(font, (lx, mid - 10.0), jigo, muted_fg);
    p.text(
        font,
        (lx, h - pad - 10.0),
        format!("{bot_side}+{:.0}", score_scale),
        muted_fg,
    );
    if state.show_pointloss {
        // M9-38: "-scale / 0" markers, offset right of the winrate ticks so
        // both columns stay readable (they overlap upstream).
        p.text(
            font,
            (pad + 26.0, pad),
            format!("-{:.0}", pl_scale),
            POINTLOSS_MARKER,
        );
        p.text(font, (pad + 26.0, h - pad - 10.0), "0", POINTLOSS_MARKER);
    }

    // Draw the enabled curves.
    let xs: Vec<f32> = (0..vm.points.len()).map(x_of).collect();
    let score_of = |pt: &crate::view_model::GraphPoint| {
        if invert { -pt.score_black } else { pt.score_black }
    };
    let wr_of = |pt: &crate::view_model::GraphPoint| {
        if invert { 1.0 - pt.winrate_black } else { pt.winrate_black }
    };
    if state.show_score {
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
}
