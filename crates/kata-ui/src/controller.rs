//! UI-framework-agnostic application controller (owns game, config, engine, AI, overlays).
//!
//! This module has ZERO `cpui` imports: it is a pure state machine driven by
//! [`UserAction`] in and [`EngineEvent`] from the analysis engine, and is 100%
//! unit-testable headlessly (see `controller/tests.rs`).

use kata_ai::{AiMoveDecision, AiMovePlan, AiRegistry};
use kata_core::{
    AppMode, Config, Game, MistakeNavigation, Move, NodeId, PlayerType, SgfSaveOptions,
    tsumego_frame_nodes,
};
use kata_engine::{
    AnalysisEngine, EngineEvent, EngineStatus, PRIORITY_ALTERNATIVES, PRIORITY_DEFAULT,
    PRIORITY_EQUALIZE, PRIORITY_EXTRA_ANALYSIS, PRIORITY_GAME_ANALYSIS, PRIORITY_SWEEP,
    QueryOptions, create_engine,
};
use std::path::Path;
use std::sync::Arc;

use crate::actions::{ExtraAnalysisKind, NewGameParams, OverlayKind, UserAction};

/// Error report for the engine-recovery dialog.
#[derive(Debug, Clone)]
pub struct EngineRecovery {
    pub message: String,
    pub code: Option<String>,
    pub engine_type: String,
    pub allow_recovery: bool,
}

/// A pending "AI to move" query: when the analysis tagged with this id
/// completes, the AI strategy selects and plays a move.
#[derive(Debug, Clone)]
pub struct PendingAiQuery {
    pub request_id: u64,
    pub node: NodeId,
    pub player_color: kata_core::Color,
    pub strategy_key: String,
}

/// Per-player clock state (main time + byo-yomi), in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerClock {
    pub main_left: f64,
    pub byo_periods_left: u32,
    pub byo_left: f64,
}

/// Sound hint returned by [`AppController::tick_timers`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockSound {
    None,
    Countdown,
    Flagged,
}

impl PlayerClock {
    fn from_config(config: &Config, color: kata_core::Color) -> Self {
        let _ = color;
        Self {
            main_left: config.timer.main_time as f64 * 60.0,
            byo_periods_left: config.timer.byo_periods,
            byo_left: config.timer.byo_length as f64,
        }
    }
}

pub struct AppController {
    pub config: Config,
    pub game: Game,
    pub mode: AppMode,
    pub engine: Option<Arc<dyn AnalysisEngine>>,
    pub ai_registry: AiRegistry,
    pub pondering: bool,
    pub rotation: u8,
    pub status_message: String,
    // --- additive state below ---
    /// Bumped on any change that affects what the board (or its overlays) draws.
    pub board_rev: u64,
    pub engine_status: EngineStatus,
    pub queries_remaining: usize,
    /// Set when the engine died; the app opens the recovery dialog and clears it.
    pub engine_recovery: Option<EngineRecovery>,
    pub pending_ai_query: Option<PendingAiQuery>,
    /// Board intersection currently under the pointer (PV preview target).
    pub hover_coord: Option<kata_core::Coord>,
    /// PV being animated on the board (principal variation of the hovered move).
    pub animating_pv: Option<Vec<Move>>,
    pub pv_index: usize,
    /// Seconds accumulated towards the next PV animation step.
    pub pv_timer: f64,
    pub selecting_roi: bool,
    pub show_coords: bool,
    pub show_move_numbers: bool,
    pub clocks: [PlayerClock; 2],
    sink: Option<kata_engine::EngineEventSink>,
    ai_request_counter: u64,
}

impl AppController {
    pub fn new(config: Config) -> Self {
        let game = Game::new(
            config.game.board_size(),
            config.game.komi,
            config.game.ruleset(),
            config.game.handicap,
        );
        let show_move_numbers = config.trainer.show_move_numbers;
        let clocks = [
            PlayerClock::from_config(&config, kata_core::Color::Black),
            PlayerClock::from_config(&config, kata_core::Color::White),
        ];
        Self {
            game,
            mode: AppMode::Analyze,
            ai_registry: AiRegistry::with_builtin_strategies(),
            engine: None,
            pondering: false,
            rotation: 0,
            status_message: String::new(),
            board_rev: 1,
            engine_status: EngineStatus::Stopped,
            queries_remaining: 0,
            engine_recovery: None,
            pending_ai_query: None,
            hover_coord: None,
            animating_pv: None,
            pv_index: 0,
            pv_timer: 0.0,
            selecting_roi: false,
            show_coords: true,
            show_move_numbers,
            clocks,
            sink: None,
            ai_request_counter: 0,
            config,
        }
    }

