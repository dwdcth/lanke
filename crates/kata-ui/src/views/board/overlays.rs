//! Board overlay painting: ownership / policy heatmaps, eval discs,
//! candidate bubbles (KaTrain top-move look), ghost children, PV preview
//! stones, hover ghost and the pass / game-end badge.

use cpui::{Color, FillRule, Font, Frame, Path, Rect, Stroke, StrokeStyle, TextDirection};
use std::collections::HashSet;

use crate::board_geometry::BoardGeometry;
use crate::theme::{
    BoardTheme, approx_board_color, bubble_ink, eval_class_color, ownership_color, policy_color,
    stone_ink,
};
use crate::view_model::BoardViewModel;

/// Candidate bubble geometry (upstream Theme): full scale 0.98 of a stone,
/// low-visit dots shrink to 0.70 and lose their text.
const HINT_SCALE: f32 = 0.98;
const UNCERTAIN_HINT_SCALE: f32 = 0.70;

pub(crate) fn ownership(
    vm: &BoardViewModel,
    geometry: &BoardGeometry,
    rect: Rect,
    cell: f32,
    frame: &mut Frame<'_>,
    _clip: Rect,
) {
    if !vm.show_ownership {
        return;
    }
    let occupied: HashSet<kata_core::Coord> = vm.stones.iter().map(|s| s.coord).collect();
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

/// Policy heatmap with percentage labels (P1-11). Percentages show for the
/// strongest cells only, so a 19x19 board stays readable.
pub(crate) fn policy(
    vm: &BoardViewModel,
    geometry: &BoardGeometry,
    rect: Rect,
    cell: f32,
    frame: &mut Frame<'_>,
    clip: Rect,
) {
    if !vm.show_policy {
        return;
    }
    let occupied: HashSet<kata_core::Coord> = vm.stones.iter().map(|s| s.coord).collect();
    let max_prob = vm.policy.iter().map(|p| p.prob).fold(0.0_f32, f32::max);
    let mut circles: Vec<Stroke> = Vec::new();
    let mut labels: Vec<(f32, f32, f32)> = Vec::new();
    for pc in &vm.policy {
        if occupied.contains(&pc.coord) {
            continue;
        }
        let (x, y) = geometry.coord_to_pixel(pc.coord);
        let r = cell * 0.5 * pc.prob.clamp(0.0, 1.0).sqrt().max(0.12);
        circles.push(Stroke::Circle(rect.x + x, rect.y + y, r));
        // Label the top cells once the circles are big enough to hold text.
        if max_prob > 0.0 && pc.prob >= max_prob * 0.6 && pc.prob >= 0.05 && cell >= 26.0 {
            labels.push((rect.x + x, rect.y + y, pc.prob));
        }
    }
    frame.stroke(&circles, 1.2, policy_color(kata_core::Coord::new(0, 0)), clip);
    let font = Font::ui((cell * 0.24).clamp(8.0, 12.0)).bold();
    let ink = Color::hex(0x075E6B);
    for (x, y, prob) in labels {
        let text = format!("{:.0}%", prob * 100.0);
        let width = frame.measure_line(font, &text, TextDirection::Ltr);
        frame.text(
            font,
            (x - width / 2.0, y + font.size * 0.35),
            &text,
            ink,
            clip,
        );
    }
}

/// KaTrain-style centered filled eval discs (badukpan.py:308-318): color =
/// loss tier, radius `(cell * 0.47) * (0.25 + sqrt(scale) * 0.25)`.
pub(crate) fn eval_dots(
    vm: &BoardViewModel,
    geometry: &BoardGeometry,
    rect: Rect,
    cell: f32,
    frame: &mut Frame<'_>,
    clip: Rect,
) {
    if !vm.show_eval_dots {
        return;
    }
    // One path per tier so each loss tier keeps its own color.
    let mut by_tier: Vec<(usize, Path)> = Vec::new();
    for stone in &vm.stones {
        let Some(class) = stone.eval_class else {
            continue;
        };
        let radius = (cell * 0.47) * (0.25 + stone.eval_dot_scale.sqrt() * 0.25);
        if radius < 1.0 {
            continue;
        }
        let (x, y) = geometry.coord_to_pixel(stone.coord);
        match by_tier.iter_mut().find(|(c, _)| *c == class) {
            Some((_, p)) => {
                p.arc((rect.x + x, rect.y + y), radius, 0.0, std::f32::consts::TAU);
            }
            None => {
                let mut p = Path::new();
                p.arc((rect.x + x, rect.y + y), radius, 0.0, std::f32::consts::TAU);
                by_tier.push((class, p));
            }
        }
    }
    for (class, p) in by_tier {
        frame.fill_path(&p, FillRule::NonZero, eval_class_color(class), clip);
    }
}

/// Dead-stone marks: a small square in the owner's color above the stone.
pub(crate) fn dead_marks(
    vm: &BoardViewModel,
    geometry: &BoardGeometry,
    rect: Rect,
    cell: f32,
    frame: &mut Frame<'_>,
    clip: Rect,
) {
    if !vm.show_ownership || vm.dead_marks.is_empty() {
        return;
    }
    let side = cell * 0.30;
    for (coord, owner) in &vm.dead_marks {
        let (x, y) = geometry.coord_to_pixel(*coord);
        let color = match owner {
            kata_core::Color::Black => Color::hex(0x14141C),
            kata_core::Color::White => Color::hex(0xF0F0F5),
        };
        frame.rect(
            Rect::new(
                rect.x + x - side / 2.0,
                rect.y + y - side / 2.0,
                side,
                side,
            ),
            color.alpha(0.92),
        );
        frame.stroke(
            &Stroke::rounded_rect(
                Rect::new(
                    rect.x + x - side / 2.0,
                    rect.y + y - side / 2.0,
                    side,
                    side,
                ),
                1.0,
            ),
            1.0,
            color,
            clip,
        );
    }
}

pub(crate) fn ghost_children(
    vm: &BoardViewModel,
    geometry: &BoardGeometry,
    rect: Rect,
    cell: f32,
    frame: &mut Frame<'_>,
    clip: Rect,
) {
    if !vm.show_children {
        return;
    }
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

/// KaTrain candidate bubbles (badukpan.py:936-1015): an opaque board-colored
/// backing disc hides the grid, the translucent colored bubble sits on top,
/// crisp contrasting two-line text, a dashed/double ring on the engine best
/// move, and low-visit candidates shrink to plain dots.
pub(crate) fn candidate_bubbles(
    vm: &BoardViewModel,
    geometry: &BoardGeometry,
    rect: Rect,
    cell: f32,
    board_theme: BoardTheme,
    frame: &mut Frame<'_>,
    clip: Rect,
) {
    if !vm.show_hints {
        return;
    }
    let backing = approx_board_color(board_theme);
    let stone_r = cell * 0.47;
    for cand in &vm.candidates {
        let Some(coord) = cand.coord else { continue };
        let (x, y) = geometry.coord_to_pixel(coord);
        let (x, y) = (rect.x + x, rect.y + y);
        let scale = if cand.low_visits {
            UNCERTAIN_HINT_SCALE
        } else {
            HINT_SCALE
        };
        let color = eval_class_color(cand.eval_class);
        let evalsize = stone_r * scale * 0.98;
        // 1. Opaque board-colored backing disc (removes grid lines under the
        //    bubble, upstream APPROX_BOARD_COLOR).
        let mut back = Path::new();
        back.arc((x, y), evalsize, 0.0, std::f32::consts::TAU);
        frame.fill_path(&back, FillRule::NonZero, backing, clip);
        // 2. Translucent colored bubble.
        let mut body = Path::new();
        body.arc((x, y), evalsize, 0.0, std::f32::consts::TAU);
        frame.fill_path(&body, FillRule::NonZero, color.alpha(0.82), clip);
        // 3. Engine best move: dashed outer ring + solid inner ring.
        if cand.is_best {
            let dashes = [3.5, 2.5];
            let style = StrokeStyle::new(1.8).dash(&dashes, 0.0);
            frame.stroke_rounded(
                Rect::new(
                    x - evalsize - 2.0,
                    y - evalsize - 2.0,
                    (evalsize + 2.0) * 2.0,
                    (evalsize + 2.0) * 2.0,
                ),
                evalsize + 2.0,
                style,
                color,
                clip,
            );
            frame.stroke(
                &[Stroke::Circle(x, y, (evalsize - 1.2).max(1.0))],
                1.2,
                color,
                clip,
            );
        }
        // 4. Two-line text (primary + secondary), dark on bright tiers.
        if cand.low_visits {
            continue;
        }
        let ink = bubble_ink(color);
        let font_p = Font::ui((cell * 0.34).clamp(8.0, 14.0)).bold();
        let font_s = Font::ui((cell * 0.26).clamp(7.0, 11.0));
        let wp = frame.measure_line(font_p, &cand.primary, TextDirection::Ltr);
        let ws = frame.measure_line(font_s, &cand.secondary, TextDirection::Ltr);
        if cand.secondary.is_empty() {
            frame.text(
                font_p,
                (x - wp / 2.0, y + font_p.size * 0.35),
                &cand.primary,
                ink,
                clip,
            );
        } else {
            frame.text(
                font_p,
                (
                    x - wp / 2.0,
                    y - cell * 0.12 + font_p.size * 0.35,
                ),
                &cand.primary,
                ink,
                clip,
            );
            frame.text(
                font_s,
                (
                    x - ws / 2.0,
                    y + cell * 0.16 + font_s.size * 0.35,
                ),
                &cand.secondary,
                ink.alpha(0.85),
                clip,
            );
        }
    }
}

/// Full-shaded PV preview stones with move numbers (colors alternate B/W).
pub(crate) fn pv_preview(
    vm: &BoardViewModel,
    geometry: &BoardGeometry,
    rect: Rect,
    cell: f32,
    frame: &mut Frame<'_>,
    clip: Rect,
) {
    for pv in &vm.pv_preview {
        let (x, y) = geometry.coord_to_pixel(pv.coord);
        let base = match pv.color {
            kata_core::Color::Black => Color::hex(0x1A1A1E),
            kata_core::Color::White => Color::hex(0xF4F2EC),
        };
        let mut path = Path::new();
        path.arc((rect.x + x, rect.y + y), cell * 0.44, 0.0, std::f32::consts::TAU);
        frame.fill_path(&path, FillRule::NonZero, base.alpha(0.72), clip);
        frame.stroke(
            &[Stroke::Circle(rect.x + x, rect.y + y, cell * 0.44)],
            1.0,
            base.alpha(0.9),
            clip,
        );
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
}

/// Translucent ghost stone on the hovered empty intersection (P1-11).
pub(crate) fn hover_ghost(
    vm: &BoardViewModel,
    geometry: &BoardGeometry,
    rect: Rect,
    cell: f32,
    frame: &mut Frame<'_>,
    clip: Rect,
) {
    if let Some((coord, color)) = vm.hover_ghost {
        let (x, y) = geometry.coord_to_pixel(coord);
        let base = match color {
            kata_core::Color::Black => Color::hex(0x1A1A1E),
            kata_core::Color::White => Color::hex(0xF4F2EC),
        };
        let mut path = Path::new();
        path.arc((rect.x + x, rect.y + y), cell * 0.45, 0.0, std::f32::consts::TAU);
        frame.fill_path(&path, FillRule::NonZero, base.alpha(0.45), clip);
        frame.stroke(
            &[Stroke::Circle(rect.x + x, rect.y + y, cell * 0.45)],
            1.2,
            base.alpha(0.8),
            clip,
        );
    }
}

/// Pass / game-end badge at the board center (`Pass` / `B+R` / `W+3.5`).
pub(crate) fn end_badge(
    vm: &BoardViewModel,
    geometry: &BoardGeometry,
    rect: Rect,
    frame: &mut Frame<'_>,
    clip: Rect,
) {
    let Some(badge) = &vm.end_badge else {
        return;
    };
    let font = Font::ui(20.0).bold();
    let width = frame.measure_line(font, badge, TextDirection::Ltr);
    let (cx, cy) = (
        rect.x + geometry.origin_x + (geometry.view_size().x as f32 - 1.0) * geometry.cell_size / 2.0,
        rect.y + geometry.origin_y + (geometry.view_size().y as f32 - 1.0) * geometry.cell_size / 2.0,
    );
    let pad = 14.0;
    let bg = Color::hex(0x22282F).alpha(0.88);
    let box_w = width + pad * 2.0;
    let box_rect = Rect::new(cx - box_w / 2.0, cy - 20.0, box_w, 40.0);
    frame.stroke_rounded(
        box_rect,
        10.0,
        StrokeStyle::new(1.5),
        Color::hex(0xE8590C),
        clip,
    );
    frame.rounded(box_rect, 10.0, bg);
    frame.text(
        font,
        (cx - width / 2.0, cy + font.size * 0.35),
        badge,
        Color::hex(0xF5F5F5),
        clip,
    );
}
