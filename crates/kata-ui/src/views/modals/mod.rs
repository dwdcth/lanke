//! All modal dialogs: one-shot open triggers + Escape-safe rendering.
//!
//! The heavy settings dialogs (engine / AI / teacher) live in
//! `modals/settings.rs`, the game report in `modals/report.rs`, the
//! KataGo distributed-training dialog in `modals/contribute.rs`; this file
//! holds the modal state machine and the remaining dialogs (new game with
//! its setup-position / edit-game modes, timer, re-analyze, tsumego, engine
//! recovery, human-model prompt).
//!
//! Layout contract (P0-4): every dialog's outer column is `.w_fill()` (the
//! CPUI dialog panel is 512 logical px wide — any fixed `.w(520..560)`
//! overflows it), every row holding a `.w_fill()` input is itself
//! `.w_fill().items_center()`, and every button footer is
//! `.w_fill().gap(8).justify_end()`.

pub mod assessment;
pub mod battle_card;
pub mod coach;
pub mod coach_ask;
pub mod contribute;
pub mod dojo;
pub mod engine_log;
pub mod game_info;
pub mod joseki;
pub mod ogs;
pub mod rating;
pub mod records;
pub mod report;
pub mod settings;
pub mod shortcuts;
pub mod style_radar;
pub mod tree_zoom;

use cpui::Ui;
use kata_core::{PlayerType, Ruleset};

use crate::actions::{NewGameParams, UserAction};
use crate::app::AppUiState;
use crate::controller::AppController;

pub const DLG_MAIN_MENU: &str = "main-menu";
pub const DLG_NEW_GAME: &str = "new-game";
pub const DLG_ENGINE: &str = "engine";
pub const DLG_AI: &str = "ai";
pub const DLG_TEACHER: &str = "teacher";
pub const DLG_TIMER: &str = "timer";
pub const DLG_REANALYZE: &str = "reanalyze";
pub const DLG_TSUMEGO: &str = "tsumego";
pub const DLG_REPORT: &str = "report";
pub const DLG_RECOVERY: &str = "recovery";
/// M5-54: KataGo distributed self-play contribution dialog (F9).
pub const DLG_CONTRIBUTE: &str = "contribute";
/// M9-32: guide shown when starting a game against the human-like AI
/// without a Human SL model configured (upstream `prompt_for_human_model`,
/// popups.py:306-359).
pub const DLG_HUMAN_MODEL_PROMPT: &str = "human-model-prompt";
/// Phase A: local game-record library right sheet (640px).
pub const DLG_RECORDS: &str = "records";
/// Phase A: coach (讲棋), diagnostics & manual update dialog.
pub const DLG_COACH_SETTINGS: &str = "coach-settings";
/// Dedicated spacious right slide-out AI Go Coach workspace (560px wide).
pub const DLG_COACH_PANEL: &str = "coach-panel";
/// Customizable keyboard shortcuts settings right sheet (720px wide).
pub const DLG_SHORTCUTS: &str = "shortcuts";
/// Phase B: Joseki dictionary & drill right sheet (700px).
pub const DLG_JOSEKI: &str = "joseki";
/// Phase B: Tsumego/Tesuji/Endgame Dojo right sheet (760px).
pub const DLG_DOJO: &str = "dojo";
/// Phase C: Glicko-2 Rating, Campaigns & Self-play presets right sheet (760px).
pub const DLG_RATING: &str = "rating";
/// Go Strength Assessment right sheet (780px).
pub const DLG_ASSESSMENT: &str = "assessment";
/// Phase C: Pure-CPU vector 5-axis radar Battle Card right sheet (720px).
pub const DLG_BATTLE_CARD: &str = "battle-card";
/// Phase C: Optional OGS spectator & active-game lock right sheet (680px).
pub const DLG_OGS: &str = "ogs";
/// Phase D: Batch Coach Ask Review / Ask Coach modals.
pub const DLG_BATCH_ASK_REVIEW: &str = "batch-ask-review";
pub const DLG_BATCH_ASK_COACH: &str = "batch-ask-coach";
/// Phase D: Enlarged MoveTree sheet (820px) and generic confirmation dialog.
pub const DLG_TREE_ZOOM: &str = "tree-zoom";
pub const DLG_CONFIRM: &str = "confirm";
/// Phase E: Full SGF game metadata editor & visual engine event log sheet.
pub const DLG_GAME_INFO: &str = "game-info";
pub const DLG_ENGINE_LOG: &str = "engine-log";
pub const DLG_SAVE_DOJO: &str = "save-dojo";
pub const DLG_DESKTOP_SHORTCUT: &str = "desktop-shortcut";
/// Compact-window slide-over wrapper for the right Studio panel (< 900px wide).
pub const DLG_COMPACT_STUDIO: &str = "compact-studio";

pub(crate) fn dialog_scroll_max_h(ui: &Ui<'_>, cap: f32, chrome_reserve: f32) -> f32 {
    (ui.window_size().1 - chrome_reserve).clamp(180.0, cap)
}

