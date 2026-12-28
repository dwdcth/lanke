//! The CPUI application shell: window layout, engine-event bus wiring,
//! file-dialog / drag-drop plumbing, keyboard shortcut entry and the
//! `App::paint` dispatch into the board painter.

use cpui::{App, AppControl, Frame, Options, Rect, Style, Ui};
use kata_core::Config;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::bus::{AppMsg, UiBus};
use crate::controller::{AppController, ClockSound};
use crate::sound::SoundPlayer;
use crate::theme::{BoardTheme, build_theme};
use crate::view_model::BoardViewModel;
use crate::views::board::{self, BoardInteraction, BoardRenderCache, TAG_BOARD};
use crate::views::graph::GraphState;
use crate::views::modals::{MODAL_IDS, ModalState};
use crate::views::{controls, modals};

/// File dialog keys (polled unconditionally at the top of every frame).
const FD_SGF_OPEN: &str = "sgf-open";
const FD_SGF_SAVE: &str = "sgf-save";

/// UI-only state: interaction bookkeeping, caches and modal drafts.
pub struct AppUiState {
    pub board: BoardInteraction,
    pub graph: GraphState,
    pub tree: crate::views::movetree::MoveTreeState,
    pub board_cache: BoardRenderCache,
    pub file: FileUiState,
    pub modals: ModalState,
    info_tab: usize,
    pub note_draft: String,
    pub note_node: Option<kata_core::NodeId>,
    /// Selected row of the candidates table (clickable move list).
    pub candidate_selected: Option<usize>,
    /// Trigger button rects cached for headless menu visual tests.
    pub file_menu_rect: Rect,
    pub analysis_menu_rect: Rect,
    /// Zen mode (F12 / backtick): 0 normal, 1 hide right sidebar, 2 board only.
    pub zen_mode: u8,
}

#[derive(Default)]
pub struct FileUiState {
    /// One-shot trigger for the "open SGF" system file dialog.
    pub open_request: bool,
    /// One-shot trigger for the "save SGF as" system file dialog.
    pub save_request: bool,
}

impl Default for AppUiState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppUiState {
    pub fn new() -> Self {
        Self {
            board: BoardInteraction::default(),
            graph: GraphState::new(),
            tree: crate::views::movetree::MoveTreeState::default(),
            board_cache: BoardRenderCache::default(),
            file: FileUiState::default(),
            modals: ModalState::new(),
            info_tab: 0,
            note_draft: String::new(),
            note_node: None,
            candidate_selected: None,
            file_menu_rect: Rect::default(),
            analysis_menu_rect: Rect::default(),
            zen_mode: 0,
        }
    }

    pub fn info_tab_index(&self) -> usize {
        self.info_tab
    }

    pub fn set_info_tab_index(&mut self, index: usize) {
        self.info_tab = index;
    }
}

pub struct KataApp {
    pub controller: AppController,
    tx: std::sync::mpsc::Sender<AppMsg>,
    rx: std::sync::mpsc::Receiver<AppMsg>,
    bus: Option<UiBus>,
    /// Waker captured on the first `update` for the settings "fetch official
    /// model list" background thread (bus.rs is frozen, so this thread uses
    /// its own mpsc channel plus a direct wake instead of a new AppMsg).
    waker: Option<cpui::Waker>,
    fetch_rx: Option<std::sync::mpsc::Receiver<Result<Vec<String>, String>>>,
    pub ui: AppUiState,
    /// Board view model snapshot computed in `ui` for `paint`.
    board_vm: BoardViewModel,
    /// SGF path given on the command line, loaded on the first frame.
    start_sgf: Option<PathBuf>,
    sound: SoundPlayer,
    last_tick: Option<Instant>,
    /// Draggable studio-panel width (the board takes the rest).
    sidebar_w: f32,
    /// Window client size in logical px, recorded every frame for the
    /// `ui_state.restoresize` write-back on close.
    window_px: Option<(f32, f32)>,
}

impl KataApp {
    pub fn new_default() -> Self {
        Self::new(Config::default(), None)
    }

