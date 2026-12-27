use std::collections::BTreeMap;

use crate::analysis::{AnalysisData, AnalysisResponse, CandidateMove};
use crate::types::{BoardSize, Color, Coord, Move, RegionOfInterest, Ruleset};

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
            undo_threshold: 0.5,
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
        self.properties.get(key).and_then(|v| v.first()).map(String::as_str)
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
        if let Some(p) = node.player() {
            return p.opponent();
        }
        if let Some(pl) = node.get_property("PL").and_then(Color::from_str_code) {
            return pl;
        }
        if node.is_root() {
            if !node.placements.is_empty()
                && node.placements.iter().all(|m| m.player == Color::Black)
                && node.placements.len() >= 2
            {
                return Color::White;
            }
            return self.initial_player;
        }
        node.parent.map_or(self.initial_player, |p| self.next_player(p))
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

    pub fn ordered_children(&self, id: NodeId) -> Vec<NodeId> {
        let mut children = self.node(id).children.clone();
        children.sort_by_key(|&cid| match self.node(cid).auto_undo {
            Some(false) => 0u8,
            None => 1u8,
            Some(true) => 2u8,
        });
        children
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
        self.nodes.push(child);
        self.nodes[parent.0].children.push(id);
        id
    }

    pub fn set_analysis(
        &mut self,
        _node_id: NodeId,
        _response: &AnalysisResponse,
        _refine_move: Option<Move>,
        _additional_moves: bool,
        _roi: Option<RegionOfInterest>,
        _partial: bool,
    ) {
    }

    pub fn candidate_moves(&self, node_id: NodeId) -> Vec<CandidateMove> {
        let next = self.next_player(node_id);
        self.node(node_id).analysis.candidate_moves(next, self.board_size)
    }

    pub fn policy_ranking(&self, _node_id: NodeId) -> Option<Vec<(f32, Move)>> {
        None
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

    pub fn place_handicap_stones(&mut self, _handicap: u8) {}

    pub fn add_shortcut(&mut self, _from: NodeId, _to: NodeId) {}

    pub fn remove_shortcut(&mut self, _to: NodeId) {}

    pub fn make_mainline(&mut self, _id: NodeId) {}

    pub fn delete_branch(&mut self, _id: NodeId) -> Option<NodeId> {
        None
    }
}