pub const MODAL_IDS: &[&str] = &[
    DLG_MAIN_MENU,
    DLG_NEW_GAME,
    DLG_ENGINE,
    DLG_AI,
    DLG_TEACHER,
    DLG_TIMER,
    DLG_REANALYZE,
    DLG_TSUMEGO,
    DLG_REPORT,
    DLG_RECOVERY,
    DLG_CONTRIBUTE,
    DLG_HUMAN_MODEL_PROMPT,
    DLG_RECORDS,
    DLG_COACH_SETTINGS,
    DLG_COACH_PANEL,
    DLG_SHORTCUTS,
    DLG_JOSEKI,
    DLG_DOJO,
    DLG_RATING,
    DLG_ASSESSMENT,
    DLG_BATTLE_CARD,
    DLG_OGS,
    DLG_BATCH_ASK_REVIEW,
    DLG_BATCH_ASK_COACH,
    DLG_TREE_ZOOM,
    DLG_CONFIRM,
    DLG_GAME_INFO,
    DLG_ENGINE_LOG,
    DLG_SAVE_DOJO,
    DLG_DESKTOP_SHORTCUT,
    DLG_COMPACT_STUDIO,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModalId {
    MainMenu,
    NewGame,
    Engine,
    Ai,
    Teacher,
    Timer,
    Reanalyze,
    Tsumego,
    Report,
    Recovery,
    Contribute,
    HumanModelPrompt,
    Records,
    CoachSettings,
    CoachPanel,
    Shortcuts,
    Joseki,
    Dojo,
    Rating,
    Assessment,
    BattleCard,
    Ogs,
    BatchAskReview,
    BatchAskCoach,
    TreeZoom,
    Confirm,
    GameInfo,
    EngineLog,
    SaveDojo,
    DesktopShortcut,
}

/// New game dialog draft state. M9-12: `mode` 0 = new game, 1 = setup
/// position (self-play), 2 = edit current game rules (upstream
/// `NewGamePopup.mode`, popups.py:270-401).
#[derive(Debug, Clone)]
pub struct NewGameDraft {
    pub mode: usize,
    pub size_index: usize,
    pub custom_w: u32,
    pub custom_h: u32,
    pub komi: f64,
    pub handicap: u32,
    pub ruleset: usize,
    pub black_kind: usize,
    pub white_kind: usize,
    pub ai_strategy: String,
    /// M9-13: PB/PW player names, submitted with both the new-game and the
    /// edit-game dispatches (`NewGameParams` / `EditGameRules` name fields).
    pub black_name: String,
    pub white_name: String,
    /// M9-15: clear the engine analysis cache on submit (edit-game mode).
    pub clear_cache: bool,
    /// M9-12: setup-position parameters (defaults from `config.game`).
    pub setup_until_move: usize,
    pub setup_b_advantage: f64,
    /// Selected engine profile id (`""` = keep current active engine settings).
    pub engine_profile_id: String,
    /// Inline AI strategy parameter draft keyed `"{strategy}/{param}"`.
    pub ai_values: std::collections::BTreeMap<String, serde_json::Value>,
}

impl Default for NewGameDraft {
    fn default() -> Self {
        Self {
            mode: 0,
            size_index: 2,
            custom_w: 19,
            custom_h: 19,
            // Default ruleset 0 = Chinese (first entry in the select, and the
            // kata-core config default), komi 7.5 to match.
            komi: 7.5,
            handicap: 0,
            ruleset: 0,
            black_kind: 0,
            white_kind: 0,
            ai_strategy: "ai:default".into(),
            black_name: String::new(),
            white_name: String::new(),
            clear_cache: false,
            setup_until_move: 100,
            setup_b_advantage: 20.0,
            engine_profile_id: String::new(),
            ai_values: std::collections::BTreeMap::new(),
        }
    }
}

/// Timer and sound dialog draft. M9-17: `minimal_use` is the minimum think
/// time in seconds (upstream `timer/minimal_use`, popups.kv:711-716).
#[derive(Debug, Clone)]
pub struct TimerDraft {
    pub main_time_min: u32,
    pub byo_length: u32,
    pub byo_periods: u32,
    pub minimal_use: u32,
    pub sound: bool,
    pub stone_sound: bool,
}

/// Re-analyze dialog draft.
#[derive(Debug, Clone)]
pub struct ReanalyzeDraft {
    pub visits: u32,
    pub mistakes_only: bool,
    pub use_range: bool,
    pub range_start: u32,
    pub range_end: u32,
}

/// Tsumego frame dialog draft.
#[derive(Debug, Clone, Copy)]
pub struct TsumegoDraft {
    pub ko: bool,
    pub margin: i32,
}

#[derive(Debug, Clone)]
pub struct SaveDojoDraft {
    pub title: String,
    pub topic_idx: usize,
    pub rank_label: String,
}

#[derive(Debug, Clone)]
pub struct DesktopShortcutDraft {
    pub prompt_pending: bool,
    pub auto_on_startup: bool,
    /// `Some(silent)` queues a background shortcut creation job.
    pub create_requested: Option<bool>,
    pub running: bool,
    pub last_summary: Option<String>,
    pub last_error: Option<String>,
}

impl Default for DesktopShortcutDraft {
    fn default() -> Self {
        Self {
            prompt_pending: false,
            auto_on_startup: true,
            create_requested: None,
            running: false,
            last_summary: None,
            last_error: None,
        }
    }
}

impl Default for SaveDojoDraft {
    fn default() -> Self {
        Self {
            title: String::new(),
            topic_idx: 0,
            rank_label: "5K".to_string(),
        }
    }
}

/// All modal UI state (one-shot open flags + input drafts).
pub struct ModalState {
    open_once: Option<ModalId>,
    pub new_game: NewGameDraft,
    pub timer: TimerDraft,
    pub reanalyze: ReanalyzeDraft,
    pub tsumego: TsumegoDraft,
    pub recovery_kind: crate::controller::EngineRecoveryKind,
    pub recovery_message: String,
    /// Raw engine error code, kept separately so the recovery text can
    /// substitute it into the translated template (M5-44).
    pub recovery_code: Option<String>,
    /// Engine backend the recovery text is written for ("local"/"remote"/
    /// "custom", from `EngineRecovery.engine_type`).
    pub recovery_engine_type: String,
    /// Whether the recovery dialog is currently on screen (M5-44 dedupe:
    /// a second engine error while it is open must not clobber it).
    pub recovery_open: bool,
    pub settings: settings::SettingsDrafts,
    pub report: report::ReportState,
    pub battle_card_cache: battle_card::BattleCardCache,
    pub contribute: contribute::ContributeDraft,
    pub records: records::RecordsDraft,
    pub coach: coach::CoachDraft,
    pub shortcuts: shortcuts::ShortcutsDraft,
    pub joseki: joseki::JosekiDraft,
    pub dojo: dojo::DojoDraft,
    pub rating: rating::RatingDraft,
    pub assessment: assessment::AssessmentDraft,
    pub ogs: ogs::OgsDraft,
    pub game_info: game_info::GameInfoDraft,
    pub engine_log: engine_log::EngineLogDraft,
    pub save_dojo: SaveDojoDraft,
    pub desktop_shortcut: DesktopShortcutDraft,
    pub pending_confirm: Option<tree_zoom::ConfirmAction>,
}

impl Default for ModalState {
    fn default() -> Self {
        Self::new()
    }
}

impl ModalState {
    pub fn has_pending(&self) -> bool {
        self.open_once.is_some()
    }

    pub fn new() -> Self {
        Self {
            open_once: None,
            new_game: NewGameDraft::default(),
            timer: TimerDraft {
                main_time_min: 10,
                byo_length: 30,
                byo_periods: 5,
                minimal_use: 0,
                sound: true,
                stone_sound: true,
            },
            // M7-09: upstream default is 2500 visits, not engine.max_visits.
            reanalyze: ReanalyzeDraft {
                visits: 2500,
                mistakes_only: false,
                use_range: false,
                range_start: 0,
                range_end: 50,
            },
            // M9-29: upstream tsumego frame margin default is 4.
            tsumego: TsumegoDraft {
                ko: false,
                margin: 4,
            },
            recovery_kind: crate::controller::EngineRecoveryKind::Crashed,
            recovery_message: String::new(),
            recovery_code: None,
            recovery_engine_type: String::new(),
            recovery_open: false,
            settings: settings::SettingsDrafts::default(),
            report: report::ReportState::default(),
            battle_card_cache: battle_card::BattleCardCache::default(),
            contribute: contribute::ContributeDraft::default(),
            records: records::RecordsDraft::default(),
            coach: coach::CoachDraft::default(),
            shortcuts: shortcuts::ShortcutsDraft::default(),
            joseki: joseki::JosekiDraft::default(),
            dojo: dojo::DojoDraft::default(),
            rating: rating::RatingDraft::default(),
            assessment: assessment::AssessmentDraft::default(),
            ogs: ogs::OgsDraft::default(),
            game_info: game_info::GameInfoDraft::default(),
            engine_log: engine_log::EngineLogDraft::default(),
            save_dojo: SaveDojoDraft::default(),
            desktop_shortcut: DesktopShortcutDraft::default(),
            pending_confirm: None,
        }
    }

    pub fn request(&mut self, id: ModalId) {
        self.open_once = Some(id);
    }

    pub fn consume_open(&mut self, id: ModalId) -> bool {
        if self.open_once == Some(id) {
            self.open_once = None;
            true
        } else {
            false
        }
    }
}

fn player_type_from_kind(kind: usize, ai_strategy: &str) -> (PlayerType, String) {
    match kind {
        1 => (PlayerType::Human, "game:teach".to_string()),
        2 => (PlayerType::Ai, ai_strategy.to_string()),
        _ => (PlayerType::Human, "game:normal".to_string()),
    }
}

/// Ruleset select order: Chinese first (index 0 — the default ruleset, the
/// kata-core config default and the dominant rule set for the target
/// audience), then the remaining international rules including the ancient
/// stone-scoring ruleset.
fn ruleset_from_index(index: usize) -> Ruleset {
    match index {
        1 => Ruleset::Japanese,
        2 => Ruleset::Korean,
        3 => Ruleset::Aga,
        4 => Ruleset::TrompTaylor,
        5 => Ruleset::NewZealand,
        6 => Ruleset::StoneScoring,
        7 => Ruleset::AncientArea,
        _ => Ruleset::Chinese,
    }
}

/// Index for the ruleset select. Chinese stays at index 0 (default);
/// custom rulesets fall back to Chinese.
fn ruleset_index(ruleset: &Ruleset) -> usize {
    match ruleset {
        Ruleset::Japanese => 1,
        Ruleset::Korean => 2,
        Ruleset::Aga => 3,
        Ruleset::TrompTaylor => 4,
        Ruleset::NewZealand => 5,
        Ruleset::StoneScoring => 6,
        Ruleset::AncientArea => 7,
        Ruleset::Chinese | Ruleset::Custom(_) => 0,
    }
}

/// Default komi for a ruleset at the given handicap (upstream quick buttons,
/// popups.kv:845-872): Ancient Chinese seat-stone games use komi 0.0;
/// 2+ handicap stones force 0.5; Chinese / AGA / stone scoring 7.5;
/// Japanese / Korean 6.5; Tromp-Taylor / New Zealand 7.
fn default_komi(ruleset: usize, handicap: u32) -> f64 {
    if matches!(ruleset_from_index(ruleset), Ruleset::AncientArea) {
        return 0.0;
    }
    if handicap >= 2 {
        return 0.5;
    }
    match ruleset_from_index(ruleset) {
        Ruleset::Japanese | Ruleset::Korean => 6.5,
        Ruleset::TrompTaylor | Ruleset::NewZealand => 7.0,
        _ => 7.5,
    }
}

/// PB/PW of the running game: the root property first (it carries the
/// generated AI display name), then the raw `PlayerInfo` name.
fn game_player_name(ctrl: &AppController, color: kata_core::Color) -> String {
    let key = if color == kata_core::Color::Black {
        "PB"
    } else {
        "PW"
    };
    let root = ctrl.game.tree.root;
    ctrl.game
        .tree
        .node(root)
        .get_property(key)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| ctrl.game.player_info(color).name.clone())
}

