//! UI-framework-agnostic application controller (owns game, config, engine, AI, overlays).
//!
//! This module has ZERO `cpui` imports: it is a pure state machine driven by
//! [`UserAction`] in and [`EngineEvent`] from the analysis engine, and is 100%
//! unit-testable headlessly (see `controller/tests.rs`).

use kata_ai::AiRegistry;
use kata_core::{
    AppMode, Config, Game, MistakeNavigation, Move, NodeId, PRIORITY_DEFAULT, PlayerType,
    SgfSaveOptions, tsumego_frame_nodes,
};
use kata_engine::{AnalysisEngine, EngineStatus, create_engine};
use std::path::Path;
use std::sync::Arc;

use crate::actions::{ExtraAnalysisKind, NewGameParams, OverlayKind, UserAction};

mod analysis;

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
    /// Deferred-action queue (see `begin_deferred_frame`).
    defer_actions: bool,
    deferred_actions: Vec<UserAction>,
    /// Rolling analysis throughput estimate (visits per second) for the
    /// status bar, updated on every completed analysis.
    pub visits_per_second: Option<f64>,
    last_visits_snapshot: Option<(u64, std::time::Instant)>,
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
            defer_actions: false,
            deferred_actions: Vec::new(),
            visits_per_second: None,
            last_visits_snapshot: None,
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
                if let Some(parent) = self.game.tree.delete_branch(id)
                    && self.game.current == id
                {
                    self.game.current = parent;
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
    // Timers & PV animation
    // ------------------------------------------------------------------

    pub fn tick_timers(&mut self, dt: f64) -> ClockSound {
        // PV animation stepping.
        if self.animating_pv.is_some() {
            let per_step = (self.config.general.anim_pv_time
                / self.config.general.anim_pv_moves.max(1) as f64)
                .max(0.02);
            self.pv_timer += dt;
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
