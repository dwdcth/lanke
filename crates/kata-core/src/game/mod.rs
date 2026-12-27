//! Upstream-Source: katrain/core/game.py (Game state machine)
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372

use std::collections::HashSet;
use std::collections::HashMap;
use std::path::PathBuf;

use crate::analysis::format_score;
use crate::board::BoardState;
use crate::config::TrainerConfig;
use crate::error::CoreError;
use crate::i18n::{Lang, tr};
use crate::sgf::SgfSaveOptions;
use crate::tree::{GameTree, NodeId};
use crate::types::{BoardSize, Color, Move, PlayerInfo, RegionOfInterest, Ruleset};

mod comment;

pub(crate) use comment::node_comment;


#[derive(Debug, Clone, Copy, Default)]
pub struct GameCommentOptions {
    pub sgf: bool,
    pub teach: bool,
    pub details: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MistakeNavigation {
    Previous,
    Next,
}

#[derive(Debug, Clone)]
pub struct Game {
    pub tree: GameTree,
    pub current: NodeId,
    pub board: BoardState,
    /// O(1) board snapshots for wheel navigation / graph clicks: populated
    /// by `play` / `set_current_node`, invalidated wholesale whenever the
    /// tree is mutated (AE clears, branch deletes, insert-mode tail copies).
    pub board_cache: HashMap<NodeId, BoardState>,
    pub game_id: String,
    pub sgf_filename: Option<PathBuf>,
    pub insert_mode: bool,
    pub insert_after: Option<NodeId>,
    pub region_of_interest: Option<RegionOfInterest>,
    pub external_game: bool,
    pub main_time_used: f64,
    pub players: [PlayerInfo; 2],
}

impl Game {
    pub fn new(board_size: BoardSize, komi: f64, ruleset: Ruleset, handicap: u8) -> Self {
        let mut tree = GameTree::new(board_size, komi, ruleset);
        if handicap >= 2 {
            tree.place_handicap_stones(handicap);
        }
        let root = tree.root;
        let mut game = Self {
            board: BoardState::new(board_size),
            tree,
            current: root,
            game_id: chrono::Local::now().format("%Y-%m-%d %H %M %S").to_string(),
            sgf_filename: None,
            insert_mode: false,
            insert_after: None,
            region_of_interest: None,
            external_game: false,
            main_time_used: 0.0,
            board_cache: HashMap::new(),
            players: [
                PlayerInfo::human(Color::Black),
                PlayerInfo::human(Color::White),
            ],
        };
        let _ = game.board.rebuild_from_path(&game.tree, root);
        game.board_cache.insert(root, game.board.clone());
        game
    }

