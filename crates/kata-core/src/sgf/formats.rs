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

fn parse_positional_ngf(input: &str, default_ruleset: Ruleset) -> Option<Result<GameTree, CoreError>> {
    let lines: Vec<&str> = input.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let has_pm = lines.iter().any(|l| {
        let b = l.as_bytes();
        b.len() >= 7
            && b[0] == b'P'
            && b[1] == b'M'
            && b[2].is_ascii_digit()
            && b[3].is_ascii_digit()
            && matches!(b[4], b'B' | b'W' | b'b' | b'w')
    });
    if !has_pm {
        return None;
    }
    let board_dim = lines
        .get(1)
        .and_then(|s| s.parse::<u8>().ok())
        .filter(|&n| (2..=52).contains(&n))
        .unwrap_or(19);
    let size = BoardSize::square(board_dim);
    let komi = lines
        .get(6)
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(6.5);
    let mut tree = GameTree::new(size, komi, default_ruleset);
    if let Some(ev) = lines.first().filter(|s| !s.is_empty()) {
        tree.nodes[0]
            .properties
            .insert("EV".to_string(), vec![(*ev).to_string()]);
    }
    if let Some(pw) = lines.get(2).filter(|s| !s.is_empty()) {
        tree.nodes[0]
            .properties
            .insert("PW".to_string(), vec![(*pw).to_string()]);
    }
    if let Some(pb) = lines.get(3).filter(|s| !s.is_empty()) {
        tree.nodes[0]
            .properties
            .insert("PB".to_string(), vec![(*pb).to_string()]);
    }
    if let Some(dt) = lines.get(7).filter(|s| !s.is_empty()) {
        tree.nodes[0]
            .properties
            .insert("DT".to_string(), vec![(*dt).to_string()]);
    }
    if let Some(re) = lines.get(8).filter(|s| !s.is_empty()) {
        tree.nodes[0]
            .properties
            .insert("RE".to_string(), vec![(*re).to_string()]);
    }
    let mut node = tree.root;
    let mut move_count = 0usize;
    for l in &lines {
        let b = l.as_bytes();
        if b.len() < 7 || b[0] != b'P' || b[1] != b'M' {
            continue;
        }
        let color = match b[4].to_ascii_uppercase() {
            b'B' => Color::Black,
            b'W' => Color::White,
            _ => continue,
        };
        let cx = b[5].to_ascii_uppercase();
        let cy = b[6].to_ascii_uppercase();
        if cx == b'A' && cy == b'A' {
            node = tree.play_child(node, Move::pass(color));
            move_count += 1;
            continue;
        }
        // Standard Cyberoro positional NGF uses 1-based 'B'..'T' (0 = 'B' - 'B')
        let (x, y_top) = if (b'B'..=b'T').contains(&cx) && (b'B'..=b'T').contains(&cy) {
            (cx - b'B', cy - b'B')
        } else {
            let cx_l = cx.to_ascii_lowercase();
            let cy_l = cy.to_ascii_lowercase();
            if cx_l >= b'a' && cy_l >= b'a' && cx_l - b'a' < board_dim && cy_l - b'a' < board_dim {
                (cx_l - b'a', cy_l - b'a')
            } else {
                continue;
            }
        };
        if x < board_dim && y_top < board_dim {
            let y_bottom = board_dim - 1 - y_top;
            node = tree.play_child(node, Move::play(color, x, y_bottom));
            move_count += 1;
        }
    }
    if move_count == 0 {
        return Some(Err(CoreError::SgfParse(
            "No valid PM moves found in positional NGF".to_string(),
        )));
    }
    Some(Ok(tree))
}

