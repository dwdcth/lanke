//! Board overlay painting: ownership / policy heatmaps, eval discs,
//! candidate bubbles, ghost children, PV preview
//! stones (with pass badges), hover ghost and the pass / game-end badge.

use cpui::{Color, FillRule, Font, Frame, Path, Rect, Stroke, StrokeStyle, TextDirection};

use crate::board_geometry::{BoardGeometry, unrotated_grid_pos};
use crate::theme::{
    BoardPaintConfig, BoardTheme, PV_SUPERSEDE_COLOR, TOP_MOVE_BORDER_COLOR, approx_board_color,
    bubble_ink, user_paint_config,
};
use crate::view_model::{BoardViewModel, OwnershipStyle};

use super::BoardRenderCache;
use super::sprites::{self, Rgba};

/// Candidate bubble geometry (upstream Theme): full scale 0.98 of a stone,
/// low-visit dots shrink to 0.70 and lose their text.
const HINT_SCALE: f32 = 0.98;
const UNCERTAIN_HINT_SCALE: f32 = 0.70;

/// Upstream stone colors used for dead-stone square marks (theme.py
/// `STONE_COLORS`).
const STONE_MARK_BLACK: Color = Color::hex(0x0D0D0D);
const STONE_MARK_WHITE: Color = Color::hex(0xF2F2F2);

/// Ink of the policy percentage text (`Theme.HINT_TEXT_COLOR` = black).
const HINT_TEXT_INK: Color = Color::hex(0x0D0D0D);

/// Multiply a color's opacity by `factor` (cpui's `Color::alpha` sets an
/// absolute opacity).
fn scale_alpha(color: Color, factor: f32) -> Color {
    color.alpha(color.a * factor)
}

// ---------------------------------------------------------------------
// Ownership / teaching-loss territory (M8-15..M8-19)
// ---------------------------------------------------------------------

/// FNV-1a over the bits of the territory values — cache key for the blended
/// texture so it is only regenerated when the analysis actually changes.
fn hash_values(values: &[f32]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for v in values {
        for byte in v.to_ne_bytes() {
            hash ^= byte as u64;
            hash = hash.wrapping_mul(0x100_0000_01b3);
        }
    }
    hash
}

/// Paint the territory overlay in the configured style. When the teaching
/// loss grid is active it replaces the ownership display (upstream
/// badukpan.py:618-631) and is painted red with `HINTS_ALPHA`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn ownership(
    vm: &BoardViewModel,
    board_theme: BoardTheme,
    geometry: &BoardGeometry,
    rect: Rect,
    cell: f32,
    cache: &mut BoardRenderCache,
    frame: &mut Frame<'_>,
    clip: Rect,
) {
    if !vm.show_ownership {
        return;
    }
    let cfg = user_paint_config();
    let flat_print = board_theme.is_flat_print();
    let loss = !vm.teaching_loss.is_empty();
    let cells: &[_] = if loss {
        &vm.teaching_loss
    } else {
        &vm.ownership
    };
    if cells.is_empty() {
        return;
    }
    let loss_color = || cfg.eval_palette(vm.colourblind)[1];
    let own_color = |v: f32| {
        if flat_print && v < 0.0 {
            Color::hex(0xB8C0CE).alpha(0.72)
        } else {
            cfg.ownership_color(v)
        }
    };
    match vm.ownership_style {
        OwnershipStyle::Blended => {
            blended_territory(
                vm,
                flat_print,
                cells,
                loss,
                loss_color(),
                cfg,
                geometry,
                rect,
                cell,
                cache,
                frame,
                clip,
            );
        }
        OwnershipStyle::Shaded | OwnershipStyle::Blocks => {
            let blocks = vm.ownership_style == OwnershipStyle::Blocks;
            for cellv in cells {
                let raw = cellv.value.abs().min(1.0);
                if blocks {
                    // Hard threshold on the RAW value (badukpan.py:820-822).
                    if raw <= cfg.blocks_threshold {
                        continue;
                    }
                } else if raw < 0.01 {
                    continue;
                }
                let alpha = raw.powf(1.0 / cfg.ownership_gamma);
                let color = if loss {
                    loss_color().alpha(cfg.hints_alpha * alpha)
                } else {
                    scale_alpha(own_color(cellv.value), alpha)
                };
                if !geometry.contains_coord(cellv.coord) {
                    continue;
                }
                let (x, y) = geometry.coord_to_pixel(cellv.coord);
                // +0.5 logical px closes anti-aliasing seams between cells.
                let side = cell + 0.5;
                frame.rect(
                    Rect::new(rect.x + x - side / 2.0, rect.y + y - side / 2.0, side, side),
                    color,
                );
            }
        }
        OwnershipStyle::Marks => {
            for cellv in cells {
                let strength = cellv.value.abs().min(1.0);
                if strength < 0.01 {
                    continue;
                }
                let color = if loss {
                    loss_color()
                } else {
                    own_color(cellv.value)
                };
                if !geometry.contains_coord(cellv.coord) {
                    continue;
                }
                let (x, y) = geometry.coord_to_pixel(cellv.coord);
                let side = cfg.mark_size * strength * cell;
                frame.rect(
                    Rect::new(rect.x + x - side / 2.0, rect.y + y - side / 2.0, side, side),
                    color,
                );
            }
        }
    }
}

