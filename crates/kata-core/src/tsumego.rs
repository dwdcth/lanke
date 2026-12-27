use crate::error::CoreError;
use crate::game::Game;
use crate::types::{Color, Move};

#[derive(Debug, Clone)]
pub struct TsumegoFrameResult {
    pub placements: Vec<Move>,
    pub next_player: Color,
    pub komi: f64,
}

pub fn tsumego_frame_nodes(_game: &Game, _ko: bool, _margin: i32) -> Result<TsumegoFrameResult, CoreError> {
    Err(CoreError::Tsumego("not implemented in skeleton".into()))
}
