//! Interactive horizontal move tree strip: scrollable
//! canvas of ~24px numbered stones with orthogonal L-branch lines, collapsed
//! shortcut folding, right-click context menu (make mainline / collapse /
//! prune / delete) and auto-scroll to the current node.

use cpui::{Color, Font, IconName, Rect, Sizing, Ui};
use kata_core::NodeId;

use crate::actions::UserAction;
use crate::controller::AppController;
use crate::i18n::{tr_key, tr_ui};
use crate::view_model::MoveTreeViewModel;
use crate::views::modals::tree_zoom::{ConfirmAction, subtree_node_count};
use crate::views::modals::{ModalId, ModalState};

/// Stone / spacing geometry (logical px).
const STONE: f32 = 24.0;
const STEP_X: f32 = 30.0;
const STEP_Y: f32 = 28.0;
const PAD: f32 = 20.0;

type MoveTreeCacheKey = (u64, NodeId, u64, u64, usize, bool);
type MoveTreeCache = (
    MoveTreeCacheKey,
    std::sync::Arc<MoveTreeViewModel>,
    std::sync::Arc<Vec<NodeDot>>,
);

/// UI-local state for the tree strip.
#[derive(Default)]
pub struct MoveTreeState {
    /// Node the strip last scrolled to (auto-scroll on change only).
    last_scrolled: Option<NodeId>,
    /// Node the zoom sheet last scrolled to.
    zoom_last_scrolled: Option<NodeId>,
    /// Node under the right click that opened the context menu.
    menu_node: Option<NodeId>,
    /// True during frames when the tree context menu is open (blocks Escape leak).
    pub context_menu_open: bool,
    /// Last known horizontal scroll offset & viewport width for culling.
    last_scroll_x: f32,
    last_view_w: f32,
    /// Memoized tree view model + precomputed layout dots.
    cached_vm: Option<MoveTreeCache>,
}

impl MoveTreeState {
    pub fn view_model_for(
        &mut self,
        ctrl: &AppController,
        annotations: &[kata_ai::AnnotatedMove],
    ) -> std::sync::Arc<MoveTreeViewModel> {
        let key = (
            ctrl.game.game_gen,
            ctrl.game.current,
            ctrl.tree_analysis_rev,
            ctrl.tree_view_rev,
            ctrl.game.tree.nodes.len(),
            ctrl.guess.active,
        );
        if let Some((cached_key, vm, _)) = &self.cached_vm
            && *cached_key == key
        {
            return std::sync::Arc::clone(vm);
        }
        let built = std::sync::Arc::new(MoveTreeViewModel::build_with_annotations(
            ctrl,
            annotations,
        ));
        let dots = std::sync::Arc::new(layout_scaled(&built, PAD, STEP_X, STEP_Y, STONE));
        self.cached_vm = Some((key, std::sync::Arc::clone(&built), dots));
        built
    }

    fn cached_dots_for(
        &self,
        vm: &MoveTreeViewModel,
    ) -> std::sync::Arc<Vec<NodeDot>> {
        if let Some((_, cached_vm, dots)) = &self.cached_vm
            && cached_vm.nodes.len() == vm.nodes.len()
            && cached_vm.current == vm.current
        {
            return std::sync::Arc::clone(dots);
        }
        std::sync::Arc::new(layout_scaled(vm, PAD, STEP_X, STEP_Y, STONE))
    }

    pub fn menu_node(&self) -> Option<NodeId> {
        self.menu_node
    }

    pub fn set_menu_node(&mut self, node: Option<NodeId>) {
        self.menu_node = node;
    }

    pub fn zoom_last_scrolled(&self) -> Option<NodeId> {
        self.zoom_last_scrolled
    }

    pub fn set_zoom_last_scrolled(&mut self, node: Option<NodeId>) {
        self.zoom_last_scrolled = node;
    }
}

/// Screen position of one tree node (strip-local canvas coordinates).
#[derive(Debug, Clone, Copy)]
pub struct NodeDot {
    pub node: NodeId,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
}

