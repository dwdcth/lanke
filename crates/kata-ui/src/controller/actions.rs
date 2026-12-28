//! The `UserAction` dispatch table: game / navigation / overlay / file and
//! settings intents, split out of `controller.rs` to keep both files focused
//! (child module of `controller`, so it reaches the controller's private
//! helpers).

use kata_core::{AppMode, Game, MistakeNavigation, Move, NodeId, SgfSaveOptions, tsumego_frame_nodes};

use crate::actions::{ExtraAnalysisKind, NewGameParams, OverlayKind, UserAction};
use crate::controller::{AppController, SoundEffect, apply_player_info};
use kata_engine::EngineStatus;
use std::path::Path;

impl AppController {
    // ------------------------------------------------------------------
    // User actions
    // ------------------------------------------------------------------

    /// While a UI frame is being laid out, dispatches are queued instead of
    /// executed (CPUI may re-run layout within a frame; running game logic in
    /// the middle of it risks double side effects). `KataApp::ui` drains the
    /// queue once the frame is complete.
    pub fn begin_deferred_frame(&mut self) {
        self.defer_actions = true;
    }

    /// Execute everything queued during the frame. Returns the action count.
    pub fn end_deferred_frame(&mut self) -> usize {
        self.defer_actions = false;
        let queued = std::mem::take(&mut self.deferred_actions);
        let n = queued.len();
        for action in queued {
            self.dispatch(action);
        }
        n
    }

