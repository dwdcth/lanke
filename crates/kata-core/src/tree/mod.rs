//! GameNode tree.
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372

use std::collections::BTreeMap;

use crate::analysis::{
    ANALYSIS_FORMAT_VERSION, AnalysisData, AnalysisResponse, CandidateMove, MoveInfo, RootInfo,
    decode_kt_analysis, var_to_grid,
};
use crate::types::{
    ADDITIONAL_MOVE_ORDER, BoardSize, Color, Coord, Move, RegionOfInterest, Ruleset,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub usize);

#[derive(Debug, Clone)]
pub struct GameNode {
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub properties: BTreeMap<String, Vec<String>>,
    pub moves: Vec<Move>,
    pub placements: Vec<Move>,
    pub clear_placements: Vec<Coord>,
    pub auto_undo: Option<bool>,
    pub played_mistake_sound: bool,
    pub ai_thoughts: String,
    pub note: String,
    pub move_number: usize,
    pub time_used: f64,
    pub undo_threshold: f64,
    pub end_state: Option<String>,
    pub shortcuts_to: Vec<(NodeId, NodeId)>,
    pub shortcut_from: Option<NodeId>,
    pub analysis_from_sgf: Option<Vec<String>>,
    pub analysis_visits_requested: u32,
    pub analysis: AnalysisData,
    pub depth: usize,
}

impl GameNode {
    pub fn new(id: NodeId, parent: Option<NodeId>, depth: usize) -> Self {
        Self {
            id,
            parent,
            children: Vec::new(),
            properties: BTreeMap::new(),
            moves: Vec::new(),
            placements: Vec::new(),
            clear_placements: Vec::new(),
            auto_undo: None,
            played_mistake_sound: false,
            ai_thoughts: String::new(),
            note: String::new(),
            move_number: 0,
            time_used: 0.0,
            // upstream game_node.py:51: random draw for fractional undo prompts
            undo_threshold: {
                // `gen` is a reserved keyword in edition 2024; uniform draw
                rand::Rng::gen_range(&mut rand::thread_rng(), 0.0..1.0)
            },
            end_state: None,
            shortcuts_to: Vec::new(),
            shortcut_from: None,
            analysis_from_sgf: None,
            analysis_visits_requested: 0,
            analysis: AnalysisData::default(),
            depth,
        }
    }

    pub fn primary_move(&self) -> Option<Move> {
        self.moves.first().copied()
    }

    pub fn is_root(&self) -> bool {
        self.parent.is_none()
    }

    pub fn is_pass(&self) -> bool {
        self.primary_move().is_some_and(Move::is_pass)
    }

    pub fn player(&self) -> Option<Color> {
        self.primary_move().map(|m| m.player)
    }

    pub fn get_property(&self, key: &str) -> Option<&str> {
        self.properties
            .get(key)
            .and_then(|v| v.first())
            .map(String::as_str)
    }

    pub fn set_property(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.properties.insert(key.into(), vec![value.into()]);
    }
}

#[derive(Debug, Clone)]
pub struct GameTree {
    pub nodes: Vec<GameNode>,
    pub root: NodeId,
    pub board_size: BoardSize,
    pub komi: f64,
    pub ruleset: Ruleset,
    pub initial_player: Color,
}

impl GameTree {
    pub fn new(board_size: BoardSize, komi: f64, ruleset: Ruleset) -> Self {
        let mut root = GameNode::new(NodeId(0), None, 0);
        root.set_property("GM", "1");
        root.set_property("FF", "4");
        // upstream stamps DT with the full game_id ("%Y-%m-%d %H %M %S",
        // game.py:60,87); the SGF-spec date form is written here instead
        root.set_property("DT", chrono::Local::now().format("%Y-%m-%d").to_string());
        root.set_property("SZ", board_size.to_sgf());
        root.set_property("KM", format!("{komi}"));
        root.set_property("RU", ruleset.as_canonical_str());
        Self {
            nodes: vec![root],
            root: NodeId(0),
            board_size,
            komi,
            ruleset,
            initial_player: Color::Black,
        }
    }

    pub fn node(&self, id: NodeId) -> &GameNode {
        &self.nodes[id.0]
    }

    pub fn node_mut(&mut self, id: NodeId) -> &mut GameNode {
        &mut self.nodes[id.0]
    }