    pub fn new(config: Config, start_sgf: Option<PathBuf>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let controller = AppController::new(config);
        let board_vm = BoardViewModel::build(&controller);
        Self {
            controller,
            tx,
            rx,
            bus: None,
            waker: None,
            fetch_rx: None,
            ui: AppUiState::new(),
            board_vm,
            start_sgf,
            sound: SoundPlayer::new(),
            last_tick: None,
            sidebar_w: 400.0,
            window_px: None,
        }
    }

    /// M4-10/M10-26: window title carries the app version; `ui_state.size`
    /// is restored when `restoresize` is set (defensive: exactly two sane
    /// entries), else the default 1360x860.
    pub fn main_window_options(&self) -> Options {
        let mut options = Options::new(format!("KaTrain RS v{}", env!("CARGO_PKG_VERSION")));
        let size = &self.controller.config.ui_state.size;
        if self.controller.config.ui_state.restoresize
            && size.len() == 2
            && size.iter().all(|&v| (400..=8192).contains(&v))
        {
            options = options.size(size[0], size[1]);
        } else {
            options = options.size(1360, 860);
        }
        options
    }

    fn poll_file_dialogs(&mut self, ui: &mut Ui<'_>) {
        // Unconditional top-of-frame polling: the result is Some only on the
        // single frame the dialog closes.
        if let Some(paths) = ui.file_dialog_result(FD_SGF_OPEN).map(|p| p.to_vec())
            && let Some(path) = paths.first()
        {
            self.controller
                .dispatch(crate::actions::UserAction::LoadSgfFileWithOptions {
                    path: path.clone(),
                    fast_analysis: self.controller.config.general.load_fast_analysis,
                    rewind: self.controller.config.general.load_sgf_rewind,
                });
        }
        if let Some(paths) = ui.file_dialog_result(FD_SGF_SAVE).map(|p| p.to_vec())
            && let Some(path) = paths.first()
        {
            self.controller
                .dispatch(crate::actions::UserAction::SaveSgf(path.clone()));
        }
        // Engine settings path browsers.
        let engine = &mut self.ui.modals.settings.engine;
        if let Some(paths) = ui.file_dialog_result(modals::settings::FD_KATAGO)
            && let Some(p) = paths.first()
        {
            engine.katago = p.display().to_string();
            engine.katago_autofilled = true;
        }
        if let Some(paths) = ui.file_dialog_result(modals::settings::FD_MODEL)
            && let Some(p) = paths.first()
        {
            engine.model = p.display().to_string();
            engine.model_autofilled = true;
        }
        if let Some(paths) = ui.file_dialog_result(modals::settings::FD_HUMAN_MODEL)
            && let Some(p) = paths.first()
        {
            engine.human_model = p.display().to_string();
            engine.human_autofilled = true;
        }
        if let Some(paths) = ui.file_dialog_result(modals::settings::FD_CONFIG)
            && let Some(p) = paths.first()
        {
            engine.config_path = p.display().to_string();
            engine.config_autofilled = true;
        }

        // One-shot triggers for opening the dialogs.
        let lang = self.controller.config.general.parsed_lang();
        if std::mem::take(&mut self.ui.file.open_request) {
            // M9-26: the open filter accepts all three replay formats.
            ui.show_file_dialog(
                FD_SGF_OPEN,
                cpui::FileDialog::open_file()
                    .title(crate::i18n::tr_ui(lang, "sgf_open_title"))
                    .filter("SGF/NGF/GIB", &["sgf", "ngf", "gib"]),
            );
        }
        if std::mem::take(&mut self.ui.file.save_request) {
            // M9-27/M3-12: prefill the original filename, falling back to the
            // generated `KaTrain_{B} vs {W} … .sgf` suggestion for fresh games.
            let file_name = self
                .controller
                .game
                .sgf_filename
                .as_ref()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_else(|| self.controller.game.generate_filename());
            let dialog = cpui::FileDialog::save_file()
                .title(crate::i18n::tr_ui(lang, "sgf_save_title"))
                .file_name(file_name);
            ui.show_file_dialog(FD_SGF_SAVE, dialog);
        }

        // M9-26: drag & drop loading accepts .sgf / .ngf / .gib replays.
        for path in ui.dropped_files().to_vec() {
            if path.extension().is_some_and(|e| {
                e.eq_ignore_ascii_case("sgf")
                    || e.eq_ignore_ascii_case("ngf")
                    || e.eq_ignore_ascii_case("gib")
            }) {
                self.controller
                    .dispatch(crate::actions::UserAction::LoadSgfFileWithOptions {
                        path,
                        fast_analysis: self.controller.config.general.load_fast_analysis,
                        rewind: self.controller.config.general.load_sgf_rewind,
                    });
            }
        }
    }