/// The upstream "blended" look (badukpan.py:793-830): a `(N+2)^2` control
/// lattice of per-intersection colors with gamma-adjusted alpha, magnified
/// with bilinear filtering so territory fades smoothly between points. cpui
/// scales pixel buffers unfiltered, so the interpolation is baked into a
/// cached destination-resolution texture.
#[allow(clippy::too_many_arguments)]
fn blended_territory(
    vm: &BoardViewModel,
    flat_print: bool,
    cells: &[crate::view_model::OwnershipCell],
    loss: bool,
    loss_color: Color,
    cfg: &BoardPaintConfig,
    geometry: &BoardGeometry,
    rect: Rect,
    cell: f32,
    cache: &mut BoardRenderCache,
    frame: &mut Frame<'_>,
    clip: Rect,
) {
    let (col_min, col_max, row_min, row_max) = geometry.view_bounds();
    let (n, m) = ((col_max - col_min + 1) as usize, (row_max - row_min + 1) as usize);
    let (gw, gh) = (n + 2, m + 2);
    let scale = frame.scale();
    // Full values in view order (padding rows stay zero).
    let mut values = vec![0.0f32; gw * gh];
    let board = vm.board_size;
    let mut flat = vec![0.0f32; board.x as usize * board.y as usize];
    for cellv in cells {
        // Bounds guard: a stale overlay from a pre-resize analysis can carry
        // coordinates past the current board — drop them instead of panicking
        // on the flat-index write below.
        if (cellv.coord.x as usize) < board.x as usize
            && (cellv.coord.y as usize) < board.y as usize
        {
            flat[cellv.coord.y as usize * board.x as usize + cellv.coord.x as usize] = cellv.value;
        }
    }
    for row in 0..m {
        for col in 0..n {
            let coord = unrotated_grid_pos(
                col_min + col as u8,
                row_min + row as u8,
                board,
                geometry.rotation,
            );
            values[(row + 1) * gw + col + 1] =
                flat[coord.y as usize * board.x as usize + coord.x as usize];
        }
    }
    let raw_dw = (((n + 2) as f32 * cell * scale).round() as u32).max(1);
    let raw_dh = (((m + 2) as f32 * cell * scale).round() as u32).max(1);
    const MAX_TERRITORY_TEX_DIM: u32 = 512;
    let max_dim = raw_dw.max(raw_dh);
    let (dw, dh) = if max_dim > MAX_TERRITORY_TEX_DIM {
        let ratio = MAX_TERRITORY_TEX_DIM as f32 / max_dim as f32;
        (
            ((raw_dw as f32 * ratio).round() as u32).max(1),
            ((raw_dh as f32 * ratio).round() as u32).max(1),
        )
    } else {
        (raw_dw, raw_dh)
    };
    let tex = cache.territory(
        dw,
        dh,
        gw,
        gh,
        &values,
        loss,
        vm.colourblind,
        flat_print,
        |v| -> [u8; 4] {
            let alpha = v.abs().min(1.0).powf(1.0 / cfg.ownership_gamma);
            let color = if loss {
                loss_color.alpha(cfg.hints_alpha * alpha)
            } else if flat_print && v < 0.0 {
                scale_alpha(Color::hex(0xB8C0CE).alpha(0.72), alpha)
            } else {
                scale_alpha(cfg.ownership_color(v), alpha)
            };
            [
                (color.r * 255.0 + 0.5) as u8,
                (color.g * 255.0 + 0.5) as u8,
                (color.b * 255.0 + 0.5) as u8,
                (color.a * 255.0 + 0.5) as u8,
            ]
        },
        hash_values(&values),
    );
    // The lattice is shifted 1.5 cells so texel centers land on the
    // intersections (upstream shifts by `grid_size * 3 / 2`).
    let dst = Rect::new(
        rect.x + geometry.origin_x - 1.5 * cell,
        rect.y + geometry.origin_y - 1.5 * cell,
        (n + 2) as f32 * cell,
        (m + 2) as f32 * cell,
    );
    frame.pixels_scaled(dst, tex.width, tex.height, &tex.rgba, clip);
}

