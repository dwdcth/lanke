//! Generic SGF joseki dictionary indexer with D4 corner lookup and category tagging.

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::board::BoardState;
use crate::error::CoreError;
use crate::sgf::parse_sgf;
use crate::tree::{GameTree, NodeId};
use crate::types::{BoardSize, Color, Coord, Move};

use super::builtin::{
    BUILTIN_JOSEKI_META_LICENSE, BUILTIN_JOSEKI_META_NAME, BUILTIN_JOSEKI_META_SOURCE,
    BUILTIN_JOSEKI_SGF,
};
use super::symmetry::{
    CornerCanonicalKey, CornerQuadrant, CornerTransform, canonicalize_corner,
    canonicalize_local_stones, extract_corner_local_stones,
};

/// Classification tag for a joseki continuation branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum JosekiCategory {
    Standard,
    Variation,
    Trick,
    AiModern,
}

impl JosekiCategory {
    pub fn label_zh(self) -> &'static str {
        match self {
            JosekiCategory::Standard => "正着",
            JosekiCategory::Variation => "变招",
            JosekiCategory::Trick => "骗招",
            JosekiCategory::AiModern => "AI 新型",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            JosekiCategory::Standard => "standard",
            JosekiCategory::Variation => "variation",
            JosekiCategory::Trick => "trick",
            JosekiCategory::AiModern => "ai-modern",
        }
    }
}

/// Attribution metadata for a loaded joseki pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JosekiPackMeta {
    pub name: String,
    pub source: String,
    pub license: String,
    pub attribution_url: String,
}

/// One indexed continuation stored in canonical corner coordinates.
#[derive(Debug, Clone, PartialEq)]
struct StoredBranch {
    canonical_local: (u8, u8),
    /// Whether this stored move uses the inverted color frame relative to the key.
    color: Color,
    category: JosekiCategory,
    label: String,
    comment: String,
    cached_score_lead: Option<f64>,
    family: String,
}

#[derive(Debug, Clone)]
struct StoredNode {
    family: String,
    comment: String,
    branches: Vec<StoredBranch>,
}

/// Resolved continuation mapped back onto the live board coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JosekiBranch {
    pub canonical_local: (u8, u8),
    pub board_coord: Option<Coord>,
    pub color: Color,
    pub category: JosekiCategory,
    pub label: String,
    pub comment: String,
    pub cached_score_lead: Option<f64>,
}

/// Browsable opening entry surfaced inside the Joseki Dictionary sheet so
/// users can jump straight onto a pattern from an empty board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JosekiOpeningEntry {
    pub family: String,
    pub label: String,
    pub category: JosekiCategory,
    pub setup_moves: Vec<(Coord, Color)>,
    pub continuation_count: usize,
}

impl JosekiOpeningEntry {
    /// Serialize this joseki opening line to a standalone SGF string.
    pub fn to_sgf(&self, size: BoardSize) -> String {
        let mut tree = crate::tree::GameTree::new(size, 7.5, crate::Ruleset::Chinese);
        let title = if self.label.is_empty() || self.label == self.family {
            self.family.clone()
        } else {
            format!("{} · {}", self.family, self.label)
        };
        {
            let root = tree.node_mut(tree.root);
            root.set_property("GN", &title);
            root.note = format!("{} ({})", title, self.category.as_str());
        }
        let mut cur = tree.root;
        for &(coord, color) in &self.setup_moves {
            let mv = Move::play(color, coord.x, coord.y);
            cur = tree.play_child(cur, mv);
        }
        crate::sgf::serialize_sgf(&tree, &crate::sgf::SgfSaveOptions::default())
    }
}

/// Joseki dictionary match for one corner of the current board.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JosekiMatch {
    pub quadrant: CornerQuadrant,
    pub family: String,
    pub comment: String,
    pub next_player: Color,
    pub branches: Vec<JosekiBranch>,
}

/// Canonicalized multi-pack joseki index supporting D4 & color-swap lookups.
#[derive(Debug, Clone)]
pub struct JosekiIndex {
    pub window: u8,
    pub packs: Vec<JosekiPackMeta>,
    /// Keyed by `(canonical_corner_key)` (always stored in un-inverted stone colors
    /// relative to the first move of the SGF corner sequence).
    entries: HashMap<CornerCanonicalKey, StoredNode>,
}