    // ------------------------------------------------------------------
    // Engine plumbing
    // ------------------------------------------------------------------

    /// Wire the channel that engine events are pushed through (the CPUI `UiBus`).
    pub fn attach_engine_sink(&mut self, sink: kata_engine::EngineEventSink) {
        self.sink = Some(sink);
    }

    /// Lazily start the configured engine. Returns whether an engine is ready.
    pub fn ensure_engine(&mut self) -> bool {
        if self.engine.is_some() {
            return true;
        }
        let Some(sink) = self.sink.clone() else {
            return false;
        };
        match create_engine(&self.config.engine, sink) {
            Ok(engine) => {
                self.engine = Some(engine);
                self.engine_status = EngineStatus::Starting;
                true
            }
            Err(e) => {
                self.engine_recovery = Some(EngineRecovery {
                    message: e.to_string(),
                    code: None,
                    engine_type: self.config.engine.backend.clone(),
                    allow_recovery: true,
                });
                self.status_message = format!("引擎启动失败: {e}");
                false
            }
        }
    }

    /// Replace the engine (used by settings "Save & Restart" and by tests).
    pub fn install_engine(&mut self, engine: Arc<dyn AnalysisEngine>) {
        self.engine = Some(engine);
        self.engine_recovery = None;
        self.engine_status = EngineStatus::Ready;
    }

    pub fn take_engine_error(&mut self) -> Option<EngineRecovery> {
        self.engine_recovery.take()
    }

    fn next_ai_request_id(&mut self) -> u64 {
        self.ai_request_counter += 1;
        self.ai_request_counter
    }

    pub fn bump_board(&mut self) {
        self.board_rev = self.board_rev.wrapping_add(1);
    }

    fn set_status(&mut self, message: impl Into<String>) {
        self.status_message = message.into();
    }

    // ------------------------------------------------------------------
    // Analysis request helpers
    // ------------------------------------------------------------------

    fn base_options(&self, fast: bool) -> QueryOptions {
        let mut opts = QueryOptions::standard();
        opts.analyze_fast = fast;
        opts
    }

    /// Request an analysis of `node`. Returns false (with a status message)
    /// when no engine is available.
    pub fn request_node_analysis(&mut self, node: NodeId, opts: QueryOptions) -> bool {
        if !self.ensure_engine() {
            self.set_status("引擎未启动，无法分析");
            return false;
        }
        let engine = self.engine.clone().expect("engine ensured");
        match engine.request_analysis(&self.game.tree, node, opts, None) {
            Ok(_) => {
                self.queries_remaining = self.queries_remaining.saturating_add(1);
                true
            }
            Err(e) => {
                self.set_status(format!("分析请求失败: {e}"));
                false
            }
        }
    }

    /// Standard "analyze this position" query for one node.
    pub fn analyze_node(&mut self, node: NodeId, fast: bool, priority: i32) -> bool {
        let mut opts = self.base_options(fast);
        opts.priority = priority;
        opts.region_of_interest = self.game.region_of_interest;
        self.request_node_analysis(node, opts)
    }

    /// Analyze the current position (used after navigation / mode switches).
    pub fn analyze_current(&mut self, fast: bool) -> bool {
        let node = self.game.current;
        self.analyze_node(node, fast, PRIORITY_DEFAULT)
    }

    /// Analyze every node in the tree (used on SGF load and re-analyze).
    pub fn analyze_all_nodes(&mut self, fast: bool, even_if_present: bool) {
        let nodes = self.game.tree.nodes_in_tree();
        for node in nodes {
            if !even_if_present && self.game.tree.node(node).analysis.exists() {
                continue;
            }
            self.analyze_node(node, fast, PRIORITY_GAME_ANALYSIS);
        }
    }

    fn request_ponder(&mut self) -> bool {
        let node = self.game.current;
        let mut opts = self.base_options(false);
        opts.ponder = true;
        opts.priority = PRIORITY_EXTRA_ANALYSIS;
        opts.time_limit = false;
        opts.region_of_interest = self.game.region_of_interest;
        self.request_node_analysis(node, opts)
    }