/// Render every modal. Called once per frame near the end of `App::ui`.
pub fn declare_all(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    // One-shot opens (never call ui.open_dialog every frame). The three
    // settings dialogs handle their own triggers in `settings::declare`.
    if state.modals.consume_open(ModalId::MainMenu) {
        ui.open_dialog(DLG_MAIN_MENU);
    }
    if state.modals.consume_open(ModalId::NewGame) {
        sync_new_game(ctrl, state);
        ui.open_dialog(DLG_NEW_GAME);
    }
    if state.modals.consume_open(ModalId::Timer) {
        let timer = &ctrl.config.timer;
        state.modals.timer = TimerDraft {
            main_time_min: timer.main_time,
            byo_length: timer.byo_length,
            byo_periods: timer.byo_periods,
            minimal_use: timer.minimal_use,
            sound: timer.sound,
            stone_sound: ctrl.config.general.stone_sound,
        };
        ui.open_dialog(DLG_TIMER);
    }
    if state.modals.consume_open(ModalId::Reanalyze) {
        // M7-09: keep the 2500 default; do not override with
        // engine.max_visits (upstream popups.kv:998-1062 uses 2500).
        ui.open_dialog(DLG_REANALYZE);
    }
    if state.modals.consume_open(ModalId::Tsumego) {
        ui.open_dialog(DLG_TSUMEGO);
    }
    if state.modals.consume_open(ModalId::Report) {
        state.modals.report.depth_tab = 0;
        ui.open_dialog(DLG_REPORT);
    }
    if state.modals.consume_open(ModalId::Recovery) {
        if state.modals.recovery_engine_type.is_empty() {
            state.modals.recovery_engine_type = ctrl.config.engine.backend.clone();
        }
        ui.open_dialog(DLG_RECOVERY);
    }
    if state.modals.consume_open(ModalId::Contribute) {
        contribute::sync_from_config(ctrl, state);
        ui.open_dialog(DLG_CONTRIBUTE);
    }
    if state.modals.consume_open(ModalId::HumanModelPrompt) {
        ui.open_dialog(DLG_HUMAN_MODEL_PROMPT);
    }
    if state.modals.consume_open(ModalId::Records) {
        state.modals.records.reset();
        ctrl.dispatch(UserAction::RefreshRecords);
        ctrl.dispatch(UserAction::TriggerContextualOnboarding("ctx_records"));
        ui.open_dialog(DLG_RECORDS);
    }
    if state.modals.consume_open(ModalId::CoachSettings) {
        coach::sync_from_config(ctrl, state);
        ui.open_dialog(DLG_COACH_SETTINGS);
    }
    if state.modals.consume_open(ModalId::CoachPanel) {
        ctrl.dispatch(UserAction::TriggerContextualOnboarding("ctx_coach"));
        ui.open_dialog(DLG_COACH_PANEL);
    }
    if state.modals.consume_open(ModalId::Shortcuts) {
        shortcuts::sync_from_config(ctrl, state);
        ui.open_dialog(DLG_SHORTCUTS);
    }
    if state.modals.consume_open(ModalId::Joseki) {
        ctrl.dispatch(UserAction::RefreshJoseki);
        ctrl.dispatch(UserAction::TriggerContextualOnboarding("ctx_joseki"));
        ui.open_dialog(DLG_JOSEKI);
    }
    if state.modals.consume_open(ModalId::Dojo) {
        ctrl.dispatch(UserAction::RefreshDojo);
        ctrl.dispatch(UserAction::TriggerContextualOnboarding("ctx_dojo"));
        ui.open_dialog(DLG_DOJO);
    }
    if state.modals.consume_open(ModalId::Rating) {
        state.modals.rating.reset();
        ctrl.dispatch(UserAction::RefreshRatingProfile);
        ctrl.dispatch(UserAction::TriggerContextualOnboarding("ctx_rating"));
        ui.open_dialog(DLG_RATING);
    }
    if state.modals.consume_open(ModalId::Assessment) {
        ctrl.dispatch(UserAction::RefreshRatingProfile);
        ctrl.dispatch(UserAction::TriggerContextualOnboarding("ctx_assessment"));
        ui.open_dialog(DLG_ASSESSMENT);
    }
    if state.modals.consume_open(ModalId::BattleCard) {
        ctrl.rating.last_battle_card_status.clear();
        ui.open_dialog(DLG_BATTLE_CARD);
    }
    if state.modals.consume_open(ModalId::Ogs) {
        ogs::sync_from_config(ctrl, state);
        ctrl.dispatch(UserAction::TriggerContextualOnboarding("ctx_ogs"));
        ui.open_dialog(DLG_OGS);
    }
    if state.modals.consume_open(ModalId::BatchAskReview) {
        if ui.is_dialog_open(DLG_COACH_PANEL) {
            ui.close_dialog(DLG_COACH_PANEL);
        }
        ui.open_dialog(DLG_BATCH_ASK_REVIEW);
    }
    if state.modals.consume_open(ModalId::BatchAskCoach) {
        if ui.is_dialog_open(DLG_COACH_PANEL) {
            ui.close_dialog(DLG_COACH_PANEL);
        }
        ui.open_dialog(DLG_BATCH_ASK_COACH);
    }
    if let Some(kind) = ctrl.coach.open_ask_modal.take() {
        if ui.is_dialog_open(DLG_COACH_PANEL) {
            ui.close_dialog(DLG_COACH_PANEL);
        }
        match kind {
            crate::controller::BatchAskModalKind::Review => ui.open_dialog(DLG_BATCH_ASK_REVIEW),
            crate::controller::BatchAskModalKind::Coach => ui.open_dialog(DLG_BATCH_ASK_COACH),
        }
    }
    if state.modals.consume_open(ModalId::TreeZoom) {
        ctrl.dispatch(UserAction::TriggerContextualOnboarding("ctx_tree_zoom"));
        ui.open_dialog(DLG_TREE_ZOOM);
    }
    if state.modals.consume_open(ModalId::Confirm) {
        ui.open_dialog(DLG_CONFIRM);
    }
    if state.modals.consume_open(ModalId::GameInfo) {
        game_info::sync_from_game(ctrl, state);
        ui.open_dialog(DLG_GAME_INFO);
    }
    if state.modals.consume_open(ModalId::EngineLog) {
        ui.open_dialog(DLG_ENGINE_LOG);
    }
    if state.modals.consume_open(ModalId::SaveDojo) {
        let cur_name = ctrl.game.node_name(ctrl.game.current).trim().to_string();
        let root_gn = ctrl
            .game
            .tree
            .node(ctrl.game.tree.root)
            .get_property("GN")
            .unwrap_or("")
            .trim()
            .to_string();
        let lang = ctrl.config.general.parsed_lang();
        state.modals.save_dojo.title = if !cur_name.is_empty() {
            cur_name
        } else if !root_gn.is_empty() {
            root_gn
        } else {
            crate::i18n::tr_ui(lang, "save_dojo:default_name")
        };
        state.modals.save_dojo.topic_idx = 0;
        state.modals.save_dojo.rank_label = "5K".to_string();
        ui.open_dialog(DLG_SAVE_DOJO);
    }
    if state.modals.consume_open(ModalId::DesktopShortcut) {
        state.modals.desktop_shortcut.auto_on_startup = true;
        ui.open_dialog(DLG_DESKTOP_SHORTCUT);
    }

    // Engine death -> recovery dialog. M5-44 dedupe: while the dialog is
    // already on screen a new error is dropped instead of resetting the
    // message / re-opening the dialog.
    if let Some(recovery) = ctrl.take_engine_error()
        && !state.modals.recovery_open
    {
        state.modals.recovery_kind = recovery.kind;
        state.modals.recovery_message = recovery.message;
        state.modals.recovery_code = recovery.code;
        state.modals.recovery_engine_type = recovery.engine_type;
        ui.open_dialog(DLG_RECOVERY);
    }

    compact_studio_sheet(ui, ctrl, state);
    crate::views::controls::menu::main_menu_sheet(ui, ctrl, state);
    new_game_dialog(ui, ctrl, state);
    human_model_prompt_dialog(ui, ctrl, state);
    timer_dialog(ui, ctrl, state);
    reanalyze_dialog(ui, ctrl, state);
    tsumego_dialog(ui, ctrl, state);
    report::report_dialog(ui, ctrl, state);
    recovery_dialog(ui, ctrl, state);
    contribute::contribute_dialog(ui, ctrl, state);
    records::records_sheet(ui, ctrl, state);
    coach::coach_dialog(ui, ctrl, state);
    coach::coach_panel_sheet(ui, ctrl, state);
    shortcuts::shortcuts_sheet(ui, ctrl, state);
    joseki::joseki_sheet(ui, ctrl, state);
    dojo::dojo_sheet(ui, ctrl, state);
    rating::rating_sheet(ui, ctrl, state);
    assessment::assessment_sheet(ui, ctrl, state);
    battle_card::battle_card_sheet(ui, ctrl, state);
    ogs::ogs_sheet(ui, ctrl, state);
    coach_ask::batch_ask_review_dialog(ui, ctrl);
    coach_ask::batch_ask_coach_dialog(ui, ctrl);
    tree_zoom::tree_zoom_sheet(ui, ctrl, state);
    tree_zoom::confirm_dialog(ui, ctrl, state);
    game_info::game_info_dialog(ui, ctrl, state);
    engine_log::engine_log_sheet(ui, ctrl, state);
    save_dojo_dialog(ui, ctrl, state);
    desktop_shortcut_dialog(ui, ctrl, state);
    settings::declare(ui, ctrl, state);
}

fn compact_studio_sheet(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    if ui.window_size().0 >= crate::app::COMPACT_SIDEBAR_BREAKPOINT || state.zen_mode != 0 {
        if ui.is_dialog_open(DLG_COMPACT_STUDIO) {
            ui.close_dialog(DLG_COMPACT_STUDIO);
        }
        return;
    }
    let lang = ctrl.config.general.parsed_lang();
    ui.sheet(DLG_COMPACT_STUDIO)
        .side(cpui::Side::Right)
        .size(380.0)
        .title(crate::i18n::tr_ui(lang, "panel:studio_title"))
        .children(|ui| {
            crate::views::controls::studio::studio_panel(ui, ctrl, state);
        });
}

fn sync_new_game(ctrl: &AppController, state: &mut AppUiState) {
    let size = ctrl.game.tree.board_size;
    let draft = &mut state.modals.new_game;
    // Every fresh open starts on the plain "new game" tab (upstream default
    // `mode = "newgame"`).
    draft.mode = 0;
    draft.size_index = match (size.x, size.y) {
        (9, 9) => 0,
        (13, 13) => 1,
        (19, 19) => 2,
        _ => 3,
    };
    draft.custom_w = size.x as u32;
    draft.custom_h = size.y as u32;
    draft.komi = ctrl.game.tree.komi;
    draft.handicap = ctrl.config.game.handicap as u32;
    // Ruleset selection resets from the persisted config (the source the
    // submit path will apply); an unconfigured/empty `game.rules` string
    // falls back to the running game's rules.
    let config_ruleset = if ctrl.config.game.rules.trim().is_empty() {
        ctrl.game.tree.ruleset.clone()
    } else {
        ctrl.config.game.ruleset()
    };
    draft.ruleset = ruleset_index(&config_ruleset);
    if !ctrl.config.ui_state.ai_strategy.is_empty() {
        draft.ai_strategy = ctrl.config.ui_state.ai_strategy.clone();
    }
    // M9-12: setup-position defaults come from the persisted config.
    draft.setup_until_move = ctrl.config.game.setup_move;
    draft.setup_b_advantage = ctrl.config.game.setup_advantage;
    // New-game mode starts from blank names (upstream update_playername).
    draft.black_name.clear();
    draft.white_name.clear();
    draft.clear_cache = ctrl.config.game.clear_cache;
    // Sync engine profile selection & AI strategy params from persisted config
    // so cancelling never leaks stale edits on reopen.
    let active_pid = &ctrl.config.engine.active_profile_id;
    draft.engine_profile_id = if ctrl
        .config
        .engine
        .profiles
        .iter()
        .any(|p| p.id == *active_pid)
    {
        active_pid.clone()
    } else {
        String::new()
    };
    draft.ai_values.clear();
    for meta in ctrl.ai_registry.list_metadata() {
        let saved_obj = ctrl.config.ai.settings_for(meta.key);
        for param in &meta.params {
            let key = format!("{}/{}", meta.key, param.key);
            let val = saved_obj
                .get(param.key)
                .cloned()
                .unwrap_or_else(|| param.default.clone());
            draft.ai_values.insert(key, val);
        }
    }
}

