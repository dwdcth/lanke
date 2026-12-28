//! Upstream-Source: pysgf 1.1.0 (NGF / GIB record readers; KaTrain opens
//! them through `KaTrainSGF.parse_file`, `__main__.py:206-213`)
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! Basic Cyberoro `.ngf` and Tygem `.gib` support plus the extension-routed
//! file entry point used by the CLI / drag-and-drop path.

use crate::error::CoreError;
use crate::sgf::{decode_sgf_bytes, parse_sgf_with_default_ruleset};
use crate::tree::GameTree;
use crate::types::{BoardSize, Color, Move, Ruleset};

/// Decode `.ngf` / `.gib` bytes with the same charset detection as SGF
/// (both formats are commonly saved in legacy single-byte or CJK encodings).
pub fn decode_game_bytes(bytes: &[u8]) -> String {
    decode_sgf_bytes(bytes)
}

/// NGF (Cyberoro) properties that are not valid FF4 and would break the SGF
/// parser; stripped before parsing. More keys are dropped than strictly
/// required — parse robustness wins over fidelity here.
const NGF_DROP_KEYS: &[&str] = &[
    "HI", "CM", "GN", "FG", "PC", "US", "CP", "EV", "SO", "RO", "V",
];

/// Parse an NGF (Cyberoro) record: one property per line, an SGF near-relative
/// with identical coordinate semantics. The surviving lines are wrapped as
/// `(;line1 line2 ...)` and fed through the plain SGF parser.
///
/// Robustness details: whitespace is allowed between a property identifier and
/// its `[`, and an unterminated `[` value continues on the following lines
/// (Cyberoro writers wrap long values). Input with neither a usable property
/// nor a move line is rejected instead of producing an empty 19x19 tree.
pub fn parse_ngf(input: &str) -> Result<GameTree, CoreError> {
    parse_ngf_with_default_ruleset(input, Ruleset::default())
}

/// [`parse_ngf`] with the ruleset inherited when the record carries no `RU`
/// (same contract as [`parse_sgf_with_default_ruleset`]).
pub fn parse_ngf_with_default_ruleset(
    input: &str,
    default_ruleset: Ruleset,
) -> Result<GameTree, CoreError> {
    // join wrapped values first: an unterminated `[` swallows the newline and
    // everything up to its closing `]` on a later line
    let mut joined = String::with_capacity(input.len());
    let mut in_value = false;
    for ch in input.chars() {
        if in_value {
            if ch == ']' {
                in_value = false;
            } else if ch == '\n' || ch == '\r' {
                continue; // soft wrap inside a value
            }
            joined.push(ch);
        } else {
            if ch == '[' {
                in_value = true;
            }
            joined.push(ch);
        }
    }
    let mut sgf = String::from("(;");
    let mut saw_content = false;
    for line in joined.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with(';') {
            sgf.push_str(line); // move line(s), kept verbatim
            saw_content = true;
            continue;
        }
        let ident: String = line
            .chars()
            .take_while(|c| c.is_ascii_alphabetic())
            .collect();
        let after_ident = line[ident.len()..].trim_start();
        let has_value = !ident.is_empty() && after_ident.starts_with('[');
        if !has_value || NGF_DROP_KEYS.contains(&ident.to_ascii_uppercase().as_str()) {
            continue;
        }
        sgf.push_str(&ident);
        sgf.push_str(after_ident);
        saw_content = true;
    }
    if !saw_content {
        return Err(CoreError::SgfParse(
            "No NGF properties or moves found in input".to_string(),
        ));
    }
    sgf.push(')');
    parse_sgf_with_default_ruleset(&sgf, default_ruleset)
}