    /// Re-analyze the current node with more visits ("Extra analysis").
    fn analyze_extra_visits(&mut self) {
        let node = self.game.current;
        let visits =
            self.game.tree.node(node).analysis_visits_requested + self.config.engine.max_visits;
        let mut opts = self.base_options(false);
        opts.visits = Some(visits);
        opts.priority = PRIORITY_EXTRA_ANALYSIS;
        opts.time_limit = false;
        opts.region_of_interest = self.game.region_of_interest;
        let visits_str = visits.to_string();
        if self.request_node_analysis(node, opts) {
            self.set_status(format!("追加分析: {visits_str} visits"));
        }
    }

    /// "Equalize": bring every analyzed candidate of the current node up to
    /// the same visit count by re-querying each move individually.
    fn analyze_equalize(&mut self) {
        let node = self.game.current;
        let analysis = &self.game.tree.node(node).analysis;
        if !analysis.is_complete() {
            self.set_status("请先等待当前分析完成");
            return;
        }
        let visits = analysis
            .moves
            .values()
            .map(|m| m.visits)
            .max()
            .unwrap_or(self.config.engine.fast_visits as u64);
        let targets: Vec<(String, u64)> = analysis
            .moves
            .values()
            .map(|m| (m.move_gtp.clone(), m.visits))
            .collect();
        for (gtp, current_visits) in targets {
            if current_visits >= visits {
                continue;
            }
            if let Ok(mv) = Move::from_gtp(&gtp, self.game.next_player()) {
                let mut opts = self.base_options(false);
                opts.visits = Some(visits as u32);
                opts.priority = PRIORITY_EQUALIZE;
                opts.time_limit = false;
                opts.next_move = Some(mv);
                self.request_node_analysis(node, opts);
            }
        }
        self.set_status(format!("均衡分析: {visits} visits"));
    }

    /// "Sweep": quickly analyze every plausible move from the current node.
    fn analyze_sweep(&mut self) {
        let node = self.game.current;
        let next = self.game.next_player();
        let size = self.game.tree.board_size;
        let occupied: Vec<kata_core::Coord> = self
            .game
            .board
            .stones()
            .into_iter()
            .filter_map(|m| m.coords)
            .collect();
        let policy = self.game.tree.node(node).analysis.policy.clone();
        let policy_grid = policy.as_ref().map(|p| kata_core::var_to_grid(p, size));
        let mut candidates: Vec<(f32, Move)> = Vec::new();
        for y in 0..size.y {
            for x in 0..size.x {
                let coord = kata_core::Coord::new(x, y);
                if occupied.contains(&coord) {
                    continue;
                }
                let prob = match policy_grid.as_ref() {
                    // With policy data only consider positive-policy points.
                    Some(grid) => {
                        let p = grid[y as usize][x as usize];
                        if p < 0.0 {
                            continue;
                        }
                        p
                    }
                    // Without policy data sweep every open intersection.
                    None => 0.0,
                };
                candidates.push((prob, Move::play(next, x, y)));
            }
        }
        candidates.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let visits = self.config.engine.fast_visits;
        for (_, mv) in candidates {
            let mut opts = self.base_options(false);
            opts.visits = Some(visits);
            opts.priority = PRIORITY_SWEEP;
            opts.time_limit = false;
            opts.next_move = Some(mv);
            self.request_node_analysis(node, opts);
        }
        self.set_status(format!("扫描分析: {visits} visits"));
    }

    /// "Find alternatives": re-analyze the position while avoiding known moves.
    fn analyze_alternatives(&mut self) {
        let node = self.game.current;
        let mut opts = self.base_options(false);
        opts.priority = PRIORITY_ALTERNATIVES;
        opts.time_limit = false;
        opts.find_alternatives = true;
        self.request_node_analysis(node, opts);
        self.set_status("寻找替代着法");
    }

    fn stop_all_analysis(&mut self) {
        self.pondering = false;
        if let Some(engine) = &self.engine {
            engine.stop_pondering();
            engine.terminate_node_queries(self.game.current);
        }
        self.set_status("已停止分析");
    }