    pub fn dispatch(&mut self, action: UserAction) {
        if self.defer_actions {
            self.deferred_actions.push(action);
            return;
        }
        match action {
            UserAction::PlayIntersection(coord) => self.play_intersection(coord),
            UserAction::Pass => {
                self.clear_pending_ai();
                let player = self.game.next_player();
                match self.game.play(Move::pass(player), false) {
                    Ok(node) => {
                        self.after_move_played(node);
                        // A taught human's AI opponent waits for the teaching
                        // verdict (see `on_analysis_result`).
                        if !self.game.player_info(player).is_being_taught() {
                            self.maybe_trigger_ai_turn();
                        }
                    }
                    Err(e) => self.set_status(format!("非法虚着: {e}")),
                }
            }
            UserAction::Resign => {
                self.clear_pending_ai();
                let player = self.game.next_player();
                self.game.resign(player);
                self.set_status(format!("{} 方认输", player.as_str()));
                self.bump_board();
            }
            UserAction::Undo(n) => {
                self.clear_pending_ai();
                self.animating_pv = None;
                self.game.undo(n);
                // Smart 2-ply undo in Play vs AI: land on the human's turn.
                self.undo_extra_ai_moves();
                self.bump_board();
            }
            UserAction::Redo(n) => {
                self.clear_pending_ai();
                self.animating_pv = None;
                self.game.redo(n);
                self.bump_board();
            }
            UserAction::SwitchBranch(dir) => {
                self.clear_pending_ai();
                self.animating_pv = None;
                self.switch_branch(dir);
                self.bump_board();
            }
            UserAction::ToggleCollapseBranch(id) => {
                self.toggle_collapse_branch(id);
                self.bump_board();
            }
            UserAction::SelfplayToEnd => {
                self.selfplay_to_end();
            }
            UserAction::StopAnalysis => {
                self.stop_all_analysis();
            }
            UserAction::UndoToBranch => {
                self.clear_pending_ai();
                self.animating_pv = None;
                self.game.undo_to_branch();
                self.bump_board();
            }
            UserAction::UndoToMainBranch => {
                self.clear_pending_ai();
                self.animating_pv = None;
                self.game.undo_to_main_branch();
                self.bump_board();
            }
            UserAction::JumpToNode(id) => {
                if let Err(e) = self.game.set_current_node(id) {
                    self.set_status(format!("无法跳转: {e}"));
                } else {
                    self.clear_pending_ai();
                    self.animating_pv = None;
                    self.bump_board();
                }
            }
            UserAction::PrevMistake => {
                self.clear_pending_ai();
                self.animating_pv = None;
                let threshold = self.mistake_threshold();
                self.game
                    .find_mistake(MistakeNavigation::Previous, threshold);
                self.bump_board();
            }
            UserAction::NextMistake => {
                self.clear_pending_ai();
                self.animating_pv = None;
                let threshold = self.mistake_threshold();
                self.game.find_mistake(MistakeNavigation::Next, threshold);
                self.bump_board();
            }
            UserAction::MakeMainline(id) => {
                self.game.tree.make_mainline(id);
                self.bump_board();
            }
            UserAction::DeleteBranch(id) => {
                // Deleting an ancestor of `current` would leave `current`
                // dangling: navigate to the deleted branch's parent first
                // (clean navigation), then drop the subtree and the stale
                // board snapshots with it.
                let current_in_branch = self
                    .game
                    .tree
                    .nodes_from_root(self.game.current)
                    .contains(&id);
                if current_in_branch
                    && let Some(parent) = self.game.tree.node(id).parent
                    && self.game.set_current_node(parent).is_err()
                {
                    self.set_status("无法删除当前所在分支");
                    return;
                }
                let _ = self.game.tree.delete_branch(id);
                self.game.invalidate_board_cache();
                self.bump_board();
            }
            UserAction::RequestAiMove => {
                self.request_ai_move(self.game.current);
            }
            UserAction::ToggleMode => self.toggle_mode(),
            UserAction::TogglePonder => {
                self.pondering = !self.pondering;
                if self.pondering {
                    self.ensure_engine();
                    self.request_ponder();
                } else if let Some(engine) = &self.engine {
                    engine.stop_pondering();
                }
                self.bump_board();
            }
            UserAction::AnalyzeExtra(kind) => self.analyze_extra(kind),
            UserAction::ReAnalyzeGame {
                visits,
                mistakes_only,
                move_range,
            } => self.reanalyze_game(visits, mistakes_only, move_range),
            UserAction::SelectRoi(roi) => {
                self.game.region_of_interest = roi;
                self.selecting_roi = false;
                self.set_status("");
                self.bump_board();
            }
            UserAction::ToggleInsertMode => {
                self.animating_pv = None;
                match self.game.toggle_insert_mode() {
                    Ok(copied) => {
                        if self.game.insert_mode {
                            self.set_status("进入插入模式");
                        } else if let Some(n) = copied {
                            self.set_status(format!("插入模式结束，复制 {n} 手"));
                        } else {
                            self.set_status("");
                        }
                        if self.mode != AppMode::Analyze {
                            self.mode = AppMode::Analyze;
                        }
                    }
                    Err(e) => self.set_status(format!("插入模式失败: {e}")),
                }
                self.bump_board();
            }
            UserAction::RotateBoard => {
                self.rotation = (self.rotation + 1) % 4;
                self.bump_board();
            }
            UserAction::ToggleOverlay(kind) => self.toggle_overlay(kind),
            UserAction::SetNote(note) => {
                let node = self.game.current;
                self.game.tree.node_mut(node).note = note;
            }
            UserAction::NewGame(params) => self.new_game(params),
            UserAction::LoadSgfFile(path) => {
                if let Err(e) = self.load_sgf_file(&path) {
                    self.set_status(format!("读取 SGF 失败: {e}"));
                }
            }
            UserAction::LoadSgfContent(content) => {
                if let Err(e) = self.load_sgf_content(&content) {
                    self.set_status(format!("解析 SGF 失败: {e}"));
                }
            }
            UserAction::SaveSgf(path) => {
                if let Err(e) = self.save_sgf(&path) {
                    self.set_status(format!("保存 SGF 失败: {e}"));
                }
            }
            UserAction::ApplyTsumegoFrame { ko, margin } => self.apply_tsumego_frame(ko, margin),
            UserAction::UpdateEngineConfig(config) => self.update_engine_config(config),
            UserAction::RestartEngine => {
                if let Some(engine) = &self.engine {
                    if let Err(e) = engine.restart() {
                        self.set_status(format!("引擎重启失败: {e}"));
                    } else {
                        self.set_status("引擎已重启");
                        self.analyze_current(true);
                    }
                } else {
                    self.ensure_engine();
                }
            }
            UserAction::UpdatePlayer {
                color,
                player_type,
                subtype,
            } => {
                let info = self.game.player_info_mut(color);
                info.player_type = player_type;
                info.subtype = subtype;
                self.bump_board();
                self.maybe_trigger_ai_turn();
            }
            UserAction::ToggleDarkMode => {
                self.config.ui_state.dark_mode = !self.config.ui_state.dark_mode;
                self.persist_config();
            }
            UserAction::ToggleStoneSound => {
                self.config.general.stone_sound = !self.config.general.stone_sound;
                self.persist_config();
            }
        }
    }

