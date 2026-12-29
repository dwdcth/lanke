//! D4 8-way symmetric canonicalization, prefix-60 hashing, content hashing,
//! richness scoring, and dojo deduplication keys.
//!
//! Strictly reuses `kata_core`'s bottom-left `A1 = (0, 0)` coordinates and
//! [`kata_core::joseki::symmetry::apply_d4`] so coordinates never invert.

use kata_core::joseki::symmetry::{D4Transform, apply_d4};
use kata_core::{BoardSize, Color, Coord, DojoProblem, GameTree, Move};

pub const PREFIX_MOVES: usize = 60;

#[derive(Debug, Clone)]
pub struct GameFingerprints {
    pub raw_hash: [u8; 32],
    pub canonical_hash: [u8; 32],
    pub canonical_sym: u8,
    pub prefix_60_hash: Option<[u8; 32]>,
    pub content_hash: [u8; 32],
    pub richness_score: u32,
    pub move_count: u16,
    pub comment_count: u16,
    pub branch_count: u16,
    pub lang_hint: u8,
}

#[inline]
fn encode_stone(buf: &mut Vec<u8>, color: Color, coord: Option<Coord>) {
    buf.push(match color {
        Color::Black => 1,
        Color::White => 2,
    });
    match coord {
        Some(c) => {
            buf.push(c.x);
            buf.push(c.y);
        }
        None => {
            buf.push(0xFF);
            buf.push(0xFF);
        }
    }
}

fn allowed_syms(size: BoardSize) -> &'static [u8] {
    if size.x == size.y {
        &[0, 1, 2, 3, 4, 5, 6, 7]
    } else {
        // Non-square boards preserve bounds only under identity, 180°, and H/V mirrors.
        &[0, 2, 4, 6]
    }
}

fn transform_opt(size: BoardSize, coord: Option<Coord>, sym: u8) -> Option<Coord> {
    coord.map(|c| apply_d4(size, c, D4Transform(sym)))
}

/// Extract setup stones and mainline moves from a `GameTree`.
pub fn extract_setup_and_mainline(tree: &GameTree) -> (Vec<Move>, Vec<Move>) {
    let root = tree.node(tree.root);
    let setup = root.placements.clone();
    let mut mainline = Vec::new();
    let mut cur = tree.root;
    while let Some(&next) = tree.node(cur).children.first() {
        let nd = tree.node(next);
        for &mv in &nd.moves {
            mainline.push(mv);
        }
        cur = next;
    }
    (setup, mainline)
}

fn canonical_bytes_hash(
    size: BoardSize,
    setup: &[Move],
    moves: &[Move],
) -> ([u8; 32], u8) {
    let syms = allowed_syms(size);
    let mut best_repr: Option<Vec<u8>> = None;
    let mut best_sym = 0u8;

    for &sym in syms {
        let mut buf = Vec::with_capacity(4 + (setup.len() + moves.len()) * 3);
        buf.push(size.x);
        buf.push(size.y);

        // Transform setup stones BEFORE sorting so order differences vanish.
        let mut t_setup: Vec<(u8, u8, u8)> = setup
            .iter()
            .map(|m| {
                let c = match m.player {
                    Color::Black => 1,
                    Color::White => 2,
                };
                match transform_opt(size, m.coords, sym) {
                    Some(p) => (c, p.x, p.y),
                    None => (c, 0xFF, 0xFF),
                }
            })
            .collect();
        t_setup.sort_unstable();
        buf.extend_from_slice(&(t_setup.len() as u16).to_le_bytes());
        for (c, x, y) in t_setup {
            buf.push(c);
            buf.push(x);
            buf.push(y);
        }

        for mv in moves {
            encode_stone(&mut buf, mv.player, transform_opt(size, mv.coords, sym));
        }

        if best_repr.as_ref().is_none_or(|b| buf < *b) {
            best_repr = Some(buf);
            best_sym = sym;
        }
    }

    let hash = *blake3::hash(best_repr.as_deref().unwrap_or(&[])).as_bytes();
    (hash, best_sym)
}

/// Detect coarse script language of commentary/metadata:
/// `0` = unknown/ASCII, `1` = zh, `2` = ja, `3` = ko, `4` = latin/en.
pub fn detect_lang_hint(text: &str) -> u8 {
    let mut han = 0usize;
    let mut kana = 0usize;
    let mut hangul = 0usize;
    let mut latin = 0usize;
    for ch in text.chars() {
        let cp = ch as u32;
        if (0x3040..=0x30FF).contains(&cp) {
            kana += 1;
        } else if (0xAC00..=0xD7AF).contains(&cp) || (0x1100..=0x11FF).contains(&cp) {
            hangul += 1;
        } else if (0x4E00..=0x9FFF).contains(&cp) {
            han += 1;
        } else if ch.is_ascii_alphabetic() || (0x00C0..=0x024F).contains(&cp) {
            latin += 1;
        }
    }
    if kana >= 2 {
        2
    } else if hangul >= 2 {
        3
    } else if han >= 2 {
        1
    } else if latin >= 12 {
        4
    } else {
        0
    }
}

