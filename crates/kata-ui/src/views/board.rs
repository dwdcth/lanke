//! The goban: `custom_area` declaration + pointer interaction in `App::ui`
//! and the full vector/raster painting in `App::paint`.

pub mod sprites;

use cpui::{
    Color, FillRule, Font, Frame, Path, Rect, Sizing, Stroke, StrokeStyle, TextDirection, Ui,
};
use kata_core::{Coord, RegionOfInterest, SgfMark};
use std::collections::HashSet;

use crate::actions::UserAction;
use crate::board_geometry::{BoardGeometry, BoardRect, star_points};
use crate::controller::AppController;
use crate::theme::{
    BoardTheme, eval_class_color, last_move_ring, ownership_color, policy_color, stone_ink,
};
use crate::view_model::BoardViewModel;

use self::sprites::Rgba;

pub const TAG_BOARD: u32 = 1;

/// Cached raster assets, keyed by pixel size / theme so they are regenerated
/// only when the board rect or cell size changes.
#[derive(Default)]
pub struct BoardRenderCache {
    wood_key: Option<(u32, u32, BoardTheme)>,
    wood: Option<Rgba>,
    sprite_px: u32,
    black: Option<Rgba>,
    white: Option<Rgba>,
}

impl BoardRenderCache {
    fn wood(&mut self, theme: BoardTheme, w: u32, h: u32) -> &Rgba {
        if self.wood_key != Some((w, h, theme)) {
            self.wood = Some(sprites::wood_texture(theme, w, h));
            self.wood_key = Some((w, h, theme));
        }
        self.wood.as_ref().expect("wood generated")
    }

    fn stone(&mut self, color: kata_core::Color, px: u32) -> &Rgba {
        self.regenerate(px);
        match color {
            kata_core::Color::Black => self.black.as_ref().expect("black sprite"),
            kata_core::Color::White => self.white.as_ref().expect("white sprite"),
        }
    }

    fn regenerate(&mut self, px: u32) {
        if self.sprite_px != px || self.black.is_none() || self.white.is_none() {
            self.black = Some(sprites::stone_sprite(kata_core::Color::Black, px));
            self.white = Some(sprites::stone_sprite(kata_core::Color::White, px));
            self.sprite_px = px;
        }
    }
}

/// Per-frame board interaction state owned by the app.
#[derive(Debug, Clone, Copy, Default)]
pub struct BoardInteraction {
    pub rect: Rect,
    pub roi_drag_start: Option<Coord>,
    pub roi_drag_current: Option<Coord>,
    /// Candidate whose PV is currently previewed.
    pub hover_pv_target: Option<Coord>,
}