    fn reset_current_analysis(&mut self) {
        let node = self.game.current;
        if let Some(engine) = &self.engine {
            engine.terminate_node_queries(node);
        }
        self.game.tree.node_mut(node).analysis.clear();
        self.analyze_node(node, false, PRIORITY_DEFAULT);
        self.set_status("已重置当前分析");
    }

    /// Re-analyze the whole game (optionally only mistakes / a move range).
    fn reanalyze_game(
        &mut self,
        visits: u32,
        mistakes_only: bool,
        move_range: Option<(usize, usize)>,
    ) {
        let nodes = self.game.tree.nodes_in_tree();
        let threshold = self.mistake_threshold();
        for node in nodes {
            let tree_node = self.game.tree.node(node);
            let depth = tree_node.depth;
            if let Some((start, end)) = &move_range {
                let d = depth.saturating_sub(1);
                if d < *start || d > *end {
                    continue;
                }
            }
            let mut max_loss = tree_node
                .primary_move()
                .and_then(|_| self.game.tree.points_lost(node))
                .unwrap_or(0.0);
            for &child in &tree_node.children {
                if let Some(loss) = self.game.tree.points_lost(child) {
                    max_loss = max_loss.max(loss);
                }
            }
            if mistakes_only && max_loss <= threshold {
                continue;
            }
            let mut opts = self.base_options(false);
            opts.visits = Some(visits);
            opts.priority = PRIORITY_GAME_ANALYSIS;
            opts.time_limit = false;
            opts.report_every = None;
            self.request_node_analysis(node, opts);
        }
        match move_range {
            Some((a, b)) => self.set_status(format!("区间分析 {a}-{b}: {visits} visits")),
            None => self.set_status(format!("整局分析: {visits} visits")),
        }
    }

    fn mistake_threshold(&self) -> f64 {
        self.config
            .trainer
            .eval_thresholds
            .iter()
            .rev()
            .nth(3)
            .copied()
            .unwrap_or(1.5)
    }

    // ------------------------------------------------------------------
    // AI move generation
    // ------------------------------------------------------------------

    /// Ask the current player's AI strategy for a move at `node`.
    pub fn request_ai_move(&mut self, node: NodeId) {
        let next = self.game.next_player();
        let info = self.game.player_info(next).clone();
        let strategy_key = info.strategy_key().to_string();
        let settings = self.config.ai.settings_for(&strategy_key);
        let mut rng = rand::thread_rng();
        match self
            .ai_registry
            .plan_move(&strategy_key, &self.game, node, &settings, &mut rng)
        {
            Ok(AiMovePlan::Ready(decision)) => {
                self.play_ai_decision(node, decision);
            }
            Ok(AiMovePlan::NeedQuery { opts, .. }) => {
                if !self.ensure_engine() {
                    self.set_status("引擎未启动，无法生成 AI 着法");
                    return;
                }
                let request_id = self.next_ai_request_id();
                let engine = self.engine.clone().expect("engine ensured");
                match engine.request_analysis(&self.game.tree, node, opts, Some(request_id)) {
                    Ok(_) => {
                        self.pending_ai_query = Some(PendingAiQuery {
                            request_id,
                            node,
                            player_color: next,
                            strategy_key,
                        });
                    }
                    Err(e) => self.set_status(format!("AI 分析请求失败: {e}")),
                }
            }
            Err(e) => self.set_status(format!("AI 策略错误: {e}")),
        }
    }

    fn play_ai_decision(&mut self, node: NodeId, decision: AiMoveDecision) {
        self.pending_ai_query = None;
        let child = if self.game.current == node {
            match self.game.play(decision.mv, false) {
                Ok(child) => Some(child),
                Err(e) => {
                    self.set_status(format!("AI 落子非法: {e}"));
                    None
                }
            }
        } else {
            Some(self.game.tree.play_child(node, decision.mv))
        };
        if let Some(child) = child {
            self.game.tree.node_mut(child).ai_thoughts = decision.thoughts;
            self.after_move_played(child);
        }
        self.maybe_trigger_ai_turn();
    }

    /// In Play mode, hand the turn to the AI when it is its move.
    pub fn maybe_trigger_ai_turn(&mut self) {
        if self.mode != AppMode::Play || self.pending_ai_query.is_some() {
            return;
        }
        let next = self.game.next_player();
        if self.game.player_info(next).is_ai() {
            self.request_ai_move(self.game.current);
        }
    }

