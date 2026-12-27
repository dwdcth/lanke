//! SGF FF[4] parsing and serialization, faithful to upstream KaTrain +
//! pysgf semantics.

mod parser;
mod serializer;

use crate::error::CoreError;
use crate::i18n::Lang;
use crate::tree::{GameTree, NodeId};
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

/// Parse an SGF FF[4] game record. Multiple roots: the first tree is used.
pub fn parse_sgf(input: &str) -> Result<GameTree, CoreError> {
    parser::parse_sgf(input)
}

/// Serialize the tree to SGF. Comments are written in the default language
/// (zh-CN, the product default); use [`serialize_sgf_lang`] to override.
pub fn serialize_sgf(tree: &GameTree, opts: &SgfSaveOptions) -> String {
    serializer::serialize(tree, opts, Lang::default())
}

/// Serialize the tree to SGF with localized auto-generated comments.
pub fn serialize_sgf_lang(tree: &GameTree, opts: &SgfSaveOptions, lang: Lang) -> String {
    serializer::serialize(tree, opts, lang)
}

/// Marks (`MA`/`SQ`/`TR`/`CR`/`LB`) attached to a node, with compressed point
/// ranges (`aa:cc`) expanded.
pub fn node_marks(tree: &GameTree, node_id: NodeId) -> Vec<SgfMark> {
    let node = tree.node(node_id);
    let size = tree.board_size;
    let mut out = Vec::new();
    let empty: Vec<String> = Vec::new();
    let coords =
        |key: &str| parser::expand_sgf_points(node.properties.get(key).unwrap_or(&empty), size);
    for c in coords("MA") {
        out.push(SgfMark::Cross(c));
    }
    for c in coords("SQ") {
        out.push(SgfMark::Square(c));
    }
    for c in coords("TR") {
        out.push(SgfMark::Triangle(c));
    }
    for c in coords("CR") {
        out.push(SgfMark::Circle(c));
    }
    if let Some(values) = node.properties.get("LB") {
        for v in values {
            if let Some((coord_raw, label)) = v.split_once(':') {
                if let Ok(Some(mv)) =
                    parser::sgf_value_to_move(coord_raw, size, crate::types::Color::Black)
                    && let Some(c) = mv.coords
                {
                    out.push(SgfMark::Label(c, label.to_string()));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
