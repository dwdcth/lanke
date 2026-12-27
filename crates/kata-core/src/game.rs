use std::path::PathBuf;

use crate::board::BoardState;
use crate::config::TrainerConfig;
use crate::error::CoreError;
use crate::sgf::SgfSaveOptions;
use crate::tree::{GameTree, NodeId};
use crate::types::{BoardSize, Color, Move, PlayerInfo, RegionOfInterest, Ruleset};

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
        Self {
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
            players: [PlayerInfo::human(Color::Black), PlayerInfo::human(Color::White)],
        }
    }

    pub fn from_tree(tree: GameTree, sgf_filename: Option<PathBuf>) -> Result<Self, CoreError> {
        let root = tree.root;
        let board = BoardState::new(tree.board_size);
        Ok(Self {
            tree,
            current: root,
            board,
            game_id: chrono::Local::now().format("%Y-%m-%d %H %M %S").to_string(),
            sgf_filename,
            insert_mode: false,
            insert_after: None,
            region_of_interest: None,
            external_game: true,
            main_time_used: 0.0,
            players: [PlayerInfo::human(Color::Black), PlayerInfo::human(Color::White)],
        })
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
        self.current = child;
        Ok(child)
    }

    pub fn set_current_node(&mut self, id: NodeId) -> Result<(), CoreError> {
        self.current = id;
        Ok(())
    }

    pub fn undo(&mut self, _n_times: usize) {}

    pub fn redo(&mut self, _n_times: usize) {}

    pub fn undo_to_branch(&mut self) {}

    pub fn undo_to_main_branch(&mut self) {}

    pub fn find_mistake(&mut self, _dir: MistakeNavigation, _threshold: f64) -> bool {
        false
    }

    pub fn toggle_insert_mode(&mut self) -> Result<Option<usize>, CoreError> {
        Ok(None)
    }

    pub fn set_region_of_interest(&mut self, x1: u8, x2: u8, y1: u8, y2: u8) {
        self.region_of_interest = RegionOfInterest::normalized(x1, x2, y1, y2, self.tree.board_size);
    }

    pub fn manual_score(&self) -> Option<String> {
        None
    }

    pub fn end_result(&self) -> Option<String> {
        None
    }

    pub fn resign(&mut self, player: Color) {
        let winner = player.opponent();
        self.tree.node_mut(self.current).end_state = Some(format!("{}+R", winner.as_str()));
    }

    pub fn analyze_undo(&mut self, _node_id: NodeId, _trainer: &TrainerConfig) -> Option<bool> {
        None
    }

    pub fn format_comment(&self, _node_id: NodeId, _opts: GameCommentOptions) -> String {
        String::new()
    }

    pub fn write_sgf(&mut self, path: &std::path::Path, opts: &SgfSaveOptions) -> Result<(), CoreError> {
        let sgf = crate::sgf::serialize_sgf(&self.tree, opts);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, sgf)?;
        self.sgf_filename = Some(path.to_path_buf());
        Ok(())
    }
}
