//! D4 dihedral symmetry (4 rotations × 2 reflections) and corner
//! canonicalization for rotation/mirror/color-invariant joseki matching.

use kata_core_types::BoardSize;
use serde::{Deserialize, Serialize};

use crate::board::BoardState;
use crate::types::{Color, Coord};

// Local alias so helper code stays clean inside `kata-core`.
mod kata_core_types {
    pub use crate::types::BoardSize;
}

/// The four corners of the board (`(0, 0)` = bottom-left `A1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CornerQuadrant {
    Sw,
    Nw,
    Se,
    Ne,
}

impl CornerQuadrant {
    pub const ALL: [CornerQuadrant; 4] = [
        CornerQuadrant::Sw,
        CornerQuadrant::Nw,
        CornerQuadrant::Se,
        CornerQuadrant::Ne,
    ];

    pub fn label_zh(self) -> &'static str {
        match self {
            CornerQuadrant::Sw => "左下角",
            CornerQuadrant::Nw => "左上角",
            CornerQuadrant::Se => "右下角",
            CornerQuadrant::Ne => "右上角",
        }
    }
}

/// Full-board D4 symmetry index (`0..8`: 4 rotations × 2 mirror states).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct D4Transform(pub u8);

impl D4Transform {
    pub const ALL: [D4Transform; 8] = [
        D4Transform(0),
        D4Transform(1),
        D4Transform(2),
        D4Transform(3),
        D4Transform(4),
        D4Transform(5),
        D4Transform(6),
        D4Transform(7),
    ];
}

/// Apply D4 symmetry `sym` (`0..8`) to a coord on a square (or rectangular
/// for non-90° transforms; 90°/270° swap `x`/`y` when `size.x == size.y`).
pub fn apply_d4(size: BoardSize, coord: Coord, sym: D4Transform) -> Coord {
    let w = size.x.saturating_sub(1);
    let h = size.y.saturating_sub(1);
    let (mut x, y) = (coord.x, coord.y);
    if sym.0 & 4 != 0 {
        // Horizontal mirror.
        x = w.saturating_sub(x);
    }
    match sym.0 & 3 {
        1 => Coord::new(h.saturating_sub(y), x),
        2 => Coord::new(w.saturating_sub(x), h.saturating_sub(y)),
        3 => Coord::new(y, w.saturating_sub(x)),
        _ => Coord::new(x, y),
    }
}

/// Exact inverse of [`apply_d4`] for every `sym` in `0..8`.
pub fn inverse_d4(size: BoardSize, coord: Coord, sym: D4Transform) -> Coord {
    let w = size.x.saturating_sub(1);
    let h = size.y.saturating_sub(1);
    let (x, y) = (coord.x, coord.y);
    let (ux, uy) = match sym.0 & 3 {
        1 => (y, h.saturating_sub(x)),
        2 => (w.saturating_sub(x), h.saturating_sub(y)),
        3 => (w.saturating_sub(y), x),
        _ => (x, y),
    };
    if sym.0 & 4 != 0 {
        Coord::new(w.saturating_sub(ux), uy)
    } else {
        Coord::new(ux, uy)
    }
}

/// Transform mapping canonical corner-local coordinates `(lx, ly)` (measured
/// from the corner origin `(0, 0)`) back to full-board coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CornerTransform {
    pub quadrant: CornerQuadrant,
    pub swap_xy: bool,
    pub invert_colors: bool,
}

impl CornerTransform {
    /// Convert a real board coordinate into local corner coordinates `(dx, dy)`
    /// relative to `quadrant` (or `None` if outside `window × window`).
    pub fn from_board(self, size: BoardSize, coord: Coord, window: u8) -> Option<(u8, u8)> {
        let w = size.x.saturating_sub(1);
        let h = size.y.saturating_sub(1);
        let (dx, dy) = match self.quadrant {
            CornerQuadrant::Sw => (coord.x, coord.y),
            CornerQuadrant::Nw => (coord.x, h.saturating_sub(coord.y)),
            CornerQuadrant::Se => (w.saturating_sub(coord.x), coord.y),
            CornerQuadrant::Ne => (w.saturating_sub(coord.x), h.saturating_sub(coord.y)),
        };
        if dx >= window || dy >= window {
            return None;
        }
        Some(if self.swap_xy { (dy, dx) } else { (dx, dy) })
    }

