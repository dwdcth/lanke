//! UI-framework-agnostic application controller (owns game, config, engine, AI, overlays).
//!
//! This module has ZERO `cpui` imports: it is a pure state machine driven by
//! [`UserAction`] in and [`EngineEvent`] from the analysis engine, and is 100%
//! unit-testable headlessly (see `controller/tests.rs`).

use kata_ai::AiRegistry;
use kata_core::{AppMode, Config, Game, Move, NodeId, PRIORITY_DEFAULT, PlayerType};
use kata_engine::{AnalysisEngine, EngineStatus, create_engine};
use std::sync::Arc;

use crate::actions::UserAction;

mod actions;
mod analysis;
mod coach;
mod contribute;
mod dojo;
mod draft;
mod hint;
mod joseki;
mod ogs;
mod rating;
mod records;

pub use coach::{
    BatchAskDialogPrompt, BatchAskModalKind, BatchCoachState, CoachChunkUpdate,
    CoachControllerState, PendingCoachJob,
};
pub use dojo::{DojoControllerState, DojoPendingQuery, DojoQueryKind};
pub use hint::HintControllerState;
pub use joseki::JosekiControllerState;
pub use ogs::{OGS_LOCK_MESSAGE, OgsActiveGame, OgsControllerState};
pub use rating::{BattleCardSnapshot, RatingControllerState};
pub use records::RecordsControllerState;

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

/// One-shot stone/capture sound emitted after a move is played.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundEffect {
    Stone,
    Capture,
    /// "Move too fast" rejection (M10-04; upstream boing.wav, Wave 2 audio).
    Boing,
}