    pub fn next_player(&self, id: NodeId) -> Color {
        let node = self.node(id);
        // explicit PL wins over everything (pysgf semantics) — tsumego frames
        // and handicap SGFs rely on it
        if let Some(pl) = node.get_property("PL").and_then(Color::from_str_code) {
            return pl;
        }
        if let Some(p) = node.player() {
            return p.opponent();
        }
        if node.is_root() {
            // handicap / AB-only games set initial_player at parse or via
            // place_handicap_stones; do not second-guess it here
            return self.initial_player;
        }
        node.parent
            .map_or(self.initial_player, |p| self.next_player(p))
    }

    pub fn nodes_from_root(&self, id: NodeId) -> Vec<NodeId> {
        let mut path = Vec::new();
        let mut cur = Some(id);
        while let Some(nid) = cur {
            path.push(nid);
            cur = self.node(nid).parent;
        }
        path.reverse();
        path
    }

    pub fn nodes_in_tree(&self) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack = vec![self.root];
        while let Some(nid) = stack.pop() {
            out.push(nid);
            for &ch in self.node(nid).children.iter().rev() {
                stack.push(ch);
            }
        }
        out
    }

    /// Nodes visited in preorder using [`Self::ordered_children`].
    pub fn preorder_nodes(&self) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack = vec![self.root];
        while let Some(nid) = stack.pop() {
            out.push(nid);
            for ch in self.ordered_children(nid).into_iter().rev() {
                stack.push(ch);
            }
        }
        out
    }

    pub fn ordered_children(&self, id: NodeId) -> Vec<NodeId> {
        let mut children = self.node(id).children.clone();
        if children.len() > 1 {
            children.sort_by_key(|&cid| match self.node(cid).auto_undo {
                Some(false) => 0u8,
                None => 1u8,
                Some(true) => 2u8,
            });
        }
        children
    }

    /// True when the root carries a non-handicap setup diagram (`AB` and `AW`
    /// without `HA >= 2`), such as a tsumego/tesuji SGF where jumping to the
    /// end of the main line would spoil the solution.
    pub fn is_setup_problem(&self) -> bool {
        let root = self.node(self.root);
        if root.placements.is_empty() {
            return false;
        }
        let handicap = root
            .get_property("HA")
            .and_then(|ha| ha.trim().parse::<u8>().ok())
            .unwrap_or(0);
        if handicap >= 2 {
            return false;
        }
        let has_black = root.placements.iter().any(|m| m.player == Color::Black);
        let has_white = root.placements.iter().any(|m| m.player == Color::White);
        has_black && has_white
    }

    /// Depth of the leaf reached from `start` by following the preferred
    /// (`ordered_children().first()`) branch.
    pub fn line_end_depth(&self, start: NodeId) -> usize {
        let mut node = start;
        while let Some(&first) = self.ordered_children(node).first() {
            node = first;
        }
        self.node(node).depth
    }

    pub fn play_child(&mut self, parent: NodeId, mv: Move) -> NodeId {
        for &cid in &self.node(parent).children {
            if self.node(cid).primary_move() == Some(mv) {
                return cid;
            }
        }
        let id = NodeId(self.nodes.len());
        let depth = self.node(parent).depth + 1;
        let mut child = GameNode::new(id, Some(parent), depth);
        child.moves.push(mv);
        // keep the SGF property in sync (upstream stores moves as properties)
        child.set_property(mv.player.as_str(), mv.to_sgf(self.board_size));
        self.nodes.push(child);
        self.nodes[parent.0].children.push(id);
        id
    }

    /// Faithful port of `GameNode.set_analysis` (`game_node.py:232-266`).
    #[allow(clippy::too_many_arguments)]
    pub fn set_analysis(
        &mut self,
        node_id: NodeId,
        response: &AnalysisResponse,
        refine_move: Option<Move>,
        additional_moves: bool,
        roi: Option<RegionOfInterest>,
        partial: bool,
    ) {
        let parent = self.node(node_id).parent;
        let primary = self.node(node_id).primary_move();
        let root_info = response.root_info.clone();
        match refine_move {
            Some(refine) => {
                let mut pv = vec![refine.to_gtp()];
                if let Some(first) = response.move_infos.first() {
                    pv.extend(first.pv.iter().cloned());
                }
                let info = match &root_info {
                    Some(r) => root_info_move(r, refine.to_gtp(), pv),
                    None => MoveInfo {
                        move_gtp: refine.to_gtp(),
                        order: ADDITIONAL_MOVE_ORDER,
                        pv,
                        ..MoveInfo::default()
                    },
                };
                self.node_mut(node_id).analysis.update_move_analysis(info);
            }
            None => {
                {
                    let node = self.node_mut(node_id);
                    if !additional_moves {
                        // normal update: old moves to end, new order matters
                        for m in node.analysis.moves.values_mut() {
                            m.order = ADDITIONAL_MOVE_ORDER;
                        }
                    }
                }
                let mut infos = response.move_infos.clone();
                if additional_moves {
                    for m in &mut infos {
                        m.order = ADDITIONAL_MOVE_ORDER; // old order matters, ignore new
                    }
                }
                {
                    let node = self.node_mut(node_id);
                    for info in infos {
                        node.analysis.update_move_analysis(info);
                    }
                    node.analysis.ownership = response.ownership.clone();
                    node.analysis.policy = response.policy.clone();
                    node.analysis.human_policy = response.human_policy.clone();
                }
                if !additional_moves && roi.is_none() {
                    // Do NOT fabricate an all-zero RootInfo when the response
                    // carried none (e.g. terminate acknowledgements).
                    let Some(mut rinfo) = root_info.clone() else {
                        return;
                    };
                    if let (Some(parent_id), Some(mv)) = (parent, primary) {
                        let mut pv = vec![mv.to_gtp()];
                        if let Some(first) = response.move_infos.first() {
                            pv.extend(first.pv.iter().cloned());
                        }
                        // build the parent's move entry BEFORE storing the pv
                        // on the root so the two never share a key
                        let info = root_info_move(&rinfo, mv.to_gtp(), pv.clone());
                        let pv_json: Vec<serde_json::Value> = pv
                            .iter()
                            .map(|s| serde_json::Value::String(s.clone()))
                            .collect();
                        // upstream mutates the shared rootInfo dict, so the
                        // stored root keeps the pv as well
                        rinfo
                            .extra
                            .insert("pv".to_string(), serde_json::Value::Array(pv_json));
                        self.node_mut(node_id).analysis.root = Some(rinfo);
                        // update analysis in parent for consistency
                        self.node_mut(parent_id).analysis.update_move_analysis(info);
                    } else {
                        self.node_mut(node_id).analysis.root = Some(rinfo);
                    }
                }
            }
        }
        let is_normal_query = refine_move.is_none() && !additional_moves;
        if is_normal_query && !partial {
            self.node_mut(node_id).analysis.completed = true;
        }
    }

    pub fn candidate_moves(&self, node_id: NodeId) -> Vec<CandidateMove> {
        let next = self.next_player(node_id);
        self.node(node_id)
            .analysis
            .candidate_moves(next, self.board_size)
    }

    /// Moves sorted from highest to lowest policy value, pass move last
    /// element of the flat policy array (port of `GameNode.policy_ranking`).
    pub fn policy_ranking(&self, node_id: NodeId) -> Option<Vec<(f32, Move)>> {
        let policy = self.node(node_id).analysis.policy.as_ref()?;
        let squares = self.board_size.len();
        if policy.len() != squares + 1 {
            return None;
        }
        let next = self.next_player(node_id);
        let grid = var_to_grid(policy, self.board_size);
        let mut moves: Vec<(f32, Move)> = Vec::with_capacity(squares + 1);
        for x in 0..self.board_size.x {
            for y in 0..self.board_size.y {
                moves.push((grid[y as usize][x as usize], Move::play(next, x, y)));
            }
        }
        moves.push((*policy.last()?, Move::pass(next)));
        moves.sort_by(|a, b| b.0.total_cmp(&a.0));
        Some(moves)
    }

    pub fn points_lost(&self, node_id: NodeId) -> Option<f64> {
        let node = self.node(node_id);
        let mv = node.primary_move()?;
        let parent_id = node.parent?;
        let parent_score = self.node(parent_id).analysis.score()?;
        let score = node.analysis.score()?;
        Some(mv.player.sign() * (parent_score - score))
    }

    pub fn parent_realized_points_lost(&self, node_id: NodeId) -> Option<f64> {
        let node = self.node(node_id);
        let mv = node.primary_move()?;
        let parent_id = node.parent?;
        let gp_id = self.node(parent_id).parent?;
        let gp_score = self.node(gp_id).analysis.score()?;
        let score = node.analysis.score()?;
        Some(mv.player.sign() * (score - gp_score))
    }

    /// Place handicap stones on the root node following pysgf
    /// `place_handicap_stones` (standard hoshi for any board size, square
    /// grid layout for >9 handicaps on square boards).
    pub fn place_handicap_stones(&mut self, handicap: u8) {
        let handicap_before = self.node(self.root).placements.len();
        let bx = self.board_size.x;
        let by = self.board_size.y;
        if bx.min(by) < 3 {
            return;
        }
        let mut near_x = if bx >= 13 { 3 } else { 2.min(bx - 1) };
        let near_y = if by >= 13 { 3 } else { 2.min(by - 1) };
        let mut far_x = bx - 1 - near_x;
        let far_y = by - 1 - near_y;
        let middle_x = bx / 2;
        let middle_y = by / 2;
        let n = handicap as usize;
        let stones: Vec<(u8, u8)> = if handicap > 9 && bx == by {
            let stones_per_row = ((handicap as f64).sqrt().ceil() as usize).max(1);
            let mut spacing = (far_x - near_x) as f64 / (stones_per_row - 1) as f64;
            if spacing < near_x as f64 {
                far_x += 1;
                near_x -= 1;
                spacing = (far_x - near_x) as f64 / (stones_per_row - 1) as f64;
            }
            let mut coords: Vec<u8> = (0..stones_per_row)
                .map(|i| (0.5 + near_x as f64 + i as f64 * spacing).floor() as u8)
                .collect();
            coords.sort_unstable();
            coords.dedup();
            let mut st: Vec<(u8, u8)> = coords
                .iter()
                .flat_map(|&x| coords.iter().map(move |&y| (x, y)))
                .collect();
            let cx = (bx as i32 - 1) as f64 / 2.0;
            let cy = (by as i32 - 1) as f64 / 2.0;
            st.sort_by(|&(x, y), &(x2, y2)| {
                let d1 = -((x as f64 - cx) * (x as f64 - cx) + (y as f64 - cy) * (y as f64 - cy));
                let d2 =
                    -((x2 as f64 - cx) * (x2 as f64 - cx) + (y2 as f64 - cy) * (y2 as f64 - cy));
                d1.partial_cmp(&d2).unwrap_or(std::cmp::Ordering::Equal)
            });
            st
        } else {
            let mut st = vec![
                (far_x, far_y),
                (near_x, near_y),
                (far_x, near_y),
                (near_x, far_y),
            ];
            if handicap % 2 == 1 {
                st.push((middle_x, middle_y));
            }
            st.extend([
                (near_x, middle_y),
                (far_x, middle_y),
                (middle_x, near_y),
                (middle_x, far_y),
            ]);
            st
        };
        let mut values: Vec<String> = Vec::new();
        for &(x, y) in stones.iter().take(n) {
            let sgf = Move::play(Color::Black, x, y).to_sgf(self.board_size);
            if !values.contains(&sgf) {
                values.push(sgf);
            }
        }
        let root = self.root;
        let board_size = self.board_size;
        if handicap >= 2 {
            self.node_mut(root).set_property("HA", handicap.to_string());
        }
        let placements: Vec<Move> = values
            .iter()
            .filter_map(|v| Move::from_sgf(v, board_size, Color::Black).ok())
            .collect();
        {
            let node = self.node_mut(root);
            node.properties.insert("AB".to_string(), values);
            node.placements = placements;
        }
        // >= 2 black handicap stones with no PL / AW / first-B-move: white
        // plays first (upstream sends initialPlayer "W" for handicap games)
        let root_node = self.node(self.root);
        let placed = root_node.placements.len() - handicap_before;
        let has_pl = root_node.get_property("PL").is_some();
        let has_aw = root_node
            .properties
            .get("AW")
            .is_some_and(|v| !v.is_empty());
        let first_child_is_black = root_node
            .children
            .first()
            .is_some_and(|&c| self.node(c).player() == Some(Color::Black));
        if placed >= 2 && !has_pl && !has_aw && !first_child_is_black {
            self.initial_player = Color::White;
        }
    }

    /// Collapse the branch between `from` and `to` into a shortcut
    /// (port of `GameNode.add_shortcut`).
    pub fn add_shortcut(&mut self, from: NodeId, to: NodeId) {
        let mut path = vec![to];
        while let Some(&last) = path.last()
            && last != from
        {
            match self.node(last).parent {
                Some(p) => path.push(p),
                None => break,
            }
        }
        if path.last() == Some(&from) && path.len() > 2 {
            let via = path[path.len() - 2];
            self.node_mut(from).shortcuts_to.push((to, via));
            self.node_mut(to).shortcut_from = Some(from);
        }
    }

    /// Remove the shortcut ending at `to`.
    pub fn remove_shortcut(&mut self, to: NodeId) {
        if let Some(from) = self.node(to).shortcut_from {
            self.node_mut(from).shortcuts_to.retain(|&(m, _)| m != to);
            self.node_mut(to).shortcut_from = None;
        }
    }

    /// Make the branch ending at `id` the main line by reordering children.
    pub fn make_mainline(&mut self, id: NodeId) {
        let path = self.nodes_from_root(id);
        for window in path.windows(2) {
            let (ancestor, child) = (window[0], window[1]);
            let children = &mut self.node_mut(ancestor).children;
            if let Some(pos) = children.iter().position(|&c| c == child) {
                children.remove(pos);
                children.insert(0, child);
            }
        }
    }

    /// The subtree [`GameTree::delete_branch`] would remove for `id`, as
    /// `(subtree, detach, parent)`: `detach` is the node actually unlinked
    /// (the shortcut `via` node when `id` is a shortcut target), `parent` is
    /// where the current node should move to. Read-only, shared with
    /// `Game::delete_branch` so both judge "is current inside the deleted
    /// subtree" identically.
    pub fn delete_branch_plan(&self, id: NodeId) -> Option<(Vec<NodeId>, NodeId, NodeId)> {
        if id == self.root || id.0 >= self.nodes.len() {
            return None;
        }
        // upstream: `parent = selected_node.shortcut_from`, `via` looked up
        // in `parent.shortcuts_to`, shortcut removed, then via unlinked
        let (detach, parent) = if let Some(from) = self.node(id).shortcut_from {
            let via = self
                .node(from)
                .shortcuts_to
                .iter()
                .find(|&&(m, _)| m == id)
                .map(|&(_, v)| v);
            match via {
                // the via node's subtree contains the target, so removing it
                // removes the entire collapsed branch
                Some(via) => (via, from),
                // inconsistent shortcut (unreachable via add_shortcut):
                // fall back to plain parent removal
                None => (id, self.node(id).parent?),
            }
        } else {
            (id, self.node(id).parent?)
        };
        let mut subtree = vec![detach];
        let mut i = 0;
        while i < subtree.len() {
            let n = subtree[i];
            i += 1;
            subtree.extend(self.node(n).children.iter().copied());
        }
        Some((subtree, detach, parent))
    }

    /// Delete the node and its subtree; returns the parent node id.
    ///
    /// Shortcut targets are special-cased exactly like upstream
    /// `MoveTree.delete_selected_node` (movetree.py:73-86): the whole
    /// collapsed path disappears by unlinking the shortcut's `via` node from
    /// the shortcut source instead of cutting at the target's real parent.
    pub fn delete_branch(&mut self, id: NodeId) -> Option<NodeId> {
        let (subtree, detach, parent) = self.delete_branch_plan(id)?;
        // shortcut targets: drop the shortcut before unlinking the via node
        // (no-op for plain nodes; `remove_shortcut` re-reads shortcut_from)
        if self.node(id).shortcut_from.is_some() {
            self.remove_shortcut(id);
        }
        self.node_mut(parent).children.retain(|&c| c != detach);
        // clean up shortcuts touched by the delete: nodes inside the removed
        // subtree lose their back-reference, and every surviving shortcut
        // whose target (`m`) or via node fell inside it is dropped so it can
        // never resurrect a dead branch
        let subtree_set: std::collections::HashSet<NodeId> = subtree.iter().copied().collect();
        for ix in 0..self.nodes.len() {
            let nid = NodeId(ix);
            if subtree_set.contains(&nid) {
                self.node_mut(nid).shortcut_from = None;
            } else {
                self.node_mut(nid)
                    .shortcuts_to
                    .retain(|&(m, v)| !subtree_set.contains(&m) && !subtree_set.contains(&v));
            }
        }
        Some(parent)
    }

    /// Keep only the branch running from the root to `id` (port of
    /// `MoveTree.prune_branch`, movetree.py:88-96: every ancestor's children
    /// collapse to just the path child). Returns false for the root or nodes
    /// that do not exist.
    pub fn prune_branch(&mut self, node_id: NodeId) -> bool {
        if node_id == self.root || node_id.0 >= self.nodes.len() {
            return false;
        }
        if self.node(node_id).parent.is_none() {
            return false;
        }
        let path = self.nodes_from_root(node_id);
        // the path must be really reachable through children edges: a node
        // with a stale parent pointer (dangling after earlier surgery) must
        // not trick the collapse into emptying some ancestor's children
        if !path
            .windows(2)
            .all(|w| self.node(w[0]).children.contains(&w[1]))
        {
            return false;
        }
        // collect every detached child first, then collapse each ancestor's
        // children list to the path child
        let mut pruned: std::collections::HashSet<NodeId> = std::collections::HashSet::new();
        for window in path.windows(2) {
            let (ancestor, child) = (window[0], window[1]);
            let node = self.node_mut(ancestor);
            for &c in node.children.iter() {
                if c != child {
                    pruned.insert(c);
                }
            }
            node.children.retain(|&c| c == child);
        }
        // detached subtree roots lose their parent pointer so they cannot be
        // walked back into the tree through `nodes_from_root`
        for &detached in &pruned {
            self.node_mut(detached).parent = None;
        }
        // expand to the full detached subtrees
        let mut stack: Vec<NodeId> = pruned.iter().copied().collect();
        while let Some(n) = stack.pop() {
            for &c in self.node(n).children.iter() {
                if pruned.insert(c) {
                    stack.push(c);
                }
            }
        }
        // shortcuts must not resurrect pruned branches on redo: drop every
        // shortcut whose target or via node was pruned and clear the
        // back-references on the pruned side
        for ix in 0..self.nodes.len() {
            let nid = NodeId(ix);
            if pruned.contains(&nid) {
                self.node_mut(nid).shortcut_from = None;
            } else {
                self.node_mut(nid)
                    .shortcuts_to
                    .retain(|&(m, v)| !pruned.contains(&m) && !pruned.contains(&v));
            }
        }
        true
    }

    /// Lazily decode `KT` analysis stored in the SGF (port of
    /// `GameNode.load_analysis`, including the `KTV` version check).
    pub fn load_sgf_analysis(&mut self, node_id: NodeId) -> bool {
        let Some(values) = self.node(node_id).analysis_from_sgf.clone() else {
            return false;
        };
        let version = self
            .node(self.root)
            .get_property("KTV")
            .unwrap_or(ANALYSIS_FORMAT_VERSION)
            .trim()
            .to_string();
        if version.as_str() > ANALYSIS_FORMAT_VERSION {
            return false;
        }
        match decode_kt_analysis(&values, self.board_size) {
            Ok(analysis) => {
                self.node_mut(node_id).analysis = analysis;
                true
            }
            Err(_) => false,
        }
    }

    /// `node` 是否在主线上（其根路径为主线前缀）。主线沿**原始**
    /// `children[0]` 链下行（与 report 的 mainline 定义一致，先于任何
    /// auto_undo 重排）。越界/不可达返回 false。
    pub fn is_prefix_of_mainline(&self, node: NodeId) -> bool {
        if node.0 >= self.nodes.len() {
            return false;
        }
        let mut cur = self.root;
        if cur == node {
            return true;
        }
        while let Some(&first) = self.node(cur).children.first() {
            if first == node {
                return true;
            }
            cur = first;
        }
        false
    }

    /// 沿 `node` 的根路径自上而下找第一个不在主线上的节点，返回其深度
    /// （距根的步数）；`node` 全程在主线上返回 `None`。越界、父指针
    /// 悬空（跳出节点表）、不在根下或父指针不构成真实子边（不可达）都
    /// 返回 `None`。
    pub fn mainline_divergence_at(&self, node: NodeId) -> Option<usize> {
        if node.0 >= self.nodes.len() {
            return None;
        }
        // 逐段向上收集根路径：悬空的 parent 直接判不可达（不索引越界）
        let mut path = vec![node];
        let mut cur = node;
        while let Some(parent) = self.node(cur).parent {
            if parent.0 >= self.nodes.len() {
                return None;
            }
            path.push(parent);
            cur = parent;
        }
        path.reverse();
        if path.first() != Some(&self.root) {
            return None;
        }
        if !path
            .windows(2)
            .all(|w| self.node(w[0]).children.contains(&w[1]))
        {
            return None;
        }
        let mut main_cur = self.root;
        for (depth, &nid) in path.iter().enumerate().skip(1) {
            match self.node(main_cur).children.first() {
                Some(&first) if first == nid => main_cur = first,
                _ => return Some(depth),
            }
        }
        None
    }
}