    fn flush_pending_sounds(&mut self) {
        let sounds = self.controller.take_pending_sounds();
        if !self.controller.config.general.stone_sound {
            return;
        }
        for effect in sounds {
            match effect {
                crate::controller::SoundEffect::Stone => self.sound.play_stone(),
                crate::controller::SoundEffect::Capture => self.sound.play_capture(),
                // M10-04: "move too fast" rejection (upstream boing.wav).
                crate::controller::SoundEffect::Boing => self.sound.play_boing(),
            }
        }
    }

    fn tick(&mut self, ui: &mut Ui<'_>) {
        let now = Instant::now();
        let dt = self
            .last_tick
            .map(|last| now.duration_since(last).as_secs_f64().min(1.0))
            .unwrap_or(0.0);
        self.last_tick = Some(now);
        let sound = self.controller.tick_timers(dt);
        match sound {
            ClockSound::Countdown if self.controller.config.timer.sound => {
                // M10-03: softer beep while more than one byo-yomi period
                // remains (upstream volume=0.5), full volume on the last one.
                let player = self.controller.game.next_player();
                let clock = &self.controller.clocks[player.index()];
                let final_period = clock.main_left <= 0.0 && clock.byo_periods_left <= 1;
                self.sound.play_countdown(final_period);
            }
            ClockSound::Flagged if self.controller.config.timer.sound => {
                self.sound.play_time_exceeded()
            }
            _ => {}
        }
        // M5-52: advance the contribute spectator games with the frame dt.
        self.controller.tick_contribute(dt);
        // Repaint ONLY while something actually animates: a ticking human
        // clock in Play mode, a PV animation (0% idle CPU in Analyze mode), or
        // an active contribute engine streaming games.
        let human_clock_ticking = self.controller.config.timer.main_time > 0
            || self.controller.config.timer.byo_periods > 0;
        let timer_active = human_clock_ticking
            && self.controller.mode == kata_core::AppMode::Play
            && self.controller.game.end_result().is_none()
            && !self
                .controller
                .game
                .player_info(self.controller.game.next_player())
                .is_ai();
        let contribute_active = self.controller.contribute_status().is_some();
        if timer_active || self.controller.animating_pv.is_some() {
            ui.request_repaint_after(Duration::from_millis(80));
        } else if contribute_active || !self.controller.contribute.active_games.is_empty() {
            // M5-52: contribute needs a steady frame cadence (also while
            // buffered games remain after the engine died).
            ui.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn poll_download_requests(&mut self) {
        let dl = &mut self.ui.modals.settings.download;
        if std::mem::take(&mut dl.cancel_requested)
            && let Some(flag) = &dl.cancel_flag
        {
            flag.store(true, std::sync::atomic::Ordering::Release);
        }
        if !std::mem::take(&mut dl.start_requested) || dl.running {
            return;
        }
        let lang = self.controller.config.general.parsed_lang();
        let Some(bus) = self.bus.clone() else {
            dl.last_error = Some(crate::i18n::tr_ui(lang, "dl:bus-not-ready"));
            return;
        };
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let include_human_model = dl.include_human_model;
        let target_dir = kata_engine::local::katrain_data_dir();
        dl.running = true;
        dl.cancel_flag = Some(Arc::clone(&cancel));
        dl.last_error = None;
        dl.last_summary = None;
        dl.progress = Some(kata_engine::download::DownloadProgress {
            item: crate::i18n::tr_ui(lang, "dl:detecting-region"),
            step_index: 0,
            step_total: if include_human_model { 4 } else { 3 },
            downloaded: 0,
            total: None,
            mirror_label: String::new(),
            phase: kata_engine::download::DownloadPhase::DetectingRegion,
            is_cn_ip: None,
        });

        let opts = kata_engine::download::DownloadOptions {
            target_dir,
            model_id: dl.selected_model_id.clone(),
            include_human_model,
            overwrite: false,
        };
        let spawned = std::thread::Builder::new()
            .name("katago-downloader".into())
            .spawn(move || {
                let progress_bus = bus.clone();
                let res =
                    kata_engine::download::install_katago_bundle(&opts, &cancel, move |progress| {
                        progress_bus.send(AppMsg::DownloadProgress(progress))
                    })
                    .map_err(|e| e.to_string());
                bus.send(AppMsg::DownloadFinished(res));
            });
        if let Err(e) = spawned {
            dl.running = false;
            dl.cancel_flag = None;
            dl.progress = None;
            dl.last_error =
                Some(crate::i18n::tr_ui(lang, "dl:thread-failed").replace("{err}", &e.to_string()));
        }
    }

    /// M5-38: "fetch official list" — background `fetch_katagotraining_models`
    /// refresh. bus.rs is frozen (no new AppMsg variant), so the thread sends
    /// through a dedicated mpsc channel and wakes the window directly with
    /// the Waker captured in `App::update`.
    fn poll_fetch_list_requests(&mut self) {
        let dl = &mut self.ui.modals.settings.download;
        if !std::mem::take(&mut dl.fetch_requested) || dl.fetch_running {
            return;
        }
        let Some(waker) = self.waker.clone() else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel::<Result<Vec<String>, String>>();
        let spawned = std::thread::Builder::new()
            .name("katago-model-list".into())
            .spawn(move || {
                let res = kata_engine::download::fetch_katagotraining_models("newest")
                    .map(|models| {
                        models
                            .into_iter()
                            .map(|m| m.name)
                            .take(8)
                            .collect::<Vec<_>>()
                    })
                    .map_err(|e| e.to_string());
                let _ = tx.send(res);
                waker.wake();
            });
        if spawned.is_ok() {
            dl.fetch_running = true;
            self.fetch_rx = Some(rx);
        }
    }

    /// Drain a finished "fetch official list" result into the download draft.
    /// Failure is silent: the built-in 4-tier catalog stays in place (M5-38).
    fn drain_fetch_list_result(&mut self) {
        let Some(rx) = &self.fetch_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(res) => {
                self.fetch_rx = None;
                let dl = &mut self.ui.modals.settings.download;
                dl.fetch_running = false;
                if let Ok(names) = res {
                    dl.remote_models = names;
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                // The fetch thread died without answering (panic, or the
                // sender dropped before sending): release the spinner so the
                // button becomes clickable again instead of waiting forever.
                self.fetch_rx = None;
                self.ui.modals.settings.download.fetch_running = false;
            }
        }
    }
}

impl App for KataApp {
    fn update(&mut self, app: &mut AppControl<'_>) {
        if self.bus.is_none() {
            let bus = UiBus::new(self.tx.clone(), app.waker());
            let sink_bus = bus.clone();
            self.controller
                .attach_engine_sink(Arc::new(move |ev| sink_bus.send(AppMsg::Engine(ev))));
            self.bus = Some(bus);
        }
        if self.waker.is_none() {
            self.waker = Some(app.waker());
        }
        self.drain_fetch_list_result();
        // Clear the wake edge BEFORE draining so events racing the drain
        // still request their own frame (see UiBus).
        if let Some(bus) = &self.bus {
            bus.clear_wake();
        }
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                AppMsg::Engine(ev) => self.controller.handle_engine_event(ev),
                AppMsg::Toast { message, .. } => self.controller.status_message = message,
                AppMsg::DownloadProgress(progress) => {
                    self.ui.modals.settings.download.progress = Some(progress);
                }
                AppMsg::DownloadFinished(result) => {
                    let lang = self.controller.config.general.parsed_lang();
                    let dl = &mut self.ui.modals.settings.download;
                    dl.running = false;
                    dl.cancel_flag = None;
                    dl.progress = None;
                    match result {
                        Ok(bundle) => {
                            let katago = bundle.katago.display().to_string();
                            let model = bundle.model.display().to_string();
                            let human = bundle
                                .human_model
                                .as_ref()
                                .map(|p| p.display().to_string())
                                .unwrap_or_default();
                            let config_path = bundle.config.display().to_string();

                            let draft = &mut self.ui.modals.settings.engine;
                            draft.backend = 0;
                            draft.katago = katago.clone();
                            draft.katago_autofilled = true;
                            draft.model = model.clone();
                            draft.model_autofilled = true;
                            if !human.is_empty() {
                                draft.human_model = human.clone();
                                draft.human_autofilled = true;
                            }
                            draft.config_path = config_path.clone();
                            draft.config_autofilled = true;

                            let mut engine_cfg = self.controller.config.engine.clone();
                            engine_cfg.backend = "local".to_string();
                            engine_cfg.katago = katago;
                            engine_cfg.model = model;
                            if !human.is_empty() {
                                engine_cfg.humanlike_model = human;
                            }
                            engine_cfg.config = config_path;
                            self.controller.dispatch(
                                crate::actions::UserAction::UpdateEngineConfig(engine_cfg),
                            );

                            let region = if bundle.is_cn_ip {
                                crate::i18n::tr_ui(lang, "dl:region-cn")
                            } else {
                                crate::i18n::tr_ui(lang, "dl:region-intl")
                            };
                            let summary = crate::i18n::tr_ui(lang, "dl:done")
                                .replace("{region}", &region)
                                .replace("{mirror}", &bundle.mirror_used);
                            dl.last_error = None;
                            dl.last_summary = Some(summary.clone());
                            self.controller.status_message = summary;
                        }
                        Err(err) => {
                            if err == "下载已取消" {
                                dl.last_error = None;
                                dl.last_summary = Some(crate::i18n::tr_ui(lang, "dl:cancelled"));
                                self.controller.status_message =
                                    crate::i18n::tr_ui(lang, "dl:cancelled-status");
                            } else {
                                dl.last_summary = None;
                                dl.last_error = Some(err.clone());
                                self.controller.status_message =
                                    crate::i18n::tr_ui(lang, "dl:failed").replace("{err}", &err);
                            }
                        }
                    }
                }
            }
        }
        if app.windows().is_empty() {
            app.quit();
        }
        self.flush_pending_sounds();
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.set_theme(build_theme(
            self.controller.config.ui_state.dark_mode,
            self.controller.config.ui_state.accent_seed,
        ));

        // Track the client size for the `restoresize` write-back on close.
        self.window_px = Some(ui.window_size());

        // 1. File dialogs / drag-drop plumbing (unconditional polling first).
        self.poll_file_dialogs(ui);

        // 2. Load a command-line SGF once, on the first frame (upstream
        // `__main__.py:208-212` loads CLI replays with fast+rewind).
        if let Some(path) = self.start_sgf.take() {
            self.controller
                .dispatch(crate::actions::UserAction::LoadSgfFileWithOptions {
                    path,
                    fast_analysis: true,
                    rewind: true,
                });
        }

        // 3. Escape guard: record modal state BEFORE rendering them.
        let modal_was_open = MODAL_IDS.iter().any(|id| ui.is_dialog_open(*id));

        // 4. Global shortcuts (skipped while a modal is open / typing).
        crate::shortcuts::handle(ui, &mut self.controller, &mut self.ui, modal_was_open);

        // 5. Clocks + PV animation + contribute spectator advance.
        self.tick(ui);

        // M5-52: drain buffered contribute engine events every frame.
        self.controller.pump_contribute_events();

        // 6. Layout: top bar, board + playback bar + studio panel (draggable
        // split), status bar, modals on top. Views only QUEUE user intents
        // during layout; they are dispatched centrally once the frame is
        // complete so CPUI's within-frame re-layouts can never re-trigger
        // game logic.
        //
        // M9-47 zen mode: 1 hides the right studio panel (board spans the
        // window), 2 reduces to a centered, enlarged board only.
        let zen = self.ui.zen_mode;
        let vm = BoardViewModel::build(&self.controller);
        self.board_vm = vm.clone();
        let background = ui.theme().background;
        let mut sidebar_w = self.sidebar_w;
        self.controller.begin_deferred_frame();
        ui.container(Style::column().w_fill().h_fill().bg(background))
            .children(|ui| {
                if zen < 2 {
                    controls::top_bar(ui, &mut self.controller, &mut self.ui);
                }
                if zen == 0 {
                    ui.resizable(&mut sidebar_w)
                        .size_second()
                        .min(340.0)
                        .max(480.0)
                        .min_rest(480.0)
                        .first(|ui| {
                            // Left area: the board with the playback bar directly
                            // below it (KaTrain analysis layout).
                            ui.column().w_fill().h_fill().children(|ui| {
                                crate::views::board::declare(
                                    ui,
                                    &mut self.controller,
                                    vm.clone(),
                                    &mut self.ui.board,
                                );
                                controls::playback::playback_bar(ui, &mut self.controller);
                            });
                        })
                        .second(|ui| {
                            controls::studio::studio_panel(ui, &mut self.controller, &mut self.ui);
                        });
                } else if zen == 1 {
                    // Board + playback spanning the whole window.
                    ui.column().w_fill().h_fill().children(|ui| {
                        crate::views::board::declare(
                            ui,
                            &mut self.controller,
                            vm.clone(),
                            &mut self.ui.board,
                        );
                        controls::playback::playback_bar(ui, &mut self.controller);
                    });
                } else {
                    // Board only, centered and enlarged.
                    let (ww, wh) = ui.window_size();
                    let side = (ww.min(wh) - 24.0).max(240.0);
                    ui.container(
                        Style::row()
                            .w_fill()
                            .h_fill()
                            .items_center()
                            .justify_center(),
                    )
                    .children(|ui| {
                        ui.container(Style::column().w(side).h(side))
                            .children(|ui| {
                                crate::views::board::declare(
                                    ui,
                                    &mut self.controller,
                                    vm.clone(),
                                    &mut self.ui.board,
                                );
                            });
                    });
                }
                if zen < 2 {
                    controls::status_bar(ui, &mut self.controller);
                }
                modals::declare_all(ui, &mut self.controller, &mut self.ui);
            });
        self.sidebar_w = sidebar_w;
        self.poll_download_requests();
        self.poll_fetch_list_requests();
        self.controller.end_deferred_frame();
        self.flush_pending_sounds();
    }