    /// In Play vs AI, a single Undo should land on the human's turn: keep
    /// undoing while the node we arrived at was the AI's reply.
    fn undo_extra_ai_moves(&mut self) {
        if self.mode != AppMode::Play {
            return;
        }
        for _ in 0..2 {
            let cur = self.game.current;
            let Some(mv) = self.game.tree.node(cur).primary_move() else {
                break;
            };
            if mv.player != self.game.next_player() && self.game.player_info(mv.player).is_ai() {
                self.game.undo(1);
            } else {
                break;
            }
        }
    }

    /// Move between sibling branches at the same depth (upstream
    /// `MoveTree.switch_branch`, movetree.py:121-132).
    fn switch_branch(&mut self, dir: i32) {
        let cur = self.game.current;
        let depth = self.game.tree.node(cur).depth;
        if depth == 0 {
            return;
        }
        // DFS order = the move tree's visual order.
        let mut stack = vec![self.game.tree.root];
        let mut same_depth: Vec<NodeId> = Vec::new();
        while let Some(nid) = stack.pop() {
            if self.game.tree.node(nid).depth == depth {
                same_depth.push(nid);
            }
            for &cid in self.game.tree.ordered_children(nid).iter().rev() {
                stack.push(cid);
            }
        }
        let Some(index) = same_depth.iter().position(|&n| n == cur) else {
            return;
        };
        let new_index = index as i32 + dir;
        if new_index < 0 || new_index as usize >= same_depth.len() {
            return;
        }
        let target = same_depth[new_index as usize];
        if self.game.set_current_node(target).is_ok() {
            self.set_status("");
        }
    }

    /// Collapse / expand the branch leading to `id` into a shortcut (upstream
    /// `toggle_selected_node_collapse`, movetree.py:107-119).
    fn toggle_collapse_branch(&mut self, id: NodeId) {
        let tree = &mut self.game.tree;
        if tree.node(id).shortcut_from.is_some() {
            tree.remove_shortcut(id);
            return;
        }
        let Some(mut node) = tree.node(id).parent else {
            return;
        };
        // Walk up to the branching point (or root) that the shortcut folds.
        loop {
            let n = tree.node(node);
            if n.parent.is_none() || n.children.len() != 1 || n.shortcut_from.is_some() {
                break;
            }
            node = n.parent.expect("checked above");
        }
        tree.add_shortcut(node, id);
    }

    /// AI-vs-AI selfplay until the game ends (`L`).
    fn selfplay_to_end(&mut self) {
        self.selfplaying = true;
        if self.game.end_result().is_none() {
            self.request_ai_move(self.game.current);
        }
    }

    fn play_intersection(&mut self, coord: kata_core::Coord) {
        self.clear_pending_ai();
        let player = self.game.next_player();
        let before_prisoners = self.game.board.prisoners_black + self.game.board.prisoners_white;
        match self.game.play(Move::play(player, coord.x, coord.y), false) {
            Ok(node) => {
                let after_prisoners =
                    self.game.board.prisoners_black + self.game.board.prisoners_white;
                self.push_sound(if after_prisoners > before_prisoners {
                    SoundEffect::Capture
                } else {
                    SoundEffect::Stone
                });
                self.after_move_played(node);
                // P0-6: a taught human's move must survive the auto-undo
                // verdict before the AI opponent takes its turn.
                if !self.game.player_info(player).is_being_taught() {
                    self.maybe_trigger_ai_turn();
                }
            }
            Err(e) => self.set_status(format!("非法落子: {e}")),
        }
    }

