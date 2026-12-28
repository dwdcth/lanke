//! Interactive horizontal move tree (KaTrain move tree strip): scrollable
//! canvas of ~24px numbered stones with orthogonal L-branch lines, collapsed
//! shortcut folding, right-click context menu (make mainline / collapse /
//! prune / delete) and auto-scroll to the current node.

use cpui::{Color, Font, Rect, Sizing, Ui};
use kata_core::NodeId;

use crate::actions::UserAction;
use crate::controller::AppController;
use crate::i18n::{tr_key, tr_ui};
use crate::view_model::MoveTreeViewModel;

/// Stone / spacing geometry (logical px).
const STONE: f32 = 24.0;
const STEP_X: f32 = 30.0;
const STEP_Y: f32 = 28.0;
const PAD: f32 = 20.0;

/// UI-local state for the tree strip.
#[derive(Default)]
pub struct MoveTreeState {
    /// Node the strip last scrolled to (auto-scroll on change only).
    last_scrolled: Option<NodeId>,
    /// Node under the right click that opened the context menu.
    menu_node: Option<NodeId>,
}

/// Screen position of one tree node (strip-local canvas coordinates).
#[derive(Debug, Clone, Copy)]
pub struct NodeDot {
    pub node: NodeId,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
}

fn layout(vm: &MoveTreeViewModel, _w: f32, _h: f32) -> Vec<NodeDot> {
    vm.nodes
        .iter()
        .map(|n| NodeDot {
            node: n.node,
            x: PAD + n.depth as f32 * STEP_X,
            y: PAD + n.row as f32 * STEP_Y,
            radius: STONE / 2.0,
        })
        .collect()
}

fn dot_position(dots: &[NodeDot], node: NodeId) -> Option<(f32, f32)> {
    dots.iter().find(|d| d.node == node).map(|d| (d.x, d.y))
}

/// Declare the move tree strip.
pub fn declare(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    vm: MoveTreeViewModel,
    state: &mut MoveTreeState,
) {
    let lang = ctrl.config.general.parsed_lang();
    let rows = vm.max_row + 1;
    let content_h = (PAD * 2.0 + rows as f32 * STEP_Y).clamp(64.0, 176.0);
    let content_w = PAD * 2.0 + vm.max_depth as f32 * STEP_X + STONE;

    ui.column().w_fill().gap(4).children(|ui| {
        let (_, canvas_resp) = ui
            .scroll()
            .flex_row()
            .w_fill()
            .h(content_h)
            .children_with_response(|ui| {
                ui.canvas(Sizing::Fixed(content_w), content_h as u32)
                    .track_pointer()
                    .paint(|p| {
                        let (w, h) = p.size();
                        let dots = layout(&vm, w, h);
                        paint_tree(&vm, &dots, p);
                    });
            });

        // Click a node to jump.
        if canvas_resp.clicked()
            && let Some((px, py)) = ui.pointer()
        {
            let rect = canvas_resp.rect();
            let (lx, ly) = (px - rect.x, py - rect.y);
            let dots = layout(&vm, rect.w, rect.h);
            if let Some(dot) = hit(&dots, lx, ly)
                && dot.node != ctrl.game.current
            {
                ctrl.dispatch(UserAction::JumpToNode(dot.node));
            }
        }
        // Right click opens the branch context menu on the node under the
        // pointer (P1-10: Make Mainline / Collapse / Prune / Delete).
        if canvas_resp.secondary_clicked()
            && let Some((px, py)) = ui.pointer()
        {
            let rect = canvas_resp.rect();
            let dots = layout(&vm, rect.w, rect.h);
            state.menu_node = hit(&dots, px - rect.x, py - rect.y).map(|d| d.node);
        }
        if let Some(node) = state.menu_node {
            ui.context_menu(&canvas_resp).children(|ui| {
                if ui
                    .menu_item(format!("{} (PageUp)", tr_key(lang, "Make Main Branch")))
                    .clicked()
                {
                    ctrl.dispatch(UserAction::MakeMainline(node));
                    state.menu_node = None;
                }
                if ui
                    .menu_item(format!("{} (C)", tr_key(lang, "Toggle Collapse Branch")))
                    .clicked()
                {
                    ctrl.dispatch(UserAction::ToggleCollapseBranch(node));
                    state.menu_node = None;
                }
                // M9-36: drop the whole subtree below the node (upstream
                // movetree.py:324-330 "Prune Branch", i18n key "Prune Branch").
                if ui.menu_item(tr_key(lang, "Prune Branch")).clicked() {
                    ctrl.dispatch(UserAction::PruneBranch(node));
                    state.menu_node = None;
                }
                if ui
                    .menu_item(format!("{} (Ctrl+Del)", tr_key(lang, "Delete Node")))
                    .danger()
                    .clicked()
                {
                    ctrl.dispatch(UserAction::DeleteBranch(node));
                    state.menu_node = None;
                }
                if ctrl.last_deleted_branch.is_some()
                    && ui
                        .menu_item(format!("{} (Ctrl+Shift+Z)", tr_ui(lang, "tree:undo_delete")))
                        .clicked()
                {
                    ctrl.dispatch(UserAction::UndoDeleteBranch);
                    state.menu_node = None;
                }
            });
        }
        // Auto-scroll the strip to the current node once laid out.
        let view_w = canvas_resp.rect().w;
        if view_w > 1.0
            && state.last_scrolled != Some(vm.current)
            && let Some((x, _)) = dot_position(&layout(&vm, 0.0, 0.0), vm.current)
        {
            state.last_scrolled = Some(vm.current);
            ui.set_scroll_offset_x(&canvas_resp, (x - view_w * 0.65).max(0.0));
        }
        if canvas_resp.hovered() {
            ui.set_cursor(cpui::CursorIcon::Pointer);
        }
    });
}