/// Prefill the edit-game tab from the running game (upstream
/// `update_from_current_game` + `update_playername` in editgame mode).
fn sync_edit_game(ctrl: &AppController, state: &mut AppUiState) {
    let root = ctrl.game.tree.root;
    let handicap = ctrl
        .game
        .tree
        .node(root)
        .get_property("HA")
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(0);
    let draft = &mut state.modals.new_game;
    draft.komi = ctrl.game.tree.komi;
    draft.handicap = handicap.min(9);
    draft.ruleset = ruleset_index(&ctrl.game.tree.ruleset);
    draft.black_name = game_player_name(ctrl, kata_core::Color::Black);
    draft.white_name = game_player_name(ctrl, kata_core::Color::White);
    draft.clear_cache = ctrl.config.game.clear_cache;
}

/// M9-32: the game can only start against `ai:human` / `ai:pro` with a
/// Human SL model configured (upstream `human_model_required`). The env
/// override goes through the same resolver as the engine settings dialog
/// (`env_file_override`, which also accepts `@file` indirection). When the user
/// picks an engine profile in New Game, validate that profile's model field.
fn human_model_missing_for_draft(ctrl: &AppController, draft: &NewGameDraft) -> bool {
    if kata_engine::local::env_file_override(&["KATAGO_HUMAN_MODEL"]).is_some() {
        return false;
    }
    if !draft.engine_profile_id.is_empty()
        && let Some(prof) = ctrl
            .config
            .engine
            .profiles
            .iter()
            .find(|p| p.id == draft.engine_profile_id)
    {
        return prof.humanlike_model.trim().is_empty();
    }
    ctrl.config.engine.humanlike_model.trim().is_empty()
}

fn human_model_required(ctrl: &AppController, draft: &NewGameDraft) -> bool {
    if draft.mode != 0 || !human_model_missing_for_draft(ctrl, draft) {
        return false;
    }
    let uses_human_model = |kind: usize| {
        kind == 2
            && (draft.ai_strategy.starts_with("ai:human")
                || draft.ai_strategy.starts_with("ai:pro"))
    };
    uses_human_model(draft.black_kind) || uses_human_model(draft.white_kind)
}

fn draft_ai_settings(
    values: &std::collections::BTreeMap<String, serde_json::Value>,
    strategy: &str,
) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    let prefix = format!("{strategy}/");
    for (key, value) in values {
        if let Some(param) = key.strip_prefix(&prefix) {
            map.insert(param.to_string(), value.clone());
        }
    }
    serde_json::Value::Object(map)
}

pub(crate) fn dispatch_new_game_with_setup(
    ctrl: &mut AppController,
    params: NewGameParams,
    engine_profile_id: Option<String>,
    ai_strategy_settings: Option<(String, serde_json::Value)>,
) {
    if ctrl.is_ogs_analysis_blocked() {
        ctrl.dispatch(UserAction::NewGame(params));
        return;
    }
    if let Some((strategy, settings)) = ai_strategy_settings {
        ctrl.dispatch(UserAction::UpdateAiStrategySettings { strategy, settings });
    }
    if let Some(pid) = engine_profile_id
        && !pid.is_empty()
        && pid != ctrl.config.engine.active_profile_id
    {
        ctrl.dispatch(UserAction::SwitchEngineProfile(pid));
    }
    ctrl.dispatch(UserAction::NewGame(params));
}