    fn toggle_mode(&mut self) {
        self.mode = match self.mode {
            AppMode::Play => AppMode::Analyze,
            AppMode::Analyze => AppMode::Play,
        };
        match self.mode {
            AppMode::Analyze => {
                self.analyze_current(false);
                if self.pondering {
                    self.request_ponder();
                }
            }
            AppMode::Play => {
                self.pondering = false;
                if let Some(engine) = &self.engine {
                    engine.stop_pondering();
                }
            }
        }
        self.bump_board();
        self.maybe_trigger_ai_turn();
    }

    fn analyze_extra(&mut self, kind: ExtraAnalysisKind) {
        match kind {
            ExtraAnalysisKind::Stop => self.stop_all_analysis(),
            ExtraAnalysisKind::ResetCurrent => self.reset_current_analysis(),
            ExtraAnalysisKind::Extra => self.analyze_extra_visits(),
            ExtraAnalysisKind::Equalize => self.analyze_equalize(),
            ExtraAnalysisKind::Sweep => self.analyze_sweep(),
            ExtraAnalysisKind::Alternative => self.analyze_alternatives(),
        }
        self.bump_board();
    }

    fn toggle_overlay(&mut self, kind: OverlayKind) {
        let ui = &mut self.config.ui_state;
        let overlays = match self.mode {
            AppMode::Play => &mut ui.play_overlays,
            AppMode::Analyze => &mut ui.analyze_overlays,
        };
        match kind {
            OverlayKind::Children => overlays.show_children = !overlays.show_children,
            OverlayKind::Eval => overlays.eval = !overlays.eval,
            OverlayKind::Hints => overlays.hints = !overlays.hints,
            OverlayKind::Policy => overlays.policy = !overlays.policy,
            OverlayKind::Ownership => overlays.ownership = !overlays.ownership,
            OverlayKind::Coordinates => self.show_coords = !self.show_coords,
            OverlayKind::MoveNumbers => self.show_move_numbers = !self.show_move_numbers,
        }
        // Saved overlay toggles must survive a restart (P0-9).
        self.persist_config();
        self.bump_board();
    }

    fn new_game(&mut self, params: NewGameParams) {
        self.config.game.size = params.board_size.to_sgf();
        self.config.game.komi = params.komi;
        self.config.game.handicap = params.handicap;
        self.config.game.rules = params.ruleset.as_canonical_str();
        let mut game = Game::new(
            params.board_size,
            params.komi,
            params.ruleset,
            params.handicap,
        );
        apply_player_info(
            &mut game,
            kata_core::Color::Black,
            params.black_type,
            &params.black_subtype,
        );
        apply_player_info(
            &mut game,
            kata_core::Color::White,
            params.white_type,
            &params.white_subtype,
        );
        self.persist_config();
        self.start_game(game, None, AppMode::Play);
        self.maybe_trigger_ai_turn();
    }

    fn start_game(&mut self, game: Game, sgf_filename: Option<std::path::PathBuf>, mode: AppMode) {
        self.pondering = false;
        self.animating_pv = None;
        self.pv_index = 0;
        self.mode = mode;
        self.rotation = 0;
        self.hover_coord = None;
        self.clear_pending_ai();
        self.game = game;
        self.game.sgf_filename = sgf_filename;
        if let Some(engine) = &self.engine {
            engine.on_new_game();
        }
        self.bump_board();
    }

    pub fn load_sgf_file(&mut self, path: &Path) -> Result<(), kata_core::CoreError> {
        let content = std::fs::read_to_string(path)?;
        let tree = kata_core::parse_sgf(&content)?;
        let game = Game::from_tree(tree, Some(path.to_path_buf()))?;
        self.start_game(game, Some(path.to_path_buf()), AppMode::Analyze);
        self.after_sgf_load();
        Ok(())
    }

    pub fn load_sgf_content(&mut self, content: &str) -> Result<(), kata_core::CoreError> {
        let tree = kata_core::parse_sgf(content)?;
        let game = Game::from_tree(tree, None)?;
        self.start_game(game, None, AppMode::Analyze);
        self.after_sgf_load();
        Ok(())
    }