/// Parse a Tygem `.gib` record (documented interchange subset).
///
/// Limitations, deliberate: `[...]` header lines are skipped without deep
/// parsing — player names there use a non-portable encoding and the board
/// size is not encoded reliably, so a 19x19 board is assumed. `STO` lines are
/// read with the assumed layout `STO <seq> <player 1|2> <flag> <x> <y>
/// <elapsed>`. GIB coordinates are 0-based from the TOP-LEFT corner, so y is
/// flipped to this project's bottom-left A1 origin (`y_ours = 18 - y`).
/// `x >= 399` encodes a pass; any other off-board stone is treated as one
/// too. GIB games are chinese-rules by convention; komi is not stored in a
/// reliably parseable way, so the Chinese-rules default of 7.5 is written.
/// PB/PW are left unset.
pub fn parse_gib(input: &str) -> Result<GameTree, CoreError> {
    const SIZE: i64 = 19;
    let mut moves: Vec<Move> = Vec::new();
    let mut saw_sto = false;
    for line in input.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            continue; // header line
        }
        let mut fields = line.split_ascii_whitespace();
        if fields.next() != Some("STO") {
            continue;
        }
        let rest: Vec<&str> = fields.collect();
        if rest.len() < 5 {
            continue;
        }
        let color = match rest[1].parse::<u8>() {
            Ok(1) => Color::Black,
            Ok(2) => Color::White,
            _ => continue,
        };
        let (Ok(x), Ok(y)) = (rest[3].parse::<i64>(), rest[4].parse::<i64>()) else {
            continue;
        };
        saw_sto = true;
        if !(0..SIZE).contains(&x) || !(0..SIZE).contains(&y) {
            moves.push(Move::pass(color));
            continue;
        }
        moves.push(Move::play(color, x as u8, (SIZE - 1 - y) as u8));
    }
    if !saw_sto {
        return Err(CoreError::SgfParse(
            "No STO lines found in GIB input".to_string(),
        ));
    }
    let mut tree = GameTree::new(BoardSize::square(SIZE as u8), 7.5, Ruleset::Chinese);
    let mut node = tree.root;
    for mv in moves {
        node = tree.play_child(node, mv);
    }
    Ok(tree)
}

/// Read a game record from disk and route it by (lowercased) extension:
/// `.sgf` and unknown extensions go through the SGF reader, `.ngf`, `.gib`
/// and `.zgf` (a Zen SGF variant, parsed leniently as plain SGF) through
/// their dedicated entry points. IO and parse errors surface as
/// [`CoreError`].
pub fn parse_game_file(path: &std::path::Path) -> Result<GameTree, CoreError> {
    parse_game_file_with_default_ruleset(path, Ruleset::default())
}

/// [`parse_game_file`] with the ruleset inherited by `.sgf` / `.ngf` / `.zgf`
/// records that carry no `RU` property (`.gib` is Chinese-rules by
/// construction).
pub fn parse_game_file_with_default_ruleset(
    path: &std::path::Path,
    default_ruleset: Ruleset,
) -> Result<GameTree, CoreError> {
    let bytes = std::fs::read(path)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("ngf") => parse_ngf_with_default_ruleset(&decode_game_bytes(&bytes), default_ruleset),
        Some("gib") => parse_gib(&decode_game_bytes(&bytes)),
        Some("zgf") => parse_zgf_with_default_ruleset(&decode_game_bytes(&bytes), default_ruleset),
        _ => parse_sgf_with_default_ruleset(&decode_sgf_bytes(&bytes), default_ruleset),
    }
}

/// Parse a Zen `.zgf` record. `.zgf` is an SGF variant written by Zen:
/// structurally plain SGF FF[4] with a few private root keys, so the record
/// is parsed leniently through the SGF reader after a sanity check on the
/// opening parenthesis.
pub fn parse_zgf(input: &str) -> Result<GameTree, CoreError> {
    parse_zgf_with_default_ruleset(input, Ruleset::default())
}

/// [`parse_zgf`] with the ruleset inherited when the record carries no `RU`
/// (same contract as [`parse_sgf_with_default_ruleset`]).
pub fn parse_zgf_with_default_ruleset(
    input: &str,
    default_ruleset: Ruleset,
) -> Result<GameTree, CoreError> {
    if !input.trim_start().starts_with('(') {
        return Err(CoreError::SgfParse(
            "Expected '(' at start of zgf input".to_string(),
        ));
    }
    parse_sgf_with_default_ruleset(input, default_ruleset)
}