/// Declare the board custom area and run all pointer interaction. `vm` is
/// taken by value so it can be built before the mutable controller borrow.
pub fn declare(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    vm: BoardViewModel,
    interaction: &mut BoardInteraction,
) {
    let resp = ui
        .custom_area(TAG_BOARD, Sizing::FILL, Sizing::FILL)
        .revision(ctrl.board_rev)
        .track_pointer()
        .opaque()
        .response();
    interaction.rect = resp.rect();
    let rect = resp.rect();
    let area = BoardRect::new(0.0, 0.0, rect.w.max(0.0), rect.h.max(0.0));
    let geometry = BoardGeometry::compute(area, vm.board_size, vm.rotation, vm.show_coords);

    // Local pointer position.
    let local = ui
        .pointer()
        .filter(|_| resp.hovered() || resp.pressed())
        .map(|(px, py)| (px - rect.x, py - rect.y));
    let hover = local.and_then(|(x, y)| geometry.pixel_to_coord(x, y));

    // Hover -> candidate PV preview animation.
    let hovered_candidate =
        hover.and_then(|c| vm.candidates.iter().find(|cand| cand.coord == Some(c)));
    match hovered_candidate {
        Some(cand) => {
            let target = cand.coord;
            if interaction.hover_pv_target != target || ctrl.animating_pv.is_none() {
                interaction.hover_pv_target = target;
                ctrl.start_pv_animation(cand.pv.clone());
            }
        }
        None => {
            if interaction.hover_pv_target.is_some() || ctrl.animating_pv.is_some() {
                interaction.hover_pv_target = None;
                ctrl.stop_pv_animation();
            }
        }
    }
    ctrl.set_hover_coord(hover);
    if hover.is_some() {
        ui.set_cursor(cpui::CursorIcon::Pointer);
    }

    // ROI drag selection.
    if ctrl.selecting_roi {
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

    // Ghost / play clicks.
    if resp.clicked()
        && let Some(coord) = hover
    {
        if let Some(ghost) = vm.ghosts.iter().find(|g| g.coord == coord) {
            ctrl.dispatch(UserAction::JumpToNode(ghost.node));
        } else {
            ctrl.dispatch(UserAction::PlayIntersection(coord));
        }
    }

    // Right click clears hover / ROI.
    if resp.secondary_clicked() {
        ctrl.stop_pv_animation();
        interaction.hover_pv_target = None;
        if vm.roi.is_some() {
            ctrl.dispatch(UserAction::SelectRoi(None));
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
    let geometry = BoardGeometry::compute(area, vm.board_size, vm.rotation, vm.show_coords);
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
    let line_w = (cell * 0.035).max(1.0 / scale);
    let grid_color = board_theme.grid_line();
    let mut lines: Vec<Stroke> = Vec::with_capacity((view.x + view.y) as usize);
    let gx0 = rect.x + geometry.origin_x;
    let gy0 = rect.y + geometry.origin_y;
    for col in 0..view.x {
        let x = gx0 + col as f32 * cell;
        lines.push(Stroke::Line(x, gy0, x, gy0 + (view.y - 1) as f32 * cell));
    }
    for row in 0..view.y {
        let y = gy0 + row as f32 * cell;
        lines.push(Stroke::Line(gx0, y, gx0 + (view.x - 1) as f32 * cell, y));
    }
    frame.stroke(&lines, line_w, grid_color, clip);

    // --- Star points -------------------------------------------------------
    let mut stars: Vec<Stroke> = Vec::new();
    for coord in star_points(vm.board_size) {
        let (x, y) = geometry.coord_to_pixel(coord);
        stars.push(Stroke::Circle(
            rect.x + x,
            rect.y + y,
            (cell * 0.11).max(1.5),
        ));
    }
    frame.stroke(&stars, line_w.max(1.2), grid_color, clip);

    // --- Coordinate labels --------------------------------------------------
    if vm.show_coords {
        let (horizontal, vertical) = geometry.edge_labels();
        let font = Font::ui((cell * 0.42).clamp(8.0, 13.0));
        let ink = board_theme.coord_ink();
        for (i, label) in horizontal.iter().enumerate() {
            let x = gx0 + i as f32 * cell;
            let width = frame.measure_line(font, label, TextDirection::Ltr);
            let top_y = gy0 - cell * 0.75 + font.size * 0.35;
            let bot_y = gy0 + (view.y - 1) as f32 * cell + cell * 0.35 + font.size * 0.35;
            frame.text(
                font,
                (rect.x + x - width / 2.0, rect.y + top_y),
                label,
                ink,
                clip,
            );
            frame.text(
                font,
                (rect.x + x - width / 2.0, rect.y + bot_y),
                label,
                ink,
                clip,
            );
        }
        for (i, label) in vertical.iter().enumerate() {
            let y = gy0 + i as f32 * cell;
            let width = frame.measure_line(font, label, TextDirection::Ltr);
            let left_x = gx0 - cell * 0.55 - width / 2.0;
            let right_x = gx0 + (view.x - 1) as f32 * cell + cell * 0.55 - width / 2.0;
            frame.text(
                font,
                (rect.x + left_x, rect.y + y + font.size * 0.35),
                label,
                ink,
                clip,
            );
            frame.text(
                font,
                (rect.x + right_x, rect.y + y + font.size * 0.35),
                label,
                ink,
                clip,
            );
        }
    }

    // --- Ownership heatmap ---------------------------------------------------
    if vm.show_ownership {
        let occupied: HashSet<Coord> = vm.stones.iter().map(|s| s.coord).collect();
        for cellv in &vm.ownership {
            let (x, y) = geometry.coord_to_pixel(cellv.coord);
            let strength = (cellv.value.abs().powf(1.0 / 1.33)).clamp(0.0, 1.0);
            let mut color = ownership_color(cellv.value);
            if occupied.contains(&cellv.coord) {
                color = color.alpha(color.a * 0.55);
            }
            let side = cell * 0.62 * strength.max(0.25);
            frame.rect(
                Rect::new(rect.x + x - side / 2.0, rect.y + y - side / 2.0, side, side),
                color.alpha(color.a * strength),
            );
        }
    }

    // --- Policy heatmap --------------------------------------------------------
    if vm.show_policy {
        let mut circles: Vec<Stroke> = Vec::new();
        let occupied: HashSet<Coord> = vm.stones.iter().map(|s| s.coord).collect();
        for pc in &vm.policy {
            if occupied.contains(&pc.coord) {
                continue;
            }
            let (x, y) = geometry.coord_to_pixel(pc.coord);
            let r = cell * 0.5 * pc.prob.clamp(0.0, 1.0).sqrt().max(0.12);
            circles.push(Stroke::Circle(rect.x + x, rect.y + y, r));
        }
        frame.stroke(&circles, 1.2, policy_color(Coord::new(0, 0)), clip);
    }

    // --- Stones ------------------------------------------------------------------
    let sprite_px = ((cell * scale).round() as u32).max(8);
    for stone in &vm.stones {
        let (x, y) = geometry.coord_to_pixel(stone.coord);
        let sprite = cache.stone(stone.color, sprite_px);
        let dst = Rect::new(rect.x + x - cell * 0.5, rect.y + y - cell * 0.5, cell, cell);
        frame.pixels_scaled(dst, sprite.width, sprite.height, &sprite.rgba, clip);
    }

    // Last move ring.
    if let Some(last) = vm.last_move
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

    // Evaluation dots.
    if vm.show_eval_dots {
        for stone in &vm.stones {
            let Some(class) = stone.eval_class else {
                continue;
            };
            let (x, y) = geometry.coord_to_pixel(stone.coord);
            // dual-dimension: colour = loss tier, radius = realized penalty ratio
            let r = cell * 0.16 * stone.eval_dot_scale.max(0.4);
            frame.stroke(
                &[Stroke::Circle(
                    rect.x + x + cell * 0.26,
                    rect.y + y + cell * 0.26,
                    r,
                )],
                (r * 1.9).max(2.5),
                eval_class_color(class),
                clip,
            );
        }
    }

    // SGF marks.
    for mark in &vm.marks {
        draw_mark(frame, &geometry, rect, mark, cell, clip);
    }

    // Ghost stones (children).
    if vm.show_children {
        for ghost in &vm.ghosts {
            let (x, y) = geometry.coord_to_pixel(ghost.coord);
            let alpha = if ghost.auto_undo == Some(true) {
                0.35
            } else {
                0.66
            };
            let color = match ghost.color {
                kata_core::Color::Black => Color::hex(0x1A1A1E),
                kata_core::Color::White => Color::hex(0xF4F2EC),
            }
            .alpha(alpha);
            frame.stroke(
                &[Stroke::Circle(rect.x + x, rect.y + y, cell * 0.42)],
                2.0,
                color,
                clip,
            );
            let dashes = [4.0, 3.0];
            let style = StrokeStyle::new(1.5).dash(&dashes, 0.0);
            let mark_color = if ghost.color == kata_core::Color::Black {
                Color::hex(0x555555)
            } else {
                Color::hex(0xAAAAAA)
            };
            frame.stroke_rounded(
                Rect::new(
                    rect.x + x - cell * 0.42,
                    rect.y + y - cell * 0.42,
                    cell * 0.84,
                    cell * 0.84,
                ),
                cell * 0.42,
                style,
                mark_color.alpha(alpha),
                clip,
            );
        }
    }

    // Candidate bubbles.
    if vm.show_hints {
        for cand in &vm.candidates {
            let Some(coord) = cand.coord else { continue };
            let (x, y) = geometry.coord_to_pixel(coord);
            let r = cell * 0.44;
            let color = eval_class_color(cand.eval_class);
            // Bubble body.
            let mut path = Path::new();
            path.arc((rect.x + x, rect.y + y), r, 0.0, std::f32::consts::TAU);
            frame.fill_path(&path, FillRule::NonZero, color.alpha(0.88), clip);
            // Best move highlight ring.
            if cand.is_best {
                frame.stroke(
                    &[Stroke::Circle(rect.x + x, rect.y + y, r + 2.5)],
                    2.5,
                    Color::hex(0x0AC8FA),
                    clip,
                );
            }
            // Primary / secondary text.
            let font_p = Font::ui((cell * 0.34).clamp(8.0, 14.0)).bold();
            let font_s = Font::ui((cell * 0.26).clamp(7.0, 11.0));
            let wp = frame.measure_line(font_p, &cand.primary, TextDirection::Ltr);
            let ws = frame.measure_line(font_s, &cand.secondary, TextDirection::Ltr);
            let ink = stone_ink_for_eval(cand.eval_class);
            if cand.secondary.is_empty() {
                frame.text(
                    font_p,
                    (rect.x + x - wp / 2.0, rect.y + y + font_p.size * 0.35),
                    &cand.primary,
                    ink,
                    clip,
                );
            } else {
                frame.text(
                    font_p,
                    (
                        rect.x + x - wp / 2.0,
                        rect.y + y - cell * 0.12 + font_p.size * 0.35,
                    ),
                    &cand.primary,
                    ink,
                    clip,
                );
                frame.text(
                    font_s,
                    (
                        rect.x + x - ws / 2.0,
                        rect.y + y + cell * 0.16 + font_s.size * 0.35,
                    ),
                    &cand.secondary,
                    ink.alpha(0.85),
                    clip,
                );
            }
        }
    }

    // PV preview stones with numbers.
    for pv in &vm.pv_preview {
        let (x, y) = geometry.coord_to_pixel(pv.coord);
        let base = match pv.color {
            kata_core::Color::Black => Color::hex(0x1A1A1E),
            kata_core::Color::White => Color::hex(0xF4F2EC),
        };
        let mut path = Path::new();
        path.arc(
            (rect.x + x, rect.y + y),
            cell * 0.44,
            0.0,
            std::f32::consts::TAU,
        );
        frame.fill_path(&path, FillRule::NonZero, base.alpha(0.55), clip);
        let font = Font::ui((cell * 0.32).clamp(8.0, 13.0)).bold();
        let text = pv.number.to_string();
        let width = frame.measure_line(font, &text, TextDirection::Ltr);
        frame.text(
            font,
            (rect.x + x - width / 2.0, rect.y + y + font.size * 0.35),
            &text,
            stone_ink(pv.color),
            clip,
        );
    }

    // ROI dashed rectangle + live drag preview.
    if let Some(roi) = vm.roi {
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
}

/// Ink with good contrast on the eval bubble color (yellow/green tiers need
/// dark text; purple/red tiers need light text).
fn stone_ink_for_eval(class: usize) -> Color {
    match class {
        0..=2 => Color::hex(0xFFFFFF),
        _ => Color::hex(0x1A1A1E),
    }
}

fn draw_mark(
    frame: &mut Frame<'_>,
    geometry: &BoardGeometry,
    rect: Rect,
    mark: &SgfMark,
    cell: f32,
    clip: Rect,
) {
    let coord = match mark {
        SgfMark::Cross(c)
        | SgfMark::Square(c)
        | SgfMark::Triangle(c)
        | SgfMark::Circle(c)
        | SgfMark::Label(c, _) => *c,
    };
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
    }
}