    /// Shared SGF post-load: decode stored `KT` analysis payloads, restore the
    /// root player metadata (`PB`/`PW`/`BR`/`WR`), honor `load_sgf_rewind`,
    /// then queue whole-game analysis for anything still missing.
    fn after_sgf_load(&mut self) {
        // 1. Decode embedded analysis (KT properties) node by node.
        for node in self.game.tree.nodes_in_tree() {
            self.game.tree.load_sgf_analysis(node);
        }
        // 2. Root player names / ranks.
        let root = self.game.tree.root;
        let (pb, pw, br, wr) = {
            let node = self.game.tree.node(root);
            (
                node.get_property("PB").map(str::to_string),
                node.get_property("PW").map(str::to_string),
                node.get_property("BR").map(str::to_string),
                node.get_property("WR").map(str::to_string),
            )
        };
        for (color, name, rank) in [
            (kata_core::Color::Black, pb, br),
            (kata_core::Color::White, pw, wr),
        ] {
            let info = self.game.player_info_mut(color);
            if let Some(name) = name.filter(|n| !n.trim().is_empty()) {
                info.name = name;
            }
            if let Some(rank) = rank.filter(|r| !r.trim().is_empty()) {
                info.sgf_rank = Some(rank);
            }
        }
        // 3. Rewind to the start (upstream `load_sgf_rewind`, default on).
        if self.config.general.load_sgf_rewind {
            let root = self.game.tree.root;
            let _ = self.game.set_current_node(root);
        }
        // 4. Analyze everything the SGF did not carry.
        self.analyze_all_nodes(true, false);
    }

    pub fn save_sgf(&mut self, path: &Path) -> Result<(), kata_core::CoreError> {
        let opts = SgfSaveOptions {
            save_comments_player: [true, true],
            save_comments_class: self.config.trainer.save_feedback.clone(),
            eval_thresholds: self.config.trainer.eval_thresholds.clone(),
            save_analysis: self.config.trainer.save_analysis,
            save_marks: self.config.trainer.save_marks,
        };
        self.game.write_sgf(path, &opts)
    }

    /// Current game serialized as SGF text (for "copy SGF").
    pub fn sgf_string(&self) -> String {
        let opts = SgfSaveOptions {
            save_comments_player: [true, true],
            save_comments_class: self.config.trainer.save_feedback.clone(),
            eval_thresholds: self.config.trainer.eval_thresholds.clone(),
            save_analysis: self.config.trainer.save_analysis,
            save_marks: self.config.trainer.save_marks,
        };
        kata_core::serialize_sgf(&self.game.tree, &opts)
    }

    fn apply_tsumego_frame(&mut self, ko: bool, margin: i32) {
        match tsumego_frame_nodes(&self.game, ko, margin) {
            Ok(result) => {
                let analysis_region = result.analysis_region;
                let mut tree = kata_core::GameTree::new(
                    self.game.tree.board_size,
                    result.komi,
                    self.game.tree.ruleset.clone(),
                );
                {
                    let root = tree.root;
                    let root_node = tree.node_mut(root);
                    root_node.placements = result.placements.clone();
                    root_node.set_property("PL", result.next_player.as_str());
                }
                match Game::from_tree(tree, None) {
                    Ok(game) => {
                        // Keep the tree in analysis scope: enter Analyze mode
                        // with the ROI set from the framed region, then start
                        // a fresh analysis over it.
                        self.start_game(game, None, AppMode::Analyze);
                        self.game.region_of_interest = analysis_region;
                        self.analyze_current(false);
                        self.set_status("死活题框架已生成，进入分析模式（ROI 已限定）");
                    }
                    Err(e) => self.set_status(format!("死活题框架失败: {e}")),
                }
            }
            Err(e) => self.set_status(format!("死活题框架失败: {e}")),
        }
    }

    fn update_engine_config(&mut self, config: kata_core::EngineConfig) {
        self.config.engine = config;
        self.persist_config();
        if let Some(engine) = &self.engine {
            engine.shutdown();
        }
        self.engine = None;
        self.pondering = false;
        self.clear_pending_ai();
        self.engine_status = EngineStatus::Stopped;
        if self.ensure_engine() {
            self.set_status("引擎配置已更新并重启");
            self.analyze_current(true);
        }
    }

}
