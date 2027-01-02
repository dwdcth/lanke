//! The goban: `custom_area` declaration + pointer interaction in `App::ui`
//! and the full vector/raster painting in `App::paint`.

pub mod export;
pub mod overlays;
pub mod sprites;

use cpui::{Color, Font, Frame, Rect, Sizing, Stroke, TextDirection, Ui};
use kata_core::{Coord, NodeId, RegionOfInterest, SgfMark};

use crate::actions::UserAction;
use crate::board_geometry::{BoardGeometry, BoardRect, star_points};
use crate::controller::AppController;
use crate::theme::{BoardTheme, last_move_ring, stone_ink, user_paint_config};
use crate::view_model::BoardViewModel;

use self::sprites::Rgba;

pub const TAG_BOARD: u32 = 1;

type TerritoryCacheKey = (u32, u32, usize, usize, bool, bool, bool, u64);

/// Cached raster assets, keyed by pixel size / theme so they are regenerated
/// only when the board rect or cell size changes.
#[derive(Default)]
pub struct BoardRenderCache {
    wood_key: Option<(u32, u32, BoardTheme)>,
    wood: Option<Rgba>,
    sprite_px: u32,
    sprite_flat: bool,
    black: Option<Rgba>,
    white: Option<Rgba>,
    /// M8-15: blended territory texture (see `overlays::ownership`).
    territory_key: Option<TerritoryCacheKey>,
    territory_tex: Option<Rgba>,
}

impl BoardRenderCache {
    fn wood(&mut self, theme: BoardTheme, w: u32, h: u32) -> &Rgba {
        if self.wood_key != Some((w, h, theme)) {
            self.wood = Some(sprites::wood_texture(theme, w, h));
            self.wood_key = Some((w, h, theme));
        }
        self.wood.as_ref().expect("wood generated")
    }

    fn stone(&mut self, color: kata_core::Color, px: u32, flat: bool) -> &Rgba {
        self.regenerate(px, flat);
        match color {
            kata_core::Color::Black => self.black.as_ref().expect("black sprite"),
            kata_core::Color::White => self.white.as_ref().expect("white sprite"),
        }
    }

