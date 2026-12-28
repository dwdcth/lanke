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
    pub ui: AppUiState,
    /// Board view model snapshot computed in `ui` for `paint`.
    board_vm: BoardViewModel,
    /// SGF path given on the command line, loaded on the first frame.
    start_sgf: Option<PathBuf>,
    sound: SoundPlayer,
    last_tick: Option<Instant>,
    /// Draggable studio-panel width (the board takes the rest).
    sidebar_w: f32,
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
            ui: AppUiState::new(),
            board_vm,
            start_sgf,
            sound: SoundPlayer::new(),
            last_tick: None,
            sidebar_w: 400.0,
        }
    }

    pub fn main_window_options(&self) -> Options {
        Options::new("KaTrain RS").size(1360, 860)
    }

    fn poll_file_dialogs(&mut self, ui: &mut Ui<'_>) {
        // Unconditional top-of-frame polling: the result is Some only on the
        // single frame the dialog closes.
        if let Some(paths) = ui.file_dialog_result(FD_SGF_OPEN).map(|p| p.to_vec())
            && let Some(path) = paths.first()
        {
            self.controller
                .dispatch(crate::actions::UserAction::LoadSgfFile(path.clone()));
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
            ui.show_file_dialog(
                FD_SGF_OPEN,
                cpui::FileDialog::open_file()
                    .title(crate::i18n::tr_ui(lang, "sgf_open_title"))
                    .filter("SGF", &["sgf"]),
            );
        }
        if std::mem::take(&mut self.ui.file.save_request) {
            let file_name = self
                .controller
                .game
                .sgf_filename
                .as_ref()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
            let mut dialog = cpui::FileDialog::save_file()
                .title(crate::i18n::tr_ui(lang, "sgf_save_title"));
            if let Some(name) = file_name {
                dialog = dialog.file_name(name);
            }
            ui.show_file_dialog(FD_SGF_SAVE, dialog);
        }

        // Drag & drop .sgf loading.
        for path in ui.dropped_files().to_vec() {
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("sgf"))
            {
                self.controller
                    .dispatch(crate::actions::UserAction::LoadSgfFile(path));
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
                self.sound.play_countdown()
            }
            ClockSound::Flagged if self.controller.config.timer.sound => {
                self.sound.play_time_exceeded()
            }
            _ => {}
        }
        // Repaint ONLY while something actually animates: a ticking human
        // clock in Play mode or a PV animation (0% idle CPU in Analyze mode).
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
        if timer_active || self.controller.animating_pv.is_some() {
            ui.request_repaint_after(Duration::from_millis(80));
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
        let Some(bus) = self.bus.clone() else {
            dl.last_error = Some("后台消息通道尚未就绪，请重试".to_string());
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
            item: "检测网络区域".to_string(),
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
                let res = kata_engine::download::install_katago_bundle(
                    &opts,
                    &cancel,
                    move |progress| progress_bus.send(AppMsg::DownloadProgress(progress)),
                )
                .map_err(|e| e.to_string());
                bus.send(AppMsg::DownloadFinished(res));
            });
        if let Err(e) = spawned {
            dl.running = false;
            dl.cancel_flag = None;
            dl.progress = None;
            dl.last_error = Some(format!("无法启动下载线程: {e}"));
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
                            self.controller
                                .dispatch(crate::actions::UserAction::UpdateEngineConfig(engine_cfg));

                            let region = if bundle.is_cn_ip { "国内 IP" } else { "海外 IP" };
                            let summary =
                                format!("下载完成（{region} · {}）", bundle.mirror_used);
                            dl.last_error = None;
                            dl.last_summary = Some(summary.clone());
                            self.controller.status_message = summary;
                        }
                        Err(err) => {
                            if err == "下载已取消" {
                                dl.last_error = None;
                                dl.last_summary = Some("已取消下载".to_string());
                                self.controller.status_message = "已取消 KataGo 下载".to_string();
                            } else {
                                dl.last_summary = None;
                                dl.last_error = Some(err.clone());
                                self.controller.status_message = format!("下载失败: {err}");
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

        // 1. File dialogs / drag-drop plumbing (unconditional polling first).
        self.poll_file_dialogs(ui);

        // 2. Load a command-line SGF once, on the first frame.
        if let Some(path) = self.start_sgf.take() {
            self.controller
                .dispatch(crate::actions::UserAction::LoadSgfFile(path));
        }

        // 3. Escape guard: record modal state BEFORE rendering them.
        let modal_was_open = MODAL_IDS.iter().any(|id| ui.is_dialog_open(*id));

        // 4. Global shortcuts (skipped while a modal is open / typing).
        crate::shortcuts::handle(ui, &mut self.controller, &mut self.ui, modal_was_open);

        // 5. Clocks + PV animation.
        self.tick(ui);

        // 6. Layout: top bar, board + playback bar + studio panel (draggable
        // split), status bar, modals on top. Views only QUEUE user intents
        // during layout; they are dispatched centrally once the frame is
        // complete so CPUI's within-frame re-layouts can never re-trigger
        // game logic.
        let vm = BoardViewModel::build(&self.controller);
        self.board_vm = vm.clone();
        let background = ui.theme().background;
        let mut sidebar_w = self.sidebar_w;
        self.controller.begin_deferred_frame();
        ui.container(Style::column().w_fill().h_fill().bg(background))
            .children(|ui| {
                controls::top_bar(ui, &mut self.controller, &mut self.ui);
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
                controls::status_bar(ui, &self.controller);
                modals::declare_all(ui, &mut self.controller, &mut self.ui);
            });
        self.sidebar_w = sidebar_w;
        self.poll_download_requests();
        self.controller.end_deferred_frame();
        self.flush_pending_sounds();
    }

    fn close_requested(&mut self, _window: cpui::Window) -> bool {
        if let Some(flag) = &self.ui.modals.settings.download.cancel_flag {
            flag.store(true, std::sync::atomic::Ordering::Release);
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
        let theme = BoardTheme::from_config(&self.controller.config.trainer.theme);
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