    /// Build a game from a parsed tree (`BaseGame.__init__` with `move_tree`),
    /// including the handicap fallback for Fox-style SGFs and shortcut
    /// restoration from `KTSID`/`KTSF`.
    pub fn from_tree(mut tree: GameTree, sgf_filename: Option<PathBuf>) -> Result<Self, CoreError> {
        // recognize both "KaTrain" and "KaTrainRS" as our own saves
        let external_game = !tree
            .node(tree.root)
            .get_property("AP")
            .is_some_and(|ap| ap.contains("KaTrain"));
        let handicap = tree
            .node(tree.root)
            .get_property("HA")
            .and_then(|ha| ha.trim().parse::<u8>().ok())
            .unwrap_or(0);
        // handicap fallback: SGF claims a handicap but has no stones and the
        // main line does not start with the right number of black moves
        let mut num_starting_moves_black = 0usize;
        let mut node = tree.root;
        while !tree.node(node).children.is_empty() {
            node = tree.node(node).children[0];
            if tree.node(node).player() == Some(Color::Black) {
                num_starting_moves_black += 1;
            } else {
                break;
            }
        }
        let first_child_has_placements = tree
            .node(tree.root)
            .children
            .first()
            .is_some_and(|&c| !tree.node(c).placements.is_empty());
        if handicap >= 2
            && tree.node(tree.root).placements.is_empty()
            && num_starting_moves_black != handicap as usize
            && !first_child_has_placements
        {
            tree.place_handicap_stones(handicap);
        }
        // restore shortcuts from KTSID/KTSF (upstream keys the map by the raw
        // string value, so non-numeric ids work too)
        let nodes = tree.nodes_in_tree();
        let shortcut_ids: Vec<(String, NodeId)> = nodes
            .iter()
            .filter_map(|&n| {
                tree.node(n)
                    .get_property("KTSID")
                    .map(|v| v.trim().to_string())
                    .map(|id| (id, n))
            })
            .collect();
        for &n in &nodes {
            if let Some(sid) = tree
                .node(n)
                .get_property("KTSF")
                .map(|v| v.trim().to_string())
                && let Some(&(_, from)) = shortcut_ids.iter().find(|(id, _)| *id == sid)
            {
                tree.add_shortcut(from, n);
            }
        }
        let root = tree.root;
        let board_size = tree.board_size;
        let mut game = Self {
            board: BoardState::new(board_size),
            tree,
            current: root,
            game_id: chrono::Local::now().format("%Y-%m-%d %H %M %S").to_string(),
            sgf_filename,
            insert_mode: false,
            insert_after: None,
            region_of_interest: None,
            external_game,
            main_time_used: 0.0,
            board_cache: HashMap::new(),
            players: [
                PlayerInfo::human(Color::Black),
                PlayerInfo::human(Color::White),
            ],
        };
        game.board.rebuild_from_path(&game.tree, root)?;
        game.board_cache.insert(root, game.board.clone());
        Ok(game)
    }

    /// Drop all cached board snapshots (call after structural tree mutations
    /// such as branch deletion or insert-mode tail copies).
    pub fn invalidate_board_cache(&mut self) {
        self.board_cache.clear();
        self.board_cache.insert(self.current, self.board.clone());
    }

    pub fn player_info(&self, color: Color) -> &PlayerInfo {
        &self.players[color.index()]
    }

    pub fn player_info_mut(&mut self, color: Color) -> &mut PlayerInfo {
        &mut self.players[color.index()]
    }

    pub fn next_player(&self) -> Color {
        self.tree.next_player(self.current)
    }

    pub fn play(&mut self, mv: Move, ignore_ko: bool) -> Result<NodeId, CoreError> {
        self.board.play_move(mv, &self.tree.ruleset, ignore_ko)?;
        let child = self.tree.play_child(self.current, mv);
        let child_has_setup = !self.tree.node(child).placements.is_empty()
            || !self.tree.node(child).clear_placements.is_empty();
        if child_has_setup {
            // placements/AE change the board beyond the played move: the
            // incrementally-updated board (and any cached snapshot for this
            // child) would be stale — rebuild from scratch instead
            let _ = self.board.rebuild_from_path(&self.tree, child);
            self.board_cache.remove(&child);
        }
        self.board_cache.insert(child, self.board.clone());
        self.current = child;
        Ok(child)
    }

    /// Jump to a node, rebuilding the board. Blocked while inserting moves.
    /// Repeated visits are served from the snapshot cache in O(1).
    pub fn set_current_node(&mut self, id: NodeId) -> Result<(), CoreError> {
        if self.insert_mode {
            return Err(CoreError::IllegalMove(tr(
                Lang::default(),
                "finish inserting before navigating",
            )));
        }
        self.board_cache.insert(self.current, self.board.clone());
        if let Some(cached) = self.board_cache.get(&id).cloned() {
            self.current = id;
            self.board = cached;
            return Ok(());
        }
        // rebuild into a scratch board and commit only on success so a failed
        // replay never leaves a half-mutated state
        let mut rebuilt = BoardState::new(self.tree.board_size);
        let result = rebuilt.rebuild_from_path(&self.tree, id);
        if result.is_ok() {
            self.current = id;
            self.board = rebuilt;
            self.board_cache.insert(id, self.board.clone());
        }
        result
    }

    fn set_current_node_inner(&mut self, id: NodeId) {
        if id != self.current {
            let _ = self.set_current_node(id);
        }
    }

