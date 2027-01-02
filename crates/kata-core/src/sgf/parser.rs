//! SGF FF[4] parser.
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! Iterative SGF FF[4] parser matching pysgf's `SGFPROP_PAT` semantics:
//! escaped values (`\]`, `\\`), multi-value properties, nested variations,
//! multiple roots (first tree wins), and `KT`/`C` interception.

use crate::error::CoreError;
use crate::tree::{GameNode, GameTree, NodeId};
use crate::types::{
    BoardSize, Color, Coord, Move, Ruleset, SGF_INTERNAL_COMMENTS_MARKER, SGF_SEPARATOR_MARKER,
};

#[derive(Debug, Default)]
struct RawNode {
    props: Vec<(String, Vec<String>)>,
    children: Vec<usize>,
}

impl RawNode {
    fn get(&self, key: &str) -> Option<&Vec<String>> {
        self.props.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    fn first(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(|v| v.first()).map(String::as_str)
    }

    fn set(&mut self, key: &str, value: String) {
        if let Some((_, values)) = self.props.iter_mut().find(|(k, _)| k == key) {
            values.clear();
            values.push(value);
        } else {
            self.props.push((key.to_string(), vec![value]));
        }
    }

    fn add_list(&mut self, key: &str, values: Vec<String>) {
        if let Some((_, existing)) = self.props.iter_mut().find(|(k, _)| k == key) {
            existing.extend(values);
        } else {
            self.props.push((key.to_string(), values));
        }
    }
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

pub(super) fn parse_sgf(input: &str) -> Result<GameTree, CoreError> {
    parse_sgf_inner(input, None)
}

pub(super) fn parse_sgf_with_default_ruleset(
    input: &str,
    default_ruleset: Ruleset,
) -> Result<GameTree, CoreError> {
    parse_sgf_inner(input, Some(default_ruleset))
}

fn parse_sgf_inner(input: &str, default_ruleset: Option<Ruleset>) -> Result<GameTree, CoreError> {
    let mut parser = Parser {
        chars: input.chars().collect(),
        pos: 0,
    };
    let raw = parser.parse_tree()?;
    build_tree(raw, default_ruleset)
}

impl Parser {
    fn skip_ws(&mut self) {
        while let Some(&c) = self.chars.get(self.pos)
            && c.is_whitespace()
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    /// True when the remainder of the input is nothing but whitespace plus the
    /// final `)` (pysgf's `useless` check for trailing semicolons).
    /// O(1) short-circuit on the first non-whitespace, non-`)` character.
    fn at_final_close(&self) -> bool {
        let mut seen_close = false;
        for &c in &self.chars[self.pos..] {
            if c == ')' {
                seen_close = true;
            } else if !c.is_whitespace() {
                return false;
            }
        }
        seen_close
    }

    fn find_tree_start(&mut self) -> Option<usize> {
        let mut i = self.pos;
        while i < self.chars.len() {
            if self.chars[i] == '(' {
                let mut j = i + 1;
                while j < self.chars.len() && self.chars[j].is_whitespace() {
                    j += 1;
                }
                if j < self.chars.len() && self.chars[j] == ';' {
                    return Some(i);
                }
                // Tolerate `(SZ[19]...` missing ';' right after '('
                if i == self.pos
                    && j < self.chars.len()
                    && self.chars[j].is_ascii_uppercase()
                    && self.chars[j..].iter().take(6).any(|&c| c == '[')
                {
                    return Some(i);
                }
            }
            i += 1;
        }
        None
    }

    fn parse_tree(&mut self) -> Result<Vec<RawNode>, CoreError> {
        self.skip_ws();
        let implicit_open = if let Some(start) = self.find_tree_start() {
            self.pos = start + 1;
            false
        } else if self.peek() == Some(';') {
            // Tolerate files missing their leading '(' (e.g. `;GM[1]...`)
            true
        } else {
            let found: String = self.chars[self.pos.min(self.chars.len())..]
                [..20.min(self.chars.len().saturating_sub(self.pos))]
                .iter()
                .collect();
            return Err(CoreError::SgfParse(format!(
                "Expected '(' at start, found {found:?}"
            )));
        };
        let _ = implicit_open;
        let mut raw: Vec<RawNode> = vec![RawNode::default()];
        let mut current = 0usize;
        let mut variation_stack: Vec<usize> = Vec::new();
        // a freshly created node ('(' or the root) is selected by the first
        // ';' that follows; subsequent ';' start new nodes
        let mut node_is_fresh = true;
        loop {
            self.skip_ws();
            let Some(c) = self.peek() else {
                // Leniently close truncated games that already parsed content
                if raw.len() > 1 || !raw[0].props.is_empty() {
                    return Ok(raw);
                }
                return Err(CoreError::SgfParse(
                    "Expected ')' at end of input".to_string(),
                ));
            };
            match c {
                '(' => {
                    self.pos += 1;
                    let child = raw.len();
                    raw.push(RawNode::default());
                    raw[current].children.push(child);
                    variation_stack.push(current);
                    current = child;
                    node_is_fresh = true;
                }
                ')' => {
                    self.pos += 1;
                    match variation_stack.pop() {
                        Some(owner) => current = owner,
                        // first game tree complete; further roots are ignored
                        None => return Ok(raw),
                    }
                }
                ';' => {
                    self.pos += 1;
                    if !node_is_fresh && !self.at_final_close() {
                        let child = raw.len();
                        raw.push(RawNode::default());
                        raw[current].children.push(child);
                        current = child;
                    }
                    node_is_fresh = false;
                }
                c if c.is_ascii_alphabetic() => {
                    let ident = self.parse_ident();
                    self.skip_ws();
                    let mut values = Vec::new();
                    while self.peek() == Some('[') {
                        self.pos += 1;
                        values.push(self.parse_value()?);
                        self.skip_ws();
                    }
                    if values.is_empty() {
                        return Err(CoreError::SgfParse(format!(
                            "Property {ident} without value"
                        )));
                    }
                    // pysgf normalizes idents by stripping lowercase letters
                    let normalized: String = ident
                        .chars()
                        .filter(|ch| !ch.is_ascii_lowercase())
                        .collect();
                    if normalized.is_empty() {
                        return Err(CoreError::SgfParse(format!(
                            "Property {ident:?} normalizes to an empty identifier"
                        )));
                    }
                    raw[current].add_list(&normalized, values);
                }
                other => {
                    return Err(CoreError::SgfParse(format!(
                        "Unexpected character {other:?} at position {}",
                        self.pos
                    )));
                }
            }
        }
    }

    fn parse_ident(&mut self) -> String {
        let start = self.pos;
        while let Some(c) = self.peek()
            && c.is_ascii_alphabetic()
        {
            self.pos += 1;
        }
        self.chars[start..self.pos].iter().collect()
    }

    /// Read a `[...]` property value, unescaping `\]` and `\\` exactly like
    /// pysgf's `_unescape_value`; other `\x` sequences are kept verbatim.
    fn parse_value(&mut self) -> Result<String, CoreError> {
        let mut value = String::new();
        loop {
            let Some(&c) = self.chars.get(self.pos) else {
                return Err(CoreError::SgfParse(
                    "Unterminated property value".to_string(),
                ));
            };
            if c == '\\' {
                self.pos += 1;
                match self.chars.get(self.pos) {
                    Some(next @ (']' | '\\')) => {
                        value.push(*next);
                        self.pos += 1;
                    }
                    Some(other) => {
                        value.push('\\');
                        value.push(*other);
                        self.pos += 1;
                    }
                    None => value.push('\\'),
                }
            } else if c == ']' {
                self.pos += 1;
                return Ok(value);
            } else {
                value.push(c);
                self.pos += 1;
            }
        }
    }
}

pub(super) fn sgf_value_to_move(
    value: &str,
    size: BoardSize,
    color: Color,
) -> Result<Option<Move>, CoreError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(Some(Move::pass(color)));
    }
    Ok(Some(Move::from_sgf(trimmed, size, color)?))
}

/// Expand compressed point lists (`aa:cc`) exactly like pysgf's
/// `_expanded_placements`: x runs from the first coord to the second, y runs
/// from the second coord up to the first (sgf y grows downwards), clipped to
/// the board; de-duplicated preserving insertion order.
pub(crate) fn expand_sgf_points(values: &[String], size: BoardSize) -> Vec<Coord> {
    let mut out: Vec<Coord> = Vec::new();
    let has_ranges = values.iter().any(|v| v.contains(':'));
    let singles = || {
        values
            .iter()
            .filter(|v| !v.contains(':'))
            .filter_map(|v| sgf_value_to_move(v, size, Color::Black).ok().flatten())
            .filter_map(|mv| mv.coords)
    };
    if !has_ranges {
        for c in singles() {
            if !out.contains(&c) {
                out.push(c);
            }
        }
        return out;
    }
    for c in singles() {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    for v in values.iter().filter(|v| v.contains(':')) {
        let parts: Vec<&str> = v.split(':').take(2).collect();
        if parts.len() != 2 {
            continue;
        }
        let (Ok(Some(from)), Ok(Some(to))) = (
            sgf_value_to_move(parts[0], size, Color::Black),
            sgf_value_to_move(parts[1], size, Color::Black),
        ) else {
            continue;
        };
        let (Some(fc), Some(tc)) = (from.coords, to.coords) else {
            continue;
        };
        for x in fc.x..=tc.x {
            for y in tc.y..=fc.y {
                if x < size.x && y < size.y && !out.contains(&Coord::new(x, y)) {
                    out.push(Coord::new(x, y));
                }
            }
        }
    }
    out
}

fn expanded_placements(values: &[String], size: BoardSize, color: Color) -> Vec<Move> {
    expand_sgf_points(values, size)
        .into_iter()
        .map(|c| Move::play(color, c.x, c.y))
        .collect()
}

/// Fox (foxwq) and Tencent (txwq) SGF komi quirks, ported from pysgf's
/// `_from_sgf_string`. `ruleset` is the already-resolved ruleset (explicit
/// non-empty `RU` or the inherited default), so sources without `RU` are
/// judged by the rules they will actually be played under.
fn apply_source_quirks(root: &mut RawNode, ruleset: &Ruleset) {
    let applications: Vec<String> = root
        .get("AP")
        .map(|values| {
            values
                .iter()
                .filter_map(|ap| ap.split(':').next())
                .map(|ap| ap.trim().to_ascii_lowercase())
                .collect()
        })
        .unwrap_or_default();
    let is_chinese = matches!(ruleset, Ruleset::Chinese);
    if applications.iter().any(|ap| ap == "foxwq") {
        // fox: handicap games get 0.5 komi, and komi is often absent or wrong
        let ha = root
            .first("HA")
            .and_then(|ha| ha.trim().parse::<i64>().ok())
            .unwrap_or(0);
        let corrected = if ha >= 1 {
            0.5
        } else {
            missing_komi_fallback(ruleset)
        };
        root.set("KM", format_komi(corrected));
    } else if applications.iter().any(|ap| ap == "txwq") {
        // tencent weiqi scales komi x100 (x2 to points for chinese rules)
        if let Some(raw_km) = root.first("KM").map(str::trim) {
            if let Ok(km) = raw_km.parse::<f64>() {
                if km.abs() >= 100.0 && (km % 25.0).abs() < 1e-9 {
                    let corrected = km / if is_chinese { 50.0 } else { 100.0 };
                    root.set("KM", format_komi(corrected));
                }
            } else {
                // unparseable komi: fall back by rules (chinese/default 7.5,
                // japanese/korean 6.5)
                root.set("KM", format_komi(missing_komi_fallback(ruleset)));
            }
        }
    }
}

/// Komi used when a record carries no usable `KM`: handicap games (HA >= 2)
/// get 0.5, otherwise Chinese-rules games (and the product default) get 7.5
/// and Japanese/Korean games 6.5. Ancient (座子制) records carry no komi.
fn missing_komi_fallback(ruleset: &Ruleset) -> f64 {
    match ruleset {
        Ruleset::Japanese | Ruleset::Korean => 6.5,
        Ruleset::AncientArea => 0.0,
        Ruleset::Chinese
        | Ruleset::Aga
        | Ruleset::TrompTaylor
        | Ruleset::NewZealand
        | Ruleset::StoneScoring
        | Ruleset::Custom(_) => 7.5,
    }
}

fn format_komi(komi: f64) -> String {
    if (komi - komi.trunc()).abs() < 1e-9 {
        format!("{}", komi as i64)
    } else {
        let s = format!("{komi:.10}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn build_tree(
    mut raw: Vec<RawNode>,
    default_ruleset: Option<Ruleset>,
) -> Result<GameTree, CoreError> {
    // Resolve the ruleset FIRST so source quirks (fox/txwq komi correction)
    // judge `is_chinese` by the rules the game will actually be played under:
    // an explicit non-empty `RU` wins; a missing/blank one inherits the
    // caller's default, written back to the root property exactly like
    // upstream `BaseGame.__init__` (game.py:106-107); with no caller default
    // the product default (Chinese) applies.
    let ruleset = if let Some(ru) = raw[0].first("RU").filter(|s| !s.trim().is_empty()) {
        Ruleset::parse(ru)
    } else if let Some(inherited) = default_ruleset {
        raw[0].set("RU", inherited.as_canonical_str());
        inherited
    } else {
        Ruleset::default()
    };
    apply_source_quirks(&mut raw[0], &ruleset);
    let size = match raw[0].first("SZ") {
        Some(sz) => BoardSize::parse_sgf(sz)?,
        None => BoardSize::square(19),
    };
    let komi = raw[0]
        .first("KM")
        .and_then(|km| km.trim().parse::<f64>().ok())
        .unwrap_or_else(|| {
            let ha = raw[0]
                .first("HA")
                .and_then(|ha| ha.trim().parse::<i64>().ok())
                .unwrap_or(0);
            if ha >= 2 {
                0.5
            } else {
                missing_komi_fallback(&ruleset)
            }
        });
    let initial_player = initial_player_from_raw(&raw);
    let mut tree = GameTree {
        nodes: Vec::with_capacity(raw.len()),
        root: NodeId(0),
        board_size: size,
        komi,
        ruleset,
        initial_player,
    };
    convert_node(&mut tree, &raw, 0, None)?;
    Ok(tree)
}

/// pysgf `initial_player`: root `PL` > colour of the first move in the first
/// child nodes > root `AB` without `AW` (handicap) > black.
fn initial_player_from_raw(raw: &[RawNode]) -> Color {
    let root = &raw[0];
    if let Some(pl) = root.first("PL") {
        let p = pl.trim();
        // FF[1]/FF[3] numeric PL[1]=Black, PL[2]=White; FF[4] "B"/"W"
        return if p.eq_ignore_ascii_case("B") || p == "1" {
            Color::Black
        } else {
            Color::White
        };
    }
    for &child in &root.children {
        for color in [Color::Black, Color::White] {
            if raw[child]
                .get(color.as_str())
                .is_some_and(|v| !v.is_empty())
            {
                return color;
            }
        }
    }
    let has_ab = root.get("AB").is_some_and(|v| !v.is_empty());
    let has_aw = root.get("AW").is_some_and(|v| !v.is_empty());
    if has_ab && !has_aw {
        return Color::White;
    }
    Color::Black
}

fn convert_node(
    tree: &mut GameTree,
    raw: &[RawNode],
    root_raw_ix: usize,
    root_parent: Option<NodeId>,
) -> Result<NodeId, CoreError> {
    let size = tree.board_size;
    let mut stack: Vec<(usize, Option<NodeId>)> = vec![(root_raw_ix, root_parent)];
    let mut first_id: Option<NodeId> = None;
    while let Some((raw_ix, parent)) = stack.pop() {
        let raw_node = &raw[raw_ix];
        let id = NodeId(tree.nodes.len());
        let mut node = GameNode::new(id, parent, 0);
        for (ident, values) in &raw_node.props {
            match ident.as_str() {
                "KT" => node.analysis_from_sgf = Some(values.clone()),
                "C" => {
                    // strip auto-generated comments, keep the user note editable
                    let mut note = String::new();
                    for v in values {
                        for part in v.split(SGF_SEPARATOR_MARKER) {
                            if !part.trim().is_empty()
                                && !part.contains(SGF_INTERNAL_COMMENTS_MARKER)
                            {
                                note.push_str(part);
                            }
                        }
                    }
                    node.note = note.trim().to_string();
                }
                _ => {
                    node.properties.insert(ident.clone(), values.clone());
                }
            }
        }
        for color in [Color::Black, Color::White] {
            if let Some(values) = node.properties.get(color.as_str()) {
                for v in values {
                    node.moves.push(Move::from_sgf(v.trim(), size, color)?);
                }
            }
        }
        if let Some(values) = node.properties.get("AB") {
            node.placements = expanded_placements(values, size, Color::Black);
        }
        if let Some(values) = node.properties.get("AW") {
            node.placements
                .extend(expanded_placements(values, size, Color::White));
        }
        if let Some(values) = node.properties.get("AE") {
            node.clear_placements = expand_sgf_points(values, size);
        }
        // pysgf: node depth = parent depth + number of own moves
        node.depth = match parent {
            None => 0,
            Some(p) => tree.node(p).depth + node.moves.len(),
        };
        node.move_number = node.depth;
        tree.nodes.push(node);
        if let Some(p) = parent {
            tree.nodes[p.0].children.push(id);
        }
        if first_id.is_none() {
            first_id = Some(id);
        }
        // Push children in reverse so they are appended in original SGF order.
        for &child in raw_node.children.iter().rev() {
            stack.push((child, Some(id)));
        }
    }
    Ok(first_id.expect("root node created"))
}
