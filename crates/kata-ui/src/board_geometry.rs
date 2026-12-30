use kata_core::types::GTP_COLS;
use kata_core::{BoardSize, Coord, RegionOfInterest};

/// Axis-aligned rectangle in local UI pixels (may be float; y points down).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoardRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl BoardRect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub const ZERO: BoardRect = BoardRect {
        x: 0.0,
        y: 0.0,
        w: 0.0,
        h: 0.0,
    };

    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

/// Board size as seen after applying `rotation` (axes swap on odd rotations).
pub fn rotated_size(size: BoardSize, rotation: u8) -> BoardSize {
    match rotation % 4 {
        1 | 3 => BoardSize {
            x: size.y,
            y: size.x,
        },
        _ => size,
    }
}

/// Map a logical board coordinate (y = 0 at bottom / A1) to a rotated view grid
/// slot: `col` counts left to right, `row` counts top to bottom.
///
/// The rotation is clockwise: at 90° the bottom-left corner (A1) moves to the
/// top-left of the view, the original bottom edge becomes the left edge.
pub fn rotated_grid_pos(coord: Coord, size: BoardSize, rotation: u8) -> (u8, u8) {
    let (w, h) = (size.x, size.y);
    match rotation % 4 {
        0 => (coord.x, h.saturating_sub(1).saturating_sub(coord.y)),
        1 => (coord.y, coord.x),
        2 => (w.saturating_sub(1).saturating_sub(coord.x), coord.y),
        _ => (
            h.saturating_sub(1).saturating_sub(coord.y),
            w.saturating_sub(1).saturating_sub(coord.x),
        ),
    }
}

/// Inverse of [`rotated_grid_pos`]: view grid slot back to logical coordinate.
pub fn unrotated_grid_pos(col: u8, row: u8, size: BoardSize, rotation: u8) -> Coord {
    let (w, h) = (size.x, size.y);
    match rotation % 4 {
        0 => Coord::new(col, h.saturating_sub(1).saturating_sub(row)),
        1 => Coord::new(row, col),
        2 => Coord::new(w.saturating_sub(1).saturating_sub(col), row),
        _ => Coord::new(
            w.saturating_sub(1).saturating_sub(row),
            h.saturating_sub(1).saturating_sub(col),
        ),
    }
}

/// Star point (hoshi) lines for one axis of a board, ascending.
/// Upstream `badukpan.draw_star_points`: edge offset 3 (<= 11) or 4, plus the
/// centre for odd sizes > 7, full cross product (13x13 and 9x9 both get 9).
fn hoshi_axis(n: u8) -> Vec<u8> {
    if n < 5 {
        return Vec::new();
    }
    let pos = if n <= 11 { 3u8 } else { 4u8 };
    let mut set = std::collections::BTreeSet::new();
    set.insert(pos - 1);
    set.insert(n - pos);
    if n % 2 == 1 && n > 7 {
        set.insert(n / 2);
    }
    set.into_iter().filter(|&v| v < n).collect()
}

/// Star points (hoshi) for the board, in logical coordinates. Handles square
/// 9/13/19 boards (standard layouts) and arbitrary / rectangular sizes.
pub fn star_points(size: BoardSize) -> Vec<Coord> {
    let xs = hoshi_axis(size.x);
    let ys = hoshi_axis(size.y);
    if xs.is_empty() || ys.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(xs.len() * ys.len());
    for &y in &ys {
        for &x in &xs {
            out.push(Coord::new(x, y));
        }
    }
    out
}

/// GTP coordinate label such as `Q16` (columns A-T skipping `I`).
pub fn gtp_label(coord: Coord) -> String {
    let col = GTP_COLS.get(coord.x as usize).copied().unwrap_or(b'?') as char;
    format!("{}{}", col, coord.y + 1)
}

/// Pure, CPUI-free math for board layout, rotation, crop/zoom, star points, and pointer hit-testing.
#[derive(Debug, Clone)]
pub struct BoardGeometry {
    pub board_size: BoardSize,
    pub rotation: u8,
    pub show_coords: bool,
    pub crop: Option<RegionOfInterest>,
    view_col_min: u8,
    view_col_max: u8,
    view_row_min: u8,
    view_row_max: u8,
    pub origin_x: f32,
    pub origin_y: f32,
    pub cell_size: f32,
    pub board_rect: BoardRect,
}