fn new_game_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    use crate::i18n::{tr_key, tr_ui};
    let lang = ctrl.config.general.parsed_lang();
    ui.dialog(DLG_NEW_GAME)
        .title(tr_key(lang, "menu:newgame"))
        .children(|ui| {
            let t = ui.theme();
            let mut open_modal_after: Option<ModalId> = None;
            ui.column().gap(10).w_fill().children(|ui| {
                // M9-12: mode tabs — new game / setup position / edit game.
                let mut mode = state.modals.new_game.mode;
                let changed = ui.segmented(&mut mode).children(|group| {
                    group.item(0, tr_key(lang, "newgame"));
                    group.item(1, tr_key(lang, "setupposition"));
                    group.item(2, tr_key(lang, "editgame"));
                });
                if changed && mode != state.modals.new_game.mode {
                    state.modals.new_game.mode = mode;
                    if mode == 2 {
                        sync_edit_game(ctrl, state);
                    } else {
                        // Blank names outside edit mode (upstream
                        // `update_playername`).
                        state.modals.new_game.black_name.clear();
                        state.modals.new_game.white_name.clear();
                    }
                }
                let mode = state.modals.new_game.mode;
                let mut submit_edit = false;
                let body_max_h = dialog_scroll_max_h(ui, 520.0, 210.0);
                ui.scroll().w_fill().max_h(body_max_h).gap(10).children(|ui| {
                let draft = &mut state.modals.new_game;
                // Engine profile selector (new-game mode only).
                if mode == 0 {
                    let cur_backend = match ctrl.config.engine.backend.trim().to_ascii_lowercase().as_str() {
                        "remote" => "remote",
                        "custom" => "custom",
                        _ => "local",
                    };
                    let cur_summary = format!("{cur_backend} · {}v", ctrl.config.engine.max_visits);
                    ui.row().gap(6).w_fill().items_center().children(|ui| {
                        ui.text(tr_ui(lang, "new_game:engine_profile"))
                            .selectable()
                            .text_sm();
                        if !ctrl.config.engine.profiles.is_empty() {
                            let mut opts: Vec<(String, String)> = vec![(
                                String::new(),
                                tr_ui(lang, "new_game:engine_current")
                                    .replace("{summary}", &cur_summary),
                            )];
                            for p in &ctrl.config.engine.profiles {
                                let p_backend = match p.backend.trim().to_ascii_lowercase().as_str() {
                                    "remote" => "remote",
                                    "custom" => "custom",
                                    _ => "local",
                                };
                                opts.push((
                                    p.id.clone(),
                                    format!("{} · {p_backend} {}v", p.name, p.max_visits),
                                ));
                            }
                            let mut sel = draft.engine_profile_id.clone();
                            ui.select(&mut sel, &opts).w_fill();
                            draft.engine_profile_id = sel;
                            if ui
                                .button("")
                                .icon(cpui::IconName::Settings)
                                .small()
                                .ghost()
                                .tooltip(tr_ui(lang, "engine:manage_profiles"))
                                .clicked()
                            {
                                open_modal_after = Some(ModalId::Engine);
                            }
                        } else {
                            ui.text(cur_summary).selectable().text_sm().mono().muted();
                            ui.spacer();
                            if ui
                                .button(tr_ui(lang, "engine:manage_profiles"))
                                .icon(cpui::IconName::Settings)
                                .small()
                                .ghost()
                                .clicked()
                            {
                                open_modal_after = Some(ModalId::Engine);
                            }
                        }
                    });
                }
                // Setup-position mode (1) only consumes the two self-play
                // parameters: the player / rules / komi / board controls
                // have no effect on that dispatch, so they are not rendered
                // (upstream's popup hides the same widgets).
                if mode != 1 {
                    player_selector(ui, draft, &tr_ui(lang, "black_player"), true, lang);
                    player_selector(ui, draft, &tr_ui(lang, "white_player"), false, lang);
                    if draft.black_kind == 2 || draft.white_kind == 2 {
                        let metadata = ctrl.ai_registry.list_metadata();
                        if !metadata.is_empty() {
                            if mode == 0 {
                                let options: Vec<(String, String)> = metadata
                                    .iter()
                                    .map(|m| (m.key.to_string(), kata_core::tr(lang, m.key)))
                                    .collect();
                                let missing_hm = human_model_missing_for_draft(ctrl, draft);
                                let cur_settings =
                                    draft_ai_settings(&draft.ai_values, &draft.ai_strategy);
                                let est_rank = ctrl
                                    .ai_registry
                                    .estimate_rank(&draft.ai_strategy, &cur_settings)
                                    .map(|r| kata_ai::format_rank_label(r, lang))
                                    .unwrap_or_else(|| "-".to_string());
                                let selected_meta =
                                    metadata.iter().find(|m| m.key == draft.ai_strategy);
                                ui.container(
                                    cpui::Style::column()
                                        .w_fill()
                                        .p(10)
                                        .gap(8)
                                        .bg(t.muted)
                                        .border(1, t.border)
                                        .rounded(t.radius),
                                )
                                .children(|ui| {
                                    // Row 1: strategy dropdown + live estimated rank badge + More…
                                    ui.row().gap(6).w_fill().items_center().children(|ui| {
                                        ui.text(tr_key(lang, "aistrategy"))
                                            .selectable()
                                            .text_sm();
                                        let mut strategy = draft.ai_strategy.clone();
                                        ui.select(&mut strategy, &options).w_fill();
                                        draft.ai_strategy = strategy;
                                        crate::cpui_compat::badge_pill(
                                            ui,
                                            &est_rank,
                                            t.accent,
                                            t.foreground,
                                        );
                                        if ui
                                            .button(tr_ui(lang, "new_game:ai_more_params"))
                                            .small()
                                            .ghost()
                                            .clicked()
                                        {
                                            open_modal_after = Some(ModalId::Ai);
                                        }
                                    });
                                    if selected_meta.is_some_and(|m| m.uses_human_model)
                                        && missing_hm
                                    {
                                        crate::cpui_compat::badge_pill(
                                            ui,
                                            &tr_ui(lang, "needs_human_model"),
                                            cpui::Color::hex(0xD97706),
                                            t.foreground,
                                        );
                                    }
                                    // Row 2: quick-rank preset strip.
                                    let cur_kyu = draft
                                        .ai_values
                                        .get("ai:p:rank/kyu_rank")
                                        .and_then(|v| v.as_f64())
                                        .map(|x| x.round() as i32);
                                    let cur_human_kyu = draft
                                        .ai_values
                                        .get("ai:human/human_kyu_rank")
                                        .and_then(|v| v.as_f64())
                                        .map(|x| x.round() as i32);
                                    let presets: [Option<i32>; 6] = [
                                        Some(15),
                                        Some(10),
                                        Some(5),
                                        Some(0),
                                        Some(-2),
                                        None,
                                    ];
                                    ui.flow().w_fill().gap(4).items_center().children(|ui| {
                                        ui.text(tr_ui(lang, "new_game:ai_strength"))
                                            .selectable()
                                            .text_size(11.0)
                                            .muted();
                                        for preset in presets {
                                            let (key_id, lbl, active) = match preset {
                                                Some(k) => (
                                                    format!("ng-preset-{k}"),
                                                    kata_ai::format_rank_label(1.0 - k as f64, lang),
                                                    (draft.ai_strategy == "ai:p:rank"
                                                        && cur_kyu == Some(k))
                                                        || (draft.ai_strategy == "ai:human"
                                                            && cur_human_kyu == Some(k)),
                                                ),
                                                None => (
                                                    "ng-preset-full".to_string(),
                                                    tr_ui(lang, "new_game:ai_full"),
                                                    draft.ai_strategy == "ai:default",
                                                ),
                                            };
                                            ui.key(key_id, |ui| {
                                                let mut btn = ui.button(lbl).small();
                                                if active {
                                                    btn = btn.primary();
                                                }
                                                if btn.clicked() {
                                                    match preset {
                                                        None => {
                                                            draft.ai_strategy =
                                                                "ai:default".to_string();
                                                        }
                                                        Some(k) => {
                                                            if draft.ai_strategy == "ai:human"
                                                                && !missing_hm
                                                            {
                                                                draft.ai_values.insert(
                                                                    "ai:human/human_kyu_rank"
                                                                        .to_string(),
                                                                    serde_json::json!(k),
                                                                );
                                                            } else {
                                                                draft.ai_strategy =
                                                                    "ai:p:rank".to_string();
                                                                draft.ai_values.insert(
                                                                    "ai:p:rank/kyu_rank"
                                                                        .to_string(),
                                                                    serde_json::json!(k),
                                                                );
                                                            }
                                                        }
                                                    }
                                                }
                                            });
                                        }
                                    });
                                    // Row 3: up to 2 key strength param sliders for selected strategy.
                                    if let Some(meta) =
                                        metadata.iter().find(|m| m.key == draft.ai_strategy)
                                    {
                                        if meta.params.is_empty() {
                                            ui.text(tr_ui(lang, "new_game:ai_full_hint"))
                                                .selectable()
                                                .text_size(11.0)
                                                .muted();
                                        } else {
                                            let key_params: Vec<_> = meta
                                                .params
                                                .iter()
                                                .filter(|p| p.is_key_property)
                                                .take(2)
                                                .collect();
                                            let shown: Vec<_> = if key_params.is_empty() {
                                                meta.params.iter().take(1).collect()
                                            } else {
                                                key_params
                                            };
                                            for p in shown {
                                                ui.key(format!("ng-ai-{}-{}", meta.key, p.key), |ui| {
                                                    settings::render_ai_param_row(
                                                        ui,
                                                        &mut draft.ai_values,
                                                        meta.key,
                                                        p,
                                                        lang,
                                                    );
                                                });
                                            }
                                        }
                                    }
                                });
                            } else {
                                let options: Vec<(String, String)> = metadata
                                    .iter()
                                    .map(|m| (m.key.to_string(), kata_core::tr(lang, m.key)))
                                    .collect();
                                ui.row().gap(8).w_fill().items_center().children(|ui| {
                                    ui.text(tr_key(lang, "aistrategy")).selectable().text_sm();
                                    let mut strategy = draft.ai_strategy.clone();
                                    ui.select(&mut strategy, &options).w_fill();
                                    draft.ai_strategy = strategy;
                                });
                            }
                        }
                    }
                    // M9-13: PB/PW name inputs (edit-game + new-game, upstream
                    // popups.kv:772-787).
                    ui.row().gap(8).w_fill().items_center().children(|ui| {
                        ui.text(tr_key(lang, "player names")).selectable().text_sm();
                        let mut black = draft.black_name.clone();
                        if ui
                            .text_input(&mut black)
                            .w_fill()
                            .placeholder(tr_key(lang, "black player name hint"))
                            .submitted()
                            && mode == 2
                        {
                            submit_edit = true;
                        }
                        draft.black_name = black;
                        let mut white = draft.white_name.clone();
                        if ui
                            .text_input(&mut white)
                            .w_fill()
                            .placeholder(tr_key(lang, "white player name hint"))
                            .submitted()
                            && mode == 2
                        {
                            submit_edit = true;
                        }
                        draft.white_name = white;
                    });
                    // Ruleset select: Chinese default first (see
                    // `ruleset_from_index`). Switching the ruleset resets the
                    // komi to that ruleset's default — only on an actual
                    // change, never per frame, so hand-entered komi survives.
                    let rulesets = [
                        (0usize, tr_key(lang, "chinese")),
                        (1, tr_key(lang, "japanese")),
                        (2, tr_key(lang, "korean")),
                        (3, tr_key(lang, "aga")),
                        (4, tr_key(lang, "tromp-taylor")),
                        (5, tr_key(lang, "new zealand")),
                        (6, tr_key(lang, "stone_scoring")),
                        (7, tr_key(lang, "ancient-area")),
                    ];
                    ui.row().gap(8).w_fill().items_center().children(|ui| {
                        ui.text(tr_key(lang, "ruleset")).selectable().text_sm();
                        let ruleset_before = draft.ruleset;
                        let mut ruleset = draft.ruleset;
                        ui.select(&mut ruleset, &rulesets).w_fill();
                        draft.ruleset = ruleset;
                        if draft.ruleset != ruleset_before {
                            if draft.ruleset == 7 {
                                draft.handicap = 0;
                                draft.komi = 0.0;
                            } else if draft.handicap < 2 {
                                draft.komi = default_komi(draft.ruleset, draft.handicap);
                            }
                        }
                    });
                    // Komi + M9-14 quick chips (upstream popups.kv:804-820).
                    ui.row().gap(8).w_fill().items_center().children(|ui| {
                        ui.text(tr_key(lang, "komi")).selectable().text_sm();
                        let mut komi = draft.komi as f32;
                        ui.number_input(&mut komi, -30.0..=30.0).decimals(1).w(110);
                        draft.komi = komi as f64;
                        for preset in [0.5f64, 6.5, 7.5] {
                            if ui.button(format!("{preset}")).small().clicked() {
                                draft.komi = preset;
                            }
                        }
                    });
                }
                // Board setup (size + handicap) applies to the new-game
                // dispatch only: hidden in edit-game AND setup-position modes
                // (upstream `board_setup_section` HideyBoxLayout).
                if mode == 0 {
                    let mut size_value = draft.size_index;
                    let changed = ui.segmented(&mut size_value).children(|group| {
                        group.item(0, "9×9");
                        group.item(1, "13×13");
                        group.item(2, "19×19");
                        group.item(3, tr_ui(lang, "custom"));
                    });
                    if changed {
                        draft.size_index = size_value;
                    }
                    if draft.size_index == 3 {
                        ui.row().gap(8).w_fill().items_center().children(|ui| {
                            ui.text(tr_ui(lang, "width")).selectable().text_sm();
                            let mut w = draft.custom_w as i64;
                            ui.number_input(&mut w, 5..=37).w(90);
                            draft.custom_w = w.clamp(5, 37) as u32;
                            ui.text(tr_ui(lang, "height")).selectable().text_sm();
                            let mut h = draft.custom_h as i64;
                            ui.number_input(&mut h, 5..=37).w(90);
                            draft.custom_h = h.clamp(5, 37) as u32;
                        });
                    }
                    // Handicap + M9-14 quick chips with komi linkage
                    // (upstream popups.kv:845-872). The linkage fires only on
                    // an actual handicap change: 2+ stones force komi 0.5,
                    // dropping below 2 restores the ruleset default.
                    ui.row().gap(8).w_fill().items_center().children(|ui| {
                        ui.text(tr_ui(lang, "handicap")).selectable().text_sm();
                        let handicap_before = draft.handicap;
                        let mut handicap = draft.handicap as i64;
                        ui.number_input(&mut handicap, 0..=9).w(90);
                        draft.handicap = handicap.clamp(0, 9) as u32;
                        if draft.handicap != handicap_before {
                            draft.komi = default_komi(draft.ruleset, draft.handicap);
                        }
                        for preset in [0u32, 2, 4, 9] {
                            if ui.button(format!("{preset}")).small().clicked() {
                                draft.handicap = preset;
                                draft.komi = default_komi(draft.ruleset, preset);
                            }
                        }
                    });
                }
                if mode == 2 {
                    // M9-15: clear-cache-and-restart checkbox (edit-game
                    // mode; the `EditGameRules` action consumes it).
                    let mut clear_cache = draft.clear_cache;
                    ui.checkbox(&mut clear_cache, tr_key(lang, "clear cache"));
                    draft.clear_cache = clear_cache;
                    ui.text(tr_key(lang, "avoids replaying")).selectable().text_sm();
                }
                if mode == 1 {
                    // M9-12/M2-19: setup-position parameters (upstream
                    // popups.kv:886-905: move number 50..251, black score
                    // -150..150).
                    ui.text(tr_key(lang, "setup position explanation")).selectable()
                        .text_sm();
                    ui.row().gap(8).w_fill().items_center().children(|ui| {
                        ui.text(tr_key(lang, "setup position move number")).selectable()
                            .text_sm()
                            .w(150.0);
                        let mut until = draft.setup_until_move as i64;
                        ui.number_input(&mut until, 1..=500).w(110);
                        draft.setup_until_move = until.clamp(1, 500) as usize;
                    });
                    ui.row().gap(8).w_fill().items_center().children(|ui| {
                        ui.text(tr_key(lang, "setup position black score")).selectable()
                            .text_sm()
                            .w(150.0);
                        let mut advantage = draft.setup_b_advantage as f32;
                        ui.number_input(&mut advantage, -150.0..=150.0)
                            .decimals(1)
                            .w(110);
                        draft.setup_b_advantage = advantage as f64;
                    });
                }
                });
                ui.row().gap(8).w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "cancel")).clicked() {
                        ui.close_dialog(DLG_NEW_GAME);
                    }
                    let submit_label = match mode {
                        1 => tr_key(lang, "setupposition"),
                        2 => tr_key(lang, "editgame"),
                        _ => tr_ui(lang, "start_game"),
                    };
                    let enter_submit = mode == 2 && submit_edit;
                    if ui.button(submit_label).primary().clicked() || enter_submit {
                        let draft = state.modals.new_game.clone();
                        if human_model_required(ctrl, &draft) {
                            // M9-32: do not start; guide the user to the
                            // engine settings instead (upstream returns
                            // early from update_config).
                            state.modals.request(ModalId::HumanModelPrompt);
                            return;
                        }
                        let ruleset = ruleset_from_index(draft.ruleset);
                        match mode {
                            1 => {
                                ctrl.dispatch(UserAction::SetupPosition {
                                    until_move: draft.setup_until_move,
                                    target_b_advantage: draft.setup_b_advantage,
                                });
                            }
                            2 => {
                                // M9-12/M9-13: edit the running game's rules
                                // and player names.
                                ctrl.dispatch(UserAction::EditGameRules {
                                    komi: draft.komi,
                                    handicap: draft.handicap.clamp(0, 9) as u8,
                                    ruleset,
                                    black_name: draft.black_name.trim().to_string(),
                                    white_name: draft.white_name.trim().to_string(),
                                    clear_cache: draft.clear_cache,
                                });
                            }
                            _ => {
                                let size = match draft.size_index {
                                    0 => kata_core::BoardSize::square(9),
                                    1 => kata_core::BoardSize::square(13),
                                    2 => kata_core::BoardSize::square(19),
                                    _ => kata_core::BoardSize::new(
                                        draft.custom_w.clamp(5, 37) as u8,
                                        draft.custom_h.clamp(5, 37) as u8,
                                    ),
                                };
                                let (black_type, black_subtype) =
                                    player_type_from_kind(draft.black_kind, &draft.ai_strategy);
                                let (white_type, white_subtype) =
                                    player_type_from_kind(draft.white_kind, &draft.ai_strategy);
                                let has_ai = draft.black_kind == 2 || draft.white_kind == 2;
                                let ai_strategy_settings = has_ai.then(|| {
                                    (
                                        draft.ai_strategy.clone(),
                                        draft_ai_settings(&draft.ai_values, &draft.ai_strategy),
                                    )
                                });
                                let engine_profile_id = (!draft.engine_profile_id.is_empty())
                                    .then(|| draft.engine_profile_id.clone());
                                // M9-13: hand the PB/PW names to the new game
                                // (empty input -> None keeps the default
                                // display name).
                                let name = |raw: &str| {
                                    let trimmed = raw.trim();
                                    (!trimmed.is_empty()).then(|| trimmed.to_string())
                                };
                                let params = NewGameParams {
                                    board_size: size,
                                    komi: draft.komi,
                                    handicap: draft.handicap.clamp(0, 9) as u8,
                                    ruleset,
                                    black_type,
                                    black_subtype,
                                    white_type,
                                    white_subtype,
                                    black_name: name(&draft.black_name),
                                    white_name: name(&draft.white_name),
                                };
                                if ctrl.game.tree.nodes.len() > 1 {
                                    state.modals.pending_confirm =
                                        Some(tree_zoom::ConfirmAction::NewGameWithMoves {
                                            params,
                                            engine_profile_id,
                                            ai_strategy_settings,
                                        });
                                    state.modals.request(ModalId::Confirm);
                                } else {
                                    dispatch_new_game_with_setup(
                                        ctrl,
                                        params,
                                        engine_profile_id,
                                        ai_strategy_settings,
                                    );
                                }
                            }
                        }
                        ui.close_dialog(DLG_NEW_GAME);
                        if enter_submit {
                            ui.request_repaint();
                        }
                    }
                });
            });
            if let Some(mid) = open_modal_after {
                ui.close_dialog(DLG_NEW_GAME);
                state.modals.request(mid);
            }
        });
}

