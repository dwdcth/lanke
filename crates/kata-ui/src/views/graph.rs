//! Winrate / score-lead graph over the moves, drawn on a `ui.canvas` with
//! click-to-jump and a Score/Winrate pill toggle.

use cpui::{Sizing, Ui};
use kata_core::NodeId;

use crate::actions::UserAction;
use crate::controller::AppController;
use crate::view_model::GraphViewModel;

/// UI-local state for the graph card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphMetric {
    Winrate,
    Score,
}

pub struct GraphState {
    pub metric: GraphMetric,
}

impl Default for GraphState {
    fn default() -> Self {
        Self {
            metric: GraphMetric::Winrate,
        }
    }
}

/// Declare the graph card: pills + interactive canvas.
pub fn declare(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    vm: GraphViewModel,
    state: &mut GraphState,
) {
    ui.column().w_fill().gap(6).children(|ui| {
        ui.row().w_fill().justify_between().children(|ui| {
            ui.text(if state.metric == GraphMetric::Winrate {
                "胜率曲线"
            } else {
                "目数领先"
            })
            .text_sm()
            .font_semibold();
            ui.row().gap(4).children(|ui| {
                if crate::cpui_compat::pill_button(
                    ui,
                    "胜率",
                    state.metric == GraphMetric::Winrate,
                    "显示胜率",
                ) {
                    state.metric = GraphMetric::Winrate;
                }
                if crate::cpui_compat::pill_button(
                    ui,
                    "目数",
                    state.metric == GraphMetric::Score,
                    "显示目数领先",
                ) {
                    state.metric = GraphMetric::Score;
                }
            });
        });
        let canvas = ui.canvas(Sizing::FILL, 132).track_pointer().paint(|p| {
            let (w, h) = p.size();
            paint_graph(&vm, state.metric, p, w, h);
        });
        // Click jumps to the nearest move under the pointer.
        if canvas.clicked()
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

fn metric_value(metric: GraphMetric, point: &crate::view_model::GraphPoint) -> f64 {
    match metric {
        GraphMetric::Winrate => point.winrate_black,
        GraphMetric::Score => point.score_black,
    }
}

fn paint_graph(
    vm: &GraphViewModel,
    metric: GraphMetric,
    p: &mut cpui::Painter<'_>,
    w: f32,
    h: f32,
) {
    use cpui::{Color, Font, Rect};
    let t = p.theme();
    let (accent, muted_fg, radius, muted, grid_color) =
        (t.accent, t.muted_foreground, t.radius, t.muted, t.border);
    // Card background.
    p.rounded(Rect::new(0.0, 0.0, w, h), radius, muted);
    let pad = 6.0;
    let usable_w = (w - pad * 2.0).max(1.0);
    let usable_h = (h - pad * 2.0).max(1.0);

    // Metric scaling: winrate 0..1 maps top..bottom; score +-12 points.
    let to_y = |v: f64| -> f32 {
        let normalized = match metric {
            GraphMetric::Winrate => v.clamp(0.0, 1.0),
            GraphMetric::Score => 0.5 + (v / 24.0).clamp(-0.5, 0.5),
        };
        pad + (1.0 - normalized as f32) * usable_h
    };
    let x_of = |i: usize| -> f32 {
        if vm.points.len() <= 1 {
            pad
        } else {
            pad + i as f32 / (vm.points.len() - 1) as f32 * usable_w
        }
    };

    // Midline + quarter grid.
    let grid = grid_color;
    let mid = pad + usable_h * 0.5;
    p.line((pad, mid), (w - pad, mid), 1.0, grid);
    for frac in [0.25, 0.75] {
        let y = pad + usable_h * frac;
        p.line((pad, y), (w - pad, y), 0.5, grid.alpha(0.5));
    }

    // Axis labels.
    let font = Font::ui(9.0);
    match metric {
        GraphMetric::Winrate => {
            p.text(font, (pad + 2.0, pad), "100%", muted_fg);
            p.text(font, (pad + 2.0, mid - 10.0), "50%", muted_fg);
            p.text(font, (pad + 2.0, h - pad - 10.0), "0%", muted_fg);
        }
        GraphMetric::Score => {
            p.text(font, (pad + 2.0, pad), "+12", muted_fg);
            p.text(font, (pad + 2.0, mid - 10.0), "0", muted_fg);
            p.text(font, (pad + 2.0, h - pad - 10.0), "-12", muted_fg);
        }
    }

    // Curve segments (broken where analysis is missing).
    let line_color = accent;
    let mut last: Option<(f32, f32, f64)> = None;
    for (i, point) in vm.points.iter().enumerate() {
        let v = metric_value(metric, point);
        if !v.is_finite() {
            last = None;
            continue;
        }
        let (x, y) = (x_of(i), to_y(v));
        if let Some((lx, ly, _)) = last {
            p.line((lx, ly), (x, y), 2.0, line_color);
        }
        last = Some((x, y, v));
    }

    // Current move cursor + dot.
    if let Some((idx, point)) = vm
        .points
        .iter()
        .enumerate()
        .find(|(_, point)| point.is_current)
    {
        let x = x_of(idx);
        p.line((x, pad), (x, h - pad), 1.0, Color::hex(0xE8590C).alpha(0.9));
        let v = metric_value(metric, point);
        if v.is_finite() {
            let y = to_y(v);
            p.circle((x, y), 4.5, 2.2, accent);
        }
    }
}