impl BoardGeometry {
    pub fn compute(
        area: BoardRect,
        board_size: BoardSize,
        rotation: u8,
        show_coords: bool,
    ) -> Self {
        Self::compute_cropped(area, board_size, rotation, show_coords, None)
    }

    pub fn compute_cropped(
        area: BoardRect,
        board_size: BoardSize,
        rotation: u8,
        show_coords: bool,
        crop: Option<RegionOfInterest>,
    ) -> Self {
        let rotation = rotation % 4;
        let view = rotated_size(board_size, rotation);
        let valid_crop = crop.and_then(|r| {
            let max_x = board_size.x.saturating_sub(1);
            let max_y = board_size.y.saturating_sub(1);
            let x_min = r.x_min.min(r.x_max).min(max_x);
            let x_max = r.x_min.max(r.x_max).min(max_x);
            let y_min = r.y_min.min(r.y_max).min(max_y);
            let y_max = r.y_min.max(r.y_max).min(max_y);
            if x_max.saturating_sub(x_min) < 1 || y_max.saturating_sub(y_min) < 1 {
                return None;
            }
            if x_min == 0 && y_min == 0 && x_max == max_x && y_max == max_y {
                return None;
            }
            Some(RegionOfInterest {
                x_min,
                x_max,
                y_min,
                y_max,
            })
        });
        let (view_col_min, view_col_max, view_row_min, view_row_max) = if let Some(r) = valid_crop {
            let corners = [
                rotated_grid_pos(Coord::new(r.x_min, r.y_min), board_size, rotation),
                rotated_grid_pos(Coord::new(r.x_max, r.y_min), board_size, rotation),
                rotated_grid_pos(Coord::new(r.x_min, r.y_max), board_size, rotation),
                rotated_grid_pos(Coord::new(r.x_max, r.y_max), board_size, rotation),
            ];
            let cmin = corners.iter().map(|p| p.0).min().unwrap_or(0);
            let cmax = corners.iter().map(|p| p.0).max().unwrap_or(view.x.saturating_sub(1));
            let rmin = corners.iter().map(|p| p.1).min().unwrap_or(0);
            let rmax = corners.iter().map(|p| p.1).max().unwrap_or(view.y.saturating_sub(1));
            (cmin, cmax, rmin, rmax)
        } else {
            (0, view.x.saturating_sub(1), 0, view.y.saturating_sub(1))
        };
        let col_span = (view_col_max - view_col_min) as f32 + 1.0;
        let row_span = (view_row_max - view_row_min) as f32 + 1.0;
        let margin_cells = if show_coords { 1.6 } else { 0.8 };
        let cols = (col_span - 1.0) + margin_cells * 2.0;
        let rows = (row_span - 1.0) + margin_cells * 2.0;
        let cell_size = ((area.w / cols).min(area.h / rows)).max(4.0);
        let bw = cols * cell_size;
        let bh = rows * cell_size;
        let bx = area.x + (area.w - bw) * 0.5;
        let by = area.y + (area.h - bh) * 0.5;
        Self {
            board_size,
            rotation,
            show_coords,
            crop: valid_crop,
            view_col_min,
            view_col_max,
            view_row_min,
            view_row_max,
            origin_x: bx + margin_cells * cell_size,
            origin_y: by + margin_cells * cell_size,
            cell_size,
            board_rect: BoardRect {
                x: bx,
                y: by,
                w: bw,
                h: bh,
            },
        }
    }

    pub fn view_size(&self) -> BoardSize {
        rotated_size(self.board_size, self.rotation)
    }

    /// Inclusive rotated grid bounds `(col_min, col_max, row_min, row_max)`.
    pub fn view_bounds(&self) -> (u8, u8, u8, u8) {
        (
            self.view_col_min,
            self.view_col_max,
            self.view_row_min,
            self.view_row_max,
        )
    }

    pub fn is_cropped(&self) -> bool {
        self.crop.is_some()
    }

    pub fn contains_coord(&self, coord: Coord) -> bool {
        if !self.board_size.contains(coord) {
            return false;
        }
        let Some(r) = self.crop else {
            return true;
        };
        coord.x >= r.x_min && coord.x <= r.x_max && coord.y >= r.y_min && coord.y <= r.y_max
    }