fn hit(dots: &[NodeDot], x: f32, y: f32) -> Option<NodeDot> {
    dots.iter().copied().find(|d| {
        let (dx, dy) = (x - d.x, y - d.y);
        dx * dx + dy * dy <= d.radius * d.radius
    })
}

fn paint_tree(vm: &MoveTreeViewModel, dots: &[NodeDot], p: &mut cpui::Painter<'_>) {
    let t = p.theme();
    let (accent, fg, muted, muted_fg, danger, success, warning) = (
        t.accent,
        t.foreground,
        t.muted,
        t.muted_foreground,
        t.danger,
        t.success,
        t.warning,
    );
    let (w, h) = p.size();
    p.rounded(Rect::new(0.0, 0.0, w, h), t.radius, muted);

    // Orthogonal L-shaped edges: out of the parent, across, down, into the
    // child (KaTrain draws strict right-then-down lines).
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
        let width = if node.is_mainline { 1.8 } else { 1.0 };
        p.line((px + STONE / 2.0, py), (cx - STONE / 2.0, py), width, color);
        p.line((cx - STONE / 2.0, py), (cx - STONE / 2.0, cy), width, color);
        p.line(
            (cx - STONE / 2.0, cy),
            (cx - STONE / 2.0 + 3.0, cy),
            width,
            color,
        );
    }

    // Numbered stones.
    let font = Font::ui(10.0).bold();
    for (node, dot) in vm.nodes.iter().zip(dots.iter()) {
        let stone_fill = match node.player {
            Some(kata_core::Color::Black) => Color::hex(0x1A1A1E),
            Some(kata_core::Color::White) => Color::hex(0xF4F2EC),
            None => muted_fg,
        };
        let dimmed = node.auto_undo == Some(true);
        let fill_alpha = if dimmed { 0.45 } else { 1.0 };
        let s = dot.radius;
        if node.is_pass {
            p.rounded(
                Rect::new(dot.x - s, dot.y - s, s * 2.0, s * 2.0),
                4.0,
                stone_fill.alpha(fill_alpha * 0.45),
            );
        } else {
            // Solid filled stone disc + subtle rim border (KaTrain movetree look).
            p.rounded(
                Rect::new(dot.x - s, dot.y - s, s * 2.0, s * 2.0),
                s,
                stone_fill.alpha(fill_alpha),
            );
            let rim = match node.player {
                Some(kata_core::Color::Black) => Color::hex(0x666A73),
                Some(kata_core::Color::White) => Color::hex(0x475569),
                None => muted_fg,
            };
            p.circle((dot.x, dot.y), s, 1.0, rim.alpha(fill_alpha * 0.75));
        }
        // Move number centered inside the stone (`Painter::text` takes top-left).
        let number = node.depth.to_string();
        let width = p.measure(font, &number);
        let ink = match node.player {
            Some(kata_core::Color::Black) => Color::hex(0xF4F2EC),
            _ => Color::hex(0x1A1A1E),
        };
        if node.depth > 0 {
            p.text(
                font,
                (dot.x - width / 2.0, dot.y - font.size * 0.62),
                &number,
                ink,
            );
        }
        // Current node highlight ring.
        if node.is_current {
            p.circle((dot.x, dot.y), s + 3.0, 2.2, accent);
        } else if node.is_on_current_path {
            p.circle((dot.x, dot.y), s + 2.0, 1.0, accent.alpha(0.4));
        }
        // Collapsed shortcut indicator: hollow diamond below the node.
        if node.shortcut_target {
            p.circle((dot.x, dot.y), s + 5.0, 1.0, muted_fg.alpha(0.5));
        }
        if dimmed {
            let s = s + 1.5;
            p.line((dot.x - s, dot.y - s), (dot.x + s, dot.y + s), 1.4, danger);
            p.line((dot.x - s, dot.y + s), (dot.x + s, dot.y - s), 1.4, danger);
        }
        if node.collapsed_shortcut {
            let (dx, dy) = (dot.x, dot.y - dot.radius - 6.0);
            let mut path = cpui::Path::new();
            path.move_to(dx, dy - 3.0)
                .line_to(dx + 3.0, dy)
                .line_to(dx, dy + 3.0)
                .line_to(dx - 3.0, dy)
                .close();
            p.fill_path(&path, cpui::FillRule::NonZero, accent.alpha(0.8));
        }
        // Phase A: subtle annotation badge (!! / ! / ?! / ? / ??) at top-right.
        if let Some(ann) = node.annotation {
            let sym = ann.symbol();
            if !sym.is_empty() {
                let badge_col = match ann {
                    kata_ai::MoveAnnotation::Brilliant | kata_ai::MoveAnnotation::Good => success,
                    kata_ai::MoveAnnotation::Inaccuracy => warning,
                    kata_ai::MoveAnnotation::Mistake | kata_ai::MoveAnnotation::Blunder => danger,
                    kata_ai::MoveAnnotation::Normal => muted_fg,
                };
                let badge_font = Font::ui(8.0).bold();
                p.text(badge_font, (dot.x + s * 0.35, dot.y - s - 2.0), sym, badge_col);
            }
        }
    }
}