    /// Undo `n_times` moves (following shortcuts). In insert mode, undo
    /// deletes the last inserted node instead (`Game.undo` override).
    pub fn undo(&mut self, n_times: usize) {
        if self.insert_mode {
            let cn = self.current;
            if n_times == 1
                && let Some(insert_after) = self.insert_after
            {
                let original_path: HashSet<NodeId> = self
                    .tree
                    .nodes_from_root(insert_after)
                    .into_iter()
                    .collect();
                if !original_path.contains(&cn)
                    && let Some(parent) = self.tree.node(cn).parent
                {
                    self.tree.node_mut(parent).children.retain(|&c| c != cn);
                    self.current = parent;
                    let _ = self.board.rebuild_from_path(&self.tree, parent);
                    self.invalidate_board_cache();
                }
            }
            return;
        }
        let mut cn = self.current;
        for _ in 0..n_times {
            let node = self.tree.node(cn);
            if let Some(from) = node.shortcut_from {
                cn = from;
            } else if let Some(parent) = node.parent {
                cn = parent;
            } else {
                break; // root
            }
        }
        self.set_current_node_inner(cn);
    }

    /// Redo `n_times` moves along the main line, jumping over shortcuts.
    pub fn redo(&mut self, n_times: usize) {
        if self.insert_mode {
            return;
        }
        let mut cn = self.current;
        for _ in 0..n_times {
            if self.tree.node(cn).children.is_empty() {
                continue;
            }
            let mut child = self.tree.ordered_children(cn)[0];
            if let Some(&(target, _)) = self
                .tree
                .node(cn)
                .shortcuts_to
                .iter()
                .find(|(_, v)| *v == child)
            {
                child = target;
            }
            cn = child;
        }
        self.set_current_node_inner(cn);
    }

    /// Undo until the nearest branching point below the current node.
    pub fn undo_to_branch(&mut self) {
        let mut cn = self.current;
        loop {
            let node = self.tree.node(cn);
            let next = if let Some(from) = node.shortcut_from {
                from
            } else if let Some(parent) = node.parent {
                parent
            } else {
                break;
            };
            cn = next;
            if self.tree.node(cn).children.len() > 1 {
                break;
            }
        }
        self.set_current_node_inner(cn);
    }

    /// Undo back to where the current line split off the main branch.
    pub fn undo_to_main_branch(&mut self) {
        let mut cn = self.current;
        let mut last_branching = cn;
        loop {
            let previous_cn = cn;
            let node = self.tree.node(cn);
            if let Some(from) = node.shortcut_from {
                cn = from;
            } else if let Some(parent) = node.parent {
                cn = parent;
            } else {
                break;
            }
            if !self.tree.node(cn).children.is_empty()
                && self.tree.ordered_children(cn)[0] != previous_cn
            {
                last_branching = cn;
            }
        }
        self.set_current_node_inner(last_branching);
    }

    /// Navigate to the previous/next mistake (>= `threshold` points lost),
    /// skipping AI moves. Mirrors upstream `undo/redo(stop_on_mistake=...)`.
    pub fn find_mistake(&mut self, dir: MistakeNavigation, threshold: f64) -> bool {
        if self.insert_mode {
            return false;
        }
        let is_player_checked = |game: &Game, node: NodeId| -> bool {
            game.tree
                .node(node)
                .player()
                .is_none_or(|p| !game.player_info(p).is_ai())
        };
        match dir {
            MistakeNavigation::Previous => {
                let mut cn = self.current;
                loop {
                    let pl = self.tree.points_lost(cn);
                    if let Some(pl) = pl
                        && pl >= threshold
                        && is_player_checked(self, cn)
                    {
                        let parent = self.tree.node(cn).parent.unwrap_or(cn);
                        self.set_current_node_inner(parent);
                        return true;
                    }
                    let node = self.tree.node(cn);
                    if let Some(from) = node.shortcut_from {
                        cn = from;
                    } else if let Some(parent) = node.parent {
                        cn = parent;
                    } else {
                        return false;
                    }
                }
            }
            MistakeNavigation::Next => {
                let mut cn = self.current;
                let mut move_index = 0usize;
                loop {
                    if self.tree.node(cn).children.is_empty() {
                        return false;
                    }
                    let mut child = self.tree.ordered_children(cn)[0];
                    if let Some(&(target, _)) = self
                        .tree
                        .node(cn)
                        .shortcuts_to
                        .iter()
                        .find(|(_, v)| *v == child)
                    {
                        child = target;
                    }
                    cn = child;
                    // upstream quirk: the first advance is never checked
                    if move_index > 0
                        && let Some(pl) = self.tree.points_lost(cn)
                        && pl >= threshold
                        && is_player_checked(self, cn)
                    {
                        let parent = self.tree.node(cn).parent.unwrap_or(cn);
                        self.set_current_node_inner(parent);
                        return true;
                    }
                    move_index += 1;
                }
            }
        }
    }