    fn close_requested(&mut self, _window: cpui::Window) -> bool {
        if let Some(flag) = &self.ui.modals.settings.download.cancel_flag {
            flag.store(true, std::sync::atomic::Ordering::Release);
        }
        // M5-52: stop a running contribute session gracefully (graceful quit,
        // hard stop fallback, then restore the user's game) via the frozen
        // StopContribute dispatch arm -> `AppController::stop_contribute`.
        if self.controller.contribute_status().is_some() {
            self.controller
                .dispatch(crate::actions::UserAction::StopContribute);
        }
        // M10-27: persist the actual window size for `restoresize`.
        if self.controller.config.ui_state.restoresize
            && let Some((w, h)) = self.window_px
            && w >= 400.0
            && h >= 400.0
        {
            self.controller.config.ui_state.size = vec![w.round() as u32, h.round() as u32];
        }
        // Persist settings and shut the engine down cleanly (P0-9).
        self.controller.persist_config();
        if let Some(engine) = &self.controller.engine {
            engine.shutdown();
        }
        self.controller.engine = None;
        true
    }

    fn paint(&mut self, tag: u32, frame: &mut Frame<'_>, rect: Rect) {
        if tag != TAG_BOARD {
            return;
        }
        let theme = BoardTheme::from_config(&self.controller.config.ui_state.board_theme);
        board::paint(
            &self.board_vm,
            &mut self.ui.board_cache,
            theme,
            &self.ui.board,
            frame,
            rect,
        );
    }
}