/// [`parse_ngf`] with the ruleset inherited when the record carries no `RU`
/// (same contract as [`parse_sgf_with_default_ruleset`]).
pub fn parse_ngf_with_default_ruleset(
    input: &str,
    default_ruleset: Ruleset,
) -> Result<GameTree, CoreError> {
    if let Some(res) = parse_positional_ngf(input, default_ruleset.clone()) {
        return res;
    }
    // join wrapped values first: an unterminated `[` swallows the newline and
    // everything up to its closing `]` on a later line (honoring `\]` escapes)
    let mut joined = String::with_capacity(input.len());
    let mut in_value = false;
    let mut escaped = false;
    for ch in input.chars() {
        if in_value {
            if escaped {
                escaped = false;
                joined.push(ch);
                continue;
            }
            if ch == '\\' {
                escaped = true;
                joined.push(ch);
                continue;
            }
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

/// Parse a Tygem `.gib` record.
///
/// Extracts common `[GAME*=...]` header metadata (`GAMEBLACKNAME`,
/// `GAMEWHITENAME`, `GAMERESULT`, `GAMEDATE`, `GAMEKOMI`, `GAMEHANDICAP`),
/// `INI` handicap/setup counts, and auto-detects both Tygem
/// (`STO 0 <seq> <color 1|2> <x> <y>`) and legacy (`STO <seq> <color 1|2> <flag> <x> <y>`)
/// column layouts.
pub fn parse_gib(input: &str) -> Result<GameTree, CoreError> {
    const SIZE: i64 = 19;
    let mut pb: Option<String> = None;
    let mut pw: Option<String> = None;
    let mut result: Option<String> = None;
    let mut date: Option<String> = None;
    let mut komi = 7.5f64;
    let mut handicap: Option<u8> = None;
    let mut sto_rows: Vec<Vec<&str>> = Vec::new();
    let mut ini_stones: Vec<Move> = Vec::new();

    for line in input.lines() {
        let line = line.trim();
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if let Some((k, v)) = inner.split_once('=') {
                let val = v.trim();
                if !val.is_empty() {
                    match k.trim().to_ascii_uppercase().as_str() {
                        "GAMEBLACKNAME" => pb = Some(val.to_string()),
                        "GAMEWHITENAME" => pw = Some(val.to_string()),
                        "GAMERESULT" => result = Some(val.to_string()),
                        "GAMEDATE" => date = Some(val.to_string()),
                        "GAMEKOMI" => {
                            if let Ok(kv) = val.parse::<f64>() {
                                komi = kv;
                            }
                        }
                        "GAMEHANDICAP" => {
                            if let Ok(hv) = val.parse::<u8>() {
                                handicap = Some(hv);
                            }
                        }
                        _ => {}
                    }
                }
            }
            continue;
        }
        let mut fields = line.split_ascii_whitespace();
        match fields.next() {
            Some("STO") => {
                let rest: Vec<&str> = fields.collect();
                if rest.len() >= 5 {
                    sto_rows.push(rest);
                }
            }
            Some("INI") => {
                let rest: Vec<&str> = fields.collect();
                if rest.len() >= 3
                    && let (Ok(x), Ok(y)) = (rest[1].parse::<i64>(), rest[2].parse::<i64>())
                    && (0..SIZE).contains(&x)
                    && (0..SIZE).contains(&y)
                {
                    ini_stones.push(Move::play(Color::Black, x as u8, (SIZE - 1 - y) as u8));
                }
            }
            _ => {}
        }
    }

    // Detect Tygem layout `STO 0 <move_seq> <color 1|2> <x> <y>` vs legacy
    // `STO <seq> <color 1|2> <flag> <x> <y> <elapsed>`.
    let tygem_layout = sto_rows.iter().any(|r| {
        r[0] == "0"
            && r[1].parse::<u32>().is_ok_and(|n| n >= 3)
            && matches!(r[2], "1" | "2")
    }) || (!sto_rows.is_empty()
        && sto_rows.iter().all(|r| {
            r.len() == 5 && r[0] == "0" && matches!(r[2], "1" | "2")
        }));

    let mut moves: Vec<Move> = Vec::new();
    for rest in sto_rows {
        let (color_idx, x_idx, y_idx) = if tygem_layout {
            (2, 3, 4)
        } else {
            (1, 3, 4)
        };
        let color = match rest[color_idx].parse::<u8>() {
            Ok(1) => Color::Black,
            Ok(2) => Color::White,
            _ => continue,
        };
        let (Ok(x), Ok(y)) = (rest[x_idx].parse::<i64>(), rest[y_idx].parse::<i64>()) else {
            continue;
        };
        if !(0..SIZE).contains(&x) || !(0..SIZE).contains(&y) {
            moves.push(Move::pass(color));
            continue;
        }
        moves.push(Move::play(color, x as u8, (SIZE - 1 - y) as u8));
    }
    if moves.is_empty() {
        return Err(CoreError::SgfParse(
            "No STO lines found in GIB input".to_string(),
        ));
    }
    let mut tree = GameTree::new(BoardSize::square(SIZE as u8), komi, Ruleset::Chinese);
    if let Some(v) = pb {
        tree.nodes[0].properties.insert("PB".into(), vec![v]);
    }
    if let Some(v) = pw {
        tree.nodes[0].properties.insert("PW".into(), vec![v]);
    }
    if let Some(v) = result {
        tree.nodes[0].properties.insert("RE".into(), vec![v]);
    }
    if let Some(v) = date {
        tree.nodes[0].properties.insert("DT".into(), vec![v]);
    }
    if let Some(ha) = handicap
        && ha > 0
    {
        tree.nodes[0]
            .properties
            .insert("HA".into(), vec![ha.to_string()]);
    }
    if !ini_stones.is_empty() {
        let bsize = BoardSize::square(SIZE as u8);
        let ab: Vec<String> = ini_stones.iter().map(|&m| m.to_sgf(bsize)).collect();
        tree.nodes[0].placements.extend(ini_stones);
        tree.nodes[0].properties.insert("AB".into(), ab);
    }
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