pub fn layout_scaled(
    vm: &MoveTreeViewModel,
    pad: f32,
    step_x: f32,
    step_y: f32,
    stone: f32,
) -> Vec<NodeDot> {
    vm.nodes
        .iter()
        .map(|n| NodeDot {
            node: n.node,
            x: pad + n.depth as f32 * step_x,
            y: pad + n.row as f32 * step_y,
            radius: stone / 2.0,
        })
        .collect()
}

fn dot_position(dots: &[NodeDot], node: NodeId) -> Option<(f32, f32)> {
    dots.iter().find(|d| d.node == node).map(|d| (d.x, d.y))
}

/// Estimated total rendered height (header row + canvas strip) used by the
/// studio panel to decide when to pin bottom tabs with `.h_fill()`.
pub fn estimated_height(vm: &MoveTreeViewModel) -> f32 {
    (PAD * 2.0 + (vm.max_row + 1) as f32 * STEP_Y).clamp(64.0, 176.0) + 28.0
}

/// Declare the move tree strip (taking an `Arc<MoveTreeViewModel>` to avoid per-frame deep clones).
pub fn declare_arc(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    vm: std::sync::Arc<MoveTreeViewModel>,
    state: &mut MoveTreeState,
    modals: &mut ModalState,
) {
    let lang = ctrl.config.general.parsed_lang();
    let rows = vm.max_row + 1;
    let content_h = (PAD * 2.0 + rows as f32 * STEP_Y).clamp(64.0, 176.0);
    let content_w = PAD * 2.0 + vm.max_depth as f32 * STEP_X + STONE;

    ui.column().w_fill().gap(4).children(|ui| {
        ui.row().w_fill().gap(4).items_center().children(|ui| {
            let hdr_r = ui
                .text(tr_ui(lang, "tree:header"))
                .selectable()
                .text_size(11.0)
                .font_semibold()
                .muted()
                .response();
            crate::views::onboarding::tip(ui, &hdr_r, ctrl, "studio_movetree", "");
            ui.spacer();
            let zoom_r = ui
                .button(tr_ui(lang, "tree:zoom_btn"))
                .icon(IconName::ZoomIn)
                .small()
                .ghost()
                .response();
            crate::views::onboarding::tip(ui, &zoom_r, ctrl, "studio_movetree_zoom", "");
            if zoom_r.clicked() {
                modals.request(ModalId::TreeZoom);
            }
        });

        let dots = state.cached_dots_for(&vm);
        let auto_scroll_pending = state.last_scrolled != Some(vm.current);
        let cull_min_x = if state.last_view_w > 1.0 && !auto_scroll_pending {
            state.last_scroll_x - STEP_X * 2.0
        } else {
            f32::NEG_INFINITY
        };
        let cull_max_x = if state.last_view_w > 1.0 && !auto_scroll_pending {
            state.last_scroll_x + state.last_view_w + STEP_X * 2.0
        } else {
            f32::INFINITY
        };
        let (_, canvas_resp) = ui
            .scroll()
            .flex_row()
            .w_fill()
            .h(content_h)
            .children_with_response(|ui| {
                let vm_paint = std::sync::Arc::clone(&vm);
                let dots_paint = std::sync::Arc::clone(&dots);
                ui.canvas(Sizing::Fixed(content_w), content_h as u32)
                    .track_pointer()
                    .paint(move |p| {
                        paint_tree_scaled_culled(
                            &vm_paint,
                            &dots_paint,
                            STONE,
                            cull_min_x,
                            cull_max_x,
                            p,
                        );
                    });
            });

        let ox_now = ui.scroll_offset(&canvas_resp);
        state.last_scroll_x = ox_now;
        state.last_view_w = canvas_resp.rect().w;

        // Click a node to jump. `flex_row()` single-axis horizontal scroll stores its offset in
        // `ui.scroll_offset(&canvas_resp)` (not `scroll_offset_x`).
        if canvas_resp.clicked()
            && let Some((px, py)) = ui.pointer()
        {
            let rect = canvas_resp.rect();
            let (lx, ly) = (px - rect.x + ox_now, py - rect.y);
            if let Some(dot) = hit_scaled(&dots, lx, ly)
                && dot.node != ctrl.game.current
            {
                ctrl.dispatch(UserAction::JumpToNode(dot.node));
            }
        }
        // Right click opens the branch context menu on the node under the
        // pointer (P1-10: Make Mainline / Collapse / Prune / Confirm Delete).
        if canvas_resp.secondary_clicked()
            && let Some((px, py)) = ui.pointer()
        {
            let rect = canvas_resp.rect();
            state.menu_node = hit_scaled(&dots, px - rect.x + ox_now, py - rect.y).map(|d| d.node);
        }
        if let Some(node) = state.menu_node {
            state.context_menu_open |= ui.context_menu(&canvas_resp).children(|ui| {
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
                // M9-36: drop the whole subtree below the node.
                if ui.menu_item(tr_key(lang, "Prune Branch")).clicked() {
                    ctrl.dispatch(UserAction::PruneBranch(node));
                    state.menu_node = None;
                }
                if ui
                    .menu_item(format!("{} (Ctrl+Del)", tr_key(lang, "Delete Node")))
                    .danger()
                    .clicked()
                {
                    let count = subtree_node_count(ctrl, node);
                    modals.pending_confirm = Some(ConfirmAction::DeleteBranch {
                        node,
                        subtree_count: count,
                    });
                    modals.request(ModalId::Confirm);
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
            }).is_some();
        }
        // Auto-scroll the strip to the current node once laid out.
        let view_w = canvas_resp.rect().w;
        if view_w > 1.0
            && state.last_scrolled != Some(vm.current)
            && let Some((x, _)) = dot_position(&dots, vm.current)
        {
            state.last_scrolled = Some(vm.current);
            let target_x = (x - view_w * 0.65).max(0.0);
            state.last_scroll_x = target_x;
            ui.set_scroll_offset(&canvas_resp, target_x);
        }
        if canvas_resp.hovered() {
            ui.set_cursor(cpui::CursorIcon::Pointer);
        }
    });
}

pub fn hit_scaled(dots: &[NodeDot], x: f32, y: f32) -> Option<NodeDot> {
    dots.iter().copied().find(|d| {
        let (dx, dy) = (x - d.x, y - d.y);
        dx * dx + dy * dy <= d.radius * d.radius
    })
}

pub fn paint_tree_scaled(
    vm: &MoveTreeViewModel,
    dots: &[NodeDot],
    stone: f32,
    p: &mut cpui::Painter<'_>,
) {
    paint_tree_scaled_culled(vm, dots, stone, f32::NEG_INFINITY, f32::INFINITY, p);
}

pub fn paint_tree_scaled_culled(
    vm: &MoveTreeViewModel,
    dots: &[NodeDot],
    stone: f32,
    cull_min_x: f32,
    cull_max_x: f32,
    p: &mut cpui::Painter<'_>,
) {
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

    let on_path_set: std::collections::HashSet<NodeId> = vm
        .nodes
        .iter()
        .filter(|n| n.is_on_current_path)
        .map(|n| n.node)
        .collect();
    let dot_pos: std::collections::HashMap<NodeId, (f32, f32)> =
        dots.iter().map(|d| (d.node, (d.x, d.y))).collect();

    // Orthogonal L-shaped edges: highlight active ancestor path in green (`t.success`).
    for node in &vm.nodes {
        let Some(parent_id) = node.parent else {
            continue;
        };
        let (Some(&(px, py)), Some(&(cx, cy))) =
            (dot_pos.get(&parent_id), dot_pos.get(&node.node))
        else {
            continue;
        };
        if px.max(cx) < cull_min_x || px.min(cx) > cull_max_x {
            continue;
        }
        let on_active_path = node.is_on_current_path && on_path_set.contains(&parent_id);
        let (color, width) = if on_active_path {
            (success, 2.4)
        } else if node.is_mainline {
            (fg.alpha(0.55), 1.8)
        } else {
            (fg.alpha(0.25), 1.0)
        };
        p.line((px + stone / 2.0, py), (cx - stone / 2.0, py), width, color);
        p.line((cx - stone / 2.0, py), (cx - stone / 2.0, cy), width, color);
        p.line(
            (cx - stone / 2.0, cy),
            (cx - stone / 2.0 + 3.0, cy),
            width,
            color,
        );
    }

    // Numbered stones.
    let font_size = (stone * 0.41).clamp(9.0, 13.0);
    let font = Font::ui(font_size).bold();
    for (node, dot) in vm.nodes.iter().zip(dots.iter()) {
        if dot.x < cull_min_x || dot.x > cull_max_x {
            continue;
        }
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
            // Solid filled stone disc + subtle rim border.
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
        // Move number centered inside the stone.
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
        // Current node highlight ring; green subtle ring for ancestor path.
        if node.is_current {
            p.circle((dot.x, dot.y), s + 3.0, 2.2, accent);
        } else if node.is_on_current_path {
            p.circle((dot.x, dot.y), s + 2.0, 1.2, success.alpha(0.65));
        }
        // Collapsed shortcut indicator.
        if node.shortcut_target {
            p.circle((dot.x, dot.y), s + 5.0, 1.0, muted_fg.alpha(0.5));
        }
        if dimmed {
            let ds = s + 1.5;
            p.line(
                (dot.x - ds, dot.y - ds),
                (dot.x + ds, dot.y + ds),
                1.4,
                danger,
            );
            p.line(
                (dot.x - ds, dot.y + ds),
                (dot.x + ds, dot.y - ds),
                1.4,
                danger,
            );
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
        // Phase D: `+N` branch count badge at bottom-right when node forks.
        if node.child_count > 1 {
            let badge = format!("+{}", node.child_count - 1);
            let bf = Font::ui(7.5).bold();
            let bw = p.measure(bf, &badge);
            let bx = dot.x + s - bw * 0.4;
            let by = dot.y + s - 6.0;
            p.rounded(
                Rect::new(bx - 2.0, by - 1.0, bw + 4.0, 10.0),
                4.0,
                accent.alpha(0.92),
            );
            p.text(bf, (bx, by - 0.5), &badge, Color::hex(0xFFFFFF));
        }
        // Phase A: subtle annotation badge (!! / ! / !? / ?! / ? / ??) at top-right.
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
        } else if node.manual_interesting {
            let badge_font = Font::ui(8.0).bold();
            p.text(badge_font, (dot.x + s * 0.35, dot.y - s - 2.0), "!?", accent);
        }
        // Note / node-name indicator dot at top-left.
        if node.has_note {
            let nx = dot.x - s * 0.72;
            let ny = dot.y - s * 0.72;
            p.rounded(
                Rect::new(nx - 3.0, ny - 3.0, 6.0, 6.0),
                3.0,
                Color::hex(0xF59E0B),
            );
            p.circle((nx, ny), 3.0, 0.8, Color::hex(0x1E293B).alpha(0.65));
        }
        // Persistent bookmark diamond at bottom-left.
        if node.is_bookmarked {
            let bx = dot.x - s * 0.72;
            let by = dot.y + s * 0.72;
            let mut path = cpui::Path::new();
            path.move_to(bx, by - 4.0)
                .line_to(bx + 3.5, by)
                .line_to(bx, by + 4.0)
                .line_to(bx - 3.5, by)
                .close();
            p.fill_path(&path, cpui::FillRule::NonZero, Color::hex(0xFACC15));
            p.stroke_path(&path, cpui::StrokeStyle::new(0.8), Color::hex(0x713F12));
        }
    }
}