    /// Toggle insert mode; on exit, copies the remaining main line after the
    /// insertion point onto the current line (`game.py:499-546`).
    /// Returns `Some(num_copied)` when leaving insert mode.
    pub fn toggle_insert_mode(&mut self) -> Result<Option<usize>, CoreError> {
        let mode = !self.insert_mode;
        if mode == self.insert_mode {
            return Ok(None);
        }
        self.insert_mode = mode;
        if mode {
            let children = self.tree.ordered_children(self.current);
            if children.is_empty() {
                self.insert_mode = false;
                return Ok(None);
            }
            self.insert_after = Some(children[0]);
            Ok(None)
        } else {
            let Some(insert_after) = self.insert_after else {
                return Ok(Some(0));
            };
            let insert_parent = self.tree.node(insert_after).parent;
            if insert_parent != Some(self.current) {
                let above_insertion_root: HashSet<NodeId> = insert_parent
                    .map(|p| self.tree.nodes_from_root(p).into_iter().collect())
                    .unwrap_or_default();
                let already_inserted: Vec<Move> = self
                    .tree
                    .nodes_from_root(self.current)
                    .into_iter()
                    .filter(|&n| !above_insertion_root.contains(&n))
                    .filter_map(|n| self.tree.node(n).primary_move())
                    .collect();
                let mut copy_from = insert_after;
                let mut copy_to = self.current;
                let mut num_copied = 0usize;
                loop {
                    let node = self.tree.node(copy_from);
                    // keep AB/AW setup stones separate from played moves
                    // (upstream copies move_with_placements but stores AB/AW
                    // back as properties, not as moves)
                    let moves: Vec<Move> = node.moves.clone();
                    let mut properties = node.properties.clone();
                    properties.remove("AB");
                    properties.remove("AW");
                    let mut stop = false;
                    for m in moves {
                        if already_inserted.contains(&m) {
                            continue;
                        }
                        // this inserts (illegal move = stop, like upstream)
                        if self.board.play_move(m, &self.tree.ruleset, true).is_err() {
                            stop = true;
                            break;
                        }
                        let id = NodeId(self.tree.nodes.len());
                        let depth = self.tree.node(copy_to).depth + 1;
                        let mut child = crate::tree::GameNode::new(id, Some(copy_to), depth);
                        child.properties = properties.clone();
                        child.moves.push(m);
                        child.set_property(m.player.as_str(), m.to_sgf(self.tree.board_size));
                        self.tree.nodes.push(child);
                        self.tree.node_mut(copy_to).children.push(id);
                        copy_to = id;
                        num_copied += 1;
                    }
                    if stop {
                        break;
                    }
                    let children = self.tree.ordered_children(copy_from);
                    if children.is_empty() {
                        break;
                    }
                    copy_from = children[0];
                }
                // recompute the board from the (possibly extended) path
                let _ = self.board.rebuild_from_path(&self.tree, self.current);
                self.insert_after = None;
                self.invalidate_board_cache();
                Ok(Some(num_copied))
            } else {
                self.insert_after = None;
                self.invalidate_board_cache();
                Ok(Some(0))
            }
        }
    }

    pub fn set_region_of_interest(&mut self, x1: u8, x2: u8, y1: u8, y2: u8) {
        self.region_of_interest =
            RegionOfInterest::normalized(x1, x2, y1, y2, self.tree.board_size);
    }