pub fn compute_fingerprints(tree: &GameTree, raw_bytes: &[u8]) -> GameFingerprints {
    let raw_hash = *blake3::hash(raw_bytes).as_bytes();
    let (setup, mainline) = extract_setup_and_mainline(tree);
    let (canonical_hash, canonical_sym) = canonical_bytes_hash(tree.board_size, &setup, &mainline);
    let prefix_60_hash = if mainline.len() >= PREFIX_MOVES {
        Some(canonical_bytes_hash(tree.board_size, &setup, &mainline[..PREFIX_MOVES]).0)
    } else {
        None
    };

    // Walk full tree in deterministic preorder DFS, hashing every node's moves,
    // setup placements, branching structure, and trimmed comments so two games
    // with identical mainline & comments but DIFFERENT variation moves always
    // produce distinct `content_hash` values (P1-1).
    let mut comment_count = 0u32;
    let mut comment_bytes = 0u32;
    let mut branch_count = 0u32;
    let mut content_hasher = blake3::Hasher::new();
    let mut lang_sample = String::new();
    let mut move_buf = Vec::with_capacity(6);

    let mut stack = vec![tree.root];
    while let Some(nid) = stack.pop() {
        let node = tree.node(nid);
        content_hasher.update(&(node.depth as u32).to_le_bytes());
        content_hasher.update(&(node.children.len() as u32).to_le_bytes());
        for &mv in &node.moves {
            move_buf.clear();
            encode_stone(&mut move_buf, mv.player, mv.coords);
            content_hasher.update(&move_buf);
        }
        if !node.placements.is_empty() {
            content_hasher.update(b"PL");
            for &pm in &node.placements {
                move_buf.clear();
                encode_stone(&mut move_buf, pm.player, pm.coords);
                content_hasher.update(&move_buf);
            }
        }
        if node.children.len() > 1 {
            branch_count += (node.children.len() - 1) as u32;
        }
        let note = node.note.trim();
        if !note.is_empty() {
            comment_count += 1;
            comment_bytes += note.len() as u32;
            content_hasher.update(b"CM");
            content_hasher.update(&(note.len() as u32).to_le_bytes());
            content_hasher.update(note.as_bytes());
            if lang_sample.len() < 1024 {
                lang_sample.push_str(note);
                lang_sample.push(' ');
            }
        }
        for &cid in node.children.iter().rev() {
            stack.push(cid);
        }
    }
    let root = tree.node(tree.root);
    for key in ["GN", "EV", "PB", "PW"] {
        if let Some(v) = root.get_property(key)
            && lang_sample.len() < 1024
        {
            lang_sample.push_str(v);
            lang_sample.push(' ');
        }
    }

    let meta_bonus = ["DT", "EV", "RE", "BR", "WR", "PB", "PW"]
        .iter()
        .filter(|k| root.get_property(k).is_some_and(|v| !v.trim().is_empty()))
        .count() as u32
        * 25;
    let move_count = mainline.len().min(u16::MAX as usize) as u16;
    let richness_score = u32::from(move_count) * 4
        + comment_count * 40
        + (comment_bytes / 16).min(1000)
        + branch_count * 35
        + meta_bonus;

    GameFingerprints {
        raw_hash,
        canonical_hash,
        canonical_sym,
        prefix_60_hash,
        content_hash: *content_hasher.finalize().as_bytes(),
        richness_score,
        move_count,
        comment_count: comment_count.min(u16::MAX as u32) as u16,
        branch_count: branch_count.min(u16::MAX as u32) as u16,
        lang_hint: detect_lang_hint(&lang_sample),
    }
}

/// D4-symmetric hash for a dojo problem position (setup stones + size + first player).
pub fn canonical_dojo_hash(problem: &DojoProblem) -> [u8; 32] {
    let (h, _) = canonical_bytes_hash(problem.board_size, &problem.setup_stones, &[]);
    let mut hasher = blake3::Hasher::new();
    hasher.update(&h);
    hasher.update(&[match problem.first_player {
        Color::Black => 1,
        Color::White => 2,
    }]);
    *hasher.finalize().as_bytes()
}

/// Check if `short` mainline is a strict prefix of `long` mainline under D4 symmetry.
pub fn is_mainline_prefix_d4(
    size: BoardSize,
    short_setup: &[Move],
    short_moves: &[Move],
    long_setup: &[Move],
    long_moves: &[Move],
) -> bool {
    if short_moves.len() >= long_moves.len() {
        return false;
    }
    let (h_short, _) = canonical_bytes_hash(size, short_setup, short_moves);
    let (h_long_prefix, _) =
        canonical_bytes_hash(size, long_setup, &long_moves[..short_moves.len()]);
    h_short == h_long_prefix
}