    // ------------------------------------------------------------------
    // Shared post-move bookkeeping
    // ------------------------------------------------------------------

    fn after_move_played(&mut self, node: NodeId) {
        self.animating_pv = None;
        self.pv_index = 0;
        let fast = self.game.region_of_interest.is_some();
        self.analyze_node(node, fast, PRIORITY_DEFAULT);
        self.bump_board();
    }

    // ------------------------------------------------------------------
    // User actions
    // ------------------------------------------------------------------

    pub fn dispatch(&mut self, action: UserAction) {
        match action {
            UserAction::PlayIntersection(coord) => self.play_intersection(coord),
            UserAction::Pass => {
                let player = self.game.next_player();
                match self.game.play(Move::pass(player), false) {
                    Ok(node) => self.after_move_played(node),
                    Err(e) => self.set_status(format!("非法虚着: {e}")),
                }
                self.maybe_trigger_ai_turn();
            }
            UserAction::Resign => {
                let player = self.game.next_player();
                self.game.resign(player);
                self.set_status(format!("{} 方认输", player.as_str()));
                self.bump_board();
            }
            UserAction::Undo(n) => {
                self.animating_pv = None;
                self.game.undo(n);
                self.bump_board();
            }
            UserAction::Redo(n) => {
                self.animating_pv = None;
                self.game.redo(n);
                self.bump_board();
            }
            UserAction::UndoToBranch => {
                self.animating_pv = None;
                self.game.undo_to_branch();
                self.bump_board();
            }
            UserAction::UndoToMainBranch => {
                self.animating_pv = None;
                self.game.undo_to_main_branch();
                self.bump_board();
            }
            UserAction::JumpToNode(id) => {
                if let Err(e) = self.game.set_current_node(id) {
                    self.set_status(format!("无法跳转: {e}"));
                } else {
                    self.animating_pv = None;
                    self.bump_board();
                }
            }
            UserAction::PrevMistake => {
                self.animating_pv = None;
                let threshold = self.mistake_threshold();
                self.game
                    .find_mistake(MistakeNavigation::Previous, threshold);
                self.bump_board();
            }
            UserAction::NextMistake => {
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
                if let Some(parent) = self.game.tree.delete_branch(id) {
                    if self.game.current == id {
                        self.game.current = parent;
                    }
                }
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
            }
        }
    }

