//! All modal dialogs: one-shot open triggers + Escape-safe rendering.
//!
//! The heavy settings dialogs (engine / AI / teacher) live in
//! `modals/settings.rs`, the game report in `modals/report.rs`; this file
//! holds the modal state machine and the remaining dialogs (new game, timer,
//! re-analyze, tsumego, engine recovery).
//!
//! Layout contract (P0-4): every dialog's outer column is `.w_fill()` (the
//! CPUI dialog panel is 512 logical px wide — any fixed `.w(520..560)`
//! overflows it), every row holding a `.w_fill()` input is itself
//! `.w_fill().items_center()`, and every button footer is
//! `.w_fill().gap(8).justify_end()`.

pub mod report;
pub mod settings;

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
}

/// New game dialog draft state.
#[derive(Debug, Clone)]
pub struct NewGameDraft {
    pub size_index: usize,
    pub custom_w: u32,
    pub custom_h: u32,
    pub komi: f64,
    pub handicap: u32,
    pub ruleset: usize,
    pub black_kind: usize,
    pub white_kind: usize,
    pub ai_strategy: String,
}

impl Default for NewGameDraft {
    fn default() -> Self {
        Self {
            size_index: 2,
            custom_w: 19,
            custom_h: 19,
            komi: 6.5,
            handicap: 0,
            ruleset: 0,
            black_kind: 0,
            white_kind: 0,
            ai_strategy: "ai:default".into(),
        }
    }
}

/// Timer and sound dialog draft.
#[derive(Debug, Clone)]
pub struct TimerDraft {
    pub main_time_min: u32,
    pub byo_length: u32,
    pub byo_periods: u32,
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

/// All modal UI state (one-shot open flags + input drafts).
pub struct ModalState {
    open_once: Option<ModalId>,
    pub new_game: NewGameDraft,
    pub timer: TimerDraft,
    pub reanalyze: ReanalyzeDraft,
    pub tsumego: TsumegoDraft,
    pub recovery_message: String,
    pub settings: settings::SettingsDrafts,
    pub report: report::ReportState,
}

impl Default for ModalState {
    fn default() -> Self {
        Self::new()
    }
}

impl ModalState {
    pub fn new() -> Self {
        Self {
            open_once: None,
            new_game: NewGameDraft::default(),
            timer: TimerDraft {
                main_time_min: 10,
                byo_length: 30,
                byo_periods: 5,
                sound: true,
                stone_sound: true,
            },
            reanalyze: ReanalyzeDraft {
                visits: 500,
                mistakes_only: false,
                use_range: false,
                range_start: 0,
                range_end: 50,
            },
            tsumego: TsumegoDraft {
                ko: false,
                margin: 0,
            },
            recovery_message: String::new(),
            settings: settings::SettingsDrafts::default(),
            report: report::ReportState::default(),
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
            sound: timer.sound,
            stone_sound: ctrl.config.general.stone_sound,
        };
        ui.open_dialog(DLG_TIMER);
    }
    if state.modals.consume_open(ModalId::Reanalyze) {
        let visits = ctrl.config.engine.max_visits;
        state.modals.reanalyze.visits = visits;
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
        ui.open_dialog(DLG_RECOVERY);
    }

    // Engine death -> recovery dialog.
    if let Some(recovery) = ctrl.take_engine_error() {
        state.modals.recovery_message = format!(
            "{}\n{}",
            recovery.message,
            recovery.code.as_deref().unwrap_or("")
        );
        state.modals.recovery_message = state.modals.recovery_message.trim().to_string();
        ui.open_dialog(DLG_RECOVERY);
    }