    /// Japanese-style ownership scoring (`game.py:326-375`).
    pub fn manual_score(&self) -> Option<String> {
        self.manual_score_with_lang(Lang::default())
    }

    pub fn manual_score_with_lang(&self, lang: Lang) -> Option<String> {
        let current = self.tree.node(self.current);
        let parent = current.parent;
        let ownership = current.analysis.ownership.as_ref();
        let is_japanese = matches!(self.tree.ruleset, Ruleset::Japanese);
        let parent_ownership = parent.and_then(|p| self.tree.node(p).analysis.ownership.as_ref());
        // upstream game.py:326: missing ownership / non-japanese / no parent
        // ownership all fall back to the rounded score estimate with a "?"
        let (ownership, parent_ownership) = match (ownership, parent_ownership) {
            (Some(o), Some(p)) if is_japanese => (o, p),
            _ => {
                let score = current.analysis.score()?;
                return Some(format!(
                    "{}?",
                    format_score(round_half_even(score * 2.0) / 2.0, lang)
                ));
            }
        };
        let sx = self.tree.board_size.x as usize;
        let sy = self.tree.board_size.y as usize;
        let mean_ownership: Vec<f32> = ownership
            .iter()
            .zip(parent_ownership.iter())
            .map(|(&c, &p)| (c + p) / 2.0)
            .collect();
        let grid = crate::analysis::var_to_grid(&mean_ownership, self.tree.board_size);
        let mut stones = std::collections::HashMap::new();
        for m in self.board.stones() {
            if let Some(c) = m.coords {
                stones.insert(c, m.player);
            }
        }
        let lo = 0.15f32;
        let hi = 0.85f32;
        let max_unknown = 10usize;
        let max_dame = 4 * (sx + sy);
        let mut num_sq = [0usize; 5]; // index = value + 2 for -2..=2
        let mut num_unkn = 0usize;
        for (y, row) in grid.iter().enumerate() {
            for (x, &owner) in row.iter().enumerate() {
                let coord = crate::types::Coord::new(x as u8, y as u8);
                let player = stones.get(&coord).copied();
                let value: Option<f64> = if (player == Some(Color::Black) && owner > hi)
                    || (player == Some(Color::White) && owner < -hi)
                    || owner.abs() < lo
                {
                    Some(0.0) // dame or own stones
                } else if player.is_none() && owner.abs() >= hi {
                    Some(round_half_even(owner as f64)) // surrounded empty intersection
                } else if (player == Some(Color::Black) && owner < -hi)
                    || (player == Some(Color::White) && owner > hi)
                {
                    Some(2.0 * round_half_even(owner as f64)) // captured stone
                } else {
                    None // unknown
                };
                match value {
                    Some(v) => num_sq[(v as i64 + 2) as usize] += 1,
                    None => num_unkn += 1,
                }
            }
        }
        let prisoners_w = self.board.prisoners_white;
        let prisoners_b = self.board.prisoners_black;
        // upstream game.py:368: sum(t * n) = 2*(dead B - dead W counted as
        // ±2) + (territory ±1) — dead stones count double against the owner
        let score = 2.0 * (num_sq[4] as f64 - num_sq[0] as f64)
            + (num_sq[3] as f64 - num_sq[1] as f64)
            + prisoners_w as f64
            - prisoners_b as f64
            - self.tree.komi;
        if num_unkn > max_unknown || num_sq[2].saturating_sub(stones.len()) > max_dame {
            return None;
        }
        Some(format_score(score, lang))
    }

    /// End result from an explicit end state or two consecutive passes.
    pub fn end_result(&self) -> Option<String> {
        self.end_result_with_lang(Lang::default())
    }

    pub fn end_result_with_lang(&self, lang: Lang) -> Option<String> {
        let current = self.tree.node(self.current);
        if let Some(state) = &current.end_state {
            return Some(state.clone());
        }
        if let Some(parent) = current.parent
            && current.is_pass()
            && self.tree.node(parent).is_pass()
        {
            return Some(
                self.manual_score_with_lang(lang)
                    .unwrap_or(tr(lang, "board-game-end")),
            );
        }
        None
    }