// ---------------------------------------------------------------------
// Policy heatmap (M8-20)
// ---------------------------------------------------------------------

/// Upstream tier of a policy probability (badukpan.py:695-712):
/// `max(0, 5 + int(log10(p)))` with `int` truncating towards zero, giving
/// the 6-step logarithmic color scale `[1, .1, .01, .001, 1e-4, 1e-5]`.
fn policy_tier(prob: f32) -> usize {
    let log = (prob - 1e-9).max(1e-9).log10();
    (5 + (log.trunc() as i32)).clamp(0, 5) as usize
}

/// Tier of the pass-move policy (badukpan.py:752-762):
/// `5 - int(-log10(p))`, drawn only when `>= 0`.
fn pass_policy_tier(prob: f32) -> Option<usize> {
    let log = -((prob - 1e-9).max(1e-9).log10());
    let order = 5 - (log.trunc() as i32);
    (order >= 0).then_some(order as usize)
}

/// Policy heatmap (badukpan.py:695-762): 6-tier logarithmic color scale,
/// percentage text on every cell above 1% with an opaque board-colored
/// backing disc, a cyan ring on the engine best move and a tier-colored
/// pass indicator at the board corner (upstream draws it on the pass
/// button, which lives outside the board here).
pub(crate) fn policy(
    vm: &BoardViewModel,
    geometry: &BoardGeometry,
    rect: Rect,
    cell: f32,
    board_theme: BoardTheme,
    frame: &mut Frame<'_>,
    clip: Rect,
) {
    if !vm.show_policy {
        return;
    }
    let cfg = user_paint_config();
    let palette = cfg.eval_palette(vm.colourblind);
    let stone_r = cell * 0.47;
    let mut best: Option<(f32, crate::view_model::PolicyCell)> = None;
    for pc in &vm.policy {
        if best.is_none_or(|(bp, _)| pc.prob > bp) {
            best = Some((pc.prob, *pc));
        }
    }
    for pc in &vm.policy {
        if !geometry.contains_coord(pc.coord) {
            continue;
        }
        let (x, y) = geometry.coord_to_pixel(pc.coord);
        let (x, y) = (rect.x + x, rect.y + y);
        let tier = policy_tier(pc.prob);
        let labeled = pc.prob > 0.01;
        if labeled {
            // Opaque board-colored backing disc hides the grid under the
            // bubble so the text stays readable.
            let mut back = Path::new();
            back.arc(
                (x, y),
                stone_r * HINT_SCALE * 0.98,
                0.0,
                std::f32::consts::TAU,
            );
            frame.fill_path(
                &back,
                FillRule::NonZero,
                approx_board_color(board_theme),
                clip,
            );
        }
        let scale = if labeled { 0.95 } else { 0.5 };
        let mut body = Path::new();
        body.arc(
            (x, y),
            HINT_SCALE * stone_r * scale,
            0.0,
            std::f32::consts::TAU,
        );
        frame.fill_path(
            &body,
            FillRule::NonZero,
            palette[tier].alpha(cfg.policy_alpha),
            clip,
        );
        if labeled {
            // 4 visible characters max ("34.5"); 99.5%+ rounds/truncates to
            // "100." so it is special-cased to a clean "100".
            let percent = if pc.prob * 100.0 >= 99.5 {
                "100".to_string()
            } else {
                let formatted = format!("{:.2}", pc.prob * 100.0);
                formatted[..formatted.len().min(4)].to_string()
            };
            let text = format!("{percent}%");
            let font = Font::ui((cell * 0.25).clamp(7.0, 12.0));
            let width = frame.measure_line(font, &text, TextDirection::Ltr);
            frame.text(
                font,
                (x - width / 2.0, y + font.size * 0.35),
                &text,
                HINT_TEXT_INK,
                clip,
            );
        }
    }
    // Cyan ring on the best cell — unless the pass move outweighs it
    // (upstream compares against `max(*policy)` which includes pass).
    if let Some((bp, pc)) = best
        && bp >= vm.pass_policy.unwrap_or(0.0)
        && geometry.contains_coord(pc.coord)
    {
        let (x, y) = geometry.coord_to_pixel(pc.coord);
        frame.stroke(
            &[Stroke::Circle(
                rect.x + x,
                rect.y + y,
                (stone_r - 1.2).max(2.0),
            )],
            2.0,
            TOP_MOVE_BORDER_COLOR,
            clip,
        );
    }
    // Pass-move indicator ring in the bottom-right board margin.
    if let Some(prob) = vm.pass_policy
        && let Some(tier) = pass_policy_tier(prob)
    {
        let r = pass_badge_radius(vm, cell);
        let (cx, cy) = pass_badge_center(geometry, rect, cell, r, 0);
        let mut disc = Path::new();
        disc.arc((cx, cy), r, 0.0, std::f32::consts::TAU);
        frame.fill_path(&disc, FillRule::NonZero, palette[tier].alpha(0.6), clip);
        frame.stroke(&[Stroke::Circle(cx, cy, r)], 1.6, palette[tier], clip);
        let font = Font::ui((r * 1.1).clamp(7.0, 12.0)).bold();
        let glyph = "P";
        let width = frame.measure_line(font, glyph, TextDirection::Ltr);
        frame.text(
            font,
            (cx - width / 2.0, cy + font.size * 0.35),
            glyph,
            bubble_ink(palette[tier]),
            clip,
        );
    }
}

