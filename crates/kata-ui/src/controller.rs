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
mod assessment;
mod coach;
mod contribute;
mod dojo;
mod draft;
mod edit;
mod engine_log;
mod fox;
mod hint;
mod joseki;
pub use joseki::joseki_catalog_key;
mod ogs;
mod rating;
mod records;
mod replay;

pub use assessment::{AssessmentBoardItem, AssessmentControllerState, AssessmentScanState};
pub use coach::{
    BatchAskDialogPrompt, BatchAskModalKind, BatchCoachState, CoachChunkUpdate, CoachContextKind,
    CoachControllerState, PendingCoachJob,
};
pub use dojo::{
    DojoControllerState, DojoHintBranch, DojoHintBranchKind, DojoHintMode, DojoHintView,
    DojoPendingQuery, DojoQueryKind,
};
pub use edit::{EditControllerState, increment_edit_label};
pub use engine_log::{ENGINE_LOG_CAPACITY, EngineLogCategory, EngineLogEntry, EngineLogState};
pub use fox::{FoxControllerState, PendingFoxDownloadJob, PendingFoxSearchJob};
pub use hint::HintControllerState;
pub use joseki::JosekiControllerState;
pub use ogs::{OGS_LOCK_MESSAGE, OgsActiveGame, OgsControllerState};
pub use rating::{BattleCardSnapshot, RatingControllerState};
pub use replay::{
    GameCollectionState, GuessFeedbackKind, GuessSide, GuessState, ReplayState, SGF_BOOKMARK_PROP,
};
pub use records::{
    DbImportJobKind, DbLocationOpMode, PendingDbImportJob, PendingDbLocationJob, PendingDbSource,
    PendingTranslationJob, RecordsControllerState, is_cloud_sync_path,
};
pub(crate) use records::{finalize_l2_backfill_game, load_l2_backfill_game};

/// Classification of an engine failure or missing-setup report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EngineRecoveryKind {
    NotInstalled,
    ModelMissing,
    ConfigMissing,
    RemoteDisconnected,
    #[default]
    Crashed,
}

/// Error report for the engine-recovery dialog.
#[derive(Debug, Clone)]
pub struct EngineRecovery {
    pub kind: EngineRecoveryKind,
    pub message: String,
    pub code: Option<String>,
    pub engine_type: String,
    pub allow_recovery: bool,
}

/// Single top move summary returned by a secondary-engine cross-check run.
#[derive(Debug, Clone, PartialEq)]
pub struct CrossCheckMove {
    pub move_gtp: String,
    pub winrate: f64,
    pub score_lead: f64,
    pub visits: u64,
}

/// Snapshot queued for a one-shot background secondary-engine cross-check.
#[derive(Debug, Clone)]
pub struct PendingCrossCheckJob {
    pub epoch: u64,
    pub node_id: NodeId,
    pub profile_name: String,
    pub visits: u32,
    pub config: kata_core::EngineConfig,
    pub tree: kata_core::GameTree,
}

/// State of the lightweight dual-engine single-position cross-check.
#[derive(Debug, Clone, Default)]
pub struct CrossCheckState {
    pub running: bool,
    pub epoch: u64,
    pub node_id: Option<NodeId>,
    pub profile_name: String,
    pub visits: u32,
    pub winrate: Option<f64>,
    pub score_lead: Option<f64>,
    pub top_moves: Vec<CrossCheckMove>,
    pub error: Option<String>,
    pub pending_job: Option<PendingCrossCheckJob>,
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

/// UI-free toast tone mapped to UI toast tones by the app shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastTone {
    Info,
    Success,
    Warning,
    Danger,
}