    pub fn resign(&mut self, player: Color) {
        let winner = player.opponent();
        self.tree.node_mut(self.current).end_state = Some(format!("{}+R", winner.as_str()));
    }

    /// Teaching auto-undo check on a completed analysis (`game.py:790-815`).
    /// Returns `Some(undid)` when applicable, `None` when not.
    pub fn analyze_undo(&mut self, node_id: NodeId, trainer: &TrainerConfig) -> Option<bool> {
        let mv = self.tree.node(node_id).primary_move()?;
        if node_id != self.current
            || self.tree.node(node_id).auto_undo.is_some()
            || !self.tree.node(node_id).analysis.is_complete()
        {
            return None;
        }
        let points_lost = self.tree.points_lost(node_id)?;
        let thresholds = &trainer.eval_thresholds;
        let num_undo_prompts = &trainer.num_undo_prompts;
        let mut i = 0usize;
        while i < thresholds.len() && points_lost < thresholds[i] {
            i += 1;
        }
        let num_undos = if i < num_undo_prompts.len() {
            num_undo_prompts[i]
        } else {
            0.0
        };
        let parent_children = self
            .tree
            .node(node_id)
            .parent
            .map(|p| self.tree.node(p).children.len())
            .unwrap_or(0);
        let undo = if num_undos == 0.0 {
            false
        } else if num_undos < 1.0 {
            // fractional: probabilistic undo, only without siblings
            self.tree.node(node_id).undo_threshold < num_undos && parent_children == 1
        } else {
            parent_children <= num_undos as usize
        };
        self.tree.node_mut(node_id).auto_undo = Some(undo);
        if undo {
            self.undo(1);
            let _ = mv;
        }
        Some(undo)
    }

    pub fn format_comment(&self, node_id: NodeId, opts: GameCommentOptions) -> String {
        node_comment(&self.tree, node_id, opts, Lang::default())
    }

    pub fn format_comment_lang(
        &self,
        node_id: NodeId,
        opts: GameCommentOptions,
        lang: Lang,
    ) -> String {
        node_comment(&self.tree, node_id, opts, lang)
    }

    pub fn write_sgf(
        &mut self,
        path: &std::path::Path,
        opts: &SgfSaveOptions,
    ) -> Result<(), CoreError> {
        // refresh root player info (upstream does this in save; skipped for
        // external games so their original player names survive)
        if !self.external_game {
            let root = self.tree.root;
            let (b_name, w_name, b_rank, w_rank) = {
                let b = self.player_info(crate::types::Color::Black);
                let w = self.player_info(crate::types::Color::White);
                (
                    b.name.clone(),
                    w.name.clone(),
                    b.sgf_rank.clone(),
                    w.sgf_rank.clone(),
                )
            };
            if !b_name.is_empty() {
                self.tree.node_mut(root).set_property("PB", b_name);
            }
            if !w_name.is_empty() {
                self.tree.node_mut(root).set_property("PW", w_name);
            }
            if let Some(rank) = b_rank {
                self.tree.node_mut(root).set_property("BR", rank);
            }
            if let Some(rank) = w_rank {
                self.tree.node_mut(root).set_property("WR", rank);
            }
            if let Some(end) = self
                .tree
                .node(self.current)
                .end_state
                .clone()
                .or_else(|| self.end_result_with_lang(crate::i18n::Lang::default()))
            {
                self.tree.node_mut(root).set_property("RE", end);
            }
        }
        let sgf = crate::sgf::serialize_sgf(&self.tree, opts);
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, sgf)?;
        self.sgf_filename = Some(path.to_path_buf());
        Ok(())
    }
}

/// Python-style banker's rounding (round half to even).
fn round_half_even(v: f64) -> f64 {
    let floor = v.floor();
    let diff = v - floor;
    if (diff - 0.5).abs() < 1e-9 {
        let even = floor / 2.0;
        if even.fract() == 0.0 {
            floor
        } else {
            floor + 1.0
        }
    } else {
        v.round()
    }
}
#[cfg(test)]
mod tests;