    /// Pixel center of the intersection, in the same coordinate space `area`
    /// was given in.
    pub fn coord_to_pixel(&self, coord: Coord) -> (f32, f32) {
        let (col, row) = rotated_grid_pos(coord, self.board_size, self.rotation);
        (
            self.origin_x + (col as f32 - self.view_col_min as f32) * self.cell_size,
            self.origin_y + (row as f32 - self.view_row_min as f32) * self.cell_size,
        )
    }

    /// Intersection whose center is within `tolerance` cells of `(px, py)`.
    pub fn pixel_to_coord(&self, px: f32, py: f32) -> Option<Coord> {
        self.pixel_to_coord_tol(px, py, 0.5)
    }

    /// Hit test with an explicit tolerance radius (in cells, 1.0 = a full cell).
    pub fn pixel_to_coord_tol(&self, px: f32, py: f32, tolerance: f32) -> Option<Coord> {
        let col_span = (self.view_col_max - self.view_col_min) as f32 + 1.0;
        let row_span = (self.view_row_max - self.view_row_min) as f32 + 1.0;
        let fx = (px - self.origin_x) / self.cell_size;
        let fy = (py - self.origin_y) / self.cell_size;
        let col = fx.round();
        let row = fy.round();
        let dx = fx - col;
        let dy = fy - row;
        if dx * dx + dy * dy > tolerance * tolerance {
            return None;
        }
        if col < 0.0 || row < 0.0 || col >= col_span || row >= row_span {
            return None;
        }
        let full_col = self.view_col_min + col as u8;
        let full_row = self.view_row_min + row as u8;
        let coord = unrotated_grid_pos(full_col, full_row, self.board_size, self.rotation);
        self.contains_coord(coord).then_some(coord)
    }

    /// Square cell around an intersection (side = one grid cell).
    pub fn cell_rect(&self, coord: Coord) -> BoardRect {
        let (x, y) = self.coord_to_pixel(coord);
        let half = self.cell_size * 0.5;
        BoardRect::new(x - half, y - half, self.cell_size, self.cell_size)
    }

    /// Pixel rectangle covering a region of interest (intersections inclusive).
    pub fn roi_to_pixel_rect(&self, roi: RegionOfInterest) -> BoardRect {
        let corner = |c: Coord| self.coord_to_pixel(c);
        let a = corner(Coord::new(roi.x_min, roi.y_min));
        let b = corner(Coord::new(roi.x_max, roi.y_max));
        let half = self.cell_size * 0.5;
        let x0 = a.0.min(b.0) - half;
        let x1 = a.0.max(b.0) + half;
        let y0 = a.1.min(b.1) - half;
        let y1 = a.1.max(b.1) + half;
        BoardRect::new(x0, y0, x1 - x0, y1 - y0)
    }

    /// Edge coordinate labels of the rotated view: horizontal labels for each
    /// column (left to right) and vertical labels for each row (top to
    /// bottom), rotated with the board exactly like upstream
    /// `badukpan.get_x_coordinate_text` / `get_y_coordinate_text`
    /// (badukpan.py:567-588).
    pub fn edge_labels(&self) -> (Vec<String>, Vec<String>) {
        let view = self.view_size();
        let letters = |n: u8| -> Vec<String> {
            (0..n)
                .map(|i| {
                    let ch = GTP_COLS.get(i as usize).copied().unwrap_or(b'?') as char;
                    ch.to_string()
                })
                .collect()
        };
        // Top-to-bottom row numbers: 19 at the top for rotation 0.
        let numbers_desc = |n: u8| -> Vec<String> { (0..n).map(|i| (n - i).to_string()).collect() };
        let numbers_asc = |n: u8| -> Vec<String> { (0..n).map(|i| (i + 1).to_string()).collect() };
        let (full_h, full_v) = match self.rotation % 4 {
            0 => (letters(view.x), numbers_desc(view.y)),
            1 => (numbers_asc(view.x), letters(view.y)),
            2 => (
                letters(view.x).into_iter().rev().collect(),
                numbers_asc(view.y),
            ),
            _ => (numbers_desc(view.x), {
                let mut v: Vec<String> = letters(view.y);
                v.reverse();
                v
            }),
        };
        let c0 = self.view_col_min as usize;
        let c1 = (self.view_col_max as usize + 1).min(full_h.len());
        let r0 = self.view_row_min as usize;
        let r1 = (self.view_row_max as usize + 1).min(full_v.len());
        (full_h[c0..c1].to_vec(), full_v[r0..r1].to_vec())
    }
}

