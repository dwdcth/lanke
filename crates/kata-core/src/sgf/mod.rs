//! SGF FF[4] parsing and serialization, faithful to upstream KaTrain +
//! pysgf semantics.

mod parser;
mod serializer;

pub mod formats;
pub mod patch;

use crate::error::CoreError;
use crate::i18n::Lang;
use crate::tree::{GameTree, NodeId};
use crate::types::{Coord, Ruleset};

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

/// Parse an SGF record, applying `default_ruleset` when the root carries no
/// `RU` property (upstream `BaseGame.__init__`, game.py:106-107: a rules-less
/// record inherits the current `game/rules` config, including on the root
/// property itself so saves carry it forward).
pub fn parse_sgf_with_default_ruleset(
    input: &str,
    default_ruleset: Ruleset,
) -> Result<GameTree, CoreError> {
    parser::parse_sgf_with_default_ruleset(input, default_ruleset)
}

/// Decode raw SGF bytes into text, in priority order:
///
/// 1. a UTF-8/UTF-16LE/UTF-16BE BOM (`Encoding::for_bom`) decodes directly
///    (BOM stripped);
/// 2. valid UTF-8 passes through unchanged, minus a stray leading ZWNBSP
///    (`\u{feff}`, a BOM that was decoded and re-encoded as text);
/// 3. an ASCII header `CA[...]` label is tried with `Encoding::for_label`
///    and used when it decodes without errors;
/// 4. otherwise the charset is detected (chardetng standing in for upstream
///    pysgf's chardet) and decoded lossily. `decode_without_bom_handling`
///    already replaces undecodable bytes with U+FFFD, giving the same result
///    as the `String::from_utf8_lossy` fallback.
pub fn decode_sgf_bytes(bytes: &[u8]) -> String {
    if let Some((encoding, _)) = encoding_rs::Encoding::for_bom(bytes) {
        let (decoded, _, _) = encoding.decode(bytes);
        return decoded.into_owned();
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.strip_prefix('\u{feff}').unwrap_or(text).to_owned();
    }
    if let Some(label) = ascii_header_ca_label(bytes)
        && let Some(encoding) = encoding_rs::Encoding::for_label(label.as_bytes())
    {
        let (decoded, had_errors) = encoding.decode_without_bom_handling(bytes);
        if !had_errors {
            return decoded.into_owned();
        }
    }
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(bytes, true);
    // no TLD hint; UTF-8 stays eligible so near-UTF-8 noise decodes as such
    let encoding = detector.guess(None, true);
    let (decoded, _had_errors) = encoding.decode_without_bom_handling(bytes);
    decoded.into_owned()
}

/// The first `CA[...]` charset label found in the leading ASCII run of the
/// document (non-ASCII bytes end the scan: a label buried after CJK text is
/// untrustworthy).
fn ascii_header_ca_label(bytes: &[u8]) -> Option<String> {
    let ascii_len = bytes
        .iter()
        .position(|b| !b.is_ascii())
        .unwrap_or(bytes.len());
    let header = std::str::from_utf8(&bytes[..ascii_len]).ok()?;
    let pos = header.find("CA[")?;
    let after = &header[pos + 3..];
    let end = after.find(']')?;
    Some(after[..end].trim().to_string())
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
            if let Some((coord_raw, label)) = v.split_once(':')
                && let Ok(Some(mv)) =
                    parser::sgf_value_to_move(coord_raw, size, crate::types::Color::Black)
                && let Some(c) = mv.coords
            {
                out.push(SgfMark::Label(c, label.to_string()));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