/// M9-32: human-model guidance prompt (upstream `prompt_for_human_model`,
/// popups.py:306-359). Rendered above the still-open new-game dialog.
fn human_model_prompt_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    use crate::i18n::tr_key;
    let lang = ctrl.config.general.parsed_lang();
    ui.dialog(DLG_HUMAN_MODEL_PROMPT)
        .title(tr_key(lang, "engine settings"))
        .children(|ui| {
            ui.column().gap(12).w_fill().children(|ui| {
                ui.text(tr_key(lang, "human model prompt")).selectable().text_sm();
                ui.row().gap(8).w_fill().justify_end().children(|ui| {
                    if ui.button(tr_key(lang, "human model cancel")).clicked() {
                        ui.close_dialog(DLG_HUMAN_MODEL_PROMPT);
                    }
                    if ui
                        .button(tr_key(lang, "human model open settings"))
                        .primary()
                        .clicked()
                    {
                        ui.close_dialog(DLG_HUMAN_MODEL_PROMPT);
                        // Upstream dismisses the new-game popup too before
                        // opening the engine settings.
                        ui.close_dialog(DLG_NEW_GAME);
                        state.modals.request(ModalId::Engine);
                    }
                });
            });
        });
}

fn player_selector(
    ui: &mut Ui<'_>,
    draft: &mut NewGameDraft,
    label: &str,
    black: bool,
    lang: kata_core::Lang,
) {
    use crate::i18n::{tr_key, tr_ui};
    ui.row().gap(8).w_fill().items_center().children(|ui| {
        let stone_fill = if black {
            cpui::Color::hex(0x1A1A1E)
        } else {
            cpui::Color::hex(0xF4F2EC)
        };
        let border = if black {
            cpui::Color::hex(0x1A1A1E)
        } else {
            cpui::Color::hex(0x64748B)
        };
        ui.canvas(18, 18).pointer_events_none().paint(move |p| {
            p.rounded(cpui::Rect::new(2.0, 2.0, 14.0, 14.0), 7.0, stone_fill);
            p.circle((9.0, 9.0), 7.0, 1.4, border);
        });
        ui.text(label).selectable().text_sm();
        let mut kind = if black {
            draft.black_kind
        } else {
            draft.white_kind
        };
        let changed = ui.segmented(&mut kind).small().children(|group| {
            group.item(0, tr_key(lang, "player:human"));
            group.item(1, tr_ui(lang, "teach_short"));
            group.item(2, tr_key(lang, "player:ai"));
        });
        if changed {
            if black {
                draft.black_kind = kind;
            } else {
                draft.white_kind = kind;
            }
        }
    });
}

fn timer_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    use crate::i18n::{tr_key, tr_ui};
    let lang = ctrl.config.general.parsed_lang();
    ui.dialog(DLG_TIMER)
        .title(tr_key(lang, "menu:clocksettings"))
        .children(|ui| {
            ui.column().gap(10).w_fill().children(|ui| {
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_ui(lang, "main_time_min")).selectable().text_sm().w(128.0);
                    let mut main = state.modals.timer.main_time_min as i64;
                    ui.number_input(&mut main, 0..=600).w(120);
                    state.modals.timer.main_time_min = main.clamp(0, 600) as u32;
                });
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_ui(lang, "byo_sec")).selectable().text_sm().w(128.0);
                    let mut len = state.modals.timer.byo_length as i64;
                    ui.number_input(&mut len, 5..=120).w(120);
                    state.modals.timer.byo_length = len.clamp(5, 120) as u32;
                });
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_ui(lang, "byo_periods")).selectable().text_sm().w(128.0);
                    let mut periods = state.modals.timer.byo_periods as i64;
                    ui.number_input(&mut periods, 0..=10).w(120);
                    state.modals.timer.byo_periods = periods.clamp(0, 10) as u32;
                });
                // M9-17: minimum think time in seconds.
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_key(lang, "minimal time use")).selectable().text_sm().w(128.0);
                    let mut minimal = state.modals.timer.minimal_use as i64;
                    ui.number_input(&mut minimal, 0..=600).w(120);
                    state.modals.timer.minimal_use = minimal.clamp(0, 600) as u32;
                });
                ui.separator();
                let mut stone_sound = state.modals.timer.stone_sound;
                ui.switch(&mut stone_sound, tr_ui(lang, "stone_sound"));
                state.modals.timer.stone_sound = stone_sound;
                let mut sound = state.modals.timer.sound;
                ui.switch(&mut sound, tr_ui(lang, "countdown_sound"));
                state.modals.timer.sound = sound;
                ui.row().gap(8).w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "cancel")).clicked() {
                        ui.close_dialog(DLG_TIMER);
                    }
                    if ui.button(tr_ui(lang, "save")).primary().clicked() {
                        let draft = state.modals.timer.clone();
                        ctrl.config.timer.main_time = draft.main_time_min;
                        ctrl.config.timer.byo_length = draft.byo_length;
                        ctrl.config.timer.byo_periods = draft.byo_periods;
                        ctrl.config.timer.minimal_use = draft.minimal_use;
                        ctrl.config.general.stone_sound = draft.stone_sound;
                        ctrl.config.timer.sound = draft.sound;
                        // Saved timer settings reset the clocks (P0-4).
                        ctrl.reset_clocks();
                        ctrl.persist_config();
                        ui.close_dialog(DLG_TIMER);
                    }
                });
            });
        });
}

