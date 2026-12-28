//! Dual-curve score & winrate graph over the moves (KaTrain graph widget):
//! `目数` blue + `胜率` green drawn simultaneously, dynamic `B+5 / Jigo / W+5`
//! and `70% / 30%` labels, vertical cursor + drag-scrub navigation.

use cpui::{Color, Font, Rect, Sizing, Ui};
use kata_core::NodeId;

use crate::actions::UserAction;
use crate::controller::AppController;
use crate::i18n::tr_key;
use crate::view_model::GraphViewModel;

/// UI-local state for the graph card.
pub struct GraphState {
    /// Toggle pills (both can be on: dual curve).
    pub show_score: bool,
    pub show_winrate: bool,
}

impl GraphState {
    pub fn new() -> Self {
        Self {
            show_score: true,
            show_winrate: true,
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

/// Declare the graph card: pills + interactive canvas.
pub fn declare(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    vm: GraphViewModel,
    state: &mut GraphState,
) {
    let lang = ctrl.config.general.parsed_lang();
    ui.column().w_fill().gap(4).children(|ui| {
        ui.row().w_fill().justify_between().children(|ui| {
            ui.text(tr_key(lang, "closedlabel:scoregraph"))
                .text_sm()
                .font_semibold();
            ui.row().gap(4).children(|ui| {
                let score_label = tr_key(lang, "tab:score");
                if crate::cpui_compat::pill_button(
                    ui,
                    &score_label,
                    state.show_score,
                    &score_label,
                ) {
                    state.show_score = !state.show_score;
                }
                let wr_label = tr_key(lang, "tab:winrate");
                if crate::cpui_compat::pill_button(
                    ui,
                    &wr_label,
                    state.show_winrate,
                    &wr_label,
                ) {
                    state.show_winrate = !state.show_winrate;
                }
            });
        });
        let canvas = ui
            .canvas(Sizing::FILL, 128)
            .track_pointer()
            .paint(|p| paint_graph(&vm, state, lang, p));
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
    let pad = 6.0;
    let usable = (width - pad * 2.0).max(1.0);
    let t = ((local_x - pad) / usable).clamp(0.0, 1.0);
    let idx = (t * (vm.points.len() - 1) as f32).round() as usize;
    vm.points.get(idx).map(|p| p.node)
}

fn paint_graph(
    vm: &GraphViewModel,
    state: &GraphState,
    lang: kata_core::Lang,
    p: &mut cpui::Painter<'_>,
) {
    let t = p.theme();
    let (muted_fg, muted, grid_color) = (t.muted_foreground, t.muted, t.border);
    let (w, h) = p.size();
    p.rounded(Rect::new(0.0, 0.0, w, h), t.radius, muted);
    let pad = 6.0;
    let right_gutter = 34.0;
    let usable_w = (w - pad * 2.0 - right_gutter).max(1.0);
    let usable_h = (h - pad * 2.0).max(1.0);

    // Score maps +-15 points onto the full height; winrate 0..1.
    let score_to_y = |v: f64| -> f32 {
        let normalized = 0.5 + (v / 30.0).clamp(-0.5, 0.5);
        pad + (1.0 - normalized as f32) * usable_h
    };
    let wr_to_y = |v: f64| -> f32 {
        let normalized = v.clamp(0.0, 1.0);
        pad + (1.0 - normalized as f32) * usable_h
    };
    let x_of = |i: usize| -> f32 {
        if vm.points.len() <= 1 {
            pad
        } else {
            pad + i as f32 / (vm.points.len() - 1) as f32 * usable_w
        }
    };

    // Midlines: 50% winrate and Jigo.
    let mid = pad + usable_h * 0.5;
    p.line((pad, mid), (w - pad - right_gutter, mid), 1.0, grid_color);
    for frac in [0.3, 0.7] {
        let y = pad + usable_h * frac;
        p.line((pad, y), (w - pad - right_gutter, y), 0.5, grid_color.alpha(0.5));
    }

    // Dynamic labels (B+5 / Jigo / W+5 on the score axis, 70% / 30% on the
    // winrate axis) — matching the analysis screenshot.
    let font = Font::ui(9.0);
    p.text(font, (pad + 2.0, pad), "70%", muted_fg);
    p.text(font, (pad + 2.0, mid - 10.0), "50%", muted_fg);
    p.text(font, (pad + 2.0, h - pad - 10.0), "30%", muted_fg);
    let lx = w - pad - right_gutter + 2.0;
    let b_short = kata_core::tr(lang, "short color B");
    let w_short = kata_core::tr(lang, "short color W");
    let jigo = kata_core::tr(lang, "Jigo");
    p.text(font, (lx, pad), format!("{b_short}+15"), muted_fg);
    p.text(font, (lx, mid - 10.0), jigo, muted_fg);
    p.text(font, (lx, h - pad - 10.0), format!("{w_short}+15"), muted_fg);

    // Draw both curves.
    let mut draw_curve = |get: &dyn Fn(&crate::view_model::GraphPoint) -> f64,
                          to_y: &dyn Fn(f64) -> f32,
                          color: Color| {
        let mut last: Option<(f32, f32)> = None;
        for (i, point) in vm.points.iter().enumerate() {
            let v = get(point);
            if !v.is_finite() {
                last = None;
                continue;
            }
            let (x, y) = (x_of(i), to_y(v));
            if let Some((lx, ly)) = last {
                p.line((lx, ly), (x, y), 2.0, color);
            }
            last = Some((x, y));
        }
    };
    if state.show_score {
        draw_curve(&|pt| pt.score_black, &score_to_y, SCORE_BLUE);
    }
    if state.show_winrate {
        draw_curve(&|pt| pt.winrate_black, &wr_to_y, WINRATE_GREEN);
    }

    // Current move: vertical cursor + dots on both curves.
    if let Some((idx, point)) = vm
        .points
        .iter()
        .enumerate()
        .find(|(_, point)| point.is_current)
    {
        let x = x_of(idx);
        p.line((x, pad), (x, h - pad), 1.0, Color::hex(0xE8590C).alpha(0.9));
        if state.show_score && point.score_black.is_finite() {
            p.circle((x, score_to_y(point.score_black)), 3.6, 2.0, SCORE_BLUE);
        }
        if state.show_winrate && point.winrate_black.is_finite() {
            p.circle((x, wr_to_y(point.winrate_black)), 3.6, 2.0, WINRATE_GREEN);
        }
    }
}
