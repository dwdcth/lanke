//! Visual move tree: canvas of the whole game tree with mainline, variations,
//! current-node highlight, auto-undo dim marks and shortcut indicators. Click
//! a node to jump; the strip below offers quick branch actions.

use cpui::{Color, Font, Rect, Sizing, Ui};
use kata_core::NodeId;

use crate::actions::UserAction;
use crate::controller::AppController;
use crate::view_model::MoveTreeViewModel;

/// Screen position of one tree node (local canvas coordinates).
#[derive(Debug, Clone, Copy)]
pub struct NodeDot {
    pub node: NodeId,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
}

/// Compute the layout used by both hit-testing and painting.
fn layout(vm: &MoveTreeViewModel, w: f32, h: f32) -> Vec<NodeDot> {
    let pad_x = 14.0;
    let pad_y = 10.0;
    let usable_w = (w - pad_x * 2.0).max(1.0);
    let usable_h = (h - pad_y * 2.0).max(1.0);
    let radius = 5.0;
    vm.nodes
        .iter()
        .map(|n| NodeDot {
            node: n.node,
            x: pad_x + n.depth as f32 / vm.max_depth as f32 * usable_w,
            y: pad_y + n.row as f32 / vm.max_row as f32 * usable_h,
            radius,
        })
        .collect()
}

fn dot_position(dots: &[NodeDot], node: NodeId) -> Option<(f32, f32)> {
    dots.iter().find(|d| d.node == node).map(|d| (d.x, d.y))
}

/// Declare the move tree card.
pub fn declare(ui: &mut Ui<'_>, ctrl: &mut AppController, vm: MoveTreeViewModel) {
    ui.column().w_fill().gap(6).children(|ui| {
        ui.row().w_fill().justify_between().children(|ui| {
            ui.text("棋谱树").text_sm().font_semibold();
            ui.row().gap(4).children(|ui| {
                if ui
                    .button("设为主分支")
                    .small()
                    .ghost()
                    .tooltip("把当前分支设为主线")
                    .clicked()
                {
                    ctrl.dispatch(UserAction::MakeMainline(ctrl.game.current));
                }
                if ui
                    .button("剪枝")
                    .small()
                    .ghost()
                    .danger()
                    .tooltip("删除当前节点所在的分支")
                    .clicked()
                {
                    ctrl.dispatch(UserAction::DeleteBranch(ctrl.game.current));
                }
            });
        });
        let canvas = ui.canvas(Sizing::FILL, 176).track_pointer().paint(|p| {
            let (w, h) = p.size();
            let dots = layout(&vm, w, h);
            paint_tree(&vm, &dots, p, w, h);
        });
        if canvas.hovered() {
            ui.set_cursor(cpui::CursorIcon::Pointer);
        }
        if canvas.clicked()
            && let Some((px, py)) = ui.pointer()
        {
            let rect = canvas.rect();
            let (lx, ly) = (px - rect.x, py - rect.y);
            let dots = layout(&vm, rect.w, rect.h);
            if let Some(dot) = hit(&dots, lx, ly)
                && dot.node != ctrl.game.current
            {
                ctrl.dispatch(UserAction::JumpToNode(dot.node));
            }
        }
    });
}

fn hit(dots: &[NodeDot], x: f32, y: f32) -> Option<NodeDot> {
    dots.iter().copied().find(|d| {
        let (dx, dy) = (x - d.x, y - d.y);
        dx * dx + dy * dy <= (d.radius + 4.0).powi(2)
    })
}

fn paint_tree(vm: &MoveTreeViewModel, dots: &[NodeDot], p: &mut cpui::Painter<'_>, w: f32, h: f32) {
    let t = p.theme();
    let (accent, fg, muted, muted_fg, danger) = (
        t.accent,
        t.foreground,
        t.muted,
        t.muted_foreground,
        t.danger,
    );
    p.rounded(Rect::new(0.0, 0.0, w, h), t.radius, muted);

    // Edges first: parent -> child lines.
    for node in &vm.nodes {
        let Some(parent_id) = node.parent else {
            continue;
        };
        let (Some((px, py)), Some((cx, cy))) =
            (dot_position(dots, parent_id), dot_position(dots, node.node))
        else {
            continue;
        };
        let color = if node.is_mainline {
            fg.alpha(0.55)
        } else {
            fg.alpha(0.25)
        };
        p.line(
            (px, py),
            (cx, cy),
            if node.is_mainline { 1.8 } else { 1.0 },
            color,
        );
    }

    // Nodes.
    let font = Font::ui(9.0);
    for (node, dot) in vm.nodes.iter().zip(dots.iter()) {
        let stone_fill = match node.player {
            Some(kata_core::Color::Black) => Color::hex(0x1A1A1E),
            Some(kata_core::Color::White) => Color::hex(0xF4F2EC),
            None => muted_fg,
        };
        let dimmed = node.auto_undo == Some(true);
        let fill_alpha = if dimmed { 0.45 } else { 1.0 };
        // Outline: circle for stones, square for passes.
        let s = dot.radius;
        if node.is_pass {
            p.rounded(
                Rect::new(dot.x - s, dot.y - s, s * 2.0, s * 2.0),
                1.5,
                stone_fill.alpha(fill_alpha * 0.3),
            );
        } else {
            p.circle(
                (dot.x, dot.y),
                dot.radius,
                1.6,
                stone_fill.alpha(fill_alpha),
            );
            // Fill disc only for analyzed nodes (hollow = no analysis yet).
            if node.has_analysis {
                p.circle(
                    (dot.x, dot.y),
                    dot.radius - 1.8,
                    0.8,
                    stone_fill.alpha(fill_alpha * 0.85),
                );
            }
        }
        // Current node highlight ring.
        if node.is_current {
            p.circle((dot.x, dot.y), dot.radius + 3.5, 2.2, accent);
        } else if node.is_on_current_path {
            p.circle((dot.x, dot.y), dot.radius + 2.0, 1.0, accent.alpha(0.4));
        }
        // Shortcut target: a faint outer ring marks a collapsed-away branch.
        if node.shortcut_target {
            p.circle((dot.x, dot.y), dot.radius + 5.0, 1.0, muted_fg.alpha(0.5));
        }
        // Auto-undo cross mark.
        if dimmed {
            let s = dot.radius + 1.5;
            p.line((dot.x - s, dot.y - s), (dot.x + s, dot.y + s), 1.4, danger);
            p.line((dot.x - s, dot.y + s), (dot.x + s, dot.y - s), 1.4, danger);
        }
        // Collapsed shortcut indicator: hollow diamond below the node.
        if node.collapsed_shortcut {
            let (dx, dy) = (dot.x, dot.y + dot.radius + 5.0);
            let mut path = cpui::Path::new();
            path.move_to(dx, dy - 3.0)
                .line_to(dx + 3.0, dy)
                .line_to(dx, dy + 3.0)
                .line_to(dx - 3.0, dy)
                .close();
            p.fill_path(&path, cpui::FillRule::NonZero, accent.alpha(0.8));
        }
        // Label for the current node.
        if node.is_current {
            let width = p.measure(font, &node.label);
            p.text(
                font,
                (dot.x - width / 2.0, dot.y - dot.radius - 12.0),
                &node.label,
                fg,
            );
        }
    }
}