fn reanalyze_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    use crate::i18n::{tr_key, tr_ui};
    let lang = ctrl.config.general.parsed_lang();
    ui.dialog(DLG_REANALYZE)
        .title(tr_key(lang, "analysis:game"))
        .children(|ui| {
            ui.column().gap(10).w_fill().children(|ui| {
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_key(lang, "reanalyze max visits")).selectable().text_sm();
                    let mut visits = state.modals.reanalyze.visits as i64;
                    ui.number_input(&mut visits, 10..=100_000).w(140);
                    state.modals.reanalyze.visits = visits.clamp(10, 100_000) as u32;
                });
                let mut mistakes = state.modals.reanalyze.mistakes_only;
                ui.checkbox(&mut mistakes, tr_ui(lang, "mistakes_only"));
                state.modals.reanalyze.mistakes_only = mistakes;
                let mut use_range = state.modals.reanalyze.use_range;
                ui.checkbox(&mut use_range, tr_ui(lang, "limit_range"));
                state.modals.reanalyze.use_range = use_range;
                if state.modals.reanalyze.use_range {
                    ui.row().gap(8).w_fill().items_center().children(|ui| {
                        let mut start = state.modals.reanalyze.range_start as i64;
                        ui.number_input(&mut start, 0..=999).w(100);
                        state.modals.reanalyze.range_start = start.clamp(0, 999) as u32;
                        ui.text(tr_ui(lang, "range_to")).selectable().text_sm();
                        let mut end = state.modals.reanalyze.range_end as i64;
                        ui.number_input(&mut end, 0..=999).w(100);
                        state.modals.reanalyze.range_end = end.clamp(0, 999) as u32;
                    });
                }
                ui.row().gap(8).w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "cancel")).clicked() {
                        ui.close_dialog(DLG_REANALYZE);
                    }
                    if ui.button(tr_ui(lang, "start_analysis")).primary().clicked() {
                        let draft = state.modals.reanalyze.clone();
                        let range = draft.use_range.then(|| {
                            let (a, b) = (draft.range_start, draft.range_end);
                            (a.min(b) as usize, a.max(b) as usize)
                        });
                        ctrl.dispatch(UserAction::ReAnalyzeGame {
                            visits: draft.visits,
                            mistakes_only: draft.mistakes_only,
                            move_range: range,
                        });
                        ui.close_dialog(DLG_REANALYZE);
                    }
                });
            });
        });
}

fn tsumego_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    use crate::i18n::{tr_key, tr_ui};
    let lang = ctrl.config.general.parsed_lang();
    ui.dialog(DLG_TSUMEGO)
        .title(tr_key(lang, "analysis:tsumegoframe"))
        .children(|ui| {
            ui.column().gap(10).w_fill().children(|ui| {
                let mut ko = state.modals.tsumego.ko;
                ui.checkbox(&mut ko, tr_key(lang, "tsumego:ko"));
                state.modals.tsumego.ko = ko;
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_ui(lang, "wall_margin")).selectable().text_sm();
                    let mut margin = state.modals.tsumego.margin as f32;
                    ui.slider(&mut margin, -2.0..=5.0).w_fill();
                    state.modals.tsumego.margin = margin.round() as i32;
                    ui.text(format!("{}", state.modals.tsumego.margin)).selectable()
                        .text_sm()
                        .w(24.0);
                });
                ui.row().gap(8).w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "cancel")).clicked() {
                        ui.close_dialog(DLG_TSUMEGO);
                    }
                    if ui.button(tr_ui(lang, "generate")).primary().clicked() {
                        let draft = state.modals.tsumego;
                        ctrl.dispatch(UserAction::ApplyTsumegoFrame {
                            ko: draft.ko,
                            margin: draft.margin,
                        });
                        ui.close_dialog(DLG_TSUMEGO);
                    }
                });
            });
        });
}

/// Engine troubleshooting page (upstream `webbrowser` "engine:help" map,
/// __main__.py:960-968: HOMEPAGE + "/blob/master/ENGINE.md").
const ENGINE_HELP_URL: &str = "https://github.com/dwdcth/lanke#katago-engine-setup";

fn recovery_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    use crate::controller::EngineRecoveryKind;
    use crate::i18n::tr_ui;
    let lang = ctrl.config.general.parsed_lang();
    let kind = state.modals.recovery_kind;
    let backend_raw = state.modals.recovery_engine_type.trim();
    let remote = backend_raw.eq_ignore_ascii_case("remote")
        || matches!(kind, EngineRecoveryKind::RemoteDisconnected);
    let is_custom = backend_raw.eq_ignore_ascii_case("custom");
    let message = state.modals.recovery_message.clone();
    let code = state.modals.recovery_code.clone();
    let title = match kind {
        EngineRecoveryKind::NotInstalled => tr_ui(lang, "engine_setup:title_missing"),
        EngineRecoveryKind::ModelMissing => tr_ui(lang, "engine_setup:title_model_missing"),
        EngineRecoveryKind::ConfigMissing => tr_ui(lang, "engine_setup:title_config_missing"),
        EngineRecoveryKind::RemoteDisconnected => tr_ui(lang, "engine_recovery:remote_title"),
        EngineRecoveryKind::Crashed => tr_ui(lang, "engine_recovery"),
    };
    let shown = ui.dialog(DLG_RECOVERY).title(title).children(|ui| {
        let t = ui.theme();
        ui.column().gap(12).w_fill().children(|ui| {
            match kind {
                EngineRecoveryKind::NotInstalled
                | EngineRecoveryKind::ModelMissing
                | EngineRecoveryKind::ConfigMissing => {
                    let body_key = match kind {
                        EngineRecoveryKind::NotInstalled => "engine_setup:body_missing",
                        EngineRecoveryKind::ModelMissing => "engine_setup:body_model_missing",
                        _ => "engine_setup:body_config_missing",
                    };
                    ui.text(tr_ui(lang, body_key)).selectable().text_sm();
                    ui.container(
                        cpui::Style::column()
                            .w_fill()
                            .p(10)
                            .gap(6)
                            .bg(t.muted)
                            .border(1, t.border)
                            .rounded(t.radius_sm),
                    )
                    .children(|ui| {
                        ui.text(tr_ui(lang, "engine_setup:offline_tip"))
                            .selectable()
                            .text_sm()
                            .muted();
                    });
                    if !message.is_empty() {
                        ui.text(message.clone())
                            .selectable()
                            .text_size(11.5)
                            .mono()
                            .muted();
                    }
                    ui.row().gap(8).w_fill().justify_end().children(|ui| {
                        if matches!(
                            kind,
                            EngineRecoveryKind::NotInstalled | EngineRecoveryKind::ModelMissing
                        ) && !remote
                            && !is_custom
                        {
                            if ui
                                .button(tr_ui(lang, "engine_setup:one_click_download"))
                                .primary()
                                .clicked()
                            {
                                ui.close_dialog(DLG_RECOVERY);
                                state.modals.settings.engine.backend = 0;
                                state.modals.settings.download.start_requested = true;
                                state.modals.request(ModalId::Engine);
                            }
                            if ui.button(tr_ui(lang, "engine_setup:manual_setup")).clicked() {
                                ui.close_dialog(DLG_RECOVERY);
                                state.modals.request(ModalId::Engine);
                            }
                            if ui.button(tr_ui(lang, "engine_setup:not_now")).clicked() {
                                ui.close_dialog(DLG_RECOVERY);
                            }
                        } else {
                            if ui
                                .button(tr_ui(lang, "open_engine_settings"))
                                .primary()
                                .clicked()
                            {
                                ui.close_dialog(DLG_RECOVERY);
                                state.modals.request(ModalId::Engine);
                            }
                            if ui.button(tr_ui(lang, "engine_setup:not_now")).clicked() {
                                ui.close_dialog(DLG_RECOVERY);
                            }
                        }
                    });
                }
                EngineRecoveryKind::Crashed | EngineRecoveryKind::RemoteDisconnected => {
                    let heading_key = if remote {
                        "engine_recovery:remote_heading"
                    } else {
                        "engine_recovery:crash_heading"
                    };
                    let hint_key = if remote {
                        "engine_recovery:remote_hint"
                    } else {
                        "engine_recovery:crash_hint"
                    };
                    ui.text(tr_ui(lang, heading_key)).selectable().text_sm();
                    let code_non_empty = code.as_deref().filter(|c| !c.trim().is_empty());
                    if !message.is_empty() || code_non_empty.is_some() {
                        ui.container(
                            cpui::Style::column()
                                .w_fill()
                                .p(10)
                                .gap(4)
                                .bg(t.muted)
                                .border(1, t.danger.alpha(0.35))
                                .rounded(t.radius_sm),
                        )
                        .children(|ui| {
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                ui.text(tr_ui(lang, "engine_recovery:error_detail"))
                                    .text_size(11.5)
                                    .font_semibold()
                                    .muted();
                                ui.spacer();
                                if let Some(c) = code_non_empty {
                                    ui.text(
                                        tr_ui(lang, "engine_recovery:exit_code")
                                            .replace("{code}", c),
                                    )
                                    .selectable()
                                    .text_size(11.5)
                                    .mono()
                                    .text_color(t.danger);
                                }
                            });
                            if !message.is_empty() {
                                ui.text(message.clone())
                                    .selectable()
                                    .text_size(12.0)
                                    .mono()
                                    .text_color(t.danger);
                            }
                        });
                    }
                    let opencl_eigen = if !remote
                        && !is_custom
                        && matches!(kind, EngineRecoveryKind::Crashed)
                        && kata_engine::is_opencl_failure(&message, code.as_deref())
                    {
                        kata_engine::download::eigen_fallback_asset_id(
                            std::env::consts::OS,
                            std::env::consts::ARCH,
                        )
                    } else {
                        None
                    };
                    if opencl_eigen.is_some() {
                        ui.container(
                            cpui::Style::column()
                                .w_fill()
                                .p(10)
                                .gap(4)
                                .bg(t.accent.alpha(0.08))
                                .border(1, t.accent.alpha(0.35))
                                .rounded(t.radius_sm),
                        )
                        .children(|ui| {
                            ui.text(tr_ui(lang, "engine_recovery:opencl_fallback_hint"))
                                .selectable()
                                .text_sm();
                        });
                    }
                    ui.text(tr_ui(lang, hint_key))
                        .selectable()
                        .text_sm()
                        .muted();
                    ui.flow().gap(8).w_fill().children(|ui| {
                        if let Some(eigen_id) = opencl_eigen {
                            if ui
                                .button(tr_ui(lang, "engine_recovery:switch_eigen_btn"))
                                .primary()
                                .clicked()
                            {
                                ui.close_dialog(DLG_RECOVERY);
                                state.modals.settings.engine.backend = 0;
                                state.modals.settings.download.selected_katago_asset_id =
                                    eigen_id.to_string();
                                state.modals.settings.download.force_overwrite_binary = true;
                                state.modals.settings.download.start_requested = true;
                                state.modals.request(ModalId::Engine);
                            }
                            if ui.button(tr_ui(lang, "restart_engine")).clicked() {
                                ctrl.dispatch(UserAction::RestartEngine);
                                ui.close_dialog(DLG_RECOVERY);
                            }
                        } else if ui.button(tr_ui(lang, "restart_engine")).primary().clicked() {
                            ctrl.dispatch(UserAction::RestartEngine);
                            ui.close_dialog(DLG_RECOVERY);
                        }
                        if ui.button(tr_ui(lang, "open_engine_settings")).clicked() {
                            ui.close_dialog(DLG_RECOVERY);
                            state.modals.request(ModalId::Engine);
                        }
                        // M9-31: help page external link.
                        if ui.button(tr_ui(lang, "help_docs")).clicked() {
                            crate::views::controls::open_external_url(ENGINE_HELP_URL);
                        }
                        if ui.button(tr_ui(lang, "ignore")).clicked() {
                            ui.close_dialog(DLG_RECOVERY);
                        }
                    });
                }
            }
        });
    });
    // M5-44 dedupe flag: `children` returns None once the dialog has fully
    // closed (including the fade-out), which is when a new engine error may
    // take the dialog over again.
    state.modals.recovery_open = shown.is_some();
}

