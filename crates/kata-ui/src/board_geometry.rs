use kata_core::{BoardSize, Coord};

#[derive(Debug, Clone, Copy)]
pub struct BoardRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Pure, CPUI-free math for board layout, rotation, star points, and pointer hit-testing.
#[derive(Debug, Clone)]
pub struct BoardGeometry {
    pub board_size: BoardSize,
    pub rotation: u8,
    pub show_coords: bool,
    pub origin_x: f32,
    pub origin_y: f32,
    pub cell_size: f32,
    pub board_rect: BoardRect,
}

impl BoardGeometry {
    pub fn compute(area: BoardRect, board_size: BoardSize, rotation: u8, show_coords: bool) -> Self {
        let margin_cells = if show_coords { 1.6 } else { 0.8 };
        let cols = (board_size.x as f32 - 1.0) + margin_cells * 2.0;
        let rows = (board_size.y as f32 - 1.0) + margin_cells * 2.0;
        let cell_size = (area.w / cols).min(area.h / rows).max(4.0);
        let bw = cols * cell_size;
        let bh = rows * cell_size;
        let bx = area.x + (area.w - bw) * 0.5;
        let by = area.y + (area.h - bh) * 0.5;
        Self {
            board_size,
            rotation: rotation % 4,
            show_coords,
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

    pub fn coord_to_pixel(&self, coord: Coord) -> (f32, f32) {
        let x = self.origin_x + coord.x as f32 * self.cell_size;
        let y = self.origin_y + (self.board_size.y.saturating_sub(1).saturating_sub(coord.y)) as f32 * self.cell_size;
        (x, y)
    }

    pub fn pixel_to_coord(&self, _px: f32, _py: f32) -> Option<Coord> {
        None
    }
}