/// Parse SGF `VW[]` (view region) property values into a bounding ROI.
/// Returns `None` for empty `VW[]`, regions smaller than 2x2, or full-board regions.
pub fn parse_sgf_view_region(
    node: &kata_core::GameNode,
    size: BoardSize,
) -> Option<RegionOfInterest> {
    let values = node.properties.get("VW")?;
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    let decode = |raw: &str| -> Option<Coord> {
        kata_core::Move::from_sgf(raw.trim(), size, kata_core::Color::Black)
            .ok()
            .and_then(|m| m.coords)
    };
    for raw in values {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some((a, b)) = trimmed.split_once(':') {
            if let (Some(ca), Some(cb)) = (decode(a), decode(b)) {
                xs.push(ca.x);
                xs.push(cb.x);
                ys.push(ca.y);
                ys.push(cb.y);
            }
        } else if let Some(c) = decode(trimmed) {
            xs.push(c.x);
            ys.push(c.y);
        }
    }
    let (&x_min, &x_max) = (xs.iter().min()?, xs.iter().max()?);
    let (&y_min, &y_max) = (ys.iter().min()?, ys.iter().max()?);
    if x_max.saturating_sub(x_min) < 1 || y_max.saturating_sub(y_min) < 1 {
        return None;
    }
    let max_x = size.x.saturating_sub(1);
    let max_y = size.y.saturating_sub(1);
    if x_min == 0 && y_min == 0 && x_max >= max_x && y_max >= max_y {
        return None;
    }
    Some(RegionOfInterest {
        x_min,
        x_max: x_max.min(max_x),
        y_min,
        y_max: y_max.min(max_y),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-4, "{a} vs {b}");
    }

    #[test]
    fn rotation_maps_corners_correctly_all_four() {
        let size = BoardSize::square(19);
        // A1 = bottom left; 90° clockwise puts it at the top-left view slot.
        assert_eq!(rotated_grid_pos(Coord::new(0, 0), size, 0), (0, 18));
        assert_eq!(rotated_grid_pos(Coord::new(0, 0), size, 1), (0, 0));
        assert_eq!(rotated_grid_pos(Coord::new(0, 0), size, 2), (18, 0));
        assert_eq!(rotated_grid_pos(Coord::new(0, 0), size, 3), (18, 18));
        // Top-left (0, 18).
        assert_eq!(rotated_grid_pos(Coord::new(0, 18), size, 0), (0, 0));
        assert_eq!(rotated_grid_pos(Coord::new(0, 18), size, 1), (18, 0));
        assert_eq!(rotated_grid_pos(Coord::new(0, 18), size, 2), (18, 18));
        assert_eq!(rotated_grid_pos(Coord::new(0, 18), size, 3), (0, 18));
        // Round trip through every rotation.
        for r in [0u8, 1, 2, 3] {
            for y in [0u8, 5, 9, 18] {
                for x in [0u8, 3, 12, 18] {
                    let c = Coord::new(x, y);
                    let (col, row) = rotated_grid_pos(c, size, r);
                    assert_eq!(unrotated_grid_pos(col, row, size, r), c, "rotation {r}");
                }
            }
        }
    }

    #[test]
    fn rectangular_board_swaps_axes_on_odd_rotations() {
        let size = BoardSize::new(9, 13);
        assert_eq!(rotated_size(size, 0), BoardSize::new(9, 13));
        assert_eq!(rotated_size(size, 1), BoardSize::new(13, 9));
        assert_eq!(rotated_size(size, 3), BoardSize::new(13, 9));
        // The long axis becomes horizontal in the rotated view.
        let (col, row) = rotated_grid_pos(Coord::new(4, 12), size, 1);
        assert_eq!((col, row), (12, 4));
        assert!(col < 13 && row < 9);
    }

    #[test]
    fn geometry_pixel_round_trip_all_rotations() {
        let size = BoardSize::square(9);
        let area = BoardRect::new(0.0, 0.0, 540.0, 540.0);
        for r in [0u8, 1, 2, 3] {
            let g = BoardGeometry::compute(area, size, r, true);
            for y in 0..9u8 {
                for x in 0..9u8 {
                    let c = Coord::new(x, y);
                    let (px, py) = g.coord_to_pixel(c);
                    assert_eq!(
                        g.pixel_to_coord(px, py),
                        Some(c),
                        "rotation {r} coord {c:?}"
                    );
                    // A point clearly between intersections does not hit one.
                    assert_eq!(
                        g.pixel_to_coord(px + g.cell_size * 0.5, py + g.cell_size * 0.5),
                        None
                    );
                }
            }
        }
    }

    #[test]
    fn pixel_to_coord_tolerance_radius() {
        let size = BoardSize::square(9);
        let g = BoardGeometry::compute(BoardRect::new(0.0, 0.0, 500.0, 500.0), size, 0, false);
        let (px, py) = g.coord_to_pixel(Coord::new(4, 4));
        let cell = g.cell_size;
        assert_eq!(
            g.pixel_to_coord_tol(px + cell * 0.4, py, 0.45),
            Some(Coord::new(4, 4))
        );
        assert_eq!(g.pixel_to_coord_tol(px + cell * 0.4, py, 0.3), None);
        assert_eq!(g.pixel_to_coord_tol(px - cell * 5.0, py, 0.5), None);
    }

    #[test]
    fn star_points_for_standard_sizes() {
        // upstream badukpan.py:541 draws the full cross product — 13x13 and
        // 9x9 both get 9 star points, not the 5 of physical boards
        assert_eq!(star_points(BoardSize::square(19)).len(), 9);
        assert_eq!(star_points(BoardSize::square(13)).len(), 9);
        assert_eq!(star_points(BoardSize::square(9)).len(), 9);
        assert!(star_points(BoardSize::square(5)).contains(&Coord::new(2, 2)));
        assert!(star_points(BoardSize::square(4)).is_empty());
        let rect = star_points(BoardSize::new(9, 19));
        assert_eq!(rect.len(), 3 * 3);
    }

    #[test]
    fn gtp_labels_skip_i() {
        assert_eq!(gtp_label(Coord::new(0, 0)), "A1");
        assert_eq!(gtp_label(Coord::new(8, 15)), "J16");
        assert_eq!(gtp_label(Coord::new(7, 15)), "H16");
        // Column index 7 is H (I is skipped in GTP_COLS itself).
        let col = GTP_COLS.get(7).copied().unwrap() as char;
        assert_eq!(col, 'H');
        let col_i = GTP_COLS.get(8).copied().unwrap() as char;
        assert_eq!(col_i, 'J');
    }

    #[test]
    fn roi_rect_covers_intersections() {
        let size = BoardSize::square(19);
        let g = BoardGeometry::compute(BoardRect::new(0.0, 0.0, 800.0, 800.0), size, 0, true);
        let roi = RegionOfInterest {
            x_min: 3,
            x_max: 9,
            y_min: 2,
            y_max: 6,
        };
        let rect = g.roi_to_pixel_rect(roi);
        for c in [
            Coord::new(3, 2),
            Coord::new(9, 6),
            Coord::new(3, 6),
            Coord::new(9, 2),
            Coord::new(6, 4),
        ] {
            let (px, py) = g.coord_to_pixel(c);
            assert!(rect.contains(px, py), "roi must cover {c:?}");
        }
        let outside = g.coord_to_pixel(Coord::new(2, 2));
        assert!(!rect.contains(outside.0, outside.1));
    }

    #[test]
    fn rotation_keeps_board_inside_area_and_centered() {
        let size = BoardSize::new(13, 9);
        let area = BoardRect::new(0.0, 0.0, 600.0, 480.0);
        for r in [0u8, 1, 2, 3] {
            let g = BoardGeometry::compute(area, size, r, true);
            assert!(g.board_rect.x >= area.x - 0.01);
            assert!(g.board_rect.y >= area.y - 0.01);
            assert!(g.board_rect.x + g.board_rect.w <= area.w + 0.01);
            assert!(g.board_rect.y + g.board_rect.h <= area.h + 0.01);
            let (cx, cy) = g.board_rect.center();
            approx(cx, area.w * 0.5);
            approx(cy, area.h * 0.5);
        }
    }

    #[test]
    fn edge_labels_rotate_with_the_board() {
        // Rotation 0: letters left-to-right, numbers descending top-to-bottom.
        let g = BoardGeometry::compute(
            BoardRect::new(0.0, 0.0, 400.0, 400.0),
            BoardSize::square(9),
            0,
            true,
        );
        let (horizontal, vertical) = g.edge_labels();
        assert_eq!(horizontal[0], "A");
        assert_eq!(horizontal[8], "J");
        assert_eq!(vertical[0], "9");
        assert_eq!(vertical[8], "1");

        // Rotation 90 (badukpan.py:572): x axis shows numbers, y axis letters.
        let g = BoardGeometry::compute(
            BoardRect::new(0.0, 0.0, 400.0, 400.0),
            BoardSize::square(9),
            1,
            true,
        );
        let (horizontal, vertical) = g.edge_labels();
        assert_eq!(horizontal[0], "1");
        assert_eq!(horizontal[8], "9");
        assert_eq!(vertical[0], "A");
        assert_eq!(vertical[8], "J");

        // Rotation 180 (badukpan.py:573-574): letters reversed, numbers ascend.
        let g = BoardGeometry::compute(
            BoardRect::new(0.0, 0.0, 400.0, 400.0),
            BoardSize::square(9),
            2,
            true,
        );
        let (horizontal, vertical) = g.edge_labels();
        assert_eq!(horizontal[0], "J");
        assert_eq!(horizontal[8], "A");
        assert_eq!(vertical[0], "1");
        assert_eq!(vertical[8], "9");

        // Rotation 270 (badukpan.py:575-576): numbers descend, letters reversed.
        let g = BoardGeometry::compute(
            BoardRect::new(0.0, 0.0, 400.0, 400.0),
            BoardSize::square(9),
            3,
            true,
        );
        let (horizontal, vertical) = g.edge_labels();
        assert_eq!(horizontal[0], "9");
        assert_eq!(horizontal[8], "1");
        assert_eq!(vertical[0], "J");
        assert_eq!(vertical[8], "A");
    }

    #[test]
    fn cropped_geometry_round_trip_and_sgf_vw_parsing() {
        let size = BoardSize::square(19);
        let roi = RegionOfInterest {
            x_min: 10,
            x_max: 18,
            y_min: 10,
            y_max: 18,
        };
        let area = BoardRect::new(0.0, 0.0, 540.0, 540.0);
        for rot in 0..4u8 {
            let g = BoardGeometry::compute_cropped(area, size, rot, true, Some(roi));
            assert!(g.is_cropped());
            let (hl, vl) = g.edge_labels();
            assert_eq!(hl.len(), 9);
            assert_eq!(vl.len(), 9);
            for y in 10..=18u8 {
                for x in 10..=18u8 {
                    let c = Coord::new(x, y);
                    let (px, py) = g.coord_to_pixel(c);
                    assert_eq!(g.pixel_to_coord(px, py), Some(c), "rot={rot} c={c:?}");
                }
            }
            // Out-of-crop coord must be rejected by contains_coord & pixel_to_coord.
            assert!(!g.contains_coord(Coord::new(3, 3)));
            let (ox, oy) = g.coord_to_pixel(Coord::new(3, 3));
            assert_eq!(g.pixel_to_coord(ox, oy), None);
        }

        let mut node = kata_core::GameNode::new(kata_core::NodeId(0), None, 0);
        node.properties.insert("VW".into(), vec!["aa:ii".into()]);
        let parsed = parse_sgf_view_region(&node, size).expect("VW should parse");
        assert_eq!(parsed.x_min, 0);
        assert_eq!(parsed.x_max, 8);
        assert_eq!(parsed.y_min, 10);
        assert_eq!(parsed.y_max, 18);

        node.properties.insert("VW".into(), vec!["".into()]);
        assert!(parse_sgf_view_region(&node, size).is_none());
        node.properties.insert("VW".into(), vec!["aa:ss".into()]);
        assert!(parse_sgf_view_region(&node, size).is_none());
    }
}
