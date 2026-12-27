use crate::error::CoreError;
use crate::tree::GameTree;
use crate::types::Coord;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SgfMark {
    Cross(Coord),
    Square(Coord),
    Triangle(Coord),
    Circle(Coord),
    Label(Coord, String),
}

#[derive(Debug, Clone)]
pub struct SgfSaveOptions {
    pub save_comments_player: [bool; 2],
    pub save_comments_class: Vec<bool>,
    pub eval_thresholds: Vec<f64>,
    pub save_analysis: bool,
    pub save_marks: bool,
}

impl Default for SgfSaveOptions {
    fn default() -> Self {
        Self {
            save_comments_player: [true, true],
            save_comments_class: vec![true, true, true, true, false, false],
            eval_thresholds: vec![12.0, 6.0, 3.0, 1.5, 0.5, 0.0],
            save_analysis: false,
            save_marks: false,
        }
    }
}

pub fn parse_sgf(_input: &str) -> Result<GameTree, CoreError> {
    Err(CoreError::SgfParse("not implemented in skeleton".into()))
}

pub fn serialize_sgf(_tree: &GameTree, _opts: &SgfSaveOptions) -> String {
    String::from("(;GM[1]FF[4])")
}