    fn regenerate(&mut self, px: u32, flat: bool) {
        if self.sprite_px != px
            || self.sprite_flat != flat
            || self.black.is_none()
            || self.white.is_none()
        {
            if flat {
                self.black = Some(sprites::flat_stone_sprite(kata_core::Color::Black, px));
                self.white = Some(sprites::flat_stone_sprite(kata_core::Color::White, px));
            } else {
                self.black = Some(sprites::stone_sprite(kata_core::Color::Black, px));
                self.white = Some(sprites::stone_sprite(kata_core::Color::White, px));
            }
            self.sprite_px = px;
            self.sprite_flat = flat;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditStrokeMode {
    Place(kata_core::Color),
    Erase,
}

/// Per-frame board interaction state owned by the app.
#[derive(Debug, Clone, Default)]
pub struct BoardInteraction {
    pub rect: Rect,
    pub roi_drag_start: Option<Coord>,
    pub roi_drag_current: Option<Coord>,
    edit_stroke: Option<EditStrokeMode>,
    edit_stroke_last: Option<Coord>,
    edit_stroke_consumed_click: bool,
    /// Candidate whose PV is currently previewed.
    pub hover_pv_target: Option<Coord>,
    /// Candidate hovered inside the Studio candidates table (fallback PV preview).
    pub table_hover_pv: Option<Coord>,
    /// Last single click on an occupied stone (M8-37: fills the Info panel;
    /// double-click still jumps to the parent node).
    pub stone_click: Option<Coord>,
    /// M8-37: node the `stone_click` was recorded at — navigation away from
    /// it clears the selection.
    stone_click_node: Option<NodeId>,
    /// Last click on an occupied stone (coord, frame timestamp in ms) for
    /// double-click-to-parent detection.
    last_stone_click: Option<(Coord, u64)>,
    /// Intersection the running PV preview was activated from (candidate,
    /// ghost or stone click) — moving ~2 cells away stops it, like upstream
    /// `on_mouse_pos` (badukpan.py:165-171).
    pv_anchor: Option<Coord>,
    /// M8-37: node whose move was last single-clicked; stones from it to the
    /// current node are "superseded" by the parent-best PV preview and get
    /// the upstream tan disc (badukpan.py `draw_pv` hide-node loop).
    pv_hide_from: Option<NodeId>,
    /// Cached coords of the superseded path (refreshed only when key changes).
    pv_hide_coords: Vec<Coord>,
    pv_hide_key: Option<(NodeId, NodeId, u64)>,
}

/// Frame timestamp source for double clicks (ms since process start).
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Chebyshev (king-move) distance between two intersections, in cells.
fn chebyshev(a: Coord, b: Coord) -> i32 {
    (a.x as i32 - b.x as i32)
        .abs()
        .max((a.y as i32 - b.y as i32).abs())
}

/// M8-37: preview the engine-best PV of the clicked stone's parent node
/// (upstream loads the comment and animates
/// `nodes_here[-1].parent.candidate_moves[0]["pv"]`, badukpan.py:210-219).
/// Stones from the clicked node onward are marked superseded and get the
/// upstream tan disc while the preview runs.
fn preview_parent_pv(ctrl: &mut AppController, interaction: &mut BoardInteraction, coord: Coord) {
    let path = ctrl.game.tree.nodes_from_root(ctrl.game.current);
    let hit = path.iter().rev().find(|&&nid| {
        ctrl.game
            .tree
            .node(nid)
            .primary_move()
            .is_some_and(|m| m.coords == Some(coord))
    });
    let Some(&nid) = hit else {
        return;
    };
    let parent = ctrl.game.tree.node(nid).parent;
    let Some(parent) = parent else {
        return;
    };
    interaction.pv_hide_from = Some(nid);
    let first = ctrl.game.tree.next_player(parent);
    let best = ctrl.game.tree.candidate_moves(parent).into_iter().next();
    match best {
        Some(cand) if !cand.info.pv.is_empty() => {
            let pv = cand
                .info
                .pv
                .iter()
                .enumerate()
                .filter_map(|(i, g)| {
                    let player = if i % 2 == 0 { first } else { first.opponent() };
                    kata_core::Move::from_gtp(g, player).ok()
                })
                .collect();
            ctrl.start_pv_animation(pv);
        }
        _ => ctrl.stop_pv_animation(),
    }
}

/// Declare the board custom area and run all pointer interaction.
pub fn declare(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    vm: &BoardViewModel,
    interaction: &mut BoardInteraction,
) {
    let resp = ui
        .custom_area(TAG_BOARD, Sizing::FILL, Sizing::FILL)
        .revision(ctrl.board_rev)
        .track_pointer()
        .opaque()
        .response();
    interaction.rect = resp.rect();
    if ctrl.onboarding.active {
        return;
    }
    let rect = resp.rect();
    let area = BoardRect::new(0.0, 0.0, rect.w.max(0.0), rect.h.max(0.0));
    let geometry =
        BoardGeometry::compute_cropped(area, vm.board_size, vm.rotation, vm.show_coords, vm.crop);

    // Local pointer position.
    let local = ui
        .pointer()
        .filter(|_| resp.hovered() || resp.pressed())
        .map(|(px, py)| (px - rect.x, py - rect.y));
    let hover = local.and_then(|(x, y)| geometry.pixel_to_coord(x, y));

    // M8-37: a stone selection only survives while the game stays on the
    // node it was recorded at — any navigation clears it.
    if interaction
        .stone_click_node
        .is_some_and(|n| n != ctrl.game.current)
    {
        interaction.stone_click = None;
        interaction.stone_click_node = None;
    }
    // A dead PV preview drops its supersede set (and anchor).
    if ctrl.animating_pv.is_none() {
        interaction.pv_anchor = None;
        interaction.pv_hide_from = None;
        interaction.pv_hide_coords.clear();
        interaction.pv_hide_key = None;
    } else if let Some(from) = interaction.pv_hide_from {
        // Keep the superseded-path coords in sync with the current node (cached).
        let key = (from, ctrl.game.current, ctrl.tree_view_rev);
        if interaction.pv_hide_key != Some(key) {
            let path = ctrl.game.tree.nodes_from_root(ctrl.game.current);
            match path.iter().position(|&n| n == from) {
                Some(at) => {
                    interaction.pv_hide_coords = path[at..]
                        .iter()
                        .filter_map(|&n| ctrl.game.tree.node(n).primary_move().and_then(|m| m.coords))
                        .collect();
                    interaction.pv_hide_key = Some(key);
                }
                None => {
                    interaction.pv_hide_from = None;
                    interaction.pv_hide_coords.clear();
                    interaction.pv_hide_key = None;
                }
            }
        }
    }

    // Hover -> PV preview animation. Candidates come first, then ghost
    // children of the current node (M8-26: hovering a ghost previews the
    // child move prefixed by its own best continuation,
    // badukpan.py:1033-1036 / on_mouse_pos:150-162). Skipped while PV is pinned.
    let table_hover_pv = interaction.table_hover_pv.take();
    if !ctrl.pv_locked
        && !ctrl.selecting_roi
        && !ctrl.dojo.board_mode
        && !ctrl.edit.active
        && !ctrl.assessment.board_exam_active
        && ctrl.joseki.drill.is_none()
    {
        let hovered_candidate =
            hover.and_then(|c| vm.candidates.iter().find(|cand| cand.coord == Some(c)));
        let hovered_ghost = hover.and_then(|c| vm.ghosts.iter().find(|g| g.coord == c));
        let table_candidate = if hovered_candidate.is_none() && hovered_ghost.is_none() {
            table_hover_pv
                .and_then(|c| vm.candidates.iter().find(|cand| cand.coord == Some(c)))
        } else {
            None
        };
        let hover_pv = match (hovered_candidate, hovered_ghost, table_candidate) {
            (Some(cand), _, _) => Some((cand.coord, &cand.pv)),
            (None, Some(ghost), _) => Some((Some(ghost.coord), &ghost.pv)),
            (None, None, Some(cand)) => Some((cand.coord, &cand.pv)),
            (None, None, None) => None,
        };
        match hover_pv {
            Some((target, pv)) => {
                if interaction.hover_pv_target != target || ctrl.animating_pv.is_none() {
                    interaction.hover_pv_target = target;
                    interaction.pv_anchor = target;
                    interaction.pv_hide_from = None;
                    interaction.pv_hide_key = None;
                    ctrl.start_pv_animation(pv.clone());
                }
            }
            None => {
                if interaction.hover_pv_target.is_some() {
                    interaction.hover_pv_target = None;
                    ctrl.stop_pv_animation();
                }
                // Upstream stops a preview once the pointer moves ~2 stone
                // widths from where it was activated (badukpan.py:168-171) —
                // this is what ends a stone-click preview.
                if let Some(anchor) = interaction.pv_anchor
                    && let Some(h) = hover
                    && h != anchor
                    && chebyshev(h, anchor) >= 2
                {
                    interaction.pv_anchor = None;
                    interaction.pv_hide_from = None;
                    interaction.pv_hide_coords.clear();
                    ctrl.stop_pv_animation();
                }
            }
        }
    }
    ctrl.set_hover_coord(hover);
    if hover.is_some() {
        ui.set_cursor(cpui::CursorIcon::Pointer);
    }

    // Mouse wheel: step the animated PV, else navigate Redo/Undo (P1-11).
    if resp.hovered()
        && !ctrl.dojo.board_mode
        && !ctrl.edit.active
        && !ctrl.assessment.board_exam_active
        && !ctrl.guess.active
        && ctrl.joseki.drill.is_none()
    {
        let scroll = ui.input().scroll;
        if scroll != 0.0 {
            if ctrl.animating_pv.is_some() {
                ctrl.pv_step(scroll < 0.0);
            } else if scroll < 0.0 {
                ctrl.dispatch(UserAction::Redo(1));
            } else {
                ctrl.dispatch(UserAction::Undo(1));
            }
        }
    }

    // Right-click on a candidate bubble pins/unpins its PV variation.
    if resp.secondary_clicked()
        && !ctrl.selecting_roi
        && !ctrl.dojo.board_mode
        && !ctrl.edit.active
        && !ctrl.assessment.board_exam_active
        && ctrl.joseki.drill.is_none()
        && let Some(c) = hover
        && let Some(cand) = vm.candidates.iter().find(|cand| cand.coord == Some(c))
    {
        if ctrl.pv_locked && interaction.hover_pv_target == Some(c) {
            ctrl.stop_pv_animation();
            interaction.hover_pv_target = None;
        } else {
            interaction.hover_pv_target = Some(c);
            interaction.pv_anchor = Some(c);
            interaction.pv_hide_from = None;
            ctrl.start_pv_animation(cand.pv.clone());
            ctrl.toggle_pv_lock();
        }
    }

    // Middle click: play the previewed PV into the tree (M8-30).
    // When locked, commits strictly up to the inspected `pv_index`; otherwise
    // up to `anim_pv_moves`.
    if resp.middle_clicked()
        && !ctrl.dojo.board_mode
        && let Some(pv) = ctrl.animating_pv.clone()
    {
        let cap = if ctrl.pv_locked {
            (ctrl.pv_index + 1).min(ctrl.config.general.anim_pv_moves.max(1))
        } else {
            ctrl.config.general.anim_pv_moves.max(1)
        };
        ctrl.dispatch(UserAction::PlayPvSequence(
            pv.into_iter().take(cap).collect(),
        ));
        interaction.pv_anchor = None;
        interaction.pv_hide_from = None;
        interaction.pv_hide_coords.clear();
    }

    // ROI drag selection.
    if ctrl.selecting_roi && !ctrl.dojo.board_mode {
        ui.set_cursor(cpui::CursorIcon::Crosshair);
        if resp.pressed() && interaction.roi_drag_start.is_none() {
            interaction.roi_drag_start = hover;
        }
        if !resp.pressed() && interaction.roi_drag_start.is_some() {
            let start = interaction.roi_drag_start.take();
            interaction.roi_drag_current = None;
            if let (Some(a), Some(b)) = (start, hover) {
                let roi = RegionOfInterest::normalized(a.x, b.x, a.y, b.y, vm.board_size);
                ctrl.dispatch(UserAction::SelectRoi(roi));
            } else {
                ctrl.selecting_roi = false;
            }
        }
        interaction.roi_drag_current = if interaction.roi_drag_start.is_some() {
            hover
        } else {
            None
        };
        return;
    }

    // Manual setup drag-to-paint / drag-to-erase in Edit Mode.
    let stroke_consumed_click = if ctrl.edit.active && !ctrl.dojo.board_mode {
        use crate::actions::EditTool;
        let paint_mode = match ctrl.edit.tool {
            EditTool::BlackStone => Some(EditStrokeMode::Place(kata_core::Color::Black)),
            EditTool::WhiteStone => Some(EditStrokeMode::Place(kata_core::Color::White)),
            EditTool::Eraser => Some(EditStrokeMode::Erase),
            _ => None,
        };
        if let Some(mode) = paint_mode
            && resp.pressed()
            && !resp.secondary_clicked()
        {
            interaction.stone_click = None;
            interaction.stone_click_node = None;
            if interaction.edit_stroke.is_none() {
                interaction.edit_stroke = Some(mode);
                interaction.edit_stroke_last = hover;
                interaction.edit_stroke_consumed_click = true;
                if let Some(coord) = hover {
                    match mode {
                        EditStrokeMode::Place(c) => {
                            ctrl.dispatch(UserAction::EditBeginStroke);
                            ctrl.dispatch(UserAction::EditPaintStone {
                                coord,
                                color: Some(c),
                            });
                        }
                        EditStrokeMode::Erase => {
                            ctrl.dispatch(UserAction::EditApplyAt {
                                coord,
                                right_click: true,
                            });
                        }
                    }
                }
            } else if let Some(active_mode) = interaction.edit_stroke
                && let Some(coord) = hover
                && interaction.edit_stroke_last != Some(coord)
            {
                interaction.edit_stroke_last = Some(coord);
                let color = match active_mode {
                    EditStrokeMode::Place(c) => Some(c),
                    EditStrokeMode::Erase => None,
                };
                ctrl.dispatch(UserAction::EditPaintStone { coord, color });
            }
            true
        } else {
            interaction.edit_stroke = None;
            interaction.edit_stroke_last = None;
            if !resp.pressed() {
                std::mem::take(&mut interaction.edit_stroke_consumed_click)
            } else {
                interaction.edit_stroke_consumed_click
            }
        }
    } else {
        interaction.edit_stroke = None;
        interaction.edit_stroke_last = None;
        interaction.edit_stroke_consumed_click = false;
        false
    };

    // Ghost / play clicks.
    if resp.clicked()
        && !stroke_consumed_click
        && let Some(coord) = hover
    {
        let occupied = vm.stones.iter().any(|s| s.coord == coord);
        if ctrl.edit.active {
            interaction.stone_click = None;
            interaction.stone_click_node = None;
            ctrl.dispatch(UserAction::EditApplyAt {
                coord,
                right_click: false,
            });
        } else if ctrl.guess.active {
            if !occupied {
                interaction.stone_click = None;
                interaction.stone_click_node = None;
                ctrl.dispatch(UserAction::SubmitGuessMove(coord));
            }
        } else if ctrl.assessment.board_exam_active {
            if !occupied {
                interaction.stone_click = None;
                interaction.stone_click_node = None;
                ctrl.dispatch(UserAction::SubmitAssessmentMove(coord));
            }
        } else if ctrl.dojo.board_mode {
            if !occupied {
                interaction.stone_click = None;
                interaction.stone_click_node = None;
                ctrl.dispatch(UserAction::PlayIntersection(coord));
            }
        } else if let Some(ghost) = vm.ghosts.iter().find(|g| g.coord == coord) {
            interaction.stone_click = None;
            interaction.stone_click_node = None;
            ctrl.stop_pv_animation();
            ctrl.dispatch(UserAction::JumpToNode(ghost.node));
        } else if occupied {
            // Click an existing stone: record it for the Info panel (M8-37)
            // and preview the parent's best PV (badukpan.py:196-219);
            // double-click jumps to the parent move instead of an "illegal
            // move" error (P1-11).
            let now = now_ms();
            let double = interaction
                .last_stone_click
                .is_some_and(|(c, t)| c == coord && now.saturating_sub(t) < 450);
            interaction.last_stone_click = Some((coord, now));
            if double {
                interaction.last_stone_click = None;
                interaction.stone_click = None;
                interaction.stone_click_node = None;
                interaction.pv_anchor = None;
                interaction.pv_hide_from = None;
                interaction.pv_hide_coords.clear();
                // Double-tap jumps to the move node that placed that stone (no spoiler in Guess Mode).
                ctrl.stop_pv_animation();
                if !ctrl.guess.active {
                    ctrl.dispatch(UserAction::JumpToStoneMove(coord));
                }
            } else {
                interaction.stone_click = Some(coord);
                interaction.stone_click_node = Some(ctrl.game.current);
                if !ctrl.guess.active {
                    preview_parent_pv(ctrl, interaction, coord);
                    let info = ctrl.stone_info_status(coord);
                    if !info.is_empty() {
                        ctrl.set_status_pub(info);
                    }
                }
            }
        } else {
            interaction.stone_click = None;
            interaction.stone_click_node = None;
            ctrl.dispatch(UserAction::PlayIntersection(coord));
        }
    }

    // Right click erases in edit mode, else clears hover / ROI.
    if resp.secondary_clicked() {
        if ctrl.edit.active {
            if let Some(coord) = hover {
                ctrl.dispatch(UserAction::EditApplyAt {
                    coord,
                    right_click: true,
                });
            }
        } else {
            ctrl.stop_pv_animation();
            interaction.hover_pv_target = None;
            if !ctrl.dojo.board_mode && !ctrl.assessment.board_exam_active && vm.roi.is_some() {
                ctrl.dispatch(UserAction::SelectRoi(None));
            }
        }
    }
}

/// Paint the whole board (called from `App::paint` with the cached view
/// model). Purely draws; state changes happened in `declare`.
pub fn paint(
    vm: &BoardViewModel,
    cache: &mut BoardRenderCache,
    board_theme: BoardTheme,
    interaction: &BoardInteraction,
    frame: &mut Frame<'_>,
    rect: Rect,
) {
    let area = BoardRect::new(0.0, 0.0, rect.w.max(0.0), rect.h.max(0.0));
    let geometry =
        BoardGeometry::compute_cropped(area, vm.board_size, vm.rotation, vm.show_coords, vm.crop);
    let cell = geometry.cell_size;
    let clip = frame.bounds();
    let scale = frame.scale();

    // --- Wooden surface -------------------------------------------------
    let wood_px_w = (geometry.board_rect.w * scale).round().max(1.0) as u32;
    let wood_px_h = (geometry.board_rect.h * scale).round().max(1.0) as u32;
    let wood = cache.wood(board_theme, wood_px_w, wood_px_h);
    frame.pixels_scaled(
        Rect::new(
            rect.x + geometry.board_rect.x,
            rect.y + geometry.board_rect.y,
            geometry.board_rect.w,
            geometry.board_rect.h,
        ),
        wood.width,
        wood.height,
        &wood.rgba,
        clip,
    );
    // Board frame.
    let outline = Stroke::rounded_rect(
        Rect::new(
            rect.x + geometry.board_rect.x,
            rect.y + geometry.board_rect.y,
            geometry.board_rect.w,
            geometry.board_rect.h,
        ),
        3.0,
    );
    frame.stroke(&outline, 1.5, board_theme.grid_line().alpha(0.65), clip);

    // --- Grid lines ------------------------------------------------------
    let view = geometry.view_size();
    let (col_min, col_max, row_min, row_max) = geometry.view_bounds();
    let col_count = (col_max - col_min + 1) as usize;
    let row_count = (row_max - row_min + 1) as usize;
    let stub = cell * 0.35;
    let left_stub = if col_min > 0 { stub } else { 0.0 };
    let right_stub = if col_max + 1 < view.x { stub } else { 0.0 };
    let top_stub = if row_min > 0 { stub } else { 0.0 };
    let bottom_stub = if row_max + 1 < view.y { stub } else { 0.0 };
    let line_w = (cell * 0.035).max(1.0 / scale);
    let grid_color = board_theme.grid_line();
    let mut lines: Vec<Stroke> = Vec::with_capacity(col_count + row_count);
    let gx0 = rect.x + geometry.origin_x;
    let gy0 = rect.y + geometry.origin_y;
    let x_end = gx0 + (col_count - 1) as f32 * cell;
    let y_end = gy0 + (row_count - 1) as f32 * cell;
    for col in 0..col_count {
        let x = gx0 + col as f32 * cell;
        lines.push(Stroke::Line(x, gy0 - top_stub, x, y_end + bottom_stub));
    }
    for row in 0..row_count {
        let y = gy0 + row as f32 * cell;
        lines.push(Stroke::Line(gx0 - left_stub, y, x_end + right_stub, y));
    }
    frame.stroke(&lines, line_w, grid_color, clip);

    // --- Star points (filled, badukpan.py:540-550) ---------------------------
    // Each disc gets its own Path so `Path::arc` never joins separate stars.
    let star_r = (cell * 0.11).max(2.0);
    for coord in star_points(vm.board_size) {
        if !geometry.contains_coord(coord) {
            continue;
        }
        let (x, y) = geometry.coord_to_pixel(coord);
        let mut p = cpui::Path::new();
        p.arc((rect.x + x, rect.y + y), star_r, 0.0, std::f32::consts::TAU)
            .close();
        frame.fill_path(&p, cpui::FillRule::NonZero, grid_color, clip);
    }

    // --- Coordinate labels (P0-1) -------------------------------------------
    // `gx0`/`gy0` already contain `rect.x`/`rect.y` — never add them again.
    // Labels sit symmetrically at ±0.90 cells outside the outer grid lines,
    // centered inside the 1.6-cell margin (no collision with first-line stones).
    if vm.show_coords {
        let (horizontal, vertical) = geometry.edge_labels();
        let font = Font::ui((cell * 0.42).clamp(8.0, 13.0)).bold();
        let ink = board_theme.coord_ink();
        for (i, label) in horizontal.iter().enumerate() {
            let x = gx0 + i as f32 * cell;
            let width = frame.measure_line(font, label, TextDirection::Ltr);
            frame.text(
                font,
                (x - width / 2.0, gy0 - cell * 0.90 + font.size * 0.35),
                label,
                ink,
                clip,
            );
            frame.text(
                font,
                (x - width / 2.0, y_end + cell * 0.90 + font.size * 0.35),
                label,
                ink,
                clip,
            );
        }
        for (i, label) in vertical.iter().enumerate() {
            let y = gy0 + i as f32 * cell;
            let width = frame.measure_line(font, label, TextDirection::Ltr);
            frame.text(
                font,
                (gx0 - cell * 0.90 - width / 2.0, y + font.size * 0.35),
                label,
                ink,
                clip,
            );
            frame.text(
                font,
                (x_end + cell * 0.90 - width / 2.0, y + font.size * 0.35),
                label,
                ink,
                clip,
            );
        }
    }

    // --- Overlays under the stones --------------------------------------------
    for mark in &vm.marks {
        if let SgfMark::Dim(coord) = mark
            && geometry.contains_coord(*coord)
        {
            let cr = geometry.cell_rect(*coord);
            frame.rect(
                Rect::new(rect.x + cr.x, rect.y + cr.y, cr.w, cr.h),
                Color::hex(0x0F172A).alpha(0.36),
            );
        }
    }
    overlays::ownership(vm, board_theme, &geometry, rect, cell, cache, frame, clip);
    overlays::policy(vm, &geometry, rect, cell, board_theme, frame, clip);

    // --- Stones ------------------------------------------------------------------
    // M8-18: dead/weak stones fade towards `STONE_MIN_ALPHA` while stones
    // sitting on their own territory ramp back up with |ownership|
    // (badukpan.py:239-243).
    let stone_min_alpha = user_paint_config().stone_min_alpha;
    let sprite_px = ((cell * scale).round() as u32).max(8);
    let flat_print = board_theme.is_flat_print();
    for stone in &vm.stones {
        if !geometry.contains_coord(stone.coord) {
            continue;
        }
        let (x, y) = geometry.coord_to_pixel(stone.coord);
        let sprite = cache.stone(stone.color, sprite_px, flat_print);
        let dst = Rect::new(rect.x + x - cell * 0.5, rect.y + y - cell * 0.5, cell, cell);
        let owner = stone.ownership.filter(|v| v.abs() > 0.0).map(|v| v >= 0.0);
        let alpha = match owner {
            Some(owner_is_black) if owner_is_black == (stone.color == kata_core::Color::Black) => {
                // Alive on its own territory: min alpha ramping to 1.0.
                stone_min_alpha + (1.0 - stone_min_alpha) * stone.ownership.unwrap_or(0.0).abs()
            }
            Some(_) => stone_min_alpha, // dead / captured
            None => 1.0,
        };
        if alpha >= 0.999 {
            frame.pixels_scaled(dst, sprite.width, sprite.height, &sprite.rgba, clip);
        } else {
            frame.with_opacity(alpha, |frame| {
                frame.pixels_scaled(dst, sprite.width, sprite.height, &sprite.rgba, clip);
            });
        }
    }

    // Last move ring: contrasting color (white ring on black stone / black
    // ring on white stone, badukpan.py:307).
    if let Some(last) = vm.last_move
        && geometry.contains_coord(last)
        && let Some(stone) = vm.stones.iter().find(|s| s.coord == last)
    {
        let (x, y) = geometry.coord_to_pixel(last);
        frame.stroke(
            &[Stroke::Circle(rect.x + x, rect.y + y, cell * 0.30)],
            2.0,
            last_move_ring(stone.color),
            clip,
        );
    }

    // Move numbers.
    if vm.show_move_numbers {
        let font = Font::ui((cell * 0.38).clamp(8.0, 15.0));
        for stone in vm.stones.iter().filter(|s| s.number.is_some()) {
            if !geometry.contains_coord(stone.coord) {
                continue;
            }
            let Some(number) = stone.number else { continue };
            let (x, y) = geometry.coord_to_pixel(stone.coord);
            let text = number.to_string();
            let width = frame.measure_line(font, &text, TextDirection::Ltr);
            frame.text(
                font,
                (rect.x + x - width / 2.0, rect.y + y + font.size * 0.35),
                &text,
                stone_ink(stone.color),
                clip,
            );
        }
    }

    // --- Overlays above the stones --------------------------------------------
    overlays::dead_marks(vm, &geometry, rect, cell, frame, clip);
    overlays::eval_dots(vm, &geometry, rect, cell, frame, clip);
    for mark in &vm.marks {
        draw_mark(frame, &geometry, rect, mark, cell, clip);
    }
    overlays::ghost_children(vm, &geometry, rect, cell, frame, clip);
    overlays::candidate_bubbles(vm, &geometry, rect, cell, board_theme, frame, clip);
    overlays::pv_preview(
        vm,
        &geometry,
        rect,
        cell,
        &interaction.pv_hide_coords,
        frame,
        clip,
    );
    overlays::hover_ghost(vm, &geometry, rect, cell, frame, clip);
    overlays::progressive_hint(vm, &geometry, rect, cell, frame, clip);
    overlays::joseki_markers(vm, &geometry, rect, cell, frame, clip);
    overlays::guess_feedback(vm, &geometry, rect, cell, frame, clip);

    // ROI dashed rectangle + live drag preview.
    if let Some(roi) = vm.roi
        && !geometry.is_cropped()
    {
        let roi_rect = geometry.roi_to_pixel_rect(roi);
        crate::cpui_compat::draw_dashed_border(
            frame,
            Rect::new(
                rect.x + roi_rect.x,
                rect.y + roi_rect.y,
                roi_rect.w,
                roi_rect.h,
            ),
            board_theme.roi_border(),
        );
    }
    if let (Some(a), Some(b)) = (interaction.roi_drag_start, interaction.roi_drag_current) {
        let rect_a = geometry.cell_rect(a);
        let rect_b = geometry.cell_rect(b);
        let preview = Rect::new(
            rect.x + rect_a.x.min(rect_b.x),
            rect.y + rect_a.y.min(rect_b.y),
            (rect_a.x - rect_b.x).abs() + cell,
            (rect_a.y - rect_b.y).abs() + cell,
        );
        crate::cpui_compat::draw_dashed_border(frame, preview, board_theme.roi_border().alpha(0.7));
    }

    // Insert mode border cue.
    if vm.insert_mode {
        crate::cpui_compat::draw_rect_border(
            frame,
            Rect::new(
                rect.x + geometry.board_rect.x - 3.0,
                rect.y + geometry.board_rect.y - 3.0,
                geometry.board_rect.w + 6.0,
                geometry.board_rect.h + 6.0,
            ),
            3.0,
            board_theme.insert_border(),
        );
    }

    // Pass / game-end center badge (P1-11).
    overlays::end_badge(vm, &geometry, rect, frame, clip);
}

fn draw_mark(
    frame: &mut Frame<'_>,
    geometry: &BoardGeometry,
    rect: Rect,
    mark: &SgfMark,
    cell: f32,
    clip: Rect,
) {
    match mark {
        SgfMark::Dim(_) => return,
        SgfMark::Line(from, to) | SgfMark::Arrow(from, to) => {
            if !geometry.contains_coord(*from) && !geometry.contains_coord(*to) {
                return;
            }
            let (fx, fy) = geometry.coord_to_pixel(*from);
            let (tx, ty) = geometry.coord_to_pixel(*to);
            let (x0, y0) = (rect.x + fx, rect.y + fy);
            let (x1, y1) = (rect.x + tx, rect.y + ty);
            let dx = x1 - x0;
            let dy = y1 - y0;
            let len = (dx * dx + dy * dy).sqrt();
            if len < 1.0 {
                return;
            }
            let (ux, uy) = (dx / len, dy / len);
            let pad_start = (cell * 0.24).min(len * 0.25);
            let is_arrow = matches!(mark, SgfMark::Arrow(_, _));
            let head_len = if is_arrow {
                (cell * 0.34).min(len * 0.45)
            } else {
                0.0
            };
            let pad_end = (cell * 0.22).min(len * 0.25);
            let sx = x0 + ux * pad_start;
            let sy = y0 + uy * pad_start;
            let ex = x1 - ux * pad_end;
            let ey = y1 - uy * pad_end;
            let shaft_ex = if is_arrow { ex - ux * head_len * 0.65 } else { ex };
            let shaft_ey = if is_arrow { ey - uy * head_len * 0.65 } else { ey };
            let ink = Color::hex(0x2563EB).alpha(0.88);
            frame.stroke(
                &[Stroke::Line(sx, sy, shaft_ex, shaft_ey)],
                2.6,
                ink,
                clip,
            );
            if is_arrow {
                let half_w = cell * 0.19;
                let px = -uy;
                let py = ux;
                let bx = ex - ux * head_len;
                let by = ey - uy * head_len;
                frame.polygon(
                    &[
                        (ex, ey),
                        (bx + px * half_w, by + py * half_w),
                        (bx - px * half_w, by - py * half_w),
                    ],
                    ink,
                    clip,
                );
            }
            return;
        }
        _ => {}
    }
    let coord = match mark {
        SgfMark::Cross(c)
        | SgfMark::Square(c)
        | SgfMark::Triangle(c)
        | SgfMark::Circle(c)
        | SgfMark::Label(c, _) => *c,
        SgfMark::Arrow(_, _) | SgfMark::Line(_, _) | SgfMark::Dim(_) => return,
    };
    if !geometry.contains_coord(coord) {
        return;
    }
    let (x, y) = geometry.coord_to_pixel(coord);
    let (cx, cy) = (rect.x + x, rect.y + y);
    let s = cell * 0.28;
    let ink = Color::hex(0x2C7BE5).alpha(0.9);
    match mark {
        SgfMark::Cross(_) => {
            frame.stroke(
                &[
                    Stroke::Line(cx - s, cy - s, cx + s, cy + s),
                    Stroke::Line(cx - s, cy + s, cx + s, cy - s),
                ],
                2.0,
                ink,
                clip,
            );
        }
        SgfMark::Square(_) => {
            frame.stroke(
                &Stroke::rounded_rect(Rect::new(cx - s, cy - s, s * 2.0, s * 2.0), 1.0),
                2.0,
                ink,
                clip,
            );
        }
        SgfMark::Triangle(_) => {
            frame.polygon(
                &[(cx, cy - s), (cx - s, cy + s * 0.8), (cx + s, cy + s * 0.8)],
                ink.alpha(0.55),
                clip,
            );
        }
        SgfMark::Circle(_) => {
            frame.stroke(&[Stroke::Circle(cx, cy, s)], 2.0, ink, clip);
        }
        SgfMark::Label(_, text) => {
            let font = Font::ui((cell * 0.34).clamp(8.0, 13.0)).bold();
            let width = frame.measure_line(font, text, TextDirection::Ltr);
            frame.text(
                font,
                (cx - width / 2.0, cy + font.size * 0.35),
                text,
                Color::hex(0xB03030),
                clip,
            );
        }
        SgfMark::Arrow(_, _) | SgfMark::Line(_, _) | SgfMark::Dim(_) => {}
    }
}