fn save_dojo_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    use crate::i18n::tr_ui;
    use cpui::Style;
    use kata_core::DojoTopic;
    let lang = ctrl.config.general.parsed_lang();
    ui.dialog(DLG_SAVE_DOJO)
        .title(tr_ui(lang, "save_dojo:title"))
        .children(|ui| {
            let t = ui.theme();
            let stone_count = ctrl.game.board.stones().len();
            let var_count = ctrl.game.tree.node(ctrl.game.current).children.len();
            let has_roi = ctrl.game.region_of_interest.is_some();
            let topics = [
                (DojoTopic::LifeDeath, tr_ui(lang, "save_dojo:topic_ld")),
                (DojoTopic::Tesuji, tr_ui(lang, "save_dojo:topic_ts")),
                (DojoTopic::Endgame, tr_ui(lang, "save_dojo:topic_eg")),
                (DojoTopic::Ko, tr_ui(lang, "save_dojo:topic_ko")),
            ];
            ui.column().w_fill().gap(10).children(|ui| {
                let mut submit_save = false;
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.container(Style::row().w(68.0).items_center()).children(|ui| {
                        ui.text(tr_ui(lang, "save_dojo:name")).text_sm().muted();
                    });
                    submit_save |= ui
                        .text_input(&mut state.modals.save_dojo.title)
                        .w_fill()
                        .submitted();
                });

                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.container(Style::row().w(68.0).items_center()).children(|ui| {
                        ui.text(tr_ui(lang, "save_dojo:topic")).text_sm().muted();
                    });
                    ui.segmented(&mut state.modals.save_dojo.topic_idx)
                        .small()
                        .children(|g| {
                            for (i, (_, lbl)) in topics.iter().enumerate() {
                                g.item(i, lbl.clone());
                            }
                        });
                });

                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.container(Style::row().w(68.0).items_center()).children(|ui| {
                        ui.text(tr_ui(lang, "save_dojo:rank")).text_sm().muted();
                    });
                    submit_save |= ui
                        .text_input(&mut state.modals.save_dojo.rank_label)
                        .w(76.0)
                        .mono()
                        .submitted();
                    ui.flow().gap(4).w_fill().children(|ui| {
                        for preset in ["15K", "10K", "5K", "1D", "3D"] {
                            ui.key(preset, |ui| {
                                let active = state.modals.save_dojo.rank_label.trim() == preset;
                                let mut b = ui.button(preset).small();
                                if active {
                                    b = b.primary();
                                } else {
                                    b = b.ghost();
                                }
                                if b.clicked() {
                                    state.modals.save_dojo.rank_label = preset.to_string();
                                }
                            });
                        }
                    });
                });

                ui.container(
                    Style::row()
                        .w_fill()
                        .p(8)
                        .bg(t.muted)
                        .border(1, t.border)
                        .rounded(t.radius_sm),
                )
                .children(|ui| {
                    let roi_tag = if has_roi {
                        crate::i18n::tr_bi(lang, " · 已含局部 ROI", " · ROI included")
                    } else {
                        String::new()
                    };
                    let info = tr_ui(lang, "save_dojo:hint")
                        .replace("{stones}", &stone_count.to_string())
                        .replace("{vars}", &var_count.to_string())
                        + &roi_tag;
                    ui.text(info).text_size(11.0).muted();
                });

                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "cancel")).clicked() {
                        ui.close_dialog(DLG_SAVE_DOJO);
                    }
                    let topic = topics
                        .get(state.modals.save_dojo.topic_idx)
                        .map(|(tp, _)| *tp)
                        .unwrap_or(DojoTopic::LifeDeath);
                    let title_empty = state.modals.save_dojo.title.trim().is_empty();
                    if ui
                        .button(tr_ui(lang, "save_dojo:save_only"))
                        .disabled(title_empty)
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::SaveEditedToDojo {
                            title: state.modals.save_dojo.title.clone(),
                            topic,
                            rank_label: state.modals.save_dojo.rank_label.clone(),
                            open_after: false,
                        });
                        ui.close_dialog(DLG_SAVE_DOJO);
                    }
                    if (!title_empty && submit_save)
                        || ui
                            .button(tr_ui(lang, "save_dojo:save_open"))
                            .primary()
                            .disabled(title_empty)
                            .clicked()
                    {
                        ctrl.dispatch(UserAction::SaveEditedToDojo {
                            title: state.modals.save_dojo.title.clone(),
                            topic,
                            rank_label: state.modals.save_dojo.rank_label.clone(),
                            open_after: true,
                        });
                        ui.close_dialog(DLG_SAVE_DOJO);
                    }
                });
            });
        });
}

fn desktop_shortcut_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    use crate::i18n::tr_ui;
    let lang = ctrl.config.general.parsed_lang();
    ui.dialog(DLG_DESKTOP_SHORTCUT)
        .title(tr_ui(lang, "shortcut:dialog_title"))
        .children(|ui| {
            ui.column().w_fill().gap(12).children(|ui| {
                ui.text(tr_ui(lang, "shortcut:dialog_desc"))
                    .selectable()
                    .text_sm();
                let mut auto = state.modals.desktop_shortcut.auto_on_startup;
                ui.switch(&mut auto, tr_ui(lang, "shortcut:auto_toggle"))
                    .tooltip(tr_ui(lang, "shortcut:auto_tip"));
                state.modals.desktop_shortcut.auto_on_startup = auto;
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "shortcut:skip_btn")).ghost().clicked() {
                        ctrl.config.ui_state.desktop_shortcut_prompted = true;
                        ctrl.config.ui_state.auto_create_desktop_shortcut = false;
                        ctrl.persist_config();
                        ui.close_dialog(DLG_DESKTOP_SHORTCUT);
                    }
                    if ui
                        .button(tr_ui(lang, "shortcut:create_btn"))
                        .primary()
                        .clicked()
                    {
                        ctrl.config.ui_state.desktop_shortcut_prompted = true;
                        ctrl.config.ui_state.auto_create_desktop_shortcut =
                            state.modals.desktop_shortcut.auto_on_startup;
                        ctrl.persist_config();
                        state.modals.desktop_shortcut.last_error = None;
                        state.modals.desktop_shortcut.create_requested = Some(false);
                        ui.close_dialog(DLG_DESKTOP_SHORTCUT);
                    }
                });
            });
        });
    if ui.dialog_dismissed(DLG_DESKTOP_SHORTCUT) {
        ctrl.config.ui_state.desktop_shortcut_prompted = true;
        ctrl.persist_config();
    }
}