impl Default for JosekiIndex {
    fn default() -> Self {
        Self::with_builtin_starter()
    }
}

impl JosekiIndex {
    pub fn empty(window: u8) -> Self {
        Self {
            window: window.clamp(5, 13),
            packs: Vec::new(),
            entries: HashMap::new(),
        }
    }

    pub fn with_builtin_starter() -> Self {
        let mut idx = Self::empty(9);
        let meta = JosekiPackMeta {
            name: BUILTIN_JOSEKI_META_NAME.into(),
            source: BUILTIN_JOSEKI_META_SOURCE.into(),
            license: BUILTIN_JOSEKI_META_LICENSE.into(),
            attribution_url: String::new(),
        };
        let _ = idx.merge_sgf_str(BUILTIN_JOSEKI_SGF, meta);
        idx
    }

    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    /// Collect unique family names in deterministic sorted order.
    pub fn families(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .entries
            .values()
            .map(|n| n.family.clone())
            .filter(|s| !s.is_empty())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// Load and merge an external SGF joseki dictionary file (UTF-8 / CA[] / chardetng).
    pub fn load_sgf_file(&mut self, path: &Path) -> Result<usize, CoreError> {
        let (text, _enc) = crate::sgf::patch::read_sgf_with_encoding(path)?;
        let fname = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("custom.sgf")
            .to_string();
        let header_end = text
            .char_indices()
            .take(4096)
            .last()
            .map(|(i, c)| i + c.len_utf8())
            .unwrap_or(text.len());
        let is_kogo = text[..header_end].to_ascii_lowercase().contains("kogo");
        let license = if is_kogo {
            "Kogo's Joseki Dictionary（非商业社区条款，需保留署名与回链）".into()
        } else {
            "用户导入 SGF 定式库".into()
        };
        let meta = JosekiPackMeta {
            name: fname,
            source: path.display().to_string(),
            license,
            attribution_url: if is_kogo {
                "https://www.waterfire.us/joseki.htm".into()
            } else {
                String::new()
            },
        };
        self.merge_sgf_str(&text, meta)
    }

    /// Parse and index an SGF string, returning the number of newly indexed nodes.
    pub fn merge_sgf_str(&mut self, sgf: &str, meta: JosekiPackMeta) -> Result<usize, CoreError> {
        let tree = parse_sgf(sgf)?;
        let added = self.index_tree(&tree);
        if let Some(existing) = self
            .packs
            .iter_mut()
            .find(|p| p.name == meta.name && p.source == meta.source)
        {
            *existing = meta;
        } else {
            self.packs.push(meta);
        }
        Ok(added)
    }

    fn index_tree(&mut self, tree: &GameTree) -> usize {
        let size = tree.board_size;
        let mut added = 0usize;
        let mut root_board = BoardState::new(size);
        let _ = root_board.rebuild_from_path(tree, tree.root);
        type IndexFrame = (NodeId, Option<CornerQuadrant>, BoardState, String);
        // Iterative DFS carrying a live `BoardState` along the path so captures
        // (ponnuki, throw-in, ko, Flying Knife) are removed from the canonical key.
        let mut stack: Vec<IndexFrame> = vec![(tree.root, None, root_board, String::new())];
        while let Some((nid, cur_quad, board, inherited_family)) = stack.pop() {
            let node = tree.node(nid);
            let comment = node.note.trim().to_string();
            let family = if inherited_family.is_empty()
                && !comment.is_empty()
                && (1..=2).contains(&node.depth)
            {
                comment_headline(&comment)
            } else {
                inherited_family
            };
            let stones = cur_quad
                .map(|q| extract_corner_local_stones(&board, q, self.window))
                .unwrap_or_default();
            let (key, swap_xy) = canonicalize_local_stones(&stones, self.window, false);
            let mut branches: Vec<StoredBranch> = Vec::new();
            for &cid in &node.children {
                let cnode = tree.node(cid);
                let c_comment = cnode.note.trim().to_string();
                let branch_family = if !family.is_empty() {
                    family.clone()
                } else {
                    comment_headline(&c_comment)
                };
                // Setup-only child node (AB/AW without a move): propagate in-window placements.
                let Some(mv) = cnode.primary_move() else {
                    if !cnode.placements.is_empty() {
                        let first_coord = cnode.placements.iter().find_map(|p| p.coords);
                        let q = cur_quad.or_else(|| first_coord.map(|c| quadrant_for_coord(size, c)));
                        if let Some(q) = q {
                            let mut next_board = board.clone();
                            for p in &cnode.placements {
                                let _ = next_board.play_move(
                                    *p,
                                    &crate::types::Ruleset::Chinese,
                                    true,
                                );
                            }
                            stack.push((cid, Some(q), next_board, branch_family));
                        }
                    }
                    continue;
                };
                let Some(coord) = mv.coords else {
                    continue;
                };
                let stay_tx = cur_quad.map(|q| CornerTransform {
                    quadrant: q,
                    swap_xy: false,
                    invert_colors: false,
                });
                let (next_quad, (dx, dy), reanchored) =
                    if let (Some(q), Some(tx)) = (cur_quad, stay_tx)
                        && let Some(local) = tx.from_board(size, coord, self.window)
                    {
                        (q, local, false)
                    } else {
                        let q = quadrant_for_coord(size, coord);
                        let tx = CornerTransform {
                            quadrant: q,
                            swap_xy: false,
                            invert_colors: false,
                        };
                        let Some(local) = tx.from_board(size, coord, self.window) else {
                            continue;
                        };
                        (q, local, cur_quad.is_some())
                    };
                let category = parse_category(cnode, &c_comment);
                let label = if c_comment.is_empty() {
                    category.label_zh().to_string()
                } else {
                    comment_headline(&c_comment)
                };
                let cached_score_lead = cnode.analysis.score();
                if reanchored {
                    // Start a fresh corner sequence under the empty-corner key so
                    // sibling corners in multi-corner packs (like KJD) are preserved.
                    let (empty_key, empty_swap) = canonicalize_local_stones(&[], self.window, false);
                    let r_local = if empty_swap { (dy, dx) } else { (dx, dy) };
                    let entry = self.entries.entry(empty_key).or_insert_with(|| {
                        added += 1;
                        StoredNode {
                            family: branch_family.clone(),
                            comment: String::new(),
                            branches: Vec::new(),
                        }
                    });
                    let rb = StoredBranch {
                        canonical_local: r_local,
                        color: mv.player,
                        category,
                        label,
                        comment: c_comment,
                        cached_score_lead,
                        family: branch_family.clone(),
                    };
                    if !entry
                        .branches
                        .iter()
                        .any(|e| e.canonical_local == rb.canonical_local && e.color == rb.color)
                    {
                        entry.branches.push(rb);
                    }
                    let mut fresh_board = BoardState::new(size);
                    let _ = fresh_board.play_move(mv, &crate::types::Ruleset::Chinese, true);
                    stack.push((cid, Some(next_quad), fresh_board, branch_family));
                } else {
                    let canonical_local = if swap_xy { (dy, dx) } else { (dx, dy) };
                    branches.push(StoredBranch {
                        canonical_local,
                        color: mv.player,
                        category,
                        label,
                        comment: c_comment,
                        cached_score_lead,
                        family: branch_family.clone(),
                    });
                    let mut next_board = board.clone();
                    let _ = next_board.play_move(mv, &crate::types::Ruleset::Chinese, true);
                    stack.push((cid, Some(next_quad), next_board, branch_family));
                }
            }
            if !branches.is_empty() && !(cur_quad.is_some() && stones.is_empty()) {
                let entry = self.entries.entry(key).or_insert_with(|| {
                    added += 1;
                    StoredNode {
                        family: family.clone(),
                        comment: comment.clone(),
                        branches: Vec::new(),
                    }
                });
                for b in branches {
                    if !entry
                        .branches
                        .iter()
                        .any(|e| e.canonical_local == b.canonical_local && e.color == b.color)
                    {
                        entry.branches.push(b);
                    }
                }
            }
        }
        added
    }

    /// Look up all four corners of `board` under D4 symmetry and both color frames.
    /// Always normalizes using `self.window` so lookups never silently miss indexed entries.
    pub fn lookup_corners(&self, board: &BoardState, window: u8) -> Vec<JosekiMatch> {
        self.lookup_corners_for_player(board, window, None)
    }

    /// Look up all four corners, preferring the color frame whose continuation
    /// branches match `expected_next` (avoids wrong-color matches in antisymmetric shapes).
    pub fn lookup_corners_for_player(
        &self,
        board: &BoardState,
        _window: u8,
        expected_next: Option<Color>,
    ) -> Vec<JosekiMatch> {
        let win = self.window;
        let size = board.size;
        let mut out = Vec::new();
        for quadrant in CornerQuadrant::ALL {
            let local_stones = extract_corner_local_stones(board, quadrant, win);
            if local_stones.is_empty() {
                continue;
            }
            let mut found: Option<JosekiMatch> = None;
            let mut fallback: Option<JosekiMatch> = None;
            for invert_colors in [false, true] {
                let (key, swap_xy) = canonicalize_local_stones(&local_stones, win, invert_colors);
                let tx = CornerTransform {
                    quadrant,
                    swap_xy,
                    invert_colors,
                };
                if let Some(stored) = self.entries.get(&key) {
                    let branches: Vec<JosekiBranch> = stored
                        .branches
                        .iter()
                        .filter_map(|b| {
                            let board_coord = tx.to_board(size, b.canonical_local)?;
                            // Skip occupied intersections on the real board.
                            if board.at(board_coord).is_some() {
                                return None;
                            }
                            Some(JosekiBranch {
                                canonical_local: b.canonical_local,
                                board_coord: Some(board_coord),
                                color: tx.map_color(b.color),
                                category: b.category,
                                label: b.label.clone(),
                                comment: b.comment.clone(),
                                cached_score_lead: b.cached_score_lead,
                            })
                        })
                        .collect();
                    if !branches.is_empty() {
                        let next_player = branches[0].color;
                        let family = if stored.family.is_empty() {
                            branches[0].category.label_zh().to_string()
                        } else {
                            stored.family.clone()
                        };
                        let candidate = JosekiMatch {
                            quadrant,
                            family,
                            comment: stored.comment.clone(),
                            next_player,
                            branches,
                        };
                        let matches_turn =
                            expected_next.is_none_or(|exp| candidate.branches.iter().any(|b| b.color == exp));
                        if matches_turn {
                            found = Some(candidate);
                            break;
                        } else if fallback.is_none() {
                            fallback = Some(candidate);
                        }
                    }
                }
            }
            if let Some(m) = found.or(fallback) {
                out.push(m);
            }
        }
        out
    }

    /// Extract a concrete move sequence for `family` (used by `JosekiDrillSession`).
    pub fn drill_sequence(&self, family: Option<&str>, size: BoardSize) -> Vec<(Coord, Color, JosekiCategory, String)> {
        let mut board = BoardState::new(size);
        let target_family = family.map(str::trim).filter(|s| !s.is_empty());
        // Seed from matching root branch if family is given; else default to first starter branch.
        let (empty_key, _) = canonicalize_corner(&board, CornerQuadrant::Ne, self.window, false);
        let Some(root_node) = self.entries.get(&empty_key) else {
            return Vec::new();
        };
        let tx = CornerTransform {
            quadrant: CornerQuadrant::Ne,
            swap_xy: false,
            invert_colors: false,
        };
        let first_branch = root_node
            .branches
            .iter()
            .find(|b| target_family.is_none_or(|f| b.family.contains(f) || b.label.contains(f)))
            .or_else(|| root_node.branches.first());
        let Some(first) = first_branch else {
            return Vec::new();
        };
        let Some(c0) = tx.to_board(size, first.canonical_local) else {
            return Vec::new();
        };
        let mut seq = vec![(c0, first.color, first.category, first.label.clone())];
        if board
            .play_move(
                Move::play(first.color, c0.x, c0.y),
                &crate::types::Ruleset::Chinese,
                true,
            )
            .is_err()
        {
            return Vec::new();
        }
        // Walk up to 8 plies along the first preferred Standard / AiModern branch.
        for _ in 0..8 {
            let matches = self.lookup_corners(&board, self.window);
            let Some(m) = matches.iter().find(|m| m.quadrant == CornerQuadrant::Ne) else {
                break;
            };
            let pick = m
                .branches
                .iter()
                .find(|b| matches!(b.category, JosekiCategory::Standard | JosekiCategory::AiModern))
                .or_else(|| m.branches.first());
            let Some(next) = pick else {
                break;
            };
            let Some(coord) = next.board_coord else {
                break;
            };
            seq.push((coord, next.color, next.category, next.label.clone()));
            if board
                .play_move(
                    Move::play(next.color, coord.x, coord.y),
                    &crate::types::Ruleset::Chinese,
                    true,
                )
                .is_err()
            {
                break;
            }
        }
        seq
    }

    /// Build a browsable catalog of opening joseki patterns anchored in the NE
    /// corner so the dictionary sheet is useful even on an empty board.
    pub fn opening_catalog(&self, size: BoardSize) -> Vec<JosekiOpeningEntry> {
        const MAX_ENTRIES: usize = 36;
        const MAX_CHILDREN_PER_OPENING: usize = 6;

        let empty = BoardState::new(size);
        let (empty_key, _) = canonicalize_corner(&empty, CornerQuadrant::Ne, self.window, false);
        let Some(root_node) = self.entries.get(&empty_key) else {
            return Vec::new();
        };
        let tx = CornerTransform {
            quadrant: CornerQuadrant::Ne,
            swap_xy: false,
            invert_colors: false,
        };
        let mut entries: Vec<JosekiOpeningEntry> = Vec::new();
        let mut seen: Vec<Vec<(Coord, Color)>> = Vec::new();
        let push_unique = |entries: &mut Vec<JosekiOpeningEntry>,
                           seen: &mut Vec<Vec<(Coord, Color)>>,
                           entry: JosekiOpeningEntry| {
            if entries.len() >= MAX_ENTRIES || seen.contains(&entry.setup_moves) {
                return;
            }
            seen.push(entry.setup_moves.clone());
            entries.push(entry);
        };

        for b0 in &root_node.branches {
            if entries.len() >= MAX_ENTRIES {
                break;
            }
            let Some(c0) = tx.to_board(size, b0.canonical_local) else {
                continue;
            };
            let mut b1 = BoardState::new(size);
            if b1
                .play_move(
                    Move::play(b0.color, c0.x, c0.y),
                    &crate::types::Ruleset::Chinese,
                    true,
                )
                .is_err()
            {
                continue;
            }
            let base_family = if !b0.family.is_empty() {
                b0.family.clone()
            } else {
                b0.label.clone()
            };
            let matches1 = self.lookup_corners(&b1, self.window);
            let Some(m1) = matches1.into_iter().find(|m| m.quadrant == CornerQuadrant::Ne) else {
                push_unique(
                    &mut entries,
                    &mut seen,
                    JosekiOpeningEntry {
                        family: base_family,
                        label: b0.label.clone(),
                        category: b0.category,
                        setup_moves: vec![(c0, b0.color)],
                        continuation_count: 0,
                    },
                );
                continue;
            };
            if m1.branches.is_empty() {
                push_unique(
                    &mut entries,
                    &mut seen,
                    JosekiOpeningEntry {
                        family: base_family,
                        label: b0.label.clone(),
                        category: b0.category,
                        setup_moves: vec![(c0, b0.color)],
                        continuation_count: 0,
                    },
                );
                continue;
            }
            let family = if !base_family.is_empty() {
                base_family
            } else {
                m1.family.clone()
            };
            for branch1 in m1.branches.into_iter().take(MAX_CHILDREN_PER_OPENING) {
                if entries.len() >= MAX_ENTRIES {
                    break;
                }
                let Some(c1) = branch1.board_coord else {
                    continue;
                };
                let mut b2 = b1.clone();
                if b2
                    .play_move(
                        Move::play(branch1.color, c1.x, c1.y),
                        &crate::types::Ruleset::Chinese,
                        true,
                    )
                    .is_err()
                {
                    continue;
                }
                let cont_count = self
                    .lookup_corners(&b2, self.window)
                    .into_iter()
                    .find(|m| m.quadrant == CornerQuadrant::Ne)
                    .map_or(0, |m| m.branches.len());
                if cont_count > 0 {
                    push_unique(
                        &mut entries,
                        &mut seen,
                        JosekiOpeningEntry {
                            family: family.clone(),
                            label: branch1.label,
                            category: branch1.category,
                            setup_moves: vec![(c0, b0.color), (c1, branch1.color)],
                            continuation_count: cont_count,
                        },
                    );
                } else {
                    push_unique(
                        &mut entries,
                        &mut seen,
                        JosekiOpeningEntry {
                            family: family.clone(),
                            label: b0.label.clone(),
                            category: b0.category,
                            setup_moves: vec![(c0, b0.color)],
                            continuation_count: 1,
                        },
                    );
                }
            }
        }
        entries
    }
}

fn quadrant_for_coord(size: BoardSize, coord: Coord) -> CornerQuadrant {
    let right = coord.x * 2 >= size.x;
    let top = coord.y * 2 >= size.y;
    match (right, top) {
        (false, false) => CornerQuadrant::Sw,
        (false, true) => CornerQuadrant::Nw,
        (true, false) => CornerQuadrant::Se,
        (true, true) => CornerQuadrant::Ne,
    }
}

fn parse_category(node: &crate::tree::GameNode, comment: &str) -> JosekiCategory {
    if comment.contains("【AI新型】") || comment.contains("[AI]") || comment.contains("AI 新型") {
        JosekiCategory::AiModern
    } else if comment.contains("【骗招】") || node.properties.contains_key("BM") {
        JosekiCategory::Trick
    } else if comment.contains("【变招】") || node.properties.contains_key("IT") {
        JosekiCategory::Variation
    } else {
        JosekiCategory::Standard
    }
}

fn comment_headline(comment: &str) -> String {
    let first = comment.lines().next().unwrap_or(comment).trim();
    let stripped = first
        .trim_start_matches("【正着】")
        .trim_start_matches("【变招】")
        .trim_start_matches("【骗招】")
        .trim_start_matches("【AI新型】")
        .trim_start_matches("[正着]")
        .trim_start_matches("[变招]")
        .trim_start_matches("[骗招]")
        .trim_start_matches("[AI新型]")
        .trim();
    stripped
        .split(['：', ':', '。'])
        .next()
        .unwrap_or(stripped)
        .trim()
        .chars()
        .take(24)
        .collect()
}

#[cfg(test)]
mod batch2_capture_tests {
    use super::*;