/// UI-free notification queued by the controller for visible Toast display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControllerToast {
    pub key: Option<&'static str>,
    pub title: String,
    pub description: Option<String>,
    pub tone: ToastTone,
    pub duration_secs: Option<u64>,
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
    /// Bumped on board/tree changes excluding hover-only and PV-step frames,
    /// so hovering across intersections never rebuilds move trees or reports.
    pub tree_view_rev: u64,
    pub engine_status: EngineStatus,
    pub queries_remaining: usize,
    /// Set when the engine died; the app opens the recovery dialog and clears it.
    pub engine_recovery: Option<EngineRecovery>,
    /// Suppress repeated missing-engine/model popups during passive moves in a session;
    /// cleared on explicit AI/engine actions or successful engine startup.
    pub engine_missing_prompt_suppressed: bool,
    pub pending_ai_query: Option<PendingAiQuery>,
    /// Node waiting for complete standard analysis before an AI move runs.
    pub pending_ai_node: Option<NodeId>,
    pending_sounds: Vec<SoundEffect>,
    pub pending_toasts: Vec<ControllerToast>,
    /// Board intersection currently under the pointer (PV preview target).
    pub hover_coord: Option<kata_core::Coord>,
    /// PV being animated on the board (principal variation of the hovered move).
    pub animating_pv: Option<Vec<Move>>,
    pub pv_index: usize,
    /// Seconds accumulated towards the next PV animation step.
    pub pv_timer: f64,
    /// When true, the displayed PV stays pinned (hover moves off / timers stop advancing).
    pub pv_locked: bool,
    /// When true, zoom/crop the board to the active ROI or SGF `VW[]` view region.
    pub zoom_to_roi: bool,
    /// One-shot secondary-engine cross-check state (LizzieYzy lightweight double-engine).
    pub cross_check: CrossCheckState,
    /// Stage 2 auto-replay state.
    pub replay: ReplayState,
    /// Stage 2 guess-next-move ("猜棋打谱") state.
    pub guess: GuessState,
    /// Stage 3 visual training mode (one-color Go / blindfold).
    pub display_mode: crate::actions::BoardDisplayMode,
    /// Stage 3 multi-game SGF / DB library prev-next navigation list.
    pub collection: GameCollectionState,
    pub selecting_roi: bool,
    pub show_coords: bool,
    pub show_move_numbers: bool,
    pub move_number_mode: crate::actions::MoveNumberMode,
    pub clocks: [PlayerClock; 2],
    /// Deferred-action queue (see `begin_deferred_frame`).
    defer_actions: bool,
    deferred_actions: Vec<UserAction>,
    /// Rolling analysis throughput estimate (visits per second) for the
    /// status bar, updated on every completed analysis.
    pub visits_per_second: Option<f64>,
    last_visits_snapshot: Option<(u64, std::time::Instant)>,
    sink: Option<kata_engine::EngineEventSink>,
    epoch_sink: Option<std::sync::Arc<dyn Fn(u64, kata_engine::EngineEvent) + Send + Sync>>,
    ai_request_counter: u64,
    /// AI-vs-AI selfplay in progress (`L`): keep requesting moves until the
    /// game ends or `StopAnalysis`.
    pub selfplaying: bool,
    /// Where `persist_config` writes; `None` in tests (temp-dir isolation).
    config_path: Option<std::path::PathBuf>,
    // --- Wave 1 Track 1D additions ---
    /// M8-38: play clocks frozen while paused (`controls.timer.paused`).
    pub timer_paused: bool,
    /// True while any modal dialog or slide-out sheet is open (or requested).
    pub ui_modal_open: bool,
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
    /// M5-45: data dir backing the contribute engine (`~/.lanke` in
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
    /// Monotonic counter bumped whenever node analysis results or loaded KT
    /// payloads mutate the active tree (cache key for `annotate_game` memos).
    pub tree_analysis_rev: u64,
    // --- Phase C (Glicko-2 Rating, Campaigns, Battle Card, OGS Guard) ---
    pub rating: RatingControllerState,
    pub ogs: OgsControllerState,
    // --- Go Strength Assessment (Modes A / B / C) ---
    pub assessment: AssessmentControllerState,
    // --- Phase E (Edit Mode, Engine Log, FoxWQ Search/Download) ---
    pub edit: EditControllerState,
    pub engine_log: EngineLogState,
    pub fox: FoxControllerState,
    /// True once an automatic OpenCL -> bundled Eigen AVX2 fallback ran for the current engine config.
    pub(crate) eigen_fallback_attempted: bool,
    // --- JSON-driven Onboarding & Rich Tooltips ---
    pub onboarding: crate::onboarding::OnboardingState,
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
            tree_view_rev: 1,
            engine_status: EngineStatus::Stopped,
            queries_remaining: 0,
            engine_recovery: None,
            engine_missing_prompt_suppressed: false,
            pending_ai_query: None,
            pending_ai_node: None,
            pending_sounds: Vec::new(),
            pending_toasts: Vec::new(),
            hover_coord: None,
            animating_pv: None,
            pv_index: 0,
            pv_timer: 0.0,
            pv_locked: false,
            zoom_to_roi: false,
            cross_check: CrossCheckState::default(),
            replay: ReplayState::default(),
            guess: GuessState::default(),
            display_mode: crate::actions::BoardDisplayMode::Normal,
            collection: GameCollectionState::default(),
            selecting_roi: false,
            show_coords: true,
            show_move_numbers,
            move_number_mode: match config.ui_state.move_number_mode.as_str() {
                "last1" => crate::actions::MoveNumberMode::Last(1),
                "last5" => crate::actions::MoveNumberMode::Last(5),
                "last10" => crate::actions::MoveNumberMode::Last(10),
                "branch" => crate::actions::MoveNumberMode::FromBranch,
                _ => crate::actions::MoveNumberMode::All,
            },
            clocks,
            defer_actions: false,
            deferred_actions: Vec::new(),
            visits_per_second: None,
            last_visits_snapshot: None,
            sink: None,
            epoch_sink: None,
            ai_request_counter: 0,
            selfplaying: false,
            config_path: None,
            timer_paused: false,
            ui_modal_open: false,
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
            tree_analysis_rev: 0,
            rating: RatingControllerState::default(),
            ogs: OgsControllerState::default(),
            assessment: AssessmentControllerState::default(),
            edit: EditControllerState::default(),
            engine_log: EngineLogState::default(),
            fox: FoxControllerState::default(),
            eigen_fallback_attempted: false,
            onboarding: crate::onboarding::OnboardingState::default(),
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
        self.onboarding.override_path = path.parent().map(|d| d.join("onboarding.json"));
        if let Some((zh, en)) = self.onboarding.reload_guide() {
            self.set_status_bi(zh, en);
        }
        self.config_path = Some(path);
    }

    /// Start onboarding automatically on first launch or after JSON guide version bump,
    /// and enable one-time click-triggered contextual onboarding guides for the session.
    pub fn maybe_start_first_run_onboarding(&mut self) {
        self.onboarding.contextual_auto_enabled = true;
        if (!self.config.ui_state.onboarding_completed
            || self.config.ui_state.onboarding_version < self.onboarding.guide.version)
            && !self.onboarding.guide.steps.is_empty()
        {
            self.onboarding.start_global();
        }
    }

    /// Enable automatic click-triggered contextual onboarding guides.
    pub fn enable_contextual_onboarding(&mut self) {
        self.onboarding.contextual_auto_enabled = true;
    }

    /// True if the given contextual onboarding topic has already been shown/dismissed.
    pub fn has_seen_onboarding_topic(&self, topic: &str) -> bool {
        self.config
            .ui_state
            .onboarding_seen_topics
            .iter()
            .any(|t| t == topic)
    }

    /// Trigger a one-time contextual guide when the user clicks/opens a feature.
    /// Never interrupts an active global tour or another guide, and never repeats
    /// once completed or skipped.
    pub fn trigger_contextual_onboarding(&mut self, topic: &str) -> bool {
        if !self.onboarding.contextual_auto_enabled
            || self.onboarding.active
            || self.has_seen_onboarding_topic(topic)
        {
            return false;
        }
        if self.onboarding.start_contextual(topic) {
            self.bump_board();
            true
        } else {
            false
        }
    }

    pub(crate) fn complete_onboarding(&mut self, skipped: bool) {
        let mode = self.onboarding.mode.clone();
        let lang = self.config.general.parsed_lang();
        let ctx_label = match &mode {
            crate::onboarding::OnboardingMode::Contextual(topic) => self
                .onboarding
                .guide
                .contextual
                .get(topic)
                .and_then(|steps| steps.first())
                .map(|step| self.onboarding.guide.step_badge(step, lang).into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| topic.clone()),
            crate::onboarding::OnboardingMode::Global => String::new(),
        };
        self.onboarding.active = false;
        self.onboarding.mode = crate::onboarding::OnboardingMode::Global;
        self.onboarding.step_index = 0;

        match mode {
            crate::onboarding::OnboardingMode::Global => {
                self.config.ui_state.onboarding_completed = true;
                self.config.ui_state.onboarding_version = self.onboarding.guide.version;
                self.persist_config();
                if skipped {
                    self.set_status_bi(
                        "已跳过新手引导（可随时从「菜单 → 新手引导」重新打开）",
                        "Onboarding skipped (reopen anytime via Menu -> Onboarding Tour)",
                    );
                } else {
                    self.set_status_bi(
                        "新手引导已完成，祝你对局愉快！（可从「菜单 → 新手引导」随时重温）",
                        "Onboarding completed! (Reopen anytime via Menu -> Onboarding Tour)",
                    );
                }
            }
            crate::onboarding::OnboardingMode::Contextual(topic) => {
                if !self.has_seen_onboarding_topic(&topic) {
                    self.config.ui_state.onboarding_seen_topics.push(topic);
                    self.config.ui_state.onboarding_seen_topics.sort();
                    self.config.ui_state.onboarding_seen_topics.dedup();
                }
                self.persist_config();
                let msg = kata_core::i18n::tr_format(
                    lang,
                    "onboarding:ctx_done",
                    &[("topic", kata_core::i18n::FmtArg::Text(ctx_label))],
                );
                self.set_status(msg);
            }
        }
        self.bump_board();
    }

    pub(crate) fn reset_all_onboarding(&mut self) {
        self.onboarding.active = false;
        self.onboarding.mode = crate::onboarding::OnboardingMode::Global;
        self.onboarding.step_index = 0;
        self.config.ui_state.onboarding_completed = false;
        self.config.ui_state.onboarding_version = 0;
        self.config.ui_state.onboarding_seen_topics.clear();
        self.persist_config();
        let lang = self.config.general.parsed_lang();
        let msg = crate::i18n::tr_ui(lang, "onboarding:reset_done");
        self.set_status(msg.clone());
        self.push_toast(ControllerToast {
            key: Some("onboarding_reset"),
            title: msg,
            description: None,
            tone: ToastTone::Info,
            duration_secs: Some(4),
        });
        self.bump_board();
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

    /// Wire an epoch-stamped engine event channel so queued events from a torn-down
    /// engine instance are vetoed deterministically before reaching controllers.
    pub fn attach_engine_epoch_sink(
        &mut self,
        sink: std::sync::Arc<dyn Fn(u64, kata_engine::EngineEvent) + Send + Sync>,
    ) {
        self.epoch_sink = Some(sink);
    }

    /// Handle an engine event tagged with the spawning instance's global epoch.
    pub fn handle_engine_event_for_epoch(&mut self, epoch: u64, event: kata_engine::EngineEvent) {
        if epoch != self.engine_instance_epoch || self.engine.is_none() {
            return;
        }
        self.handle_engine_event(event);
    }

    /// Lazily start the configured engine. Returns whether an engine is ready.
    /// Hard-blocked while an active OGS game is registered.
    pub fn ensure_engine(&mut self) -> bool {
        if self.is_ogs_analysis_blocked() {
            self.set_status(self.ogs_lock_message());
            return false;
        }
        if self.engine.is_some() {
            return true;
        }
        let next_epoch = self.engine_instance_epoch.wrapping_add(1);
        let sink: kata_engine::EngineEventSink = if let Some(es) = self.epoch_sink.clone() {
            std::sync::Arc::new(move |ev| es(next_epoch, ev))
        } else if let Some(s) = self.sink.clone() {
            s
        } else {
            return false;
        };
        let backend = self.config.engine.resolve_backend();
        let lang = self.config.general.parsed_lang();
        if backend == kata_core::EngineBackend::Local {
            let katago_path = match kata_engine::local::find_katago(&self.config.engine.katago) {
                Ok(p) => p,
                Err(e) => {
                    self.engine_log.push(
                        EngineLogCategory::Error,
                        format!("Engine not installed / not found: {e}"),
                        None,
                    );
                    self.engine_status = EngineStatus::Stopped;
                    self.status_message = crate::i18n::tr_ui(lang, "engine_setup:status_missing");
                    if !self.engine_missing_prompt_suppressed {
                        self.engine_missing_prompt_suppressed = true;
                        let explicit = self.config.engine.katago.trim().to_string();
                        self.engine_recovery = Some(EngineRecovery {
                            kind: EngineRecoveryKind::NotInstalled,
                            message: explicit,
                            code: None,
                            engine_type: "local".into(),
                            allow_recovery: true,
                        });
                    }
                    return false;
                }
            };
            let model_resolved =
                kata_engine::local::resolve_default_model(&self.config.engine.model);
            if model_resolved.trim().is_empty() || !std::path::Path::new(&model_resolved).is_file()
            {
                self.engine_log.push(
                    EngineLogCategory::Error,
                    "Engine model not found".to_string(),
                    None,
                );
                self.engine_status = EngineStatus::Stopped;
                self.status_message = crate::i18n::tr_ui(lang, "engine_setup:status_model_missing");
                if !self.engine_missing_prompt_suppressed {
                    self.engine_missing_prompt_suppressed = true;
                    self.engine_recovery = Some(EngineRecovery {
                        kind: EngineRecoveryKind::ModelMissing,
                        message: self.config.engine.model.trim().to_string(),
                        code: None,
                        engine_type: "local".into(),
                        allow_recovery: true,
                    });
                }
                return false;
            }
            let cfg_resolved =
                kata_engine::local::resolve_default_config(&self.config.engine.config);
            if cfg_resolved.trim().is_empty() && !cfg!(test) && self.epoch_sink.is_some() {
                let target_cfg = kata_engine::local::lanke_data_dir()
                    .join(kata_engine::download::DEFAULT_CONFIG_FILENAME);
                let is_cpu = katago_path
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .contains("eigen");
                if let Err(e) =
                    kata_engine::download::write_default_analysis_config_for(&target_cfg, is_cpu)
                {
                    self.engine_log.push(
                        EngineLogCategory::Error,
                        format!("Failed to write default analysis_config.cfg: {e}"),
                        None,
                    );
                }
            }
        }
        match create_engine(&self.config.engine, sink) {
            Ok(engine) => {
                self.engine_instance_epoch = next_epoch;
                self.engine = Some(engine);
                self.engine_missing_prompt_suppressed = false;
                self.engine_status = EngineStatus::Starting;
                self.engine_log.push(
                    EngineLogCategory::Info,
                    format!(
                        "Engine starting (backend={}, epoch={next_epoch})",
                        self.config.engine.backend
                    ),
                    None,
                );
                true
            }
            Err(e) => {
                self.engine_log.push(
                    EngineLogCategory::Error,
                    format!("Engine failed to start: {e}"),
                    None,
                );
                let is_remote = backend == kata_core::EngineBackend::Remote;
                let kind = match &e {
                    kata_engine::EngineError::ExecutableNotFound(_) => {
                        EngineRecoveryKind::NotInstalled
                    }
                    kata_engine::EngineError::InvalidConfig(_) if is_remote => {
                        EngineRecoveryKind::RemoteDisconnected
                    }
                    kata_engine::EngineError::InvalidConfig(_) => EngineRecoveryKind::ConfigMissing,
                    _ if is_remote => EngineRecoveryKind::RemoteDisconnected,
                    _ => EngineRecoveryKind::Crashed,
                };
                if matches!(
                    kind,
                    EngineRecoveryKind::NotInstalled
                        | EngineRecoveryKind::ModelMissing
                        | EngineRecoveryKind::ConfigMissing
                ) {
                    let status_key = match kind {
                        EngineRecoveryKind::NotInstalled => "engine_setup:status_missing",
                        EngineRecoveryKind::ModelMissing => "engine_setup:status_model_missing",
                        _ => "engine_setup:status_config_missing",
                    };
                    self.engine_status = EngineStatus::Stopped;
                    self.status_message = crate::i18n::tr_ui(lang, status_key);
                    if !self.engine_missing_prompt_suppressed {
                        self.engine_missing_prompt_suppressed = true;
                        self.engine_recovery = Some(EngineRecovery {
                            kind,
                            message: e.to_string(),
                            code: None,
                            engine_type: self.config.engine.backend.clone(),
                            allow_recovery: true,
                        });
                    }
                } else {
                    self.engine_recovery = Some(EngineRecovery {
                        kind,
                        message: e.to_string(),
                        code: None,
                        engine_type: self.config.engine.backend.clone(),
                        allow_recovery: true,
                    });
                    self.status_message = crate::i18n::tr_bi(
                        lang,
                        &format!("引擎启动失败: {e}"),
                        &format!("Engine failed to start: {e}"),
                    );
                }
                false
            }
        }
    }

    /// Replace the engine (used by settings "Save & Restart" and by tests).
    pub fn install_engine(&mut self, engine: Arc<dyn AnalysisEngine>) {
        self.engine_instance_epoch = self.engine_instance_epoch.wrapping_add(1);
        self.engine = Some(engine);
        self.engine_recovery = None;
        self.engine_missing_prompt_suppressed = false;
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
        self.tree_view_rev = self.tree_view_rev.wrapping_add(1);
    }

    pub(crate) fn bump_board_hover_only(&mut self) {
        self.board_rev = self.board_rev.wrapping_add(1);
    }

    pub(crate) fn set_status(&mut self, message: impl Into<String>) {
        self.status_message = message.into();
    }

    pub fn set_status_bi(&mut self, zh: impl AsRef<str>, en: impl AsRef<str>) {
        let lang = self.config.general.parsed_lang();
        self.status_message = crate::i18n::tr_bi(lang, zh.as_ref(), en.as_ref());
    }

    /// Queue a UI-free toast notification. Deduplicates by `key` when provided
    /// and caps the queue at 8 entries.
    pub fn push_toast(&mut self, toast: ControllerToast) {
        if let Some(key) = toast.key
            && let Some(pos) = self.pending_toasts.iter().position(|t| t.key == Some(key))
        {
            self.pending_toasts[pos] = toast;
            return;
        }
        if self.pending_toasts.len() >= 8 {
            let overflow = self.pending_toasts.len() - 7;
            self.pending_toasts.drain(0..overflow);
        }
        self.pending_toasts.push(toast);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push_toast_bi(
        &mut self,
        key: Option<&'static str>,
        tone: ToastTone,
        zh_title: impl AsRef<str>,
        en_title: impl AsRef<str>,
        zh_desc: Option<&str>,
        en_desc: Option<&str>,
        duration_secs: Option<u64>,
    ) {
        let lang = self.config.general.parsed_lang();
        let title = crate::i18n::tr_bi(lang, zh_title.as_ref(), en_title.as_ref());
        let description = match (zh_desc, en_desc) {
            (Some(zh), Some(en)) => Some(crate::i18n::tr_bi(lang, zh, en)),
            _ => None,
        };
        self.push_toast(ControllerToast {
            key,
            title,
            description,
            tone,
            duration_secs,
        });
    }

    pub fn take_pending_toasts(&mut self) -> Vec<ControllerToast> {
        std::mem::take(&mut self.pending_toasts)
    }

    pub(crate) fn ogs_lock_message(&self) -> String {
        crate::i18n::tr_bi(
            self.config.general.parsed_lang(),
            OGS_LOCK_MESSAGE,
            "Locked during active OGS game: analysis, AI moves, and coach disabled",
        )
    }

    /// Public status setter for views (stone info on click, etc).
    pub fn set_status_pub(&mut self, message: impl Into<String>) {
        self.set_status(message);
    }

    // ------------------------------------------------------------------
    // Shared post-move bookkeeping
    // ------------------------------------------------------------------

    pub(crate) fn in_isolated_board_mode(&self) -> bool {
        self.dojo.board_mode
            || self.joseki.drill.is_some()
            || self.joseki.explore_mode
            || self.game.is_in_draft()
            || self.edit.active
            || self.assessment.board_exam_active
    }

    pub fn is_play_clock_running(&self) -> bool {
        !self.timer_paused
            && !self.ui_modal_open
            && !self.is_ogs_analysis_blocked()
            && self.mode == AppMode::Play
            && self.game.end_result().is_none()
            && self.game.tree.ordered_children(self.game.current).is_empty()
            && !self.game.player_info(self.game.next_player()).is_ai()
            && !self.dojo.board_mode
            && self.joseki.drill.is_none()
            && !self.joseki.explore_mode
            && !self.game.is_in_draft()
            && !self.edit.active
            && !self.assessment.board_exam_active
            && !self.guess.active
            && !self.replay.playing
            && self.setup_position.is_none()
    }

    fn after_move_played(&mut self, node: NodeId) {
        self.animating_pv = None;
        self.pv_index = 0;
        self.pv_locked = false;
        if !self.in_isolated_board_mode() {
            // The opponent's turn starts now: reset the per-turn clock used by the
            // minimal-use gate (M10-04). AI turns are never gated, but the elapsed
            // counter still tracks whose turn is running.
            self.turn_start = Some(std::time::Instant::now());
            self.move_start_elapsed = 0.0;
            // Byo-yomi clock resets for the player who just moved.
            if let Some(mover) = self.game.tree.node(node).primary_move().map(|m| m.player) {
                let clock = &mut self.clocks[mover.index()];
                if clock.main_left <= 0.0 {
                    clock.byo_left = self.config.timer.byo_length as f64;
                }
            }
        }
        // M6-19: the teaching loss grid is only valid for the undo it was
        // computed from — any new move clears it (badukpan.py:618-631).
        self.teaching_loss_grid = None;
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
        // `anim_pv_time`), never divided by the PV length. Pause while hidden
        // behind Dojo board mode or an open modal/sheet.
        if self.animating_pv.is_some()
            && !self.pv_locked
            && !self.dojo.board_mode
            && !self.assessment.board_exam_active
            && !self.ui_modal_open
        {
            let per_step = self.config.general.anim_pv_time.max(0.02);
            self.pv_timer += dt;
            while self.pv_timer >= per_step {
                self.pv_timer -= per_step;
                self.pv_step(true);
            }
        }
        self.tick_auto_replay(dt);
        if !self.is_play_clock_running() {
            return ClockSound::None;
        }
        if self.turn_start.is_some() {
            self.move_start_elapsed += dt;
        }
        let clocks_configured =
            self.config.timer.main_time > 0 || self.config.timer.byo_periods > 0;
        if !clocks_configured {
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
            self.bump_board_hover_only();
        }
    }

    /// Begin animating the principal variation of the candidate at `coord`.
    pub fn start_pv_animation(&mut self, pv: Vec<Move>) {
        self.animating_pv = (!pv.is_empty()).then_some(pv);
        self.pv_index = 0;
        self.pv_timer = 0.0;
        self.pv_locked = false;
        self.bump_board();
    }

    pub fn stop_pv_animation(&mut self) {
        if self.animating_pv.is_some() || self.pv_locked {
            self.animating_pv = None;
            self.pv_index = 0;
            self.pv_locked = false;
            self.bump_board();
        }
    }

    /// Pin/unpin the current PV preview (or lock the top #1 candidate PV if none is active).
    pub fn toggle_pv_lock(&mut self) {
        if self.animating_pv.is_some() {
            self.pv_locked = !self.pv_locked;
            self.pv_timer = 0.0;
            self.bump_board();
            return;
        }
        let start = self.game.next_player();
        let best_pv = self
            .game
            .tree
            .candidate_moves(self.game.current)
            .into_iter()
            .next()
            .map(|c| {
                c.info
                    .pv
                    .iter()
                    .enumerate()
                    .filter_map(|(i, g)| {
                        let color = if i % 2 == 0 { start } else { start.opponent() };
                        Move::from_gtp(g, color).ok()
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if best_pv.is_empty() {
            self.set_status_bi(
                "当前局面暂无可锁定的变化图",
                "No PV variation available to lock",
            );
            return;
        }
        let cap = self.config.general.anim_pv_moves.max(1);
        self.pv_index = best_pv.len().min(cap).saturating_sub(1);
        self.pv_timer = 0.0;
        self.animating_pv = Some(best_pv);
        self.pv_locked = true;
        self.bump_board();
    }

    /// Commit the visible prefix of the locked/animated PV (`..=pv_index`) as real moves.
    pub fn play_locked_pv(&mut self) {
        let Some(pv) = self.animating_pv.clone() else {
            return;
        };
        let take_n = (self.pv_index + 1).min(pv.len());
        self.animating_pv = None;
        self.pv_index = 0;
        self.pv_locked = false;
        self.dispatch(UserAction::PlayPvSequence(
            pv.into_iter().take(take_n).collect(),
        ));
    }

    /// Active sub-board crop when ROI/VW zoom is enabled.
    pub fn active_board_crop(&self) -> Option<kata_core::RegionOfInterest> {
        if !self.zoom_to_roi {
            return None;
        }
        let size = self.game.tree.board_size;
        self.game
            .region_of_interest
            .or_else(|| {
                crate::board_geometry::parse_sgf_view_region(
                    self.game.tree.node(self.game.current),
                    size,
                )
            })
            .or_else(|| {
                crate::board_geometry::parse_sgf_view_region(
                    self.game.tree.node(self.game.tree.root),
                    size,
                )
            })
    }

    /// Pick a saved engine profile distinct from the currently active profile.
    pub fn secondary_engine_profile(
        &self,
        preferred_id: &str,
    ) -> Option<&kata_core::EngineProfile> {
        if !preferred_id.trim().is_empty() {
            return self
                .config
                .engine
                .profiles
                .iter()
                .find(|p| p.id == preferred_id);
        }
        let active_id = self.config.engine.active_profile_id.as_str();
        self.config
            .engine
            .profiles
            .iter()
            .find(|p| p.id != active_id)
    }

    /// Queue a one-shot background cross-check analysis using a secondary engine profile.
    pub fn start_cross_check(&mut self, profile_id: &str) {
        if self.cross_check.running {
            self.set_status_bi(
                "双引擎复核正在进行中，请稍候",
                "Cross-check is already running, please wait",
            );
            return;
        }
        let Some(prof) = self.secondary_engine_profile(profile_id).cloned() else {
            self.set_status_bi(
                "请先在引擎设置中保存第二个引擎方案",
                "Save a second engine profile in Engine Settings first",
            );
            return;
        };
        let mut cfg = self.config.engine.clone();
        cfg.apply_profile(&prof);
        let visits = prof.max_visits.clamp(50, 1000);
        let next_epoch = self.cross_check.epoch.wrapping_add(1);
        let node_id = self.game.current;
        self.cross_check = CrossCheckState {
            running: true,
            epoch: next_epoch,
            node_id: Some(node_id),
            profile_name: prof.name.clone(),
            visits,
            winrate: None,
            score_lead: None,
            top_moves: Vec::new(),
            error: None,
            pending_job: Some(PendingCrossCheckJob {
                epoch: next_epoch,
                node_id,
                profile_name: prof.name.clone(),
                visits,
                config: cfg,
                tree: self.game.tree.clone(),
            }),
        };
        self.set_status_bi(
            format!("正在用「{}」复核当前局面 ({visits}v)…", prof.name),
            format!("Cross-checking position with '{}' ({visits}v)…", prof.name),
        );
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
            self.bump_board_hover_only();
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
                let lang = self.config.general.parsed_lang();
                let color_zh = if mv.player == kata_core::Color::Black { "黑" } else { "白" };
                let color_en = if mv.player == kata_core::Color::Black { "B" } else { "W" };
                return crate::i18n::tr_bi(
                    lang,
                    &format!("{color_zh} 第 {i} 手 {}", mv.to_gtp()),
                    &format!("{color_en} Move {i} {}", mv.to_gtp()),
                );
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
mod tests_phase_e;
#[cfg(test)]
mod tests_track4;
#[cfg(test)]
mod tests_wave1;
#[cfg(test)]
mod tests_wave3;