/// 可恢复的分支删除快照（`Game::delete_branch_undoable` 的产出，
/// `Game::restore_branch` 的输入）。`tree_gen` 是删除前的树代号；
/// 恢复要求当前树代号恰为 `tree_gen + 1`（中间发生过任何其他结构性
/// 变更或换了 `Game` 实例都会拒绝）。
#[derive(Debug, Clone)]
pub struct BranchTrash {
    pub tree_gen: u64,
    pub tree_snapshot: GameTree,
    pub parent: NodeId,
    /// 删除时 `detach` 节点在 `parent.children` 里的原下标。
    pub child_index: usize,
    pub branch_root: NodeId,
    pub current_before: NodeId,
}

/// 主线签名的 FNV-1a 哈希辅助。
fn fnv1a_feed(state: &mut u64, bytes: &[u8]) {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    if *state == 0 {
        *state = FNV_OFFSET;
    }
    for &b in bytes {
        *state ^= u64::from(b);
        *state = state.wrapping_mul(FNV_PRIME);
    }
}

/// 主线的稳定签名：FNV-1a 64 位，输入 = (board_size.x, board_size.y) 加
/// 主线（root 沿**原始 `children[0]`** 链，与 report.rs 的 mainline 定义
/// 一致）每手的 (player 字节, x, y)，pass 用 (255, 255)。输出 16 位
/// 零填充小写 hex；同树稳定，变一手即变。
pub fn mainline_sig(tree: &GameTree) -> String {
    let mut hash: u64 = 0;
    fnv1a_feed(&mut hash, &[tree.board_size.x, tree.board_size.y]);
    let mut cur = tree.root;
    loop {
        for mv in &tree.node(cur).moves {
            let player_byte = match mv.player {
                Color::Black => b'B',
                Color::White => b'W',
            };
            match mv.coords {
                Some(c) => fnv1a_feed(&mut hash, &[player_byte, c.x, c.y]),
                None => fnv1a_feed(&mut hash, &[player_byte, 255, 255]),
            }
        }
        match tree.node(cur).children.first() {
            Some(&next) => cur = next,
            None => break,
        }
    }
    format!("{hash:016x}")
}