// ---------------------------------------------------------------------
// Eval discs / dead-stone marks
// ---------------------------------------------------------------------

/// Centered filled eval discs: color =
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
    let cfg = user_paint_config();
    let palette = cfg.eval_palette(vm.colourblind);
    // Each disc gets its own Path so `Path::arc` never joins disjoint stones.
    for stone in &vm.stones {
        let Some(class) = stone.eval_class else {
            continue;
        };
        let radius = (cell * 0.47) * (0.25 + stone.eval_dot_scale.sqrt() * 0.25);
        if radius < 1.0 || !geometry.contains_coord(stone.coord) {
            continue;
        }
        let (x, y) = geometry.coord_to_pixel(stone.coord);
        let mut p = Path::new();
        p.arc((rect.x + x, rect.y + y), radius, 0.0, std::f32::consts::TAU)
            .close();
        frame.fill_path(&p, FillRule::NonZero, palette[class.min(5)], clip);
    }
}

/// Dead-stone marks: a square in the owner's color above the stone, its side
/// scaling with the ownership strength (M8-17). While the teaching loss grid
/// is up, the marks are red and sized by the loss instead (upstream passes
/// `loss` into `draw_stone`, badukpan.py:259-290).
pub(crate) fn dead_marks(
    vm: &BoardViewModel,
    geometry: &BoardGeometry,
    rect: Rect,
    cell: f32,
    frame: &mut Frame<'_>,
    clip: Rect,
) {
    if !vm.show_ownership {
        return;
    }
    let cfg = user_paint_config();
    let mut square = |coord: kata_core::Coord, side: f32, color: Color, outline: Color| {
        if side < 1.0 || !geometry.contains_coord(coord) {
            return;
        }
        let (x, y) = geometry.coord_to_pixel(coord);
        let r = Rect::new(rect.x + x - side / 2.0, rect.y + y - side / 2.0, side, side);
        frame.rect(r, color);
        frame.stroke(&Stroke::rounded_rect(r, 1.0), 1.0, outline, clip);
    };
    for (coord, owner, strength) in &vm.dead_marks {
        let (color, other) = match owner {
            kata_core::Color::Black => (STONE_MARK_BLACK, STONE_MARK_WHITE),
            kata_core::Color::White => (STONE_MARK_WHITE, STONE_MARK_BLACK),
        };
        // Outline: the average of the two stone colors (badukpan.py:266-269).
        let outline = Color {
            r: (color.r + other.r) * 0.5,
            g: (color.g + other.g) * 0.5,
            b: (color.b + other.b) * 0.5,
            a: 1.0,
        };
        let side = cfg.mark_size * strength * cell;
        square(*coord, side, color.alpha(0.92), outline);
    }
    let loss_color = cfg.eval_palette(vm.colourblind)[1];
    for (coord, strength) in &vm.loss_marks {
        square(
            *coord,
            cfg.mark_size * strength * cell,
            loss_color,
            loss_color,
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
        if !geometry.contains_coord(ghost.coord) {
            continue;
        }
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

/// Candidate move bubbles: an opaque board-colored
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
    let cfg = user_paint_config();
    let palette = cfg.eval_palette(vm.colourblind);
    let backing = approx_board_color(board_theme);
    let stone_r = cell * 0.47;
    for cand in &vm.candidates {
        let Some(coord) = cand.coord else { continue };
        if !geometry.contains_coord(coord) {
            continue;
        }
        let (x, y) = geometry.coord_to_pixel(coord);
        let (x, y) = (rect.x + x, rect.y + y);
        let scale = if cand.low_visits {
            UNCERTAIN_HINT_SCALE
        } else {
            HINT_SCALE
        };
        let color = palette[cand.eval_class.min(5)];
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
        // 4. 1–3 line text with circle-chord auto-fit, dark on bright tiers.
        if cand.low_visits {
            continue;
        }
        let ink = bubble_ink(color);
        let lines: Vec<&str> = [cand.primary.as_str(), cand.secondary.as_str(), cand.tertiary.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        let draw_line =
            |frame: &mut Frame<'_>, base: Font, text: &str, dy: f32, line_ink: Color| {
                let (font, width) = fit_bubble_line(frame, base, text, evalsize, dy);
                frame.text(
                    font,
                    (x - width / 2.0, y + dy + font.size * 0.35),
                    text,
                    line_ink,
                    clip,
                );
            };
        match lines.as_slice() {
            [] => {}
            [l0] => {
                let f0 = Font::ui((cell * 0.34).clamp(8.0, 14.0)).bold();
                draw_line(frame, f0, l0, 0.0, ink);
            }
            [l0, l1] => {
                let f0 = Font::ui((cell * 0.32).clamp(7.5, 13.5)).bold();
                let f1 = Font::ui((cell * 0.25).clamp(6.8, 10.5));
                draw_line(frame, f0, l0, -cell * 0.12, ink);
                draw_line(frame, f1, l1, cell * 0.16, ink.alpha(0.86));
            }
            [l0, l1, l2, ..] => {
                let f0 = Font::ui((cell * 0.25).clamp(6.8, 11.5)).bold();
                let f1 = Font::ui((cell * 0.23).clamp(6.6, 10.5));
                let f2 = Font::ui((cell * 0.21).clamp(6.2, 9.5));
                draw_line(frame, f0, l0, -cell * 0.23, ink);
                draw_line(frame, f1, l1, cell * 0.01, ink.alpha(0.92));
                draw_line(frame, f2, l2, cell * 0.24, ink.alpha(0.82));
            }
        }
    }
}

fn fit_bubble_line(
    frame: &mut Frame<'_>,
    mut font: Font,
    text: &str,
    radius: f32,
    dy: f32,
) -> (Font, f32) {
    let max_w = 2.0 * (radius * radius - dy * dy).max(0.0).sqrt() * 0.94;
    let w = frame.measure_line(font, text, TextDirection::Ltr);
    if max_w > 0.0 && w > max_w {
        let scaled = (font.size * (max_w / w)).max(6.2);
        font.size = scaled;
        let w2 = frame.measure_line(font, text, TextDirection::Ltr);
        (font, w2)
    } else {
        (font, w)
    }
}

// ---------------------------------------------------------------------
// PV preview (M8-31 pass badges + superseded-stone discs)
// ---------------------------------------------------------------------

/// Radius of one badge in the pass-indicator strip at the bottom-right
/// board margin (upstream uses half the pass-button height; scaled to the
/// available margin here).
fn pass_badge_radius(vm: &BoardViewModel, cell: f32) -> f32 {
    let margin = if vm.show_coords { 1.6f32 } else { 0.8f32 };
    (margin * 0.36).min(0.42) * cell
}

/// Center of the `index`-th badge in the pass strip, laid out right-to-left
/// from the bottom-right wood corner.
fn pass_badge_center(
    geometry: &BoardGeometry,
    rect: Rect,
    cell: f32,
    r: f32,
    index: usize,
) -> (f32, f32) {
    let board = geometry.board_rect;
    let cx = rect.x + board.x + board.w - r - cell * 0.12 - index as f32 * (2.0 * r + 4.0);
    let cy = rect.y + board.y + board.h - r - cell * 0.12;
    (cx, cy)
}

/// Full-shaded PV preview stones with move numbers (colors alternate B/W).
/// Pass moves paint a numbered mini-stone badge in the corner strip instead
/// of on an intersection (M8-31; upstream draws them next to the pass
/// button, badukpan.py:1117-1124). `superseded` are stones overridden by a
/// preview started from an ancestor node — they get the upstream tan disc.
pub(crate) fn pv_preview(
    vm: &BoardViewModel,
    geometry: &BoardGeometry,
    rect: Rect,
    cell: f32,
    superseded: &[kata_core::Coord],
    frame: &mut Frame<'_>,
    clip: Rect,
) {
    // Tan discs over stones the preview replaces (badukpan.py draw_pv).
    for coord in superseded {
        if !geometry.contains_coord(*coord) {
            continue;
        }
        let (x, y) = geometry.coord_to_pixel(*coord);
        let mut disc = Path::new();
        disc.arc(
            (rect.x + x, rect.y + y),
            cell * 0.47,
            0.0,
            std::f32::consts::TAU,
        );
        frame.fill_path(&disc, FillRule::NonZero, PV_SUPERSEDE_COLOR, clip);
    }
    let r = pass_badge_radius(vm, cell);
    // When the policy pass ring is on screen it occupies strip slot 0 (same
    // `pass_badge_center` anchor); shift the PV pass badges one slot right so
    // the two never overlap.
    let pass_offset = usize::from(
        vm.pass_policy
            .is_some_and(|p| pass_policy_tier(p).is_some()),
    );
    let mut pass_index = 0usize;
    for pv in &vm.pv_preview {
        let base = match pv.color {
            kata_core::Color::Black => Color::hex(0x1A1A1E),
            kata_core::Color::White => Color::hex(0xF4F2EC),
        };
        let Some(coord) = pv.coord else {
            // Pass: mini stone in the corner strip with its PV number.
            let (cx, cy) = pass_badge_center(geometry, rect, cell, r, pass_index + pass_offset);
            pass_index += 1;
            let mut path = Path::new();
            path.arc((cx, cy), r, 0.0, std::f32::consts::TAU);
            frame.fill_path(&path, FillRule::NonZero, base.alpha(0.9), clip);
            frame.stroke(&[Stroke::Circle(cx, cy, r)], 1.0, base, clip);
            let font = Font::ui((r * 1.1).clamp(7.0, 12.0)).bold();
            let text = pv.number.to_string();
            let width = frame.measure_line(font, &text, TextDirection::Ltr);
            frame.text(
                font,
                (cx - width / 2.0, cy + font.size * 0.35),
                &text,
                crate::theme::stone_ink(pv.color),
                clip,
            );
            continue;
        };
        if !geometry.contains_coord(coord) {
            continue;
        }
        let (x, y) = geometry.coord_to_pixel(coord);
        let mut path = Path::new();
        path.arc(
            (rect.x + x, rect.y + y),
            cell * 0.44,
            0.0,
            std::f32::consts::TAU,
        );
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
            crate::theme::stone_ink(pv.color),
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
    if let Some((coord, color)) = vm.hover_ghost
        && geometry.contains_coord(coord)
    {
        let (x, y) = geometry.coord_to_pixel(coord);
        let base = match color {
            kata_core::Color::Black => Color::hex(0x1A1A1E),
            kata_core::Color::White => Color::hex(0xF4F2EC),
        };
        let mut path = Path::new();
        path.arc(
            (rect.x + x, rect.y + y),
            cell * 0.45,
            0.0,
            std::f32::consts::TAU,
        );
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
        rect.x
            + geometry.origin_x
            + (geometry.view_size().x as f32 - 1.0) * geometry.cell_size / 2.0,
        rect.y
            + geometry.origin_y
            + (geometry.view_size().y as f32 - 1.0) * geometry.cell_size / 2.0,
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

// ---------------------------------------------------------------------
// Phase B: 3-tier progressive hint overlay (5x5 focus box / top-3 rings)
// ---------------------------------------------------------------------

pub(crate) fn progressive_hint(
    vm: &BoardViewModel,
    geometry: &BoardGeometry,
    rect: Rect,
    cell: f32,
    frame: &mut Frame<'_>,
    clip: Rect,
) {
    let accent = Color::hex(0x0D9488);
    if let Some(bx) = vm.hint_focus_box {
        // Compute screen bounds from all 4 corners so board rotation works cleanly.
        let corners = [
            geometry.coord_to_pixel(kata_core::Coord::new(bx.x_min, bx.y_min)),
            geometry.coord_to_pixel(kata_core::Coord::new(bx.x_max, bx.y_min)),
            geometry.coord_to_pixel(kata_core::Coord::new(bx.x_min, bx.y_max)),
            geometry.coord_to_pixel(kata_core::Coord::new(bx.x_max, bx.y_max)),
        ];
        let min_x = corners.iter().map(|c| c.0).fold(f32::INFINITY, f32::min);
        let max_x = corners.iter().map(|c| c.0).fold(f32::NEG_INFINITY, f32::max);
        let min_y = corners.iter().map(|c| c.1).fold(f32::INFINITY, f32::min);
        let max_y = corners.iter().map(|c| c.1).fold(f32::NEG_INFINITY, f32::max);
        let pad = cell * 0.52;
        let box_rect = Rect::new(
            rect.x + min_x - pad,
            rect.y + min_y - pad,
            (max_x - min_x) + pad * 2.0,
            (max_y - min_y) + pad * 2.0,
        );
        frame.rounded(box_rect, 8.0, accent.alpha(0.16));
        frame.stroke(
            &Stroke::rounded_rect(box_rect, 8.0),
            2.4,
            accent.alpha(0.88),
            clip,
        );
    }
    if !vm.hint_candidates.is_empty() {
        let font = Font::ui((cell * 0.42).clamp(10.0, 18.0)).bold();
        for (coord, tag) in &vm.hint_candidates {
            if !geometry.contains_coord(*coord) {
                continue;
            }
            let (x, y) = geometry.coord_to_pixel(*coord);
            let (cx, cy) = (rect.x + x, rect.y + y);
            let r = cell * 0.36;
            frame.rounded(
                Rect::new(cx - r, cy - r, r * 2.0, r * 2.0),
                r,
                accent.alpha(0.88),
            );
            frame.stroke(
                &[Stroke::Circle(cx, cy, r)],
                2.0,
                Color::hex(0xFFFFFF),
                clip,
            );
            let tw = frame.measure_line(font, tag, TextDirection::Ltr);
            frame.text(
                font,
                (cx - tw / 2.0, cy + font.size * 0.34),
                tag,
                Color::hex(0xFFFFFF),
                clip,
            );
        }
    }
}

/// Joseki exploration branch labels (`A`/`B`/`C`...) and drill start/hint
/// markers (`1`/`?`), colored by `JosekiCategory`.
pub(crate) fn joseki_markers(
    vm: &BoardViewModel,
    geometry: &BoardGeometry,
    rect: Rect,
    cell: f32,
    frame: &mut Frame<'_>,
    clip: Rect,
) {
    if vm.joseki_marks.is_empty() {
        return;
    }
    let font = Font::ui((cell * 0.42).clamp(10.0, 18.0)).bold();
    for (coord, tag, category) in &vm.joseki_marks {
        let color = match category {
            kata_core::JosekiCategory::Standard => Color::hex(0x1E8E5A),
            kata_core::JosekiCategory::AiModern => Color::hex(0x147D8B),
            kata_core::JosekiCategory::Variation => Color::hex(0xD97706),
            kata_core::JosekiCategory::Trick => Color::hex(0xDC2626),
        };
        if !geometry.contains_coord(*coord) {
            continue;
        }
        let (x, y) = geometry.coord_to_pixel(*coord);
        let (cx, cy) = (rect.x + x, rect.y + y);
        let r = cell * 0.36;
        frame.rounded(
            Rect::new(cx - r, cy - r, r * 2.0, r * 2.0),
            r,
            color.alpha(0.90),
        );
        frame.stroke(
            &[Stroke::Circle(cx, cy, r)],
            2.0,
            Color::hex(0xFFFFFF),
            clip,
        );
        let tw = frame.measure_line(font, tag, TextDirection::Ltr);
        frame.text(
            font,
            (cx - tw / 2.0, cy + font.size * 0.34),
            tag,
            Color::hex(0xFFFFFF),
            clip,
        );
    }
}

/// Stage 2 guess-next-move warm/cold concentric feedback ring.
pub(crate) fn guess_feedback(
    vm: &BoardViewModel,
    geometry: &BoardGeometry,
    rect: Rect,
    cell: f32,
    frame: &mut Frame<'_>,
    clip: Rect,
) {
    let Some((coord, kind)) = vm.guess_marker else {
        return;
    };
    if !geometry.contains_coord(coord) {
        return;
    }
    let color = match kind {
        crate::controller::GuessFeedbackKind::Exact => Color::hex(0x10B981),
        crate::controller::GuessFeedbackKind::VeryWarm => Color::hex(0xEF4444),
        crate::controller::GuessFeedbackKind::Warm => Color::hex(0xF59E0B),
        crate::controller::GuessFeedbackKind::Cool => Color::hex(0x0EA5E9),
        crate::controller::GuessFeedbackKind::Cold => Color::hex(0x64748B),
    };
    let (x, y) = geometry.coord_to_pixel(coord);
    let (cx, cy) = (rect.x + x, rect.y + y);
    let r_outer = cell * 0.40;
    let r_inner = cell * 0.22;
    frame.rounded(
        Rect::new(cx - r_outer, cy - r_outer, r_outer * 2.0, r_outer * 2.0),
        r_outer,
        color.alpha(0.24),
    );
    frame.stroke(
        &[Stroke::Circle(cx, cy, r_outer)],
        2.4,
        color.alpha(0.95),
        clip,
    );
    frame.stroke(
        &[Stroke::Circle(cx, cy, r_inner)],
        1.8,
        Color::hex(0xFFFFFF).alpha(0.92),
        clip,
    );
    frame.rounded(
        Rect::new(cx - cell * 0.09, cy - cell * 0.09, cell * 0.18, cell * 0.18),
        cell * 0.09,
        color,
    );
}

// ---------------------------------------------------------------------
// Blended-territory raster cache plumbing
// ---------------------------------------------------------------------

impl BoardRenderCache {
    /// Cached bilinear-upscaled territory texture, regenerated only when the
    /// destination size or the territory values change.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn territory(
        &mut self,
        dw: u32,
        dh: u32,
        gw: usize,
        gh: usize,
        values: &[f32],
        loss: bool,
        colourblind: bool,
        flat_print: bool,
        mut colorize: impl FnMut(f32) -> [u8; 4],
        values_hash: u64,
    ) -> &Rgba {
        let key = (dw, dh, gw, gh, loss, colourblind, flat_print, values_hash);
        if self.territory_key != Some(key) {
            let mut grid = Vec::with_capacity(gw * gh * 4);
            for &v in values {
                grid.extend_from_slice(&colorize(v));
            }
            self.territory_tex = Some(sprites::bilinear_upscale(
                &grid, gw as u32, gh as u32, dw, dh,
            ));
            self.territory_key = Some(key);
        }
        self.territory_tex.as_ref().expect("territory texture")
    }
}