    #[test]
    fn joseki_index_simulates_captures_for_matching() {
        // White captures Black A1 by playing A2 and B1; next follow-up is Black C1.
        let sgf = "(;GM[1]FF[4]SZ[19]C[Capture];B[as];W[ar];W[bs];B[cs])";
        let mut idx = JosekiIndex::empty(9);
        idx.merge_sgf_str(
            sgf,
            JosekiPackMeta {
                name: "cap".into(),
                source: "test".into(),
                license: "MIT".into(),
                attribution_url: String::new(),
            },
        )
        .unwrap();
        let mut board = BoardState::new(BoardSize::square(19));
        board
            .play_move(Move::play(Color::Black, 0, 0), &crate::types::Ruleset::Chinese, true)
            .unwrap();
        board
            .play_move(Move::play(Color::White, 0, 1), &crate::types::Ruleset::Chinese, true)
            .unwrap();
        board
            .play_move(Move::play(Color::White, 1, 0), &crate::types::Ruleset::Chinese, true)
            .unwrap();
        assert!(board.at(Coord::new(0, 0)).is_none(), "A1 captured");
        let matches = idx.lookup_corners_for_player(&board, 9, Some(Color::Black));
        assert!(
            matches
                .iter()
                .any(|m| m.branches.iter().any(|b| b.board_coord == Some(Coord::new(2, 0)))),
            "expected post-capture C1 branch match, got {matches:?}"
        );
    }
}