/// Build the `MoveInfo` shape upstream creates with
/// `{"pv": pv, **analysis_json["rootInfo"]}`.
fn root_info_move(r: &RootInfo, move_gtp: String, pv: Vec<String>) -> MoveInfo {
    // Strip keys colliding with MoveInfo's named (camelCase) fields so the
    // serialized KT payload never carries duplicate JSON keys.
    const MOVE_INFO_KEYS: &[&str] = &[
        "move",
        "visits",
        "edgeVisits",
        "winrate",
        "scoreLead",
        "scoreMean",
        "scoreSelfplay",
        "scoreStdev",
        "prior",
        "humanPrior",
        "utility",
        "utilityLcb",
        "lcb",
        "order",
        "pv",
        "ownership",
        "isSymmetryOf",
    ];
    let extra = r
        .extra
        .iter()
        .filter(|(k, _)| !MOVE_INFO_KEYS.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    MoveInfo {
        move_gtp,
        visits: r.visits,
        winrate: r.winrate,
        score_lead: r.score_lead,
        score_selfplay: r.score_selfplay,
        score_stdev: r.score_stdev,
        utility: r.utility,
        order: ADDITIONAL_MOVE_ORDER,
        pv,
        extra,
        ..MoveInfo::default()
    }
}
#[cfg(test)]
mod tests;