    fn play_intersection(&mut self, coord: kata_core::Coord) {
        let player = self.game.next_player();
        match self.game.play(Move::play(player, coord.x, coord.y), false) {
            Ok(node) => {
                self.after_move_played(node);
                self.maybe_trigger_ai_turn();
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
        self.start_game(game, None, AppMode::Play);
    }

    fn start_game(&mut self, game: Game, sgf_filename: Option<std::path::PathBuf>, mode: AppMode) {
        self.pondering = false;
        self.animating_pv = None;
        self.pv_index = 0;
        self.mode = mode;
        self.rotation = 0;
        self.hover_coord = None;
        self.pending_ai_query = None;
        self.game = game;
        self.game.sgf_filename = sgf_filename;
        if let Some(engine) = &self.engine {
            engine.on_new_game();
        }
        self.bump_board();
    }

    fn load_sgf_file(&mut self, path: &Path) -> Result<(), kata_core::CoreError> {
        let content = std::fs::read_to_string(path)?;
        let tree = kata_core::parse_sgf(&content)?;
        let game = Game::from_tree(tree, Some(path.to_path_buf()))?;
        self.start_game(game, Some(path.to_path_buf()), AppMode::Analyze);
        self.analyze_all_nodes(true, false);
        Ok(())
    }

    pub fn load_sgf_content(&mut self, content: &str) -> Result<(), kata_core::CoreError> {
        let tree = kata_core::parse_sgf(content)?;
        let game = Game::from_tree(tree, None)?;
        self.start_game(game, None, AppMode::Analyze);
        self.analyze_all_nodes(true, false);
        Ok(())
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
                        self.start_game(game, None, AppMode::Play);
                        self.set_status("死活题框架已生成，进入对弈模式");
                    }
                    Err(e) => self.set_status(format!("死活题框架失败: {e}")),
                }
            }
            Err(e) => self.set_status(format!("死活题框架失败: {e}")),
        }
    }

    fn update_engine_config(&mut self, config: kata_core::EngineConfig) {
        self.config.engine = config;
        if let Some(engine) = &self.engine {
            engine.shutdown();
        }
        self.engine = None;
        self.pondering = false;
        self.engine_status = EngineStatus::Stopped;
        if self.ensure_engine() {
            self.set_status("引擎配置已更新并重启");
            self.analyze_current(true);
        }
    }

    // ------------------------------------------------------------------
    // Engine events
    // ------------------------------------------------------------------

    pub fn handle_engine_event(&mut self, event: EngineEvent) {
        match event {
            EngineEvent::AnalysisResult {
                node_id,
                generation,
                response,
                partial,
                refine_move,
                region_of_interest,
                ai_request_id,
                ..
            } => self.on_analysis_result(
                node_id,
                generation,
                *response,
                partial,
                refine_move,
                region_of_interest,
                ai_request_id,
            ),
            EngineEvent::QueryError {
                message,
                ai_request_id,
                ..
            } => {
                if let Some(id) = ai_request_id {
                    if self
                        .pending_ai_query
                        .as_ref()
                        .is_some_and(|q| q.request_id == id)
                    {
                        self.pending_ai_query = None;
                    }
                }
                self.set_status(format!("分析错误: {message}"));
            }
            EngineEvent::StatusChanged { status, .. } => {
                self.engine_status = status;
            }
            EngineEvent::EngineError {
                message,
                code,
                engine_type,
                allow_recovery,
            } => {
                self.pondering = false;
                self.engine_status = EngineStatus::Error(message.clone());
                if allow_recovery && self.config.engine.allow_recovery {
                    self.engine_recovery = Some(EngineRecovery {
                        message,
                        code,
                        engine_type,
                        allow_recovery: true,
                    });
                } else {
                    self.set_status(format!("引擎错误: {message}"));
                }
            }
            EngineEvent::StderrLine(_) => {}
            EngineEvent::QueriesRemaining(n) => {
                self.queries_remaining = n;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn on_analysis_result(
        &mut self,
        node_id: NodeId,
        generation: u64,
        response: kata_core::AnalysisResponse,
        partial: bool,
        refine_move: Option<Move>,
        region_of_interest: Option<kata_core::RegionOfInterest>,
        ai_request_id: Option<u64>,
    ) {
        // Discard results from a previous game / terminated generation.
        if let Some(engine) = &self.engine
            && generation != engine.generation()
        {
            return;
        }
        let additional_moves = false;
        self.game.tree.set_analysis(
            node_id,
            &response,
            refine_move,
            additional_moves,
            region_of_interest,
            partial,
        );
        self.refresh_engine_counters();

        // Complete a pending AI move query.
        if let Some(id) = ai_request_id
            && let Some(pending) = self.pending_ai_query.clone()
            && pending.request_id == id
            && pending.node == node_id
            && !partial
        {
            let settings = self.config.ai.settings_for(&pending.strategy_key);
            let mut rng = rand::thread_rng();
            let analysis = self.game.tree.node(node_id).analysis.clone();
            match self.ai_registry.select_from_analysis(
                &pending.strategy_key,
                &self.game,
                node_id,
                &analysis,
                &settings,
                &mut rng,
            ) {
                Ok(decision) => {
                    self.play_ai_decision(node_id, decision);
                    self.bump_board();
                    return;
                }
                Err(e) => {
                    self.pending_ai_query = None;
                    self.set_status(format!("AI 选择着法失败: {e}"));
                }
            }
        }

        // Teaching auto-undo once the (complete) analysis of the played move is in.
        if !partial
            && self.mode == AppMode::Play
            && node_id == self.game.current
            && self.game.tree.node(node_id).primary_move().is_some()
        {
            let trainer = self.config.trainer.clone();
            if let Some(true) = self.game.analyze_undo(node_id, &trainer) {
                let mv = self.game.tree.node(node_id).primary_move();
                let label = mv.map(|m| m.to_gtp()).unwrap_or_default();
                self.set_status(format!("教学模式: 收回 {label}（失误过大）"));
                self.maybe_trigger_ai_turn();
            }
        }

        if node_id == self.game.current {
            self.bump_board();
            if self.pondering && self.queries_remaining == 0 {
                self.request_ponder();
            }
        }
    }

    fn refresh_engine_counters(&mut self) {
        if let Some(engine) = &self.engine {
            self.queries_remaining = engine.queries_remaining();
        } else {
            self.queries_remaining = self.queries_remaining.saturating_sub(1);
        }
    }

    // ------------------------------------------------------------------
    // Timers & PV animation
    // ------------------------------------------------------------------

    pub fn tick_timers(&mut self, dt: f64) -> ClockSound {
        // PV animation stepping.
        if self.animating_pv.is_some() {
            let per_step = (self.config.general.anim_pv_time
                / self.config.general.anim_pv_moves.max(1) as f64)
                .max(0.02);
            self.pv_timer = self.pv_timer + dt;
            while self.pv_timer >= per_step {
                self.pv_timer -= per_step;
                self.pv_step(true);
            }
        }
        if self.config.timer.main_time == 0 && self.config.timer.byo_periods == 0 {
            return ClockSound::None;
        }
        let player = self.game.next_player();
        let clock = &mut self.clocks[player.index()];
        let mut sound = ClockSound::None;
        if clock.main_left > 0.0 {
            clock.main_left = (clock.main_left - dt).max(0.0);
            if clock.main_left <= 10.0 && clock.main_left > 0.0 && clock.main_left.fract() < dt {
                sound = ClockSound::Countdown;
            } else if clock.main_left == 0.0 {
                sound = ClockSound::Flagged;
            }
        } else if clock.byo_periods_left > 0 {
            clock.byo_left -= dt;
            if clock.byo_left <= 0.0 {
                clock.byo_periods_left = clock.byo_periods_left.saturating_sub(1);
                clock.byo_left = self.config.timer.byo_length as f64;
                sound = ClockSound::Flagged;
            }
        }
        sound
    }

    pub fn set_hover_coord(&mut self, coord: Option<kata_core::Coord>) {
        if self.hover_coord != coord {
            self.hover_coord = coord;
            self.bump_board();
        }
    }

    /// Begin animating the principal variation of the candidate at `coord`.
    pub fn start_pv_animation(&mut self, pv: Vec<Move>) {
        self.animating_pv = (!pv.is_empty()).then_some(pv);
        self.pv_index = 0;
        self.pv_timer = 0.0;
        self.bump_board();
    }

    pub fn stop_pv_animation(&mut self) {
        if self.animating_pv.is_some() {
            self.animating_pv = None;
            self.pv_index = 0;
            self.bump_board();
        }
    }

    /// Step the animated PV forward or back.
    pub fn pv_step(&mut self, forward: bool) {
        let Some(pv) = &self.animating_pv else {
            return;
        };
        let len = pv.len();
        let next = if forward {
            (self.pv_index + 1).min(len.saturating_sub(1))
        } else {
            self.pv_index.saturating_sub(1)
        };
        if next != self.pv_index {
            self.pv_index = next;
            self.bump_board();
        }
    }

    // ------------------------------------------------------------------
    // Misc helpers for views
    // ------------------------------------------------------------------

    pub fn current_note(&self) -> String {
        self.game.tree.node(self.game.current).note.clone()
    }

    pub fn game_report(&self) -> kata_ai::GameReport {
        let thresholds = self.config.trainer.eval_thresholds.clone();
        kata_ai::generate_game_report(&self.game, &thresholds, None)
    }

    /// Estimated rank label of the given player (calculated or AI-configured).
    pub fn player_rank_label(&self, color: kata_core::Color) -> String {
        let info = self.game.player_info(color);
        let lang = self.config.general.parsed_lang();
        if let Some(rank) = info.calculated_rank {
            return kata_ai::format_rank_label(rank, lang);
        }
        if info.is_ai()
            && let Some(rank) = self
                .ai_registry
                .estimate_rank(&info.subtype, &self.config.ai.settings_for(&info.subtype))
        {
            return kata_ai::format_rank_label(rank, lang);
        }
        info.sgf_rank.clone().unwrap_or_else(|| "-".to_string())
    }
}

fn apply_player_info(
    game: &mut Game,
    color: kata_core::Color,
    player_type: PlayerType,
    subtype: &str,
) {
    let info = game.player_info_mut(color);
    info.player_type = player_type;
    info.subtype = subtype.to_string();
    info.calculated_rank = None;
}

#[cfg(test)]
mod tests;
