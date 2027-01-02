//! Chain-based Go rules engine.
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372

use std::collections::HashSet;

use crate::error::CoreError;
use crate::tree::{GameTree, NodeId};
use crate::types::{BoardSize, Color, Coord, Move, Ruleset};

const EMPTY_CHAIN: i32 = -1;

/// Chain-based Go rules engine for LanKe.
/// `BaseGame._validate_move_and_update_chains` (`game.py:145-205`).
#[derive(Debug, Clone)]
pub struct BoardState {
    pub size: BoardSize,
    /// `grid[y * size.x + x]` where `y = 0` is bottom row (A1).
    pub grid: Vec<Option<Color>>,
    /// Number of black stones captured (by white).
    pub prisoners_black: u32,
    /// Number of white stones captured (by black).
    pub prisoners_white: u32,
    pub last_capture: Vec<Coord>,
    /// Colour of the stones in `last_capture` (ko must recapture the SAME
    /// colour; frozen `last_capture` keeps coords only).
    last_capture_color: Option<Color>,
    /// chain id per intersection (`EMPTY_CHAIN` = empty), same indexing as `grid`.
    chain_ids: Vec<i32>,
    /// chain id -> stones of the chain (empty once captured / merged away).
    chains: Vec<Vec<Coord>>,
}

impl BoardState {
    pub fn new(size: BoardSize) -> Self {
        let len = size.len();
        Self {
            size,
            grid: vec![None; len],
            prisoners_black: 0,
            prisoners_white: 0,
            last_capture: Vec::new(),
            last_capture_color: None,
            chain_ids: vec![EMPTY_CHAIN; len],
            chains: Vec::new(),
        }
    }

    fn idx(&self, c: Coord) -> usize {
        c.y as usize * self.size.x as usize + c.x as usize
    }