    crate::views::controls::menu::main_menu_sheet(ui, ctrl, state);
    new_game_dialog(ui, ctrl, state);
    timer_dialog(ui, ctrl, state);
    reanalyze_dialog(ui, ctrl, state);
    tsumego_dialog(ui, ctrl, state);
    report::report_dialog(ui, ctrl, state);
    recovery_dialog(ui, ctrl, state);
    settings::declare(ui, ctrl, state);
}

fn sync_new_game(ctrl: &AppController, state: &mut AppUiState) {
    let size = ctrl.game.tree.board_size;
    let draft = &mut state.modals.new_game;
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
    if !ctrl.config.ui_state.ai_strategy.is_empty() {
        draft.ai_strategy = ctrl.config.ui_state.ai_strategy.clone();
    }
}

fn new_game_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    use crate::i18n::{tr_key, tr_ui};
    let lang = ctrl.config.general.parsed_lang();
    ui.dialog(DLG_NEW_GAME)
        .title(tr_key(lang, "menu:newgame"))
        .children(|ui| {
            let draft = &mut state.modals.new_game;
            ui.column().gap(10).w_fill().children(|ui| {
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
                        ui.text(tr_ui(lang, "width")).text_sm();
                        let mut w = draft.custom_w as i64;
                        ui.number_input(&mut w, 5..=37).w(90);
                        draft.custom_w = w.clamp(5, 37) as u32;
                        ui.text(tr_ui(lang, "height")).text_sm();
                        let mut h = draft.custom_h as i64;
                        ui.number_input(&mut h, 5..=37).w(90);
                        draft.custom_h = h.clamp(5, 37) as u32;
                    });
                }
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_key(lang, "komi")).text_sm();
                    let mut komi = draft.komi as f32;
                    ui.number_input(&mut komi, -30.0..=30.0).decimals(1).w(110);
                    draft.komi = komi as f64;
                    ui.text(tr_ui(lang, "handicap")).text_sm();
                    let mut handicap = draft.handicap as i64;
                    ui.number_input(&mut handicap, 0..=9).w(90);
                    draft.handicap = handicap.clamp(0, 9) as u32;
                });
                let rulesets = [
                    (0usize, tr_key(lang, "japanese")),
                    (1, tr_key(lang, "chinese")),
                    (2, tr_key(lang, "korean")),
                    (3, tr_key(lang, "aga")),
                    (4, tr_key(lang, "tromp-taylor")),
                    (5, tr_key(lang, "new zealand")),
                ];
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_key(lang, "ruleset")).text_sm();
                    let mut ruleset = draft.ruleset;
                    ui.select(&mut ruleset, &rulesets).w_fill();
                    draft.ruleset = ruleset;
                });
                ui.separator();
                player_selector(ui, draft, &tr_ui(lang, "black_player"), true, lang);
                player_selector(ui, draft, &tr_ui(lang, "white_player"), false, lang);
                if draft.black_kind == 2 || draft.white_kind == 2 {
                    let metadata = ctrl.ai_registry.list_metadata();
                    if !metadata.is_empty() {
                        let options: Vec<(String, String)> = metadata
                            .iter()
                            .map(|m| (m.key.to_string(), kata_core::tr(lang, m.key)))
                            .collect();
                        ui.row().gap(8).w_fill().items_center().children(|ui| {
                            ui.text(tr_key(lang, "aistrategy")).text_sm();
                            let mut strategy = draft.ai_strategy.clone();
                            ui.select(&mut strategy, &options).w_fill();
                            draft.ai_strategy = strategy;
                        });
                    }
                }
                ui.row().gap(8).w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "cancel")).clicked() {
                        ui.close_dialog(DLG_NEW_GAME);
                    }
                    if ui.button(tr_ui(lang, "start_game")).primary().clicked() {
                        let draft = draft.clone();
                        let size = match draft.size_index {
                            0 => kata_core::BoardSize::square(9),
                            1 => kata_core::BoardSize::square(13),
                            2 => kata_core::BoardSize::square(19),
                            _ => kata_core::BoardSize::new(
                                draft.custom_w.clamp(5, 37) as u8,
                                draft.custom_h.clamp(5, 37) as u8,
                            ),
                        };
                        let ruleset = match draft.ruleset {
                            1 => Ruleset::Chinese,
                            2 => Ruleset::Korean,
                            3 => Ruleset::Aga,
                            4 => Ruleset::TrompTaylor,
                            5 => Ruleset::NewZealand,
                            _ => Ruleset::Japanese,
                        };
                        let (black_type, black_subtype) =
                            player_type_from_kind(draft.black_kind, &draft.ai_strategy);
                        let (white_type, white_subtype) =
                            player_type_from_kind(draft.white_kind, &draft.ai_strategy);
                        if draft.black_kind == 2 || draft.white_kind == 2 {
                            ctrl.config.ui_state.ai_strategy = draft.ai_strategy.clone();
                        }
                        ctrl.dispatch(UserAction::NewGame(NewGameParams {
                            board_size: size,
                            komi: draft.komi,
                            handicap: draft.handicap.clamp(0, 9) as u8,
                            ruleset,
                            black_type,
                            black_subtype,
                            white_type,
                            white_subtype,
                        }));
                        ui.close_dialog(DLG_NEW_GAME);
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
        ui.text(label).text_sm();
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
            let draft = &mut state.modals.timer;
            ui.column().gap(10).w_fill().children(|ui| {
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_ui(lang, "main_time_min")).text_sm().w(128.0);
                    let mut main = draft.main_time_min as i64;
                    ui.number_input(&mut main, 0..=600).w(120);
                    draft.main_time_min = main.clamp(0, 600) as u32;
                });
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_ui(lang, "byo_sec")).text_sm().w(128.0);
                    let mut len = draft.byo_length as i64;
                    ui.number_input(&mut len, 5..=120).w(120);
                    draft.byo_length = len.clamp(5, 120) as u32;
                });
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_ui(lang, "byo_periods")).text_sm().w(128.0);
                    let mut periods = draft.byo_periods as i64;
                    ui.number_input(&mut periods, 0..=10).w(120);
                    draft.byo_periods = periods.clamp(0, 10) as u32;
                });
                ui.separator();
                let mut stone_sound = draft.stone_sound;
                ui.switch(&mut stone_sound, tr_ui(lang, "stone_sound"));
                draft.stone_sound = stone_sound;
                let mut sound = draft.sound;
                ui.switch(&mut sound, tr_ui(lang, "countdown_sound"));
                draft.sound = sound;
                ui.row().gap(8).w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "cancel")).clicked() {
                        ui.close_dialog(DLG_TIMER);
                    }
                    if ui.button(tr_ui(lang, "save")).primary().clicked() {
                        let draft = draft.clone();
                        ctrl.config.timer.main_time = draft.main_time_min;
                        ctrl.config.timer.byo_length = draft.byo_length;
                        ctrl.config.timer.byo_periods = draft.byo_periods;
                        ctrl.config.timer.sound = draft.sound;
                        ctrl.config.general.stone_sound = draft.stone_sound;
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
            let draft = &mut state.modals.reanalyze;
            ui.column().gap(10).w_fill().children(|ui| {
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_key(lang, "reanalyze max visits")).text_sm();
                    let mut visits = draft.visits as i64;
                    ui.number_input(&mut visits, 10..=100_000).w(140);
                    draft.visits = visits.clamp(10, 100_000) as u32;
                });
                let mut mistakes = draft.mistakes_only;
                ui.checkbox(&mut mistakes, tr_ui(lang, "mistakes_only"));
                draft.mistakes_only = mistakes;
                let mut use_range = draft.use_range;
                ui.checkbox(&mut use_range, tr_ui(lang, "limit_range"));
                draft.use_range = use_range;
                if draft.use_range {
                    ui.row().gap(8).w_fill().items_center().children(|ui| {
                        let mut start = draft.range_start as i64;
                        ui.number_input(&mut start, 0..=999).w(100);
                        draft.range_start = start.clamp(0, 999) as u32;
                        ui.text(tr_ui(lang, "range_to")).text_sm();
                        let mut end = draft.range_end as i64;
                        ui.number_input(&mut end, 0..=999).w(100);
                        draft.range_end = end.clamp(0, 999) as u32;
                    });
                }
                ui.row().gap(8).w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "cancel")).clicked() {
                        ui.close_dialog(DLG_REANALYZE);
                    }
                    if ui
                        .button(tr_ui(lang, "start_analysis"))
                        .primary()
                        .clicked()
                    {
                        let draft = draft.clone();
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
            let draft = &mut state.modals.tsumego;
            ui.column().gap(10).w_fill().children(|ui| {
                let mut ko = draft.ko;
                ui.checkbox(&mut ko, tr_key(lang, "tsumego:ko"));
                draft.ko = ko;
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_ui(lang, "wall_margin")).text_sm();
                    let mut margin = draft.margin as f32;
                    ui.slider(&mut margin, -2.0..=5.0).w_fill();
                    draft.margin = margin.round() as i32;
                    ui.text(format!("{}", draft.margin)).text_sm().w(24.0);
                });
                ui.row().gap(8).w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "cancel")).clicked() {
                        ui.close_dialog(DLG_TSUMEGO);
                    }
                    if ui.button(tr_ui(lang, "generate")).primary().clicked() {
                        let draft = *draft;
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

fn recovery_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    use crate::i18n::tr_ui;
    let lang = ctrl.config.general.parsed_lang();
    ui.dialog(DLG_RECOVERY)
        .title(tr_ui(lang, "engine_recovery"))
        .children(|ui| {
            let message = state.modals.recovery_message.clone();
            ui.column().gap(12).w_fill().children(|ui| {
                ui.text(&message).text_sm();
                ui.row().gap(8).w_fill().justify_end().children(|ui| {
                    if ui
                        .button(tr_ui(lang, "restart_engine"))
                        .primary()
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::RestartEngine);
                        ui.close_dialog(DLG_RECOVERY);
                    }
                    if ui.button(tr_ui(lang, "open_engine_settings")).clicked() {
                        ui.close_dialog(DLG_RECOVERY);
                        state.modals.request(ModalId::Engine);
                    }
                    if ui.button(tr_ui(lang, "ignore")).clicked() {
                        ui.close_dialog(DLG_RECOVERY);
                    }
                });
            });
        });
}