/// M2-19/M7-14: state of an in-progress "setup position" AI self-play run
/// (upstream `Game.selfplay(until_move, target_b_advantage)`, game.py:690-780).
#[derive(Debug, Clone)]
pub struct SetupPositionState {
    /// Node the setup started from (upstream `cn`).
    pub anchor: NodeId,
    pub anchor_depth: usize,
    /// Upstream reads `cn.score` directly: `analysis.score().unwrap_or(0.0)`
    /// when no analysis exists yet (game.py:732).
    pub anchor_score: f64,
    pub until_move: usize,
    pub target_b_advantage: f64,
    /// Node whose analysis we are currently waiting for.
    pub current: NodeId,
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
    /// Node waiting for complete standard analysis before an AI move runs.
    pub pending_ai_node: Option<NodeId>,
    pending_sounds: Vec<SoundEffect>,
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
    /// AI-vs-AI selfplay in progress (`L`): keep requesting moves until the
    /// game ends or `StopAnalysis`.
    pub selfplaying: bool,
    /// Where `persist_config` writes; `None` in tests (temp-dir isolation).
    config_path: Option<std::path::PathBuf>,
    // --- Wave 1 Track 1D additions ---
    /// M8-38: play clocks frozen while paused (`controls.timer.paused`).
    pub timer_paused: bool,
    /// Seconds consumed by the turn in progress (upstream
    /// `current_node.time_used`); reset by every played move, accumulated by
    /// `tick_timers` only while the clocks run.
    pub move_start_elapsed: f64,
    /// When the current turn started (`None` until the first move of a game —
    /// the minimal-use gate never blocks the very first move).
    turn_start: Option<std::time::Instant>,
    /// M6-19/M8-19: red-tint grid shown after a teaching auto-undo
    /// (badukpan.py:618-631), cleared by the next move / navigation.
    pub teaching_loss_grid: Option<Vec<f32>>,
    /// M2-19/M7-14: in-progress setup-position self-play run.
    pub setup_position: Option<SetupPositionState>,
    /// M5-52: KataGo contribute (distributed training) controller state.
    pub(crate) contribute: contribute::ContributeControllerState,
    /// M5-45: data dir backing the contribute engine (`~/.katrain` in
    /// production); tests inject a temp directory.
    pub contribute_data_dir: Option<std::path::PathBuf>,
    // --- Phase A (RapaceGo + Zen fusion) ---
    /// Most recently deleted branch token (undoable if `tree_gen` still matches).
    pub last_deleted_branch: Option<kata_core::BranchTrash>,
    /// Local RecordLibrary state (injectable `dir_override` for tests).
    pub records: RecordsControllerState,
    /// Coach (讲棋) facts, verdict, streaming text & diagnostics/update triggers.
    pub coach: CoachControllerState,
    /// Nodes queued by an explicit `reanalyze_game` request, allowed to overwrite
    /// higher-visit existing analyses once when their final result arrives.
    pub(crate) force_overwrite_nodes: std::collections::HashSet<NodeId>,
    // --- Phase B (Joseki + Dojo + 3-tier Progressive Hints) ---
    pub hint: HintControllerState,
    pub joseki: JosekiControllerState,
    pub dojo: DojoControllerState,
    /// Monotonic counter bumped on every engine install/start/teardown so
    /// Dojo/Joseki pending `QueryId` interceptors never collide across restarts.
    pub engine_instance_epoch: u64,
    // --- Phase C (Glicko-2 Rating, Campaigns, Battle Card, OGS Guard) ---
    pub rating: RatingControllerState,
    pub ogs: OgsControllerState,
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
            pending_ai_node: None,
            pending_sounds: Vec::new(),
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
            selfplaying: false,
            config_path: None,
            timer_paused: false,
            move_start_elapsed: 0.0,
            turn_start: None,
            teaching_loss_grid: None,
            setup_position: None,
            contribute: contribute::ContributeControllerState::default(),
            contribute_data_dir: None,
            last_deleted_branch: None,
            records: RecordsControllerState::default(),
            coach: CoachControllerState::default(),
            force_overwrite_nodes: std::collections::HashSet::new(),
            hint: HintControllerState::default(),
            joseki: JosekiControllerState::default(),
            dojo: DojoControllerState::default(),
            engine_instance_epoch: 0,
            rating: RatingControllerState::default(),
            ogs: OgsControllerState::default(),
            config,
        }
    }

    /// True when `visits` meets the configured convergence floor
    /// (`settled_visit_ratio * max_visits`, RapaceGo `evalSettled`).
    pub fn is_eval_settled(&self, visits: u64) -> bool {
        let ratio = self.config.engine.settled_visit_ratio.clamp(0.1, 1.0);
        let floor = ((self.config.engine.max_visits as f64) * ratio).ceil() as u64;
        visits >= floor.max(1)
    }

    /// Enable config persistence to `path` (called once by the app shell;
    /// tests keep it `None` so nothing ever writes outside temp dirs).
    pub fn set_config_path(&mut self, path: std::path::PathBuf) {
        self.config_path = Some(path);
    }

    /// Persist the config when a preferences/settings change happened.
    pub fn persist_config(&self) {
        let Some(path) = &self.config_path else {
            return;
        };
        let _ = self.config.save_to(path);
    }

    // ------------------------------------------------------------------
    // Engine plumbing
    // ------------------------------------------------------------------

    /// Wire the channel that engine events are pushed through (the CPUI `UiBus`).
    pub fn attach_engine_sink(&mut self, sink: kata_engine::EngineEventSink) {
        self.sink = Some(sink);
    }

    /// Lazily start the configured engine. Returns whether an engine is ready.
    /// Hard-blocked while an active OGS game is registered.
    pub fn ensure_engine(&mut self) -> bool {
        if self.is_ogs_analysis_blocked() {
            self.set_status(OGS_LOCK_MESSAGE);
            return false;
        }
        if self.engine.is_some() {
            return true;
        }
        let Some(sink) = self.sink.clone() else {
            return false;
        };
        match create_engine(&self.config.engine, sink) {
            Ok(engine) => {
                self.engine_instance_epoch = self.engine_instance_epoch.wrapping_add(1);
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
        self.engine_instance_epoch = self.engine_instance_epoch.wrapping_add(1);
        self.engine = Some(engine);
        self.engine_recovery = None;
        self.engine_status = EngineStatus::Ready;
    }

    pub fn take_engine_error(&mut self) -> Option<EngineRecovery> {
        self.engine_recovery.take()
    }

    pub fn take_pending_sounds(&mut self) -> Vec<SoundEffect> {
        std::mem::take(&mut self.pending_sounds)
    }

    pub(crate) fn push_sound(&mut self, effect: SoundEffect) {
        self.pending_sounds.push(effect);
    }

    pub(crate) fn clear_pending_ai(&mut self) {
        self.pending_ai_query = None;
        self.pending_ai_node = None;
    }

    fn next_ai_request_id(&mut self) -> u64 {
        self.ai_request_counter += 1;
        self.ai_request_counter
    }

    pub fn bump_board(&mut self) {
        self.board_rev = self.board_rev.wrapping_add(1);
    }

    pub(crate) fn set_status(&mut self, message: impl Into<String>) {
        self.status_message = message.into();
    }

    /// Public status setter for views (stone info on click, etc).
    pub fn set_status_pub(&mut self, message: impl Into<String>) {
        self.set_status(message);
    }

    // ------------------------------------------------------------------
    // Shared post-move bookkeeping
    // ------------------------------------------------------------------

    fn after_move_played(&mut self, node: NodeId) {
        self.animating_pv = None;
        self.pv_index = 0;
        // The opponent's turn starts now: reset the per-turn clock used by the
        // minimal-use gate (M10-04). AI turns are never gated, but the elapsed
        // counter still tracks whose turn is running.
        self.turn_start = Some(std::time::Instant::now());
        self.move_start_elapsed = 0.0;
        // M6-19: the teaching loss grid is only valid for the undo it was
        // computed from — any new move clears it (badukpan.py:618-631).
        self.teaching_loss_grid = None;
        // Byo-yomi clock resets for the player who just moved.
        if let Some(mover) = self.game.tree.node(node).primary_move().map(|m| m.player) {
            let clock = &mut self.clocks[mover.index()];
            if clock.main_left <= 0.0 {
                clock.byo_left = self.config.timer.byo_length as f64;
            }
        }
        let fast = self.game.region_of_interest.is_some();
        self.clear_progressive_hint();
        self.refresh_joseki();
        self.analyze_node(node, fast, PRIORITY_DEFAULT);
        self.bump_board();
    }
}

// ------------------------------------------------------------------
// Timers & PV animation
// ------------------------------------------------------------------

impl AppController {
    pub fn tick_timers(&mut self, dt: f64) -> ClockSound {
        // PV animation stepping: `anim_pv_time` is seconds PER MOVE (upstream
        // `anim_pv_time`), never divided by the PV length.
        if self.animating_pv.is_some() {
            let per_step = self.config.general.anim_pv_time.max(0.02);
            self.pv_timer += dt;
            while self.pv_timer >= per_step {
                self.pv_timer -= per_step;
                self.pv_step(true);
            }
        }
        // M9-48: while the timer is paused every clock (and the per-turn
        // elapsed counter feeding the minimal-use gate) stays frozen.
        if self.timer_paused {
            return ClockSound::None;
        }
        // Per-turn elapsed time (upstream `current_node.time_used`): runs
        // under the same conditions as the clocks, even when no clock is
        // configured, so `timer/minimal_use` works on its own.
        if self.mode == AppMode::Play
            && self.game.end_result().is_none()
            && !self.game.player_info(self.game.next_player()).is_ai()
            && self.turn_start.is_some()
        {
            self.move_start_elapsed += dt;
        }
        // Clocks only run in Play mode while a HUMAN is on the move and the
        // game has not ended (0% idle CPU in Analyze mode).
        let clocks_configured =
            self.config.timer.main_time > 0 || self.config.timer.byo_periods > 0;
        if !clocks_configured
            || self.mode != AppMode::Play
            || self.game.end_result().is_some()
            || self.game.player_info(self.game.next_player()).is_ai()
        {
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
            // Byo-yomi countdown beeps during the last 10 seconds.
            if clock.byo_left > 0.0 && clock.byo_left <= 10.0 && clock.byo_left.fract() < dt {
                sound = ClockSound::Countdown;
            }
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

    /// Reset both clocks from the current timer settings (used when timer
    /// settings are saved).
    pub fn reset_clocks(&mut self) {
        self.clocks = [
            PlayerClock::from_config(&self.config, kata_core::Color::Black),
            PlayerClock::from_config(&self.config, kata_core::Color::White),
        ];
    }

    pub(crate) fn after_board_change(&mut self) {
        self.clear_progressive_hint();
        self.refresh_joseki();
    }

    pub fn current_note(&self) -> String {
        self.game.tree.node(self.game.current).note.clone()
    }

    /// Human-readable info for clicking an existing stone (move number,
    /// player, coordinates) — shown in the status line instead of an
    /// "illegal move" error (P1-11).
    pub fn stone_info_status(&self, coord: kata_core::Coord) -> String {
        let path = self.game.tree.nodes_from_root(self.game.current);
        for (i, &nid) in path.iter().enumerate() {
            let Some(mv) = self.game.tree.node(nid).primary_move() else {
                continue;
            };
            if mv.coords == Some(coord) {
                let player = if mv.player == kata_core::Color::Black {
                    "黑"
                } else {
                    "白"
                };
                return format!("{player} 第 {i} 手 {}", mv.to_gtp());
            }
        }
        String::new()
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

pub(crate) fn apply_player_info(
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
#[cfg(test)]
mod tests_nav;
#[cfg(test)]
mod tests_phase_a;
#[cfg(test)]
mod tests_phase_b;
#[cfg(test)]
mod tests_phase_c;
#[cfg(test)]
mod tests_phase_d;
#[cfg(test)]
mod tests_track4;
#[cfg(test)]
mod tests_wave1;
#[cfg(test)]
mod tests_wave3;
