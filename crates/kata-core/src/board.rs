use crate::error::CoreError;
use crate::types::{BoardSize, Color, Coord, Move, Ruleset};

#[derive(Debug, Clone)]
pub struct BoardState {
    pub size: BoardSize,
    /// `grid[y * size.x + x]` where `y = 0` is bottom row (A1).
    pub grid: Vec<Option<Color>>,
    pub prisoners_black: u32,
    pub prisoners_white: u32,
    pub last_capture: Vec<Coord>,
}

impl BoardState {
    pub fn new(size: BoardSize) -> Self {
        Self {
            size,
            grid: vec![None; size.len()],
            prisoners_black: 0,
            prisoners_white: 0,
            last_capture: Vec::new(),
        }
    }

    pub fn at(&self, c: Coord) -> Option<Color> {
        if !self.size.contains(c) {
            return None;
        }
        self.grid[c.y as usize * self.size.x as usize + c.x as usize]
    }

    pub fn stones(&self) -> Vec<Move> {
        let mut out = Vec::new();
        for y in 0..self.size.y {
            for x in 0..self.size.x {
                if let Some(color) = self.at(Coord::new(x, y)) {
                    out.push(Move::play(color, x, y));
                }
            }
        }
        out
    }

    pub fn play_move(&mut self, _mv: Move, _ruleset: &Ruleset, _ignore_ko: bool) -> Result<(), CoreError> {
        Ok(())
    }

    pub fn clear_coords(&mut self, _coords: &[Coord], _ruleset: &Ruleset) -> Result<(), CoreError> {
        Ok(())
    }
}