    pub fn at(&self, c: Coord) -> Option<Color> {
        if !self.size.contains(c) {
            return None;
        }
        self.grid[self.idx(c)]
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

    /// Stones in chain order, mirroring upstream `sum(self.chains, [])`.
    fn stones_in_chain_order(&self) -> Vec<Move> {
        let mut out = Vec::new();
        for chain in &self.chains {
            for &c in chain {
                if let Some(color) = self.at(c) {
                    out.push(Move::play(color, c.x, c.y));
                }
            }
        }
        out
    }

    /// Reset to the empty board (upstream `_init_state`): clears chains,
    /// prisoners and the ko marker.
    fn init_state(&mut self) {
        self.grid.fill(None);
        self.chain_ids.fill(EMPTY_CHAIN);
        self.chains.clear();
        self.prisoners_black = 0;
        self.prisoners_white = 0;
        self.last_capture.clear();
        self.last_capture_color = None;
    }

    fn neighbours(&self, c: Coord) -> ([Coord; 4], usize) {
        let mut out = [c; 4];
        let mut len = 0usize;
        if c.x > 0 {
            out[len] = Coord::new(c.x - 1, c.y);
            len += 1;
        }
        if c.x + 1 < self.size.x {
            out[len] = Coord::new(c.x + 1, c.y);
            len += 1;
        }
        if c.y > 0 {
            out[len] = Coord::new(c.x, c.y - 1);
            len += 1;
        }
        if c.y + 1 < self.size.y {
            out[len] = Coord::new(c.x, c.y + 1);
            len += 1;
        }
        (out, len)
    }

    fn chain_id_at(&self, c: Coord) -> Option<i32> {
        if !self.size.contains(c) {
            return None;
        }
        match self.chain_ids[self.idx(c)] {
            EMPTY_CHAIN => None,
            id => Some(id),
        }
    }

    fn chain_color(&self, chain: &[Coord]) -> Option<Color> {
        chain.first().and_then(|&c| self.at(c))
    }

    fn chain_has_liberty(&self, chain: &[Coord]) -> bool {
        chain.iter().any(|&s| {
            let (nbs, nlen) = self.neighbours(s);
            nbs[..nlen].iter().any(|&n| self.chain_id_at(n).is_none())
        })
    }

    fn remove_stones(&mut self, stones: &[Coord]) {
        let mut captured_color = None;
        for &s in stones {
            let i = self.idx(s);
            if let Some(color) = self.grid[i] {
                match color {
                    Color::Black => self.prisoners_black += 1,
                    Color::White => self.prisoners_white += 1,
                }
                captured_color = Some(color);
            }
            self.grid[i] = None;
            self.chain_ids[i] = EMPTY_CHAIN;
            self.last_capture.push(s);
        }
        if !stones.is_empty() {
            self.last_capture_color = captured_color;
        }
    }

    /// Faithful port of `BaseGame._validate_move_and_update_chains`.
    /// Mutates the board incrementally; callers that need rollback semantics
    /// should operate on a clone (see [`BoardState::play_move`]).
    fn validate_move_and_update_chains(
        &mut self,
        mv: Move,
        ruleset: &Ruleset,
        ignore_ko: bool,
    ) -> Result<(), CoreError> {
        // Recapturing the single stone captured by the previous move, at the
        // same point and by the same colour, is either ko or snapback.
        let ko_or_snapback = mv.coords.is_some()
            && self.last_capture.len() == 1
            && self.last_capture[0] == mv.coords.expect("checked")
            && self.last_capture_color == Some(mv.player);
        self.last_capture.clear();
        self.last_capture_color = None;

        let Some(c) = mv.coords else {
            return Ok(()); // pass: only clears the ko marker (done above)
        };
        if !self.size.contains(c) {
            return Err(CoreError::IllegalMove(format!(
                "Move {} outside of board coordinates",
                mv.to_gtp()
            )));
        }
        if self.at(c).is_some() {
            return Err(CoreError::IllegalMove("Space occupied".to_string()));
        }

        // merge chains connected by this move, or create a new one
        let (nbs_arr, nbs_len) = self.neighbours(c);
        let nbs = &nbs_arr[..nbs_len];
        let mut nb_chains = [EMPTY_CHAIN; 4];
        let mut nb_len = 0usize;
        for &n in nbs {
            if let Some(id) = self.chain_id_at(n)
                && self.chain_color(&self.chains[id as usize]) == Some(mv.player)
                && !nb_chains[..nb_len].contains(&id)
            {
                nb_chains[nb_len] = id;
                nb_len += 1;
            }
        }
        let this_chain = if nb_len > 0 {
            let first = nb_chains[0];
            if nb_len > 1 {
                let merged = &nb_chains[1..nb_len];
                for cell in self.chain_ids.iter_mut() {
                    if merged.contains(cell) {
                        *cell = first;
                    }
                }
                for &id in merged {
                    let extra = std::mem::take(&mut self.chains[id as usize]);
                    self.chains[first as usize].extend(extra);
                }
            }
            self.chains[first as usize].push(c);
            first
        } else if let Some(reuse_ix) = self.chains.iter().position(Vec::is_empty) {
            self.chains[reuse_ix].push(c);
            reuse_ix as i32
        } else {
            let id = self.chains.len() as i32;
            self.chains.push(vec![c]);
            id
        };
        let ci = self.idx(c);
        self.grid[ci] = Some(mv.player);
        self.chain_ids[ci] = this_chain;

        // check captures of opponent chains adjacent to the played stone
        let mut opp_ids = [EMPTY_CHAIN; 4];
        let mut opp_len = 0usize;
        for &n in nbs {
            if let Some(id) = self.chain_id_at(n)
                && self.chain_color(&self.chains[id as usize]) != Some(mv.player)
                && !opp_ids[..opp_len].contains(&id)
            {
                opp_ids[opp_len] = id;
                opp_len += 1;
            }
        }
        for &id in &opp_ids[..opp_len] {
            let chain = std::mem::take(&mut self.chains[id as usize]);
            if !self.chain_has_liberty(&chain) {
                self.remove_stones(&chain);
            } else {
                self.chains[id as usize] = chain;
            }
        }
        if ko_or_snapback && self.last_capture.len() == 1 && !ignore_ko {
            return Err(CoreError::IllegalMove("Ko".to_string()));
        }

        // suicide: check rules and fail if not allowed
        let own_chain = std::mem::take(&mut self.chains[this_chain as usize]);
        if !self.chain_has_liberty(&own_chain) {
            if own_chain.len() == 1 {
                // even in new zealand rules, single stone suicide is not allowed
                self.chains[this_chain as usize] = own_chain;
                return Err(CoreError::IllegalMove("Single stone suicide".to_string()));
            } else if ruleset.allows_suicide() {
                self.remove_stones(&own_chain); // multi-stone suicide removes the group
            } else {
                self.chains[this_chain as usize] = own_chain;
                return Err(CoreError::IllegalMove("Suicide".to_string()));
            }
        } else {
            self.chains[this_chain as usize] = own_chain;
        }
        Ok(())
    }

    /// Play a move from the current position, returning an error if invalid.
    /// The board is only mutated when the move is legal (clone-and-commit,
    /// matching upstream's rollback via `_calculate_groups`).
    pub fn play_move(
        &mut self,
        mv: Move,
        ruleset: &Ruleset,
        ignore_ko: bool,
    ) -> Result<(), CoreError> {
        let mut next = self.clone();
        next.validate_move_and_update_chains(mv, ruleset, ignore_ko)?;
        *self = next;
        Ok(())
    }

    /// Remove stones at the given coordinates (`AE` SGF property), replaying
    /// the surviving stones from an empty board, mirroring the `clear_placements`
    /// branch of upstream `_calculate_groups`.
    pub fn clear_coords(&mut self, coords: &[Coord], ruleset: &Ruleset) -> Result<(), CoreError> {
        let clear: HashSet<Coord> = coords.iter().copied().collect();
        let stones: Vec<Move> = self
            .stones_in_chain_order()
            .into_iter()
            .filter(|m| m.coords.is_some_and(|c| !clear.contains(&c)))
            .collect();
        self.init_state();
        for m in stones {
            self.validate_move_and_update_chains(m, ruleset, true)?;
        }
        Ok(())
    }

    /// Rebuild the board by replaying every move and placement along the path
    /// from the root to `node_id` (upstream `_calculate_groups`). Used by
    /// undo/redo/jump navigation for deterministic board reconstruction.
    pub fn rebuild_from_path(&mut self, tree: &GameTree, node_id: NodeId) -> Result<(), CoreError> {
        self.init_state();
        for nid in tree.nodes_from_root(node_id) {
            let node = tree.node(nid);
            for mv in node.placements.iter().chain(node.moves.iter()) {
                self.validate_move_and_update_chains(*mv, &tree.ruleset, true)?;
            }
            if !node.clear_placements.is_empty() {
                self.clear_coords(&node.clear_placements, &tree.ruleset)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn b(x: u8, y: u8) -> Move {
        Move::play(Color::Black, x, y)
    }

    const fn w(x: u8, y: u8) -> Move {
        Move::play(Color::White, x, y)
    }

    fn jp() -> Ruleset {
        Ruleset::Japanese
    }

    fn nz() -> Ruleset {
        Ruleset::NewZealand
    }

    fn board19() -> BoardState {
        BoardState::new(BoardSize::square(19))
    }

    #[test]
    fn simple_capture_center() {
        let mut bd = board19();
        for mv in [
            b(8, 9),
            w(9, 9),
            b(10, 9),
            w(5, 5),
            b(9, 8),
            w(5, 6),
            b(9, 10),
        ] {
            bd.play_move(mv, &jp(), false).unwrap();
        }
        // the last move closed white's final liberty: (9,9) was captured
        assert_eq!(bd.at(Coord::new(9, 9)), None);
        assert_eq!(bd.prisoners_white, 1);
        assert_eq!(bd.last_capture, vec![Coord::new(9, 9)]);
        assert_eq!(bd.prisoners_black, 0);
        // the captured point is empty again and playable
        bd.play_move(b(9, 9), &jp(), false).unwrap();
        assert_eq!(bd.at(Coord::new(9, 9)), Some(Color::Black));
    }

    #[test]
    fn corner_capture() {
        let mut bd = board19();
        for mv in [w(0, 0), b(1, 0), w(18, 18), b(0, 1)] {
            bd.play_move(mv, &jp(), false).unwrap();
        }
        assert_eq!(bd.at(Coord::new(0, 0)), None);
        assert_eq!(bd.prisoners_white, 1);
        assert_eq!(bd.last_capture, vec![Coord::new(0, 0)]);
        // edge capture
        let mut bd2 = board19();
        for mv in [w(18, 10), b(17, 10), w(4, 4), b(18, 9), w(4, 5), b(18, 11)] {
            bd2.play_move(mv, &jp(), false).unwrap();
        }
        assert_eq!(bd2.at(Coord::new(18, 10)), None);
        assert_eq!(bd2.prisoners_white, 1);
    }

    #[test]
    fn multi_stone_capture_and_chain_merge() {
        let mut bd = board19();
        // white group of two at (3,3),(3,4) surrounded by black
        for mv in [
            w(3, 3),
            b(2, 3),
            w(3, 4),
            b(2, 4),
            b(4, 3),
            w(10, 10),
            b(4, 4),
            w(11, 11),
            b(3, 2),
            w(12, 12),
            b(3, 5),
        ] {
            bd.play_move(mv, &jp(), false).unwrap();
        }
        assert_eq!(bd.at(Coord::new(3, 3)), None);
        assert_eq!(bd.at(Coord::new(3, 4)), None);
        assert_eq!(bd.prisoners_white, 2);
        let mut sorted = bd.last_capture.clone();
        sorted.sort_by_key(|c| (c.y, c.x));
        assert_eq!(sorted, vec![Coord::new(3, 3), Coord::new(3, 4)]);
    }

    #[test]
    fn ko_is_illegal_unless_ignored() {
        // classic direct ko around (4,3)
        let base = [
            b(3, 3),
            w(4, 3),
            b(5, 3),
            w(3, 2),
            b(4, 4),
            w(5, 2),
            w(4, 1),
        ];
        let mut bd = board19();
        for mv in base {
            bd.play_move(mv, &jp(), false).unwrap();
        }
        bd.play_move(b(4, 2), &jp(), false).unwrap(); // black captures white (4,3)
        assert_eq!(bd.at(Coord::new(4, 3)), None);
        assert_eq!(bd.prisoners_white, 1);
        // white recapture at the ko point: forbidden
        let err = bd.play_move(w(4, 3), &jp(), false).unwrap_err();
        assert!(
            err.to_string().contains("Ko"),
            "expected Ko error, got {err}"
        );
        // ... but legal when ko is ignored (forced variation replay)
        bd.play_move(w(4, 3), &jp(), true).unwrap();
        assert_eq!(bd.at(Coord::new(4, 3)), Some(Color::White));
        assert_eq!(bd.prisoners_black, 1);
    }

    #[test]
    fn snapback_is_legal() {
        // snapback: white recaptures TWO stones, so it is not ko.
        // white (4,4) is a lone stone with its single liberty at (4,3);
        // black (4,3)+(4,2) form a chain whose only liberty is (4,4).
        let mut bd = board19();
        for mv in [
            b(4, 2),
            b(4, 5),
            b(3, 4),
            b(5, 4),
            w(4, 4),
            w(3, 3),
            w(5, 3),
            w(3, 2),
            w(5, 2),
            w(4, 1),
            b(4, 3), // black fills (4,3): captures the lone white stone at (4,4)
        ] {
            bd.play_move(mv, &jp(), false).unwrap();
        }
        assert_eq!(bd.at(Coord::new(4, 4)), None);
        assert_eq!(bd.prisoners_white, 1);
        assert_eq!(bd.last_capture, vec![Coord::new(4, 4)]);
        // white plays back at (4,4), capturing the two black stones (4,3)+(4,2):
        // capturing more than one stone => snapback, not ko
        bd.play_move(w(4, 4), &jp(), false).unwrap();
        assert_eq!(bd.at(Coord::new(4, 4)), Some(Color::White));
        assert_eq!(bd.at(Coord::new(4, 3)), None);
        assert_eq!(bd.at(Coord::new(4, 2)), None);
        assert_eq!(bd.prisoners_black, 2);
    }

    #[test]
    fn single_stone_suicide_always_illegal() {
        for ruleset in [jp(), nz(), Ruleset::TrompTaylor] {
            let mut bd = board19();
            for mv in [b(1, 0), b(0, 1), w(9, 9)] {
                bd.play_move(mv, &ruleset, false).unwrap();
            }
            let err = bd.play_move(w(0, 0), &ruleset, false).unwrap_err();
            assert!(
                err.to_string().contains("Single stone suicide"),
                "ruleset {:?}: {err}",
                ruleset
            );
        }
    }

    #[test]
    fn multi_stone_suicide_ruleset_dependent() {
        // black (1,1) has its single liberty at (1,2); black filling it makes a
        // 2-stone chain with no liberties and captures nothing: multi-stone suicide
        let setup = [
            b(1, 1),
            w(0, 1),
            w(2, 1),
            w(1, 0),
            w(0, 2),
            w(2, 2),
            w(1, 3),
        ];
        // japanese: illegal
        let mut bd2 = board19();
        for mv in setup {
            bd2.play_move(mv, &jp(), false).unwrap();
        }
        let err = bd2.play_move(b(1, 2), &jp(), false).unwrap_err();
        assert!(err.to_string().contains("Suicide"), "got {err}");
        assert_eq!(bd2.at(Coord::new(1, 1)), Some(Color::Black));
        // new zealand / tromp-taylor: legal, own group removed
        for ruleset in [nz(), Ruleset::TrompTaylor] {
            let mut bd3 = board19();
            for mv in setup {
                bd3.play_move(mv, &ruleset, false).unwrap();
            }
            bd3.play_move(b(1, 2), &ruleset, false).unwrap();
            assert_eq!(bd3.at(Coord::new(1, 1)), None, "{:?}", ruleset);
            assert_eq!(bd3.at(Coord::new(1, 2)), None);
            assert_eq!(bd3.prisoners_black, 2);
            assert_eq!(bd3.prisoners_white, 0);
        }
        // custom ruleset with suicide enabled
        let custom = Ruleset::Custom(serde_json::json!({"suicide": true}));
        let mut bd4 = board19();
        for mv in setup {
            bd4.play_move(mv, &custom, false).unwrap();
        }
        bd4.play_move(b(1, 2), &custom, false).unwrap();
        assert_eq!(bd4.at(Coord::new(1, 1)), None);
        assert_eq!(bd4.at(Coord::new(1, 2)), None);
    }

    #[test]
    fn pass_clears_ko_marker() {
        let mut bd = board19();
        for mv in [
            b(3, 3),
            w(4, 3),
            b(5, 3),
            w(3, 2),
            b(4, 4),
            w(5, 2),
            w(4, 1),
            b(4, 2),
        ] {
            bd.play_move(mv, &jp(), false).unwrap();
        }
        // white passes, then recaptures: no longer ko
        bd.play_move(Move::pass(Color::White), &jp(), false)
            .unwrap();
        bd.play_move(w(4, 3), &jp(), false).unwrap();
        assert_eq!(bd.at(Coord::new(4, 3)), Some(Color::White));
    }

    #[test]
    fn occupied_and_outside_board_errors() {
        let mut bd = board19();
        bd.play_move(b(3, 3), &jp(), false).unwrap();
        assert!(bd.play_move(w(3, 3), &jp(), false).is_err());
        assert!(bd.play_move(b(19, 5), &jp(), false).is_err());
        assert!(bd.play_move(b(5, 19), &jp(), false).is_err());
    }

    #[test]
    fn clear_coords_removes_stones() {
        let mut bd = board19();
        for mv in [b(3, 3), w(15, 15), b(4, 3), b(3, 4)] {
            bd.play_move(mv, &jp(), false).unwrap();
        }
        bd.clear_coords(&[Coord::new(3, 3), Coord::new(3, 4)], &jp())
            .unwrap();
        assert_eq!(bd.at(Coord::new(3, 3)), None);
        assert_eq!(bd.at(Coord::new(3, 4)), None);
        assert_eq!(bd.at(Coord::new(4, 3)), Some(Color::Black));
        assert_eq!(bd.at(Coord::new(15, 15)), Some(Color::White));
        // prisoner counts reset per upstream AE replay semantics
        assert_eq!(bd.prisoners_black + bd.prisoners_white, 0);
    }

    #[test]
    fn rectangular_board_9x13() {
        let mut bd = BoardState::new(BoardSize::new(9, 13));
        for mv in [b(0, 0), w(1, 0), b(0, 1), w(1, 1), w(0, 2)] {
            bd.play_move(mv, &jp(), false).unwrap();
        }
        assert_eq!(bd.at(Coord::new(0, 0)), None);
        assert_eq!(bd.prisoners_black, 2);
        assert!(bd.play_move(b(9, 5), &jp(), false).is_err()); // x out of range
        assert!(bd.play_move(b(5, 13), &jp(), false).is_err()); // y out of range
        bd.play_move(b(8, 12), &jp(), false).unwrap(); // top right corner ok
    }

    #[test]
    fn rebuild_from_path_matches_incremental_play() {
        let mut tree = GameTree::new(BoardSize::square(19), 6.5, jp());
        let mut nid = tree.root;
        for mv in [b(4, 4), w(16, 16), b(3, 2), w(2, 4), b(4, 3)] {
            nid = tree.play_child(nid, mv);
        }
        let mut rebuilt = BoardState::new(BoardSize::square(19));
        rebuilt.rebuild_from_path(&tree, nid).unwrap();
        let mut incremental = BoardState::new(BoardSize::square(19));
        for mv in [b(4, 4), w(16, 16), b(3, 2), w(2, 4), b(4, 3)] {
            incremental.play_move(mv, &jp(), false).unwrap();
        }
        assert_eq!(rebuilt.grid, incremental.grid);
        assert_eq!(rebuilt.prisoners_black, incremental.prisoners_black);
        assert_eq!(rebuilt.prisoners_white, incremental.prisoners_white);
    }

    #[test]
    fn rebuild_from_path_with_placements_and_ae() {
        let mut tree = GameTree::new(BoardSize::square(9), 0.5, jp());
        let root = tree.root;
        tree.node_mut(root).placements = vec![b(2, 2), b(6, 6), w(4, 4)];
        let n1 = tree.play_child(root, b(2, 3));
        let n2 = tree.play_child(n1, w(6, 5));
        // clear one setup stone from n2
        tree.node_mut(n2).clear_placements = vec![Coord::new(4, 4)];
        let mut bd = BoardState::new(BoardSize::square(9));
        bd.rebuild_from_path(&tree, n2).unwrap();
        assert_eq!(bd.at(Coord::new(2, 2)), Some(Color::Black));
        assert_eq!(bd.at(Coord::new(6, 6)), Some(Color::Black));
        assert_eq!(bd.at(Coord::new(4, 4)), None, "AE should clear the stone");
        assert_eq!(bd.at(Coord::new(2, 3)), Some(Color::Black));
        assert_eq!(bd.at(Coord::new(6, 5)), Some(Color::White));
    }
}