    /// Map a canonical corner-local coordinate `(lx, ly)` back onto the board.
    pub fn to_board(self, size: BoardSize, local: (u8, u8)) -> Option<Coord> {
        let (dx, dy) = if self.swap_xy {
            (local.1, local.0)
        } else {
            local
        };
        if dx >= size.x || dy >= size.y {
            return None;
        }
        let w = size.x.saturating_sub(1);
        let h = size.y.saturating_sub(1);
        let coord = match self.quadrant {
            CornerQuadrant::Sw => Coord::new(dx, dy),
            CornerQuadrant::Nw => Coord::new(dx, h.saturating_sub(dy)),
            CornerQuadrant::Se => Coord::new(w.saturating_sub(dx), dy),
            CornerQuadrant::Ne => Coord::new(w.saturating_sub(dx), h.saturating_sub(dy)),
        };
        size.contains(coord).then_some(coord)
    }

    pub fn map_color(self, color: Color) -> Color {
        if self.invert_colors {
            color.opponent()
        } else {
            color
        }
    }
}

/// Canonical rotation/reflection/color-normalized key for one corner window.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CornerCanonicalKey {
    pub window: u8,
    /// Sorted list of `(lx, ly, normalized_color)`.
    pub stones: Vec<(u8, u8, Color)>,
}

/// Canonicalize a set of corner stones (already in quadrant-local `(dx, dy)`).
/// Picks the lexicographically smallest representation between `swap_xy = false`
/// and `swap_xy = true`, and returns the winning `(key, swap_xy)`.
pub fn canonicalize_local_stones(
    raw_stones: &[(u8, u8, Color)],
    window: u8,
    invert_colors: bool,
) -> (CornerCanonicalKey, bool) {
    let mut a: Vec<(u8, u8, Color)> = raw_stones
        .iter()
        .filter(|&&(x, y, _)| x < window && y < window)
        .map(|&(x, y, c)| (x, y, if invert_colors { c.opponent() } else { c }))
        .collect();
    a.sort();

    let mut b: Vec<(u8, u8, Color)> = raw_stones
        .iter()
        .filter(|&&(x, y, _)| x < window && y < window)
        .map(|&(x, y, c)| (y, x, if invert_colors { c.opponent() } else { c }))
        .collect();
    b.sort();

    if b < a {
        (CornerCanonicalKey { window, stones: b }, true)
    } else {
        (CornerCanonicalKey { window, stones: a }, false)
    }
}

/// Extract only the `window × window` corner cells in quadrant-local coordinates
/// (avoids scanning the full board and allocating `Vec<Move>`).
pub fn extract_corner_local_stones(
    board: &BoardState,
    quadrant: CornerQuadrant,
    window: u8,
) -> Vec<(u8, u8, Color)> {
    let w = window.min(board.size.x).min(board.size.y);
    let mut local = Vec::new();
    for dy in 0..w {
        for dx in 0..w {
            let coord = match quadrant {
                CornerQuadrant::Sw => Coord::new(dx, dy),
                CornerQuadrant::Nw => Coord::new(dx, board.size.y - 1 - dy),
                CornerQuadrant::Se => Coord::new(board.size.x - 1 - dx, dy),
                CornerQuadrant::Ne => {
                    Coord::new(board.size.x - 1 - dx, board.size.y - 1 - dy)
                }
            };
            if let Some(color) = board.at(coord) {
                local.push((dx, dy, color));
            }
        }
    }
    local
}

/// Extract and canonicalize one board corner's `window × window` region.
pub fn canonicalize_corner(
    board: &BoardState,
    quadrant: CornerQuadrant,
    window: u8,
    invert_colors: bool,
) -> (CornerCanonicalKey, CornerTransform) {
    let local_stones = extract_corner_local_stones(board, quadrant, window);
    let (key, swap_xy) = canonicalize_local_stones(&local_stones, window, invert_colors);
    (
        key,
        CornerTransform {
            quadrant,
            swap_xy,
            invert_colors,
        },
    )
}
