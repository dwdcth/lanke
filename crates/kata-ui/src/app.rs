//! The CPUI application shell: window layout, engine-event bus wiring,
//! file-dialog / drag-drop plumbing, keyboard shortcut entry and the
//! `App::paint` dispatch into the board painter.

use cpui::{App, AppControl, Frame, Options, Rect, Style, Ui};
use kata_core::{Config, Lang};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::bus::{AppMsg, UiBus};
use crate::controller::{AppController, ClockSound};
use crate::sound::SoundPlayer;
use crate::theme::{BoardTheme, build_theme};
use crate::view_model::{BoardViewModel, InfoViewModel};
use crate::views::board::{self, BoardInteraction, BoardRenderCache, TAG_BOARD};
use crate::views::graph::GraphState;
use crate::views::modals::{MODAL_IDS, ModalState};
use crate::views::{controls, modals};

/// OS-enforced minimum window dimensions (Option B: supports half-screen & compact replay).
pub const MIN_WINDOW_W: f32 = 640.0;
pub const MIN_WINDOW_H: f32 = 560.0;
/// Below this logical width, the right studio panel collapses into a slide-over sheet.
pub const COMPACT_SIDEBAR_BREAKPOINT: f32 = 900.0;

/// File dialog keys (polled unconditionally at the top of every frame).
const FD_SGF_OPEN: &str = "sgf-open";
const FD_SGF_SAVE: &str = "sgf-save";

pub type AnnotationCacheKey = (u64, u64, usize);
pub type AnnotationCache = (AnnotationCacheKey, Arc<Vec<kata_ai::AnnotatedMove>>);

#[derive(Clone)]
pub(crate) struct MoveListRow {
    pub nid: kata_core::NodeId,
    pub depth: usize,
    pub color: Option<kata_core::Color>,
    pub coord_lbl: String,
    pub loss: Option<f64>,
    pub bookmarked: bool,
    pub snippet: String,
}

type BoardVmCacheKey = (
    u64,
    u64,
    bool,
    bool,
    crate::actions::EditTool,
    bool,
    bool,
    crate::actions::BoardDisplayMode,
    kata_core::AppMode,
    bool,
    Lang,
);

pub type InfoCacheKey = (
    u64,
    kata_core::NodeId,
    u64,
    u64,
    usize,
    bool,
    bool,
    bool,
    bool,
    String,
    usize,
    Lang,
);
pub type InfoCache = (InfoCacheKey, Arc<InfoViewModel>);

pub type MoveListCacheKey = (u64, u64, u64, kata_core::NodeId, usize, String, Lang);
pub(crate) type MoveListCache = (MoveListCacheKey, Arc<Vec<MoveListRow>>);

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
    pub edit_node_name_draft: String,
    pub note_history_rev: u64,
    pub note_game_gen: u64,
    /// Named screen rectangles captured every frame for onboarding spotlights.
    pub onboarding_anchors: std::collections::HashMap<&'static str, Rect>,
    /// Selected row of the candidates table (clickable move list).
    pub candidate_selected: Option<usize>,
    /// Trigger button rects cached for headless menu visual tests.
    pub file_menu_rect: Rect,
    pub display_menu_rect: Rect,
    pub analysis_menu_rect: Rect,
    pub settings_menu_rect: Rect,
    pub move_numbers_menu_rect: Rect,
    pub compact_studio_btn_rect: Rect,
    pub popup_menu_open: bool,
    /// Zen mode (F12 / backtick): 0 normal, 1 hide right sidebar, 2 board only.
    pub zen_mode: u8,
    /// Phase D: inline player-card name edit state.
    pub editing_player: Option<kata_core::Color>,
    pub player_name_draft: String,
    /// Problem ID whose Dojo solution hint pills are currently expanded.
    pub dojo_hint_problem: Option<String>,
    /// Memoized `annotate_game` results keyed by `(game_gen, tree_analysis_rev, nodes_len)`.
    pub cached_annotations: Option<AnnotationCache>,
    /// Memoized SGF preview string keyed by `(game_gen, tree_gen, tree_analysis_rev)`.
    pub sgf_preview_cache: Option<((u64, u64, u64), Arc<str>)>,
    /// Stage 2 inline move-number jump editor state on the playback bar.
    pub move_jump_editing: bool,
    pub move_jump_draft: String,
    /// Stage 3 Moves tab search, filter (0=All, 1=Notes, 2=Mistakes, 3=Bookmarks) & kifu chunk size.
    pub move_list_filter: String,
    pub move_list_mode: usize,
    pub kifu_moves_per_fig: usize,
    pub(crate) move_list_cache: Option<MoveListCache>,
    pub(crate) cached_info: Option<InfoCache>,
    /// Stage 4 background hardware / KataGo backend probe results (never spawned in Offscreen).
    pub detected_gpus: Vec<kata_engine::GpuDevice>,
    pub katago_backend_banner: String,
    pub hardware_probe_started: bool,
    pub hardware_probe_done: bool,
    pub gpu_tip_status_shown: bool,
}

#[derive(Debug, Clone)]
pub enum BatchExportKind {
    DbGames(Vec<u64>),
    DbCollections(Vec<u32>),
    LegacyRecords(Vec<String>),
    FoxDownloaded(Vec<String>),
    LocalDojo(Vec<String>),
    DbDojo(Vec<u64>),
    JosekiCatalog(Vec<String>),
}

pub const FD_BATCH_EXPORT_ZIP: &str = "batch-export-zip";
pub const FD_BATCH_EXPORT_DIR: &str = "batch-export-dir";

fn dispatch_batch_export(
    ctrl: &mut AppController,
    kind: BatchExportKind,
    path: std::path::PathBuf,
    as_zip: bool,
) {
    use crate::actions::UserAction;
    match kind {
        BatchExportKind::DbGames(game_ids) => ctrl.dispatch(UserAction::BatchExportDbGames {
            game_ids,
            path,
            as_zip,
        }),
        BatchExportKind::DbCollections(collection_ids) => {
            ctrl.dispatch(UserAction::BatchExportDbCollections {
                collection_ids,
                path,
                as_zip,
            })
        }
        BatchExportKind::LegacyRecords(names) => {
            ctrl.dispatch(UserAction::BatchExportLegacyRecords {
                names,
                path,
                as_zip,
            })
        }
        BatchExportKind::FoxDownloaded(chessids) => {
            ctrl.dispatch(UserAction::BatchExportFoxDownloaded {
                chessids,
                path,
                as_zip,
            })
        }
        BatchExportKind::LocalDojo(ids) => ctrl.dispatch(UserAction::BatchExportLocalDojo {
            ids,
            path,
            as_zip,
        }),
        BatchExportKind::DbDojo(ids) => ctrl.dispatch(UserAction::BatchExportDbDojo {
            ids,
            path,
            as_zip,
        }),
        BatchExportKind::JosekiCatalog(keys) => {
            ctrl.dispatch(UserAction::BatchExportJosekiCatalog {
                keys,
                path,
                as_zip,
            })
        }
    }
}

#[derive(Default)]
pub struct FileUiState {
    /// One-shot trigger for the "open SGF" system file dialog.
    pub open_request: bool,
    /// One-shot trigger for the "save SGF as" system file dialog.
    pub save_request: bool,
    /// Phase A: one-shot triggers for records import & coach binary/model browsers.
    pub import_records_request: bool,
    pub migrate_records_request: bool,
    pub db_import_request: bool,
    pub db_import_folder_request: bool,
    pub db_open_folder_request: bool,
    pub db_open_zip_request: bool,
    pub db_export_request: Option<(u64, u16)>,
    pub db_export_coll_zip_request: Option<(u32, String)>,
    pub batch_export_zip_request: Option<(BatchExportKind, String)>,
    pub batch_export_dir_request: Option<BatchExportKind>,
    pub pending_batch_export: Option<BatchExportKind>,
    pub export_translated_sgf_request: bool,
    pub llama_server_request: bool,
    pub coach_model_request: bool,
    /// Phase B: one-shot trigger for joseki SGF import.
    pub joseki_import_request: bool,
    /// Phase C: one-shot trigger for battle card PNG export.
    pub export_battle_card_request: bool,
    /// Assessment certificate PNG export trigger.
    pub export_assessment_card_request: bool,
    /// Edit mode board diagram PNG export.
    pub export_board_png_request: bool,
    /// Stage 3 multi-figure kifu PNG folder export.
    pub export_kifu_dir_request: bool,
    /// P1-1: one-shot triggers for dojo SGF collection import & directory selection.
    pub dojo_import_request: bool,
    pub dojo_dir_request: bool,
    /// Phase 5: one-shot trigger for bulk ZIP/folder import into `fjall` dojo store.
    pub dojo_db_import_request: bool,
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
            edit_node_name_draft: String::new(),
            note_history_rev: 0,
            note_game_gen: 0,
            onboarding_anchors: std::collections::HashMap::new(),
            candidate_selected: None,
            file_menu_rect: Rect::default(),
            display_menu_rect: Rect::default(),
            analysis_menu_rect: Rect::default(),
            settings_menu_rect: Rect::default(),
            move_numbers_menu_rect: Rect::default(),
            compact_studio_btn_rect: Rect::default(),
            popup_menu_open: false,
            zen_mode: 0,
            editing_player: None,
            player_name_draft: String::new(),
            dojo_hint_problem: None,
            cached_annotations: None,
            sgf_preview_cache: None,
            move_jump_editing: false,
            move_jump_draft: String::new(),
            move_list_filter: String::new(),
            move_list_mode: 0,
            kifu_moves_per_fig: 50,
            move_list_cache: None,
            cached_info: None,
            detected_gpus: Vec::new(),
            katago_backend_banner: String::new(),
            hardware_probe_started: false,
            hardware_probe_done: false,
            gpu_tip_status_shown: false,
        }
    }

    pub fn annotations_for(&mut self, ctrl: &AppController) -> Arc<Vec<kata_ai::AnnotatedMove>> {
        let key = (
            ctrl.game.game_gen,
            ctrl.tree_analysis_rev,
            ctrl.game.tree.nodes.len(),
        );
        if let Some((cached_key, cached)) = &self.cached_annotations
            && *cached_key == key
        {
            return Arc::clone(cached);
        }
        let computed = Arc::new(kata_ai::annotate_game(
            &ctrl.game.tree,
            &kata_ai::AnnotationThresholds::default(),
        ));
        self.cached_annotations = Some((key, Arc::clone(&computed)));
        computed
    }

    /// Memoized `InfoViewModel` keyed by tree/engine/status/note state.
    pub fn info_for(
        &mut self,
        ctrl: &AppController,
        anns: &[kata_ai::AnnotatedMove],
        need_details: bool,
    ) -> Arc<crate::view_model::InfoViewModel> {
        let engine_busy = ctrl
            .engine
            .as_ref()
            .is_some_and(|e| e.queries_remaining() > 0 || !e.is_idle());
        let key = (
            ctrl.game.game_gen,
            ctrl.game.current,
            ctrl.tree_view_rev,
            ctrl.tree_analysis_rev,
            ctrl.queries_remaining,
            engine_busy,
            need_details,
            ctrl.config.ui_state.winrate_perspective_current,
            ctrl.last_deleted_branch.is_some(),
            ctrl.status_message.clone(),
            ctrl.game.tree.node(ctrl.game.current).note.len(),
            ctrl.config.general.parsed_lang(),
        );
        if let Some((cached_key, cached)) = &self.cached_info
            && *cached_key == key
        {
            return Arc::clone(cached);
        }
        let built = Arc::new(crate::view_model::InfoViewModel::build_with_annotations(
            ctrl,
            anns,
            need_details,
        ));
        self.cached_info = Some((key, Arc::clone(&built)));
        built
    }

    pub fn info_tab_index(&self) -> usize {
        self.info_tab
    }

    pub fn set_info_tab_index(&mut self, index: usize) {
        self.info_tab = index;
    }
}

type LlamaCacheKey = (String, String, u16);

enum LlamaCacheState {
    Starting(Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>),
    Ready(Arc<kata_engine::LocalLlamaProcess>),
}

struct LlamaCacheEntry {
    key: LlamaCacheKey,
    state: LlamaCacheState,
}

type CachedLlama = Arc<std::sync::Mutex<Option<LlamaCacheEntry>>>;

/// Acquire (or coalesce startup for) a shared local `llama-server` process.
/// Prevents concurrent coach queries and probes from double-spawning or
/// killing an active stream when keys match (P1-4).
fn acquire_cached_llama(
    cached_llama: &CachedLlama,
    coach_shutdown: &std::sync::atomic::AtomicBool,
    cfg: &kata_core::CoachConfig,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<Arc<kata_engine::LocalLlamaProcess>, kata_engine::EngineError> {
    use std::sync::atomic::Ordering;
    let key: LlamaCacheKey = (
        cfg.llama_server_path.clone(),
        cfg.model_path.clone(),
        cfg.port,
    );
    loop {
        if coach_shutdown.load(Ordering::Acquire)
            || cancel.is_some_and(|c| c.load(Ordering::Acquire))
        {
            return Err(kata_engine::EngineError::Cancelled);
        }
        let stale: Option<Arc<kata_engine::LocalLlamaProcess>>;
        let waiter: Option<Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>>;
        let starter_signal: Option<Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>>;
        {
            let mut guard = cached_llama.lock().unwrap_or_else(|e| e.into_inner());
            match guard.as_ref() {
                Some(entry) if entry.key == key => match &entry.state {
                    LlamaCacheState::Ready(proc) => return Ok(Arc::clone(proc)),
                    LlamaCacheState::Starting(sig) => {
                        stale = None;
                        waiter = Some(Arc::clone(sig));
                        starter_signal = None;
                    }
                },
                Some(entry) => match &entry.state {
                    LlamaCacheState::Starting(sig) => {
                        stale = None;
                        waiter = Some(Arc::clone(sig));
                        starter_signal = None;
                    }
                    LlamaCacheState::Ready(_) => {
                        stale = match guard.take() {
                            Some(LlamaCacheEntry {
                                state: LlamaCacheState::Ready(proc),
                                ..
                            }) => Some(proc),
                            _ => None,
                        };
                        let sig = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
                        *guard = Some(LlamaCacheEntry {
                            key: key.clone(),
                            state: LlamaCacheState::Starting(Arc::clone(&sig)),
                        });
                        waiter = None;
                        starter_signal = Some(sig);
                    }
                },
                None => {
                    stale = None;
                    let sig = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
                    *guard = Some(LlamaCacheEntry {
                        key: key.clone(),
                        state: LlamaCacheState::Starting(Arc::clone(&sig)),
                    });
                    waiter = None;
                    starter_signal = Some(sig);
                }
            }
        }
        if let Some(old_proc) = stale {
            old_proc.shutdown();
        }
        if let Some(sig) = waiter {
            let (mu, cv) = &*sig;
            let mut done = mu.lock().unwrap_or_else(|e| e.into_inner());
            while !*done {
                if coach_shutdown.load(Ordering::Acquire)
                    || cancel.is_some_and(|c| c.load(Ordering::Acquire))
                {
                    return Err(kata_engine::EngineError::Cancelled);
                }
                let (next, _) = cv
                    .wait_timeout(done, Duration::from_millis(100))
                    .unwrap_or_else(|e| e.into_inner());
                done = next;
            }
            continue;
        }
        let sig = starter_signal.expect("starter signal assigned");
        let finish_signal = |sig: &Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>| {
            let (mu, cv) = &**sig;
            let mut done = mu.lock().unwrap_or_else(|e| e.into_inner());
            *done = true;
            cv.notify_all();
        };
        let started = kata_engine::LocalLlamaProcess::start(cfg);
        match started {
            Ok(proc) => {
                let arc = Arc::new(proc);
                let cancelled = coach_shutdown.load(Ordering::Acquire)
                    || cancel.is_some_and(|c| c.load(Ordering::Acquire));
                let mut guard = cached_llama.lock().unwrap_or_else(|e| e.into_inner());
                if cancelled {
                    if matches!(
                        guard.as_ref(),
                        Some(LlamaCacheEntry {
                            state: LlamaCacheState::Starting(s),
                            ..
                        }) if Arc::ptr_eq(s, &sig)
                    ) {
                        guard.take();
                    }
                    drop(guard);
                    finish_signal(&sig);
                    arc.shutdown();
                    return Err(kata_engine::EngineError::Cancelled);
                }
                *guard = Some(LlamaCacheEntry {
                    key,
                    state: LlamaCacheState::Ready(Arc::clone(&arc)),
                });
                drop(guard);
                finish_signal(&sig);
                return Ok(arc);
            }
            Err(e) => {
                let mut guard = cached_llama.lock().unwrap_or_else(|e| e.into_inner());
                if matches!(
                    guard.as_ref(),
                    Some(LlamaCacheEntry {
                        state: LlamaCacheState::Starting(s),
                        ..
                    }) if Arc::ptr_eq(s, &sig)
                ) {
                    guard.take();
                }
                drop(guard);
                finish_signal(&sig);
                return Err(e);
            }
        }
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
    /// Lazily started local `llama-server` process reused across coach queries.
    coach_llama: CachedLlama,
    /// Signals in-flight coach workers to shut down newly spawned servers on exit.
    coach_shutdown: Arc<std::sync::atomic::AtomicBool>,
    pub ui: AppUiState,
    /// Board view model snapshot computed in `ui` for `paint`.
    board_vm: Arc<BoardViewModel>,
    board_vm_key: Option<BoardVmCacheKey>,
    cached_theme_key: Option<(bool, u32)>,
    cached_title_lang: Option<Lang>,
    /// SGF path given on the command line, loaded on the first frame.
    start_sgf: Option<PathBuf>,
    sound: SoundPlayer,
    last_tick: Option<Instant>,
    /// Tracks previous play-clock running state to avoid a stale `dt` jump on resume.
    was_clock_running: bool,
    /// Draggable studio-panel width (the board takes the rest).
    sidebar_w: f32,
    /// Window client size in logical px, recorded every frame for the
    /// `ui_state.restoresize` write-back on close.
    window_px: Option<(f32, f32)>,
    /// Handle for in-flight desktop shortcut creation so shutdown joins briefly.
    shortcut_thread: Option<std::thread::JoinHandle<()>>,
}

impl KataApp {
    pub fn new_default() -> Self {
        Self::new(Config::default(), None)
    }

    pub fn new(config: Config, start_sgf: Option<PathBuf>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut controller = AppController::new(config);
        controller.records.db_async_import = true;
        let board_vm = Arc::new(BoardViewModel::build(&controller));
        Self {
            controller,
            tx,
            rx,
            bus: None,
            waker: None,
            fetch_rx: None,
            coach_llama: Arc::new(std::sync::Mutex::new(None)),
            coach_shutdown: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            ui: AppUiState::new(),
            board_vm,
            board_vm_key: None,
            cached_theme_key: None,
            cached_title_lang: None,
            start_sgf,
            sound: SoundPlayer::new(),
            last_tick: None,
            was_clock_running: false,
            sidebar_w: 400.0,
            window_px: None,
            shortcut_thread: None,
        }
    }

    pub(crate) fn app_window_title(lang: Lang) -> String {
        let ver = env!("CARGO_PKG_VERSION");
        match lang {
            Lang::ZhCn => format!("烂柯棋道 v{ver}"),
            Lang::ZhTw => format!("爛柯棋道 v{ver}"),
            _ => format!("LanKe v{ver}"),
        }
    }

    pub fn prepare_startup_desktop_shortcut(&mut self) {
        if !crate::desktop_shortcut::is_supported_platform() {
            return;
        }
        if self.controller.config.ui_state.auto_create_desktop_shortcut {
            self.ui.modals.desktop_shortcut.create_requested = Some(true);
        } else if !self.controller.config.ui_state.desktop_shortcut_prompted
            && !crate::desktop_shortcut::desktop_shortcut_exists_fast()
        {
            self.ui.modals.desktop_shortcut.prompt_pending = true;
            self.ui.modals.desktop_shortcut.auto_on_startup = true;
        }
    }

    pub(crate) fn load_app_icon_bitmap() -> Option<cpui::Bitmap> {
        let bytes = include_bytes!("../assets/appicon.png");
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
        let mut reader = decoder.read_info().ok()?;
        let mut buf = vec![0u8; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).ok()?;
        let src = &buf[..info.buffer_size()];
        let rgba = match info.color_type {
            png::ColorType::Rgba => src.to_vec(),
            png::ColorType::Rgb => {
                let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
                for px in src.as_chunks::<3>().0 {
                    out.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
                out
            }
            png::ColorType::GrayscaleAlpha => {
                let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
                for px in src.as_chunks::<2>().0 {
                    out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
                }
                out
            }
            png::ColorType::Grayscale => {
                let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
                for &g in src {
                    out.extend_from_slice(&[g, g, g, 255]);
                }
                out
            }
            png::ColorType::Indexed => return None,
        };
        cpui::Bitmap::from_rgba(info.width, info.height, rgba)
    }

    /// M4-10/M10-26: window title carries the app version; `ui_state.size`
    /// is restored when `restoresize` is set (defensive: exactly two sane
    /// entries), else the default 1360x860.
    pub fn main_window_options(&self) -> Options {
        let lang = self.controller.config.general.parsed_lang();
        let mut options = Options::new(Self::app_window_title(lang))
            .app_id(crate::desktop_shortcut::APP_ID)
            .min_size(MIN_WINDOW_W, MIN_WINDOW_H)
            .pause_loading_when_unfocused(true);
        if let Some(icon) = Self::load_app_icon_bitmap() {
            options = options.icon(icon);
        }
        let size = &self.controller.config.ui_state.size;
        if self.controller.config.ui_state.restoresize
            && size.len() == 2
            && size.iter().all(|&v| (400..=8192).contains(&v))
        {
            options = options.size(
                size[0].max(MIN_WINDOW_W as u32),
                size[1].max(MIN_WINDOW_H as u32),
            );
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
            let fast_analysis = self.controller.config.general.load_fast_analysis;
            let rewind = self.controller.config.general.load_sgf_rewind;
            let has_moves = !self
                .controller
                .game
                .tree
                .node(self.controller.game.tree.root)
                .children
                .is_empty();
            if !self.controller.is_ogs_analysis_blocked() && has_moves {
                self.ui.modals.pending_confirm =
                    Some(modals::tree_zoom::ConfirmAction::LoadSgfWithMoves {
                        path: path.clone(),
                        fast_analysis,
                        rewind,
                    });
                self.ui.modals.request(modals::ModalId::Confirm);
            } else {
                self.controller
                    .dispatch(crate::actions::UserAction::LoadSgfFileWithOptions {
                        path: path.clone(),
                        fast_analysis,
                        rewind,
                    });
            }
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
        // Phase A: unconditional polling for records import & coach browsers.
        if let Some(paths) = ui.file_dialog_result(modals::records::FD_RECORDS_IMPORT)
            && !paths.is_empty()
        {
            self.controller
                .dispatch(crate::actions::UserAction::ImportRecords(paths.to_vec()));
        }
        if let Some(paths) = ui.file_dialog_result(modals::records::FD_RECORDS_MIGRATE)
            && let Some(dir) = paths.first()
        {
            self.controller
                .dispatch(crate::actions::UserAction::MigrateRecordsDir(dir.clone()));
        }
        // Phase 1 `kata-db`: unconditional polling for DB import (files/ZIP),
        // external DB open (folder/ZIP), & export SGF.
        if let Some(paths) = ui.file_dialog_result(modals::records::FD_DB_IMPORT)
            && !paths.is_empty()
        {
            if paths.len() == 1 && kata_db::is_db_zip_archive(&paths[0]) {
                self.controller.dispatch(
                    crate::actions::UserAction::SelectExternalDbSource(paths[0].clone()),
                );
            } else {
                self.controller
                    .dispatch(crate::actions::UserAction::ImportPathsToDb(paths.to_vec()));
            }
        }
        if let Some(paths) = ui.file_dialog_result(modals::records::FD_DB_IMPORT_FOLDER)
            && !paths.is_empty()
        {
            self.controller
                .dispatch(crate::actions::UserAction::ImportPathsToDb(paths.to_vec()));
        }
        if let Some(paths) = ui.file_dialog_result(modals::records::FD_DB_EXPORT_COLL_ZIP)
            && let Some(path) = paths.first()
            && let Some(cid) = self.ui.modals.records.pending_export_coll_id.take()
        {
            self.controller.dispatch(
                crate::actions::UserAction::ExportDbCollectionZip {
                    collection_id: cid,
                    path: path.clone(),
                },
            );
        }
        if let Some(paths) = ui.file_dialog_result(FD_BATCH_EXPORT_ZIP)
            && let Some(path) = paths.first()
            && let Some(kind) = self.ui.file.pending_batch_export.take()
        {
            dispatch_batch_export(&mut self.controller, kind, path.clone(), true);
        }
        if let Some(paths) = ui.file_dialog_result(FD_BATCH_EXPORT_DIR)
            && let Some(path) = paths.first()
            && let Some(kind) = self.ui.file.pending_batch_export.take()
        {
            dispatch_batch_export(&mut self.controller, kind, path.clone(), false);
        }
        if let Some(paths) = ui.file_dialog_result(modals::records::FD_DB_OPEN_FOLDER)
            && let Some(dir) = paths.first()
        {
            self.controller
                .dispatch(crate::actions::UserAction::SelectExternalDbSource(dir.clone()));
        }
        if let Some(paths) = ui.file_dialog_result(modals::records::FD_DB_OPEN_ZIP)
            && let Some(zip_path) = paths.first()
        {
            self.controller.dispatch(
                crate::actions::UserAction::SelectExternalDbSource(zip_path.clone()),
            );
        }
        if let Some(paths) = ui.file_dialog_result(modals::records::FD_DB_EXPORT_SGF)
            && let Some(path) = paths.first()
            && let Some((game_id, edition_id)) = self.ui.modals.records.pending_export.take()
        {
            self.controller.dispatch(crate::actions::UserAction::ExportDbGameSgf {
                game_id,
                edition_id,
                path: path.clone(),
            });
        }
        // Phase 3: unconditional polling for translated SGF export.
        if let Some(paths) = ui.file_dialog_result("export-translated-sgf")
            && let Some(path) = paths.first()
        {
            self.controller
                .dispatch(crate::actions::UserAction::ExportTranslatedSgf(path.clone()));
        }
        if let Some(paths) = ui.file_dialog_result(modals::coach::FD_LLAMA_SERVER)
            && let Some(p) = paths.first()
        {
            self.ui.modals.coach.llama_server_path = p.display().to_string();
        }
        if let Some(paths) = ui.file_dialog_result(modals::coach::FD_COACH_MODEL)
            && let Some(p) = paths.first()
        {
            self.ui.modals.coach.model_path = p.display().to_string();
        }
        // Phase B: unconditional polling for joseki SGF import.
        if let Some(paths) = ui.file_dialog_result(modals::joseki::FD_JOSEKI_IMPORT)
            && let Some(p) = paths.first()
        {
            self.controller
                .dispatch(crate::actions::UserAction::LoadJosekiSgf(p.clone()));
        }
        // P1-1: unconditional polling for dojo SGF pack import & directory picker.
        if let Some(paths) = ui.file_dialog_result(modals::dojo::FD_DOJO_IMPORT)
            && !paths.is_empty()
        {
            let topic = match self.ui.modals.dojo.topic_filter {
                1 => kata_core::DojoTopic::Classroom,
                3 => kata_core::DojoTopic::Tesuji,
                4 => kata_core::DojoTopic::Endgame,
                5 => kata_core::DojoTopic::Ko,
                6 => kata_core::DojoTopic::FromMistake,
                _ => kata_core::DojoTopic::LifeDeath,
            };
            self.controller.dispatch(crate::actions::UserAction::ImportDojoSgf {
                paths: paths.to_vec(),
                topic,
            });
        }
        if let Some(paths) = ui.file_dialog_result(modals::dojo::FD_DOJO_DIR)
            && let Some(dir) = paths.first()
        {
            self.controller
                .dispatch(crate::actions::UserAction::SetDojoDir(dir.clone()));
        }
        if let Some(paths) = ui.file_dialog_result(modals::dojo::FD_DOJO_DB_IMPORT)
            && !paths.is_empty()
        {
            self.controller
                .dispatch(crate::actions::UserAction::ImportPathsToDbDojo(
                    paths.to_vec(),
                ));
        }
        // Phase C: unconditional polling for battle card PNG export.
        if let Some(paths) = ui.file_dialog_result(modals::battle_card::FD_EXPORT_BATTLE_CARD)
            && let Some(p) = paths.first()
        {
            let lang = self.controller.config.general.parsed_lang();
            let dark = self.controller.config.ui_state.dark_mode;
            let snap = self.controller.build_battle_card_snapshot();
            match modals::battle_card::export_battle_card_png(&snap, p, lang, dark) {
                Ok(()) => {
                    let msg = crate::i18n::tr_bi(
                        lang,
                        &format!("战报卡已导出：{}", p.display()),
                        &format!("Battle card exported: {}", p.display()),
                    );
                    self.controller.rating.last_battle_card_status = msg.clone();
                    self.controller.set_status_pub(msg);
                }
                Err(e) => {
                    let msg = crate::i18n::tr_bi(
                        lang,
                        &format!("导出战报卡失败：{e}"),
                        &format!("Failed to export battle card: {e}"),
                    );
                    self.controller.rating.last_battle_card_status = msg.clone();
                    self.controller.set_status_pub(msg);
                }
            }
        }
        // Unconditional polling for Assessment certificate PNG export.
        if let Some(paths) = ui.file_dialog_result(modals::assessment::FD_EXPORT_ASSESSMENT_CARD)
            && let Some(p) = paths.first()
            && let Some(rec) = self
                .controller
                .assessment
                .latest_report
                .clone()
                .or_else(|| self.controller.rating.profile.assessments.last().cloned())
        {
            let lang = self.controller.config.general.parsed_lang();
            let dark = self.controller.config.ui_state.dark_mode;
            match modals::assessment::export_assessment_certificate_png(
                &rec,
                &self.controller.rating.profile.player_name,
                p,
                lang,
                dark,
            ) {
                Ok(()) => {
                    let msg = crate::i18n::tr_bi(
                        lang,
                        &format!("测评证书已导出：{}", p.display()),
                        &format!("Assessment certificate exported: {}", p.display()),
                    );
                    self.ui.modals.assessment.last_export_status = msg.clone();
                    self.controller.set_status_pub(msg);
                }
                Err(e) => {
                    let msg = crate::i18n::tr_bi(
                        lang,
                        &format!("导出测评证书失败：{e}"),
                        &format!("Failed to export assessment certificate: {e}"),
                    );
                    self.ui.modals.assessment.last_export_status = msg.clone();
                    self.controller.set_status_pub(msg);
                }
            }
        }
        // Unconditional polling for Edit Mode board diagram PNG export.
        if let Some(paths) = ui.file_dialog_result(board::export::FD_EXPORT_KIFU_DIR)
            && let Some(dir) = paths.first()
        {
            self.controller
                .dispatch(crate::actions::UserAction::ExportKifuFigures {
                    dir: dir.to_path_buf(),
                    moves_per_figure: self.ui.kifu_moves_per_fig,
                });
        }

        if let Some(paths) = ui.file_dialog_result(board::export::FD_EXPORT_BOARD_PNG)
            && let Some(p) = paths.first()
        {
            match board::export::export_board_diagram_png(&self.controller, p) {
                Ok((w, h)) => {
                    self.controller.set_status_bi(
                        format!("棋图已导出（{w}×{h}）：{}", p.display()),
                        format!("Board diagram exported ({w}×{h}): {}", p.display()),
                    );
                }
                Err(e) => {
                    self.controller.set_status_bi(
                        format!("导出棋图失败：{e}"),
                        format!("Failed to export board diagram: {e}"),
                    );
                }
            }
        }

        // One-shot triggers for opening the dialogs.
        let lang = self.controller.config.general.parsed_lang();
        if std::mem::take(&mut self.ui.file.open_request) {
            // M9-26 / Phase A: accept .sgf / .ngf / .gib / .zgf replays.
            ui.show_file_dialog(
                FD_SGF_OPEN,
                cpui::FileDialog::open_file()
                    .title(crate::i18n::tr_ui(lang, "sgf_open_title"))
                    .filter("SGF/NGF/GIB/ZGF", &["sgf", "ngf", "gib", "zgf"]),
            );
        }
        if std::mem::take(&mut self.ui.file.import_records_request) {
            ui.show_file_dialog(
                modals::records::FD_RECORDS_IMPORT,
                cpui::FileDialog::open_files()
                    .title(crate::i18n::tr_ui(lang, "records:import_title"))
                    .filter("SGF/NGF/GIB/ZGF", &["sgf", "ngf", "gib", "zgf"]),
            );
        }
        if std::mem::take(&mut self.ui.file.migrate_records_request) {
            ui.show_file_dialog(
                modals::records::FD_RECORDS_MIGRATE,
                cpui::FileDialog::open_folder()
                    .title(crate::i18n::tr_ui(lang, "records:migrate_title")),
            );
        }
        if std::mem::take(&mut self.ui.file.db_import_request) {
            ui.show_file_dialog(
                modals::records::FD_DB_IMPORT,
                cpui::FileDialog::open_files()
                    .title(crate::i18n::tr_ui(lang, "records:db_import_title"))
                    .filter(
                        "Go Records / ZIP",
                        &["sgf", "mgt", "ngf", "gib", "zgf", "zip"],
                    ),
            );
        }
        if std::mem::take(&mut self.ui.file.db_import_folder_request) {
            ui.show_file_dialog(
                modals::records::FD_DB_IMPORT_FOLDER,
                cpui::FileDialog::open_folder()
                    .title(crate::i18n::tr_bi(lang, "导入棋谱文件夹", "Import SGF Folder")),
            );
        }
        if let Some((cid, cname)) = self.ui.file.db_export_coll_zip_request.take() {
            self.ui.modals.records.pending_export_coll_id = Some(cid);
            let safe: String = cname
                .chars()
                .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
                .collect();
            ui.show_file_dialog(
                modals::records::FD_DB_EXPORT_COLL_ZIP,
                cpui::FileDialog::save_file()
                    .title(crate::i18n::tr_bi(lang, "导出棋谱集 ZIP", "Export Collection ZIP"))
                    .file_name(format!("lanke_coll_{safe}.zip"))
                    .filter("ZIP", &["zip"]),
            );
        }
        if let Some((kind, fname)) = self.ui.file.batch_export_zip_request.take() {
            self.ui.file.pending_batch_export = Some(kind);
            ui.show_file_dialog(
                FD_BATCH_EXPORT_ZIP,
                cpui::FileDialog::save_file()
                    .title(crate::i18n::tr_bi(lang, "批量导出为 ZIP", "Batch Export to ZIP"))
                    .file_name(fname)
                    .filter("ZIP", &["zip"]),
            );
        }
        if let Some(kind) = self.ui.file.batch_export_dir_request.take() {
            self.ui.file.pending_batch_export = Some(kind);
            ui.show_file_dialog(
                FD_BATCH_EXPORT_DIR,
                cpui::FileDialog::open_folder()
                    .title(crate::i18n::tr_bi(lang, "批量导出到文件夹", "Batch Export to Folder")),
            );
        }
        if std::mem::take(&mut self.ui.file.db_open_folder_request) {
            ui.show_file_dialog(
                modals::records::FD_DB_OPEN_FOLDER,
                cpui::FileDialog::open_folder()
                    .title(crate::i18n::tr_ui(lang, "records:db_open_folder_title")),
            );
        }
        if std::mem::take(&mut self.ui.file.db_open_zip_request) {
            ui.show_file_dialog(
                modals::records::FD_DB_OPEN_ZIP,
                cpui::FileDialog::open_file()
                    .title(crate::i18n::tr_ui(lang, "records:db_open_zip_title"))
                    .filter("LanKe DB Archive", &["zip"]),
            );
        }
        if let Some((gid, ed)) = self.ui.file.db_export_request.take() {
            self.ui.modals.records.pending_export = Some((gid, ed));
            ui.show_file_dialog(
                modals::records::FD_DB_EXPORT_SGF,
                cpui::FileDialog::save_file()
                    .title(crate::i18n::tr_ui(lang, "records:db_export_title"))
                    .file_name(format!("lanke_{gid}_ed{ed}.sgf"))
                    .filter("SGF", &["sgf"]),
            );
        }
        if std::mem::take(&mut self.ui.file.export_translated_sgf_request) {
            let fname = match self.controller.records.active_db_game {
                Some((gid, ed)) => format!("lanke_{gid}_ed{ed}_{}.sgf", lang.code()),
                None => format!("lanke_translated_{}.sgf", lang.code()),
            };
            ui.show_file_dialog(
                "export-translated-sgf",
                cpui::FileDialog::save_file()
                    .title(crate::i18n::tr_ui(lang, "tr:export_sgf"))
                    .file_name(fname)
                    .filter("SGF", &["sgf"]),
            );
        }
        if std::mem::take(&mut self.ui.file.llama_server_request) {
            ui.show_file_dialog(
                modals::coach::FD_LLAMA_SERVER,
                cpui::FileDialog::open_file()
                    .title(crate::i18n::tr_ui(lang, "coach:llama_select_title")),
            );
        }
        if std::mem::take(&mut self.ui.file.coach_model_request) {
            ui.show_file_dialog(
                modals::coach::FD_COACH_MODEL,
                cpui::FileDialog::open_file()
                    .title(crate::i18n::tr_ui(lang, "coach:model_select_title"))
                    .filter("GGUF", &["gguf"]),
            );
        }
        if std::mem::take(&mut self.ui.file.joseki_import_request) {
            ui.show_file_dialog(
                modals::joseki::FD_JOSEKI_IMPORT,
                cpui::FileDialog::open_file()
                    .title(crate::i18n::tr_ui(lang, "joseki:import_title"))
                    .filter("SGF", &["sgf"]),
            );
        }
        if std::mem::take(&mut self.ui.file.dojo_import_request) {
            ui.show_file_dialog(
                modals::dojo::FD_DOJO_IMPORT,
                cpui::FileDialog::open_files()
                    .title(crate::i18n::tr_ui(lang, "dojo:import_title"))
                    .filter("SGF", &["sgf"]),
            );
        }
        if std::mem::take(&mut self.ui.file.dojo_dir_request) {
            ui.show_file_dialog(
                modals::dojo::FD_DOJO_DIR,
                cpui::FileDialog::open_folder()
                    .title(crate::i18n::tr_ui(lang, "dojo:dir_title")),
            );
        }
        if std::mem::take(&mut self.ui.file.dojo_db_import_request) {
            ui.show_file_dialog(
                modals::dojo::FD_DOJO_DB_IMPORT,
                cpui::FileDialog::open_files()
                    .title(crate::i18n::tr_ui(lang, "dojo:db_import_zip"))
                    .filter("ZIP/SGF", &["zip", "sgf"]),
            );
        }
        if std::mem::take(&mut self.ui.file.export_battle_card_request) {
            ui.show_file_dialog(
                modals::battle_card::FD_EXPORT_BATTLE_CARD,
                cpui::FileDialog::save_file()
                    .title(crate::i18n::tr_ui(lang, "battle_card:export_png"))
                    .file_name("battle_card.png"),
            );
        }
        if std::mem::take(&mut self.ui.file.export_assessment_card_request) {
            ui.show_file_dialog(
                modals::assessment::FD_EXPORT_ASSESSMENT_CARD,
                cpui::FileDialog::save_file()
                    .title(crate::i18n::tr_ui(lang, "assess:export_png"))
                    .file_name("lanke_assessment.png"),
            );
        }
        if std::mem::take(&mut self.ui.file.export_kifu_dir_request) {
            ui.show_file_dialog(
                board::export::FD_EXPORT_KIFU_DIR,
                cpui::FileDialog::open_folder().title(crate::i18n::tr_ui(lang, "moves:export_kifu")),
            );
        }
        if std::mem::take(&mut self.ui.file.export_board_png_request) {
            let depth = self.controller.game.tree.node(self.controller.game.current).depth;
            ui.show_file_dialog(
                board::export::FD_EXPORT_BOARD_PNG,
                cpui::FileDialog::save_file()
                    .title(crate::i18n::tr_ui(lang, "edit:export_png"))
                    .file_name(format!("board_move_{depth}.png")),
            );
        }
        if std::mem::take(&mut self.ui.file.save_request) {
            // M9-27/M3-12: prefill the original filename, falling back to the
            // generated `LanKe_{B} vs {W} … .sgf` suggestion for fresh games.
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

        // M9-26 / Phase A: drag & drop loading accepts .sgf / .ngf / .gib / .zgf.
        for path in ui.dropped_files().to_vec() {
            if path.extension().is_some_and(|e| {
                e.eq_ignore_ascii_case("sgf")
                    || e.eq_ignore_ascii_case("ngf")
                    || e.eq_ignore_ascii_case("gib")
                    || e.eq_ignore_ascii_case("zgf")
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
        let clock_running = self.controller.is_play_clock_running();
        let clock_dt = if clock_running && !self.was_clock_running {
            0.0
        } else {
            dt
        };
        self.was_clock_running = clock_running;
        let sound = self.controller.tick_timers(clock_dt);
        if self.controller.take_replay_stepped() && self.controller.config.general.stone_sound {
            self.sound.play_stone();
        }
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
        // clock in Play mode, a visible PV animation (0% idle CPU in Analyze mode), or
        // an active contribute engine streaming games.
        let clocks_configured = self.controller.config.timer.main_time > 0
            || self.controller.config.timer.byo_periods > 0;
        let timer_active = clocks_configured && clock_running;
        let pv_active = self.controller.animating_pv.is_some()
            && !self.controller.pv_locked
            && !self.controller.dojo.board_mode
            && !self.controller.assessment.board_exam_active
            && !self.controller.ui_modal_open;
        let contribute_active = self.controller.contribute_status().is_some();
        let search_debouncing = self.ui.modals.records.search_dirty_since.is_some()
            || self.ui.modals.records.player_search_dirty_since.is_some();
        let replay_active = self.controller.replay.playing
            && !self.controller.ui_modal_open
            && !self.controller.guess.active;
        if timer_active || pv_active || replay_active || search_debouncing {
            ui.request_repaint_after(Duration::from_millis(80));
        } else if contribute_active
            || !self.controller.contribute.active_games.is_empty()
            || self.controller.coach.running
            || self.controller.coach.probe_running
            || self.controller.coach.compat_running
            || self.controller.coach.update_running
            || self.controller.ogs.oauth_in_progress
            || self.controller.ogs.loading
            || self.controller.joseki.downloading_pack
            || self.controller.dojo.judging
            || self.controller.fox.searching
            || self.controller.fox.downloading
            || self.controller.records.db_importing
            || self.controller.records.db_location_busy
            || self.controller.records.db_opening
            || self.controller.records.db_calibrating
            || self.controller.records.translating
            || self.ui.modals.settings.download.running
            || self.controller.assessment.scan.active
            || self.controller.cross_check.running
            || self.controller.records.l2_backfill.active
        {
            // M5-52 / Phase A: steady frame cadence for contribute, coach stream,
            // diagnostics & manual update checks.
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
        let katago_asset_id = (!dl.selected_katago_asset_id.trim().is_empty())
            .then(|| dl.selected_katago_asset_id.clone());
        let diff_from_rec = katago_asset_id.as_deref().is_some_and(|id| {
            kata_engine::download::recommended_katago_asset().is_some_and(|r| r.id != id)
        });
        let overwrite_binary = dl.force_overwrite_binary || diff_from_rec;
        let target_dir = kata_engine::local::lanke_data_dir();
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
        if overwrite_binary {
            self.controller.teardown_engine();
        }

        let opts = kata_engine::download::DownloadOptions {
            target_dir,
            katago_asset_id,
            model_id: dl.selected_model_id.clone(),
            include_human_model,
            overwrite: false,
            overwrite_binary,
        };
        let spawned = std::thread::Builder::new()
            .name("katago-downloader".into())
            .spawn(move || {
                let progress_bus = bus.clone();
                let res =
                    kata_engine::download::install_katago_bundle(&opts, &cancel, move |progress| {
                        progress_bus.send(AppMsg::DownloadProgress(progress))
                    });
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

    fn poll_hardware_probe(&mut self) {
        // Strictly gate on live UiBus so headless Offscreen tests never spawn subprocesses.
        let Some(bus) = self.bus.clone() else {
            return;
        };
        if self.ui.hardware_probe_started {
            return;
        }
        self.ui.hardware_probe_started = true;
        let explicit_katago = self.controller.config.engine.katago.clone();
        let _ = std::thread::Builder::new()
            .name("lanke-hw-probe".into())
            .spawn(move || {
                let (gpus, backend_banner) = std::panic::catch_unwind(
                    std::panic::AssertUnwindSafe(|| {
                        let gpus = kata_engine::detect_system_gpus();
                        let backend_banner = kata_engine::local::find_katago(&explicit_katago)
                            .ok()
                            .and_then(|exe| kata_engine::probe_katago_backend(&exe).ok())
                            .unwrap_or_default();
                        (gpus, backend_banner)
                    }),
                )
                .unwrap_or_default();
                bus.send(AppMsg::HardwareProbeFinished {
                    gpus,
                    backend_banner,
                });
            });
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

    /// Non-blocking eviction of any ready cached `LocalLlamaProcess` (never stalls UI thread).
    fn evict_cached_llama_nonblocking(&self) {
        let evicted = self.coach_llama.try_lock().ok().and_then(|mut guard| {
            let is_ready = matches!(
                guard.as_ref(),
                Some(LlamaCacheEntry {
                    state: LlamaCacheState::Ready(_),
                    ..
                })
            );
            if is_ready {
                match guard.take() {
                    Some(LlamaCacheEntry {
                        state: LlamaCacheState::Ready(proc),
                        ..
                    }) => Some(proc),
                    _ => None,
                }
            } else {
                None
            }
        });
        if let Some(proc) = evicted {
            proc.shutdown();
        }
    }

    fn evict_cached_llama_if_mismatch(&self) {
        let cfg = &self.controller.config.coach;
        if cfg.backend != kata_core::CoachBackend::LocalLlama {
            self.evict_cached_llama_nonblocking();
            return;
        }
        let evicted = self.coach_llama.try_lock().ok().and_then(|mut guard| {
            let mismatch_ready = match guard.as_ref() {
                Some(LlamaCacheEntry {
                    key: (s, m, p),
                    state: LlamaCacheState::Ready(_),
                }) => s != &cfg.llama_server_path || m != &cfg.model_path || *p != cfg.port,
                _ => false,
            };
            if mismatch_ready {
                match guard.take() {
                    Some(LlamaCacheEntry {
                        state: LlamaCacheState::Ready(proc),
                        ..
                    }) => Some(proc),
                    _ => None,
                }
            } else {
                None
            }
        });
        if let Some(proc) = evicted {
            proc.shutdown();
        }
    }

    fn poll_coach_jobs(&mut self) {
        self.evict_cached_llama_if_mismatch();
        let lang = self.controller.config.general.parsed_lang();
        let Some(job) = self.controller.coach.pending_job.take() else {
            return;
        };
        let Some(bus) = self.bus.clone() else {
            self.controller
                .on_coach_chunk(crate::controller::CoachChunkUpdate {
                    game_gen: job.game_gen,
                    job_epoch: job.job_epoch,
                    node_id: job.node_id,
                    delta: String::new(),
                    done: true,
                    error: Some(crate::i18n::tr_bi(
                        lang,
                        "UI 消息总线未就绪",
                        "UI message bus not ready",
                    )),
                    expected_coord: job.expected_coord,
                    prefill: job.prefill,
                });
            return;
        };
        let cached_llama = Arc::clone(&self.coach_llama);
        let coach_shutdown = Arc::clone(&self.coach_shutdown);
        let fallback_game_gen = job.game_gen;
        let fallback_job_epoch = job.job_epoch;
        let fallback_node_id = job.node_id;
        let fallback_coord = job.expected_coord.clone();
        let fallback_prefill = job.prefill.clone();
        let spawned = std::thread::Builder::new()
            .name("coach-worker".into())
            .spawn(move || {
                use kata_engine::CoachTransport;
                let stream_bus = bus.clone();
                let exp_coord = job.expected_coord.clone();
                let prefill = job.prefill.clone();
                let exp_coord_done = job.expected_coord.clone();
                let prefill_done = job.prefill.clone();
                let job_game_gen = job.game_gen;
                let job_epoch = job.job_epoch;
                let job_node_id = job.node_id;
                let res: Result<String, kata_engine::EngineError> =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        match job.config.backend {
                            kata_core::CoachBackend::Disabled => Ok(String::new()),
                            kata_core::CoachBackend::LocalLlama => {
                                match acquire_cached_llama(
                                    &cached_llama,
                                    &coach_shutdown,
                                    &job.config,
                                    Some(&job.cancel),
                                ) {
                                    Ok(proc) => proc.stream_completion(
                                        &job.request,
                                        &job.cancel,
                                        &mut |chunk| {
                                            if !chunk.delta.is_empty() {
                                                stream_bus.send(AppMsg::CoachChunk {
                                                    game_gen: job_game_gen,
                                                    job_epoch,
                                                    node_id: job_node_id,
                                                    delta: chunk.delta,
                                                    done: false,
                                                    error: None,
                                                    expected_coord: exp_coord.clone(),
                                                    prefill: prefill.clone(),
                                                });
                                            }
                                        },
                                    ),
                                    Err(e) => Err(e),
                                }
                            }
                            kata_core::CoachBackend::OpenAiCompat => {
                                match kata_engine::OpenAiCompatClient::new(&job.config) {
                                    Ok(client) => client.stream_completion(
                                        &job.request,
                                        &job.cancel,
                                        &mut |chunk| {
                                            if !chunk.delta.is_empty() {
                                                stream_bus.send(AppMsg::CoachChunk {
                                                    game_gen: job_game_gen,
                                                    job_epoch,
                                                    node_id: job_node_id,
                                                    delta: chunk.delta,
                                                    done: false,
                                                    error: None,
                                                    expected_coord: exp_coord.clone(),
                                                    prefill: prefill.clone(),
                                                });
                                            }
                                        },
                                    ),
                                    Err(e) => Err(e),
                                }
                            }
                        }
                    }))
                    .unwrap_or_else(|_| {
                        Err(kata_engine::EngineError::Protocol(crate::i18n::tr_bi(
                            lang,
                            "讲棋线程异常退出",
                            "Coach worker thread exited unexpectedly",
                        )))
                    });
                match res {
                    Ok(_) => bus.send(AppMsg::CoachChunk {
                        game_gen: job_game_gen,
                        job_epoch,
                        node_id: job_node_id,
                        delta: String::new(),
                        done: true,
                        error: None,
                        expected_coord: exp_coord_done,
                        prefill: prefill_done,
                    }),
                    Err(kata_engine::EngineError::Cancelled) => {}
                    Err(e) => bus.send(AppMsg::CoachChunk {
                        game_gen: job_game_gen,
                        job_epoch,
                        node_id: job_node_id,
                        delta: String::new(),
                        done: true,
                        error: Some(kata_engine::redact_secrets(&e.to_string())),
                        expected_coord: exp_coord_done,
                        prefill: prefill_done,
                    }),
                }
            });
        if let Err(e) = spawned {
            self.controller
                .on_coach_chunk(crate::controller::CoachChunkUpdate {
                    game_gen: fallback_game_gen,
                    job_epoch: fallback_job_epoch,
                    node_id: fallback_node_id,
                    delta: String::new(),
                    done: true,
                    error: Some(e.to_string()),
                    expected_coord: fallback_coord,
                    prefill: fallback_prefill,
                });
        }
    }

    fn poll_coach_probe(&mut self) {
        let lang = self.controller.config.general.parsed_lang();
        if self.controller.coach.probe_running {
            if self.controller.coach.probe_requested.take().is_some() {
                self.controller.coach.probe_status = Some(crate::i18n::tr_bi(
                    lang,
                    "正在探测中，请稍候…",
                    "Probe already in progress, please wait…",
                ));
            }
            return;
        }
        let Some(cfg) = self.controller.coach.probe_requested.take() else {
            return;
        };
        let Some(bus) = self.bus.clone() else {
            return;
        };
        self.controller.coach.probe_running = true;
        self.controller.coach.probe_is_error = false;
        self.controller.coach.probe_status = Some(crate::i18n::tr_ui(lang, "coach:probe_starting"));
        let cached_llama = Arc::clone(&self.coach_llama);
        let coach_shutdown = Arc::clone(&self.coach_shutdown);
        let spawned = std::thread::Builder::new()
            .name("coach-probe".into())
            .spawn(move || {
                use kata_engine::CoachTransport;
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    match cfg.backend {
                        kata_core::CoachBackend::OpenAiCompat => {
                            let client = kata_engine::OpenAiCompatClient::for_probe(&cfg)
                                .map_err(|e| e.to_string())?;
                            let models = client.list_models().map_err(|e| e.to_string())?;
                            let summary = if models.is_empty() {
                                crate::i18n::tr_ui(lang, "coach:probe_ok_no_models")
                            } else {
                                kata_core::i18n::tr_format(
                                    lang,
                                    "coach:probe_ok_models",
                                    &[(
                                        "count",
                                        kata_core::i18n::FmtArg::Int(models.len() as i64),
                                    )],
                                )
                            };
                            Ok((summary, models))
                        }
                        kata_core::CoachBackend::LocalLlama => {
                            let proc = acquire_cached_llama(
                                &cached_llama,
                                &coach_shutdown,
                                &cfg,
                                None,
                            )
                            .map_err(|e| e.to_string())?;
                            proc.health_check().map_err(|e| e.to_string())?;
                            Ok((
                                kata_core::i18n::tr_format(
                                    lang,
                                    "coach:probe_llama_ready",
                                    &[("port", kata_core::i18n::FmtArg::Int(cfg.port as i64))],
                                ),
                                Vec::new(),
                            ))
                        }
                        kata_core::CoachBackend::Disabled => {
                            Ok((crate::i18n::tr_ui(lang, "coach:probe_disabled"), Vec::new()))
                        }
                    }
                }))
                .unwrap_or_else(|_| Err(crate::i18n::tr_ui(lang, "coach:probe_panic")));
                bus.send(AppMsg::CoachProbeFinished(res));
            });
        if let Err(e) = spawned {
            self.controller.coach.probe_running = false;
            self.controller.coach.probe_is_error = true;
            self.controller.coach.probe_status = Some(kata_core::i18n::tr_format(
                lang,
                "coach:probe_spawn_err",
                &[("err", kata_core::i18n::FmtArg::Text(e.to_string()))],
            ));
        }
    }

    fn poll_compat_check(&mut self) {
        if !std::mem::take(&mut self.controller.coach.compat_requested)
            || self.controller.coach.compat_running
        {
            return;
        }
        let Some(bus) = self.bus.clone() else {
            return;
        };
        let lang = self.controller.config.general.parsed_lang();
        let katago_cfg = self.controller.config.engine.katago.clone();
        let llama_cfg = self.controller.config.coach.llama_server_path.clone();
        self.controller.coach.compat_running = true;
        let spawned = std::thread::Builder::new()
            .name("compat-check".into())
            .spawn(move || {
                let mut lines = Vec::new();
                let gpus = kata_engine::detect_system_gpus();
                if gpus.is_empty() {
                    lines.push(crate::i18n::tr_ui(lang, "diag:no_gpu"));
                } else {
                    for gpu in gpus {
                        lines.push(format!(
                            "GPU: {:?} {} [{}]",
                            gpu.vendor, gpu.name, gpu.backend_hint
                        ));
                    }
                }
                if let Ok(exe) = kata_engine::local::find_katago(&katago_cfg) {
                    match kata_engine::probe_katago_backend(&exe) {
                        Ok(info) => {
                            let one_line = info.lines().next().unwrap_or(&info);
                            lines.push(
                                crate::i18n::tr_ui(lang, "diag:katago_ok")
                                    .replace("{info}", one_line),
                            );
                        }
                        Err(e) => lines.push(
                            crate::i18n::tr_ui(lang, "diag:katago_err")
                                .replace("{err}", &e.to_string()),
                        ),
                    }
                }
                let llama_trimmed = llama_cfg.trim();
                if !llama_trimmed.is_empty() {
                    let exe = PathBuf::from(kata_engine::local::expand_home(llama_trimmed));
                    match kata_engine::probe_llama_devices(&exe) {
                        Ok(devs) => {
                            let summary = if devs.is_empty() {
                                "-".to_string()
                            } else {
                                devs.join(" | ")
                            };
                            lines.push(
                                crate::i18n::tr_ui(lang, "diag:llama_ok")
                                    .replace("{info}", &summary),
                            );
                        }
                        Err(e) => lines.push(
                            crate::i18n::tr_ui(lang, "diag:llama_err")
                                .replace("{err}", &e.to_string()),
                        ),
                    }
                }
                bus.send(AppMsg::CompatCheckFinished(lines));
            });
        if spawned.is_err() {
            self.controller.coach.compat_running = false;
        }
    }

    fn poll_update_check(&mut self) {
        if !std::mem::take(&mut self.controller.coach.update_requested)
            || self.controller.coach.update_running
        {
            return;
        }
        let Some(bus) = self.bus.clone() else {
            return;
        };
        self.controller.coach.update_running = true;
        let current = env!("CARGO_PKG_VERSION");
        let repo = self
            .controller
            .config
            .general
            .extra
            .get("update_repo")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("dwdcth/lanke")
            .to_string();
        let spawned = std::thread::Builder::new()
            .name("update-check".into())
            .spawn(move || {
                let res = kata_engine::check_latest_release(current, &repo)
                    .map_err(|e| e.to_string());
                bus.send(AppMsg::UpdateCheckFinished(res));
            });
        if spawned.is_err() {
            self.controller.coach.update_running = false;
        }
    }

    fn poll_resource_pack_downloads(&mut self) {
        let Some(pack_id) = self.controller.joseki.pending_pack_download.take() else {
            return;
        };
        let Some(bus) = self.bus.clone() else {
            self.controller.joseki.downloading_pack = false;
            return;
        };
        let lang = self.controller.config.general.parsed_lang();
        let Some(entry) = kata_engine::resource_pack_by_id(&pack_id) else {
            self.controller.joseki.downloading_pack = false;
            self.controller.joseki.last_error = Some(crate::i18n::tr_bi(
                lang,
                &format!("未知定式资源包: {pack_id}"),
                &format!("Unknown joseki pack: {pack_id}"),
            ));
            return;
        };
        let dest_dir = kata_engine::local::lanke_data_dir().join("joseki");
        let spawned = std::thread::Builder::new()
            .name("joseki-pack-dl".into())
            .spawn(move || {
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let custom = kata_engine::download::read_mirror_override();
                    let is_cn = if let Some(ref m) = custom {
                        !matches!(m.to_ascii_lowercase().as_str(), "none" | "direct" | "off")
                    } else {
                        kata_engine::download::detect_is_china_ip()
                    };
                    kata_engine::download_resource_pack(
                        entry,
                        &dest_dir,
                        is_cn,
                        custom.as_deref(),
                    )
                    .map_err(|e| e.to_string())
                }))
                .unwrap_or_else(|_| {
                    Err(crate::i18n::tr_bi(
                        lang,
                        "资源包下载线程异常退出",
                        "Resource pack download thread exited unexpectedly",
                    ))
                });
                bus.send(AppMsg::ResourcePackFinished(res));
            });
        if let Err(e) = spawned {
            self.controller.joseki.downloading_pack = false;
            self.controller.joseki.last_error = Some(e.to_string());
        }
    }

    fn poll_fox_jobs(&mut self) {
        let lang = self.controller.config.general.parsed_lang();
        if let Some(job) = self.controller.fox.pending_search_job.take() {
            if let Some(bus) = self.bus.clone() {
                let epoch = job.epoch;
                let bus_err = bus.clone();
                let spawned = std::thread::Builder::new()
                    .name("fox-search".into())
                    .spawn(move || {
                        let panic_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            let client = kata_engine::FoxClient::new();
                            if !job.full_history {
                                let user = match client.query_user(&job.query) {
                                    Ok(u) => u,
                                    Err(e) => {
                                        bus.send(AppMsg::FoxSearchBatch {
                                            epoch,
                                            user: None,
                                            entries: Vec::new(),
                                            done: true,
                                            truncated: false,
                                            error: Some(e.to_string()),
                                        });
                                        return;
                                    }
                                };
                                if job.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                                    bus.send(AppMsg::FoxSearchBatch {
                                        epoch,
                                        user: Some(user),
                                        entries: Vec::new(),
                                        done: true,
                                        truncated: false,
                                        error: None,
                                    });
                                    return;
                                }
                                let uid = user.uid.clone();
                                match client.fetch_latest(&uid) {
                                    Ok(games) => {
                                        if games.is_empty() {
                                            bus.send(AppMsg::FoxSearchBatch {
                                                epoch,
                                                user: Some(user),
                                                entries: Vec::new(),
                                                done: true,
                                                truncated: false,
                                                error: None,
                                            });
                                            return;
                                        }
                                        let chunks: Vec<&[kata_engine::FoxGameEntry]> =
                                            games.chunks(20).collect();
                                        let total_chunks = chunks.len();
                                        for (idx, chunk) in chunks.into_iter().enumerate() {
                                            if job.cancel.load(std::sync::atomic::Ordering::Relaxed)
                                            {
                                                break;
                                            }
                                            bus.send(AppMsg::FoxSearchBatch {
                                                epoch,
                                                user: (idx == 0).then(|| user.clone()),
                                                entries: chunk.to_vec(),
                                                done: idx + 1 == total_chunks,
                                                truncated: false,
                                                error: None,
                                            });
                                        }
                                    }
                                    Err(e) => {
                                        bus.send(AppMsg::FoxSearchBatch {
                                            epoch,
                                            user: Some(user),
                                            entries: Vec::new(),
                                            done: true,
                                            truncated: false,
                                            error: Some(e.to_string()),
                                        });
                                    }
                                }
                            } else {
                                let user_opt = client.query_user(&job.query).ok();
                                let keyword = if job.opponent.is_empty() {
                                    job.query.clone()
                                } else {
                                    format!("{} {}", job.query, job.opponent)
                                };
                                let mut last_err: Option<String> = None;
                                for page in 1..=20u32 {
                                    if job.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                                        break;
                                    }
                                    if page > 1
                                        && !kata_engine::sleep_interruptible(
                                            kata_engine::fox_polite_delay(page as usize),
                                            &job.cancel,
                                        )
                                    {
                                        break;
                                    }
                                    match client.fetch_qipu_search_page_with_retry(
                                        &keyword,
                                        page,
                                        &job.cancel,
                                    ) {
                                        Ok((entries, has_more)) => {
                                            let is_last = !has_more || page == 20;
                                            bus.send(AppMsg::FoxSearchBatch {
                                                epoch,
                                                user: (page == 1).then(|| user_opt.clone()).flatten(),
                                                entries,
                                                done: is_last,
                                                truncated: has_more && page == 20,
                                                error: None,
                                            });
                                            if is_last {
                                                return;
                                            }
                                        }
                                        Err(e) => {
                                            last_err = Some(e.to_string());
                                            break;
                                        }
                                    }
                                }
                                bus.send(AppMsg::FoxSearchBatch {
                                    epoch,
                                    user: user_opt,
                                    entries: Vec::new(),
                                    done: true,
                                    truncated: false,
                                    error: last_err,
                                });
                            }
                        }));
                        if panic_res.is_err() {
                            bus_err.send(AppMsg::FoxSearchBatch {
                                epoch,
                                user: None,
                                entries: Vec::new(),
                                done: true,
                                truncated: false,
                                error: Some(crate::i18n::tr_bi(
                                    lang,
                                    "野狐搜索线程异常退出",
                                    "FoxWQ search thread exited unexpectedly",
                                )),
                            });
                        }
                    });
                if let Err(e) = spawned {
                    self.controller.fox.searching = false;
                    self.controller.fox.last_error = Some(e.to_string());
                }
            } else {
                self.controller.fox.searching = false;
            }
        }

        if let Some(job) = self.controller.records.pending_db_import_job.take()
            && let Some(bus) = self.bus.clone()
        {
            let epoch = job.epoch;
            let is_migration = matches!(
                job.kind,
                crate::controller::DbImportJobKind::MigrateLegacy { .. }
            );
            let is_dojo = matches!(
                job.kind,
                crate::controller::DbImportJobKind::DojoPaths(_)
            );
            let bus_err = bus.clone();
            let spawned = std::thread::Builder::new()
                .name("db-import".into())
                .spawn(move || {
                    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        match job.kind {
                            crate::controller::DbImportJobKind::Paths(paths) => {
                                let mut total = kata_db::ImportReport::default();
                                for p in paths {
                                    match kata_db::import_path(&job.db, &p, None) {
                                        Ok(rep) => total.merge(rep),
                                        Err(e) => {
                                            total.skipped_broken += 1;
                                            if total.errors.len() < 32 {
                                                total.errors.push(format!("{}: {e}", p.display()));
                                            }
                                        }
                                    }
                                }
                                Ok(total)
                            }
                            crate::controller::DbImportJobKind::DojoPaths(paths) => {
                                let mut total = kata_db::ImportReport::default();
                                for p in paths {
                                    let pack = p
                                        .file_stem()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("imported_dojo");
                                    match kata_db::import_dojo_pack(&job.db, &p, pack) {
                                        Ok(rep) => total.merge(rep),
                                        Err(e) => {
                                            total.skipped_broken += 1;
                                            if total.errors.len() < 32 {
                                                total.errors.push(format!("{}: {e}", p.display()));
                                            }
                                        }
                                    }
                                }
                                let _ = job.db.persist();
                                Ok(total)
                            }
                            crate::controller::DbImportJobKind::MigrateLegacy {
                                root,
                                collection_name,
                            } => kata_db::migrate_legacy_records_into(
                                &job.db,
                                &root,
                                &collection_name,
                            )
                            .map_err(|e| e.to_string()),
                        }
                    }));
                    match res {
                        Ok(Ok(report)) => bus.send(AppMsg::DbImportFinished {
                            epoch,
                            report: Some(report),
                            is_migration,
                            is_dojo,
                            error: None,
                        }),
                        Ok(Err(e)) => bus.send(AppMsg::DbImportFinished {
                            epoch,
                            report: None,
                            is_migration,
                            is_dojo,
                            error: Some(e),
                        }),
                        Err(_) => bus.send(AppMsg::DbImportFinished {
                            epoch,
                            report: None,
                            is_migration,
                            is_dojo,
                            error: Some("background import panicked".into()),
                        }),
                    }
                });
            if let Err(e) = spawned {
                bus_err.send(AppMsg::DbImportFinished {
                    epoch,
                    report: None,
                    is_migration,
                    is_dojo,
                    error: Some(format!("failed to spawn import thread: {e}")),
                });
            }
        }

        if let Some(job) = self.controller.records.pending_db_location_job.take()
            && let Some(bus) = self.bus.clone()
        {
            let epoch = job.epoch;
            let mode = job.mode;
            let source = job.source.clone();
            let dest_dir = job.dest_dir.clone();
            let bus_err = bus.clone();
            let source_err = source.clone();
            let dest_err = dest_dir.clone();
            let spawned = std::thread::Builder::new()
                .name("db-location".into())
                .spawn(move || {
                    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match mode {
                        crate::controller::DbLocationOpMode::ExtractZipInPlace => {
                            kata_db::extract_db_zip_to_dir(&source, &dest_dir)
                                .map(|out| (out, None))
                                .map_err(|e| e.to_string())
                        }
                        crate::controller::DbLocationOpMode::ImportToDefault => {
                            kata_db::import_external_db_to_default(&source, &dest_dir)
                                .map(|rep| (dest_dir.clone(), Some(rep)))
                                .map_err(|e| e.to_string())
                        }
                        crate::controller::DbLocationOpMode::MergeBundled => {
                            kata_db::merge_user_db_onto_bundled(&dest_dir, &source)
                                .map(|rep| (dest_dir.clone(), Some(rep)))
                                .map_err(|e| e.to_string())
                        }
                    }));
                    match res {
                        Ok(Ok((result_dir, report))) => bus.send(AppMsg::DbLocationOpFinished {
                            epoch,
                            mode,
                            source,
                            result_dir,
                            report,
                            error: None,
                        }),
                        Ok(Err(e)) => bus.send(AppMsg::DbLocationOpFinished {
                            epoch,
                            mode,
                            source,
                            result_dir: dest_dir,
                            report: None,
                            error: Some(e),
                        }),
                        Err(_) => bus.send(AppMsg::DbLocationOpFinished {
                            epoch,
                            mode,
                            source,
                            result_dir: dest_dir,
                            report: None,
                            error: Some("background database operation panicked".into()),
                        }),
                    }
                });
            if let Err(e) = spawned {
                bus_err.send(AppMsg::DbLocationOpFinished {
                    epoch,
                    mode,
                    source: source_err,
                    result_dir: dest_err,
                    report: None,
                    error: Some(format!("failed to spawn db-location thread: {e}")),
                });
            }
        }

        if let Some(job) = self.controller.records.pending_translation_job.take() {
            if let Some(bus) = self.bus.clone() {
                let epoch = job.epoch;
                let game_gen = job.game_gen;
                let game_id = job.game_id;
                let target_lang = job.target_lang;
                let cached_llama = Arc::clone(&self.coach_llama);
                let coach_shutdown = self.coach_shutdown.clone();
                let bus_err = bus.clone();
                let spawned = std::thread::Builder::new()
                    .name("sgf-translate".into())
                    .spawn(move || {
                        use kata_engine::CoachTransport;
                        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            let model_name = match job.coach_config.backend {
                                kata_core::CoachBackend::OpenAiCompat => {
                                    job.coach_config.api_model.clone()
                                }
                                kata_core::CoachBackend::LocalLlama => {
                                    std::path::Path::new(&job.coach_config.model_path)
                                        .file_name()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("local-llama")
                                        .to_string()
                                }
                                kata_core::CoachBackend::Disabled => {
                                    return Err("LLM backend disabled".to_string());
                                }
                            };
                            let openai_client = match job.coach_config.backend {
                                kata_core::CoachBackend::OpenAiCompat => Some(
                                    kata_engine::OpenAiCompatClient::new(&job.coach_config)
                                        .map_err(|e| kata_engine::redact_secrets(&e.to_string()))?,
                                ),
                                _ => None,
                            };
                            let call_res = kata_db::translate_tree_with(
                                job.db.as_deref(),
                                &job.tree,
                                job.edition_id,
                                target_lang,
                                &model_name,
                                &job.cancel,
                                |sys_prompt, usr_prompt| {
                                    let mut req =
                                        kata_engine::CoachRequest::new(sys_prompt, usr_prompt);
                                    req.temperature = 0.2;
                                    req.max_tokens = 2048;
                                    req.cache_prompt = true;
                                    match job.coach_config.backend {
                                        kata_core::CoachBackend::OpenAiCompat => {
                                            let client = openai_client.as_ref().ok_or_else(
                                                || "OpenAI client missing".to_string(),
                                            )?;
                                            client
                                                .stream_completion(&req, &job.cancel, &mut |_| {})
                                                .map_err(|e| {
                                                    kata_engine::redact_secrets(&e.to_string())
                                                })
                                        }
                                        kata_core::CoachBackend::LocalLlama => {
                                            let proc = acquire_cached_llama(
                                                &cached_llama,
                                                &coach_shutdown,
                                                &job.coach_config,
                                                Some(&job.cancel),
                                            )
                                            .map_err(|e| {
                                                kata_engine::redact_secrets(&e.to_string())
                                            })?;
                                            proc.stream_completion(&req, &job.cancel, &mut |_| {})
                                                .map_err(|e| {
                                                    kata_engine::redact_secrets(&e.to_string())
                                                })
                                        }
                                        kata_core::CoachBackend::Disabled => {
                                            Err("LLM backend disabled".to_string())
                                        }
                                    }
                                },
                            );
                            match call_res {
                                Ok((tr, stats)) => {
                                    if !job.cancel.load(std::sync::atomic::Ordering::Acquire)
                                        && let Some(gid) = game_id
                                        && let Some(db) = job.db.as_ref()
                                    {
                                        db.put_game_translation(gid, &tr).map_err(|e| {
                                            kata_engine::redact_secrets(&e.to_string())
                                        })?;
                                        db.persist().map_err(|e| {
                                            kata_engine::redact_secrets(&e.to_string())
                                        })?;
                                    }
                                    Ok((tr, stats))
                                }
                                Err(e) => Err(kata_engine::redact_secrets(&e.to_string())),
                            }
                        }));
                        let final_res = match res {
                            Ok(r) => r,
                            Err(_) => Err("translation worker panicked".into()),
                        };
                        bus.send(AppMsg::TranslationFinished {
                            epoch,
                            game_gen,
                            game_id,
                            target_lang,
                            result: final_res,
                        });
                    });
                if let Err(e) = spawned {
                    bus_err.send(AppMsg::TranslationFinished {
                        epoch,
                        game_gen,
                        game_id,
                        target_lang,
                        result: Err(format!("failed to spawn translation thread: {e}")),
                    });
                }
            } else {
                self.controller.records.translating = false;
            }
        }

        if let Some((epoch, dir, bundled)) = self.controller.records.pending_db_open.take()
            && let Some(bus) = self.bus.clone()
        {
            let bus_err = bus.clone();
            let spawned = std::thread::Builder::new()
                .name("db-open".into())
                .spawn(move || {
                    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let mut seeded = false;
                        if let Some(bundle_dir) = bundled.as_deref() {
                            match kata_db::seed_db_from_bundle_if_empty(&dir, bundle_dir) {
                                Ok(s) => seeded = s,
                                Err(e) => return Err(e.to_string()),
                            }
                        }
                        kata_db::GoDatabase::open(&dir)
                            .map(|db| (seeded, Arc::new(db)))
                            .map_err(|e| e.to_string())
                    }));
                    match res {
                        Ok(Ok((seeded, db))) => bus.send(AppMsg::DbOpened {
                            epoch,
                            seeded,
                            result: Ok(db),
                        }),
                        Ok(Err(e)) => bus.send(AppMsg::DbOpened {
                            epoch,
                            seeded: false,
                            result: Err(e),
                        }),
                        Err(_) => bus.send(AppMsg::DbOpened {
                            epoch,
                            seeded: false,
                            result: Err("database open worker panicked".into()),
                        }),
                    }
                });
            if let Err(e) = spawned {
                bus_err.send(AppMsg::DbOpened {
                    epoch,
                    seeded: false,
                    result: Err(format!("failed to spawn db-open thread: {e}")),
                });
            }
        }

        if let Some(job) = self.controller.fox.pending_download_job.take() {
            if let Some(bus) = self.bus.clone() {
                let epoch = job.epoch;
                let total = job.entries.len();
                let bus_err = bus.clone();
                let spawned = std::thread::Builder::new()
                    .name("fox-download".into())
                    .spawn(move || {
                        let panic_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            let client = kata_engine::FoxClient::new();
                            let mut done = 0usize;
                            let mut skipped = 0usize;
                            let mut failed = 0usize;
                            let mut consecutive_rate_limits = 0usize;
                            let mut failed_ids: Vec<String> = Vec::new();
                            let mut last_err: Option<String> = None;
                            let mut net_calls = 0usize;
                            let mut pending_chessids: Vec<String> = Vec::new();
                            let mut last_emit = Instant::now();
                            for entry in &job.entries {
                                if job.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                                    break;
                                }
                                if let Ok(Some((gid, ed))) =
                                    job.db.lookup_fox_chessid(&entry.chessid)
                                {
                                    skipped += 1;
                                    pending_chessids.push(entry.chessid.clone());
                                    if job.open_after && total == 1 {
                                        bus.send(AppMsg::FoxDownloadProgress {
                                            epoch,
                                            done,
                                            total,
                                            skipped,
                                            failed,
                                            saved_game: Some((gid, ed)),
                                            saved_chessids: std::mem::take(&mut pending_chessids),
                                            open_after: true,
                                            finished: false,
                                            error: None,
                                        });
                                        last_emit = Instant::now();
                                    } else if total == 1
                                        || last_emit.elapsed() >= Duration::from_millis(150)
                                    {
                                        bus.send(AppMsg::FoxDownloadProgress {
                                            epoch,
                                            done,
                                            total,
                                            skipped,
                                            failed,
                                            saved_game: None,
                                            saved_chessids: std::mem::take(&mut pending_chessids),
                                            open_after: false,
                                            finished: false,
                                            error: None,
                                        });
                                        last_emit = Instant::now();
                                    }
                                    continue;
                                }
                                if net_calls > 0
                                    && !kata_engine::sleep_interruptible(
                                        kata_engine::fox_polite_delay(net_calls),
                                        &job.cancel,
                                    )
                                {
                                    break;
                                }
                                net_calls += 1;
                                let filename = kata_engine::safe_fox_filename(entry);
                                match client
                                    .fetch_sgf_with_retry(&entry.chessid, &job.cancel)
                                    .and_then(|raw| kata_engine::normalize_fox_sgf(&raw, Some(entry)))
                                {
                                    Ok(sgf) => match job.db.ingest_fox_game(
                                        &entry.chessid,
                                        &sgf,
                                        &job.fox_collection,
                                        filename,
                                        job.default_ruleset.clone(),
                                    ) {
                                        Ok((gid, ed, _)) => {
                                            done += 1;
                                            consecutive_rate_limits = 0;
                                            if done % 25 == 0 {
                                                let _ = job.db.persist();
                                            }
                                            pending_chessids.push(entry.chessid.clone());
                                            if (job.open_after && total == 1)
                                                || total == 1
                                                || last_emit.elapsed() >= Duration::from_millis(150)
                                            {
                                                bus.send(AppMsg::FoxDownloadProgress {
                                                    epoch,
                                                    done,
                                                    total,
                                                    skipped,
                                                    failed,
                                                    saved_game: (job.open_after && total == 1)
                                                        .then_some((gid, ed)),
                                                    saved_chessids: std::mem::take(
                                                        &mut pending_chessids,
                                                    ),
                                                    open_after: job.open_after && total == 1,
                                                    finished: false,
                                                    error: None,
                                                });
                                                last_emit = Instant::now();
                                            }
                                        }
                                        Err(e) => {
                                            failed += 1;
                                            if failed_ids.len() < 5 {
                                                failed_ids.push(entry.chessid.clone());
                                            }
                                            last_err = Some(e.to_string());
                                            if total == 1
                                                || last_emit.elapsed() >= Duration::from_millis(150)
                                            {
                                                bus.send(AppMsg::FoxDownloadProgress {
                                                    epoch,
                                                    done,
                                                    total,
                                                    skipped,
                                                    failed,
                                                    saved_game: None,
                                                    saved_chessids: std::mem::take(
                                                        &mut pending_chessids,
                                                    ),
                                                    open_after: false,
                                                    finished: false,
                                                    error: last_err.clone(),
                                                });
                                                last_emit = Instant::now();
                                            }
                                        }
                                    },
                                    Err(e) => {
                                        let msg = e.to_string();
                                        let is_rl = kata_engine::is_fox_rate_limited_error(&msg);
                                        failed += 1;
                                        if failed_ids.len() < 5 {
                                            failed_ids.push(entry.chessid.clone());
                                        }
                                        if is_rl {
                                            consecutive_rate_limits += 1;
                                        } else {
                                            consecutive_rate_limits = 0;
                                        }
                                        last_err = Some(msg);
                                        if total == 1
                                            || last_emit.elapsed() >= Duration::from_millis(150)
                                        {
                                            bus.send(AppMsg::FoxDownloadProgress {
                                                epoch,
                                                done,
                                                total,
                                                skipped,
                                                failed,
                                                saved_game: None,
                                                saved_chessids: std::mem::take(
                                                    &mut pending_chessids,
                                                ),
                                                open_after: false,
                                                finished: false,
                                                error: last_err.clone(),
                                            });
                                            last_emit = Instant::now();
                                        }
                                        if consecutive_rate_limits >= 3 {
                                            last_err = Some(crate::i18n::tr_bi(
                                                lang,
                                                "野狐服务器限流 (HTTP 429)，已自动暂停，请稍后再试",
                                                "FoxWQ rate limited (HTTP 429), paused automatically",
                                            ));
                                            break;
                                        }
                                    }
                                }
                            }
                            if done > 0 {
                                let _ = job.db.persist();
                            }
                            let final_err = if !failed_ids.is_empty() {
                                Some(format!(
                                    "{} ({})",
                                    last_err.unwrap_or_default(),
                                    failed_ids.join(", ")
                                ))
                            } else {
                                last_err
                            };
                            bus.send(AppMsg::FoxDownloadProgress {
                                epoch,
                                done,
                                total,
                                skipped,
                                failed,
                                saved_game: None,
                                saved_chessids: pending_chessids,
                                open_after: false,
                                finished: true,
                                error: final_err,
                            });
                        }));
                        if panic_res.is_err() {
                            bus_err.send(AppMsg::FoxDownloadProgress {
                                epoch,
                                done: 0,
                                total,
                                skipped: 0,
                                failed: total,
                                saved_game: None,
                                saved_chessids: Vec::new(),
                                open_after: false,
                                finished: true,
                                error: Some(crate::i18n::tr_bi(
                                    lang,
                                    "野狐下载线程异常退出",
                                    "FoxWQ download thread exited unexpectedly",
                                )),
                            });
                        }
                    });
                if let Err(e) = spawned {
                    self.controller.fox.downloading = false;
                    self.controller.fox.last_error = Some(e.to_string());
                }
            } else {
                self.controller.fox.downloading = false;
            }
        }
    }

    fn poll_db_l2_io(&mut self) {
        if let Some(db) = self.controller.records.pending_calibrate_db.take() {
            if let Some(bus) = self.bus.clone() {
                let bus_err = bus.clone();
                let spawned = std::thread::Builder::new()
                    .name("db-calibrate".into())
                    .spawn(move || {
                        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            db.calibrate_style_baseline()
                                .and_then(|_| db.persist())
                                .map_err(|e| e.to_string())
                        }))
                        .unwrap_or_else(|_| Err("baseline calibration panicked".into()));
                        bus.send(AppMsg::DbStyleCalibrated(res));
                    });
                if spawned.is_err() {
                    bus_err.send(AppMsg::DbStyleCalibrated(Err(
                        "failed to spawn calibration thread".into(),
                    )));
                }
            } else {
                self.controller
                    .on_db_style_calibrated(Err("no async bus".into()));
            }
        }
        if let Some((epoch, db, gid)) = self.controller.records.l2_backfill.pending_load_job.take()
        {
            if let Some(bus) = self.bus.clone() {
                let bus_err = bus.clone();
                let spawned = std::thread::Builder::new()
                    .name("db-l2-load".into())
                    .spawn(move || {
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            crate::controller::load_l2_backfill_game(&db, gid)
                        }))
                        .ok()
                        .flatten();
                        bus.send(AppMsg::DbL2GameLoaded {
                            epoch,
                            game_id: gid,
                            result,
                        });
                    });
                if spawned.is_err() {
                    bus_err.send(AppMsg::DbL2GameLoaded {
                        epoch,
                        game_id: gid,
                        result: None,
                    });
                }
            } else {
                self.controller.on_l2_game_loaded(epoch, gid, None);
            }
        }
        let finalize_jobs =
            std::mem::take(&mut self.controller.records.l2_backfill.pending_finalize_jobs);
        for (epoch, db, gid, ed_id, tree) in finalize_jobs {
            if let Some(bus) = self.bus.clone() {
                let bus_err = bus.clone();
                let spawned = std::thread::Builder::new()
                    .name("db-l2-finalize".into())
                    .spawn(move || {
                        let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            crate::controller::finalize_l2_backfill_game(
                                &db, gid, ed_id, &tree,
                            )
                        }))
                        .unwrap_or(false);
                        bus.send(AppMsg::DbL2GameFinalized {
                            epoch,
                            game_id: gid,
                            ok,
                        });
                    });
                if spawned.is_err() {
                    bus_err.send(AppMsg::DbL2GameFinalized {
                        epoch,
                        game_id: gid,
                        ok: false,
                    });
                }
            } else {
                self.controller.on_l2_game_finalized(epoch, gid, false);
            }
        }
    }

    fn poll_ogs_jobs(&mut self) {
        let lang = self.controller.config.general.parsed_lang();
        // 1. Anonymous read-only spectator fetch.
        if let Some(game_id) = self.controller.ogs.pending_fetch_game_id.take() {
            if let Some(bus) = self.bus.clone() {
                let base_url = self.controller.config.ogs.base_url.clone();
                let spawned = std::thread::Builder::new()
                    .name("ogs-spectator-fetch".into())
                    .spawn(move || {
                        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            let client = kata_engine::OgsClient::new(&base_url, "")
                                .map_err(|e| e.to_string())?;
                            let summary = client
                                .fetch_public_game(game_id)
                                .map_err(|e| e.to_string())?;
                            let sgf =
                                client.fetch_game_sgf(game_id).map_err(|e| e.to_string())?;
                            let label = format!(
                                "#{} {} vs {} ({}×{}, {})",
                                summary.id,
                                summary.black_player,
                                summary.white_player,
                                summary.width,
                                summary.height,
                                summary.rules
                            );
                            Ok((label, sgf))
                        }))
                        .unwrap_or_else(|_| {
                            Err(crate::i18n::tr_bi(
                                lang,
                                "OGS 观战拉取线程异常退出",
                                "OGS spectator fetch thread exited unexpectedly",
                            ))
                        });
                        bus.send(AppMsg::OgsFetchFinished(res));
                    });
                if let Err(e) = spawned {
                    self.controller.ogs.loading = false;
                    self.controller.ogs.error = Some(e.to_string());
                }
            } else {
                self.controller.ogs.loading = false;
            }
        }

        // 2. OAuth2 + PKCE browser login with loopback callback.
        if self.controller.ogs.pending_oauth_login {
            self.controller.ogs.pending_oauth_login = false;
            if let Some(bus) = self.bus.clone() {
                let base_url = self.controller.config.ogs.base_url.clone();
                let client_id = self.controller.config.ogs.client_id.clone();
                let cb = match kata_engine::OgsLoopbackCallback::bind() {
                    Ok(c) => c,
                    Err(e) => {
                        self.controller.on_ogs_auth_finished(Err(e.to_string()));
                        return;
                    }
                };
                let redirect_uri = cb.redirect_uri();
                let pkce = kata_engine::generate_pkce();
                let state = kata_engine::generate_oauth_state();
                let auth_url = match kata_engine::build_authorize_url(
                    &base_url,
                    &client_id,
                    &redirect_uri,
                    &state,
                    &pkce,
                ) {
                    Ok(u) => u,
                    Err(e) => {
                        self.controller.on_ogs_auth_finished(Err(e.to_string()));
                        return;
                    }
                };
                let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let oauth_epoch = self.controller.ogs.oauth_epoch;
                self.controller.ogs.oauth_cancel = Some(Arc::clone(&cancel));
                crate::views::controls::open_external_url(&auth_url);
                let spawned = std::thread::Builder::new()
                    .name("ogs-oauth-pkce".into())
                    .spawn(move || {
                        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            let code = cb
                                .wait_for_code(&state, Duration::from_secs(120), &cancel)
                                .map_err(|e| e.to_string())?;
                            let client = kata_engine::OgsClient::new(&base_url, "")
                                .map_err(|e| e.to_string())?;
                            let tok = client
                                .exchange_oauth_code(&client_id, &code, &redirect_uri, &pkce.verifier)
                                .map_err(|e| e.to_string())?;
                            Ok(crate::bus::RedactedToken(tok.access_token))
                        }))
                        .unwrap_or_else(|_| {
                            Err(crate::i18n::tr_bi(
                                lang,
                                "OGS OAuth 线程异常退出",
                                "OGS OAuth thread exited unexpectedly",
                            ))
                        });
                        bus.send(AppMsg::OgsAuthFinished {
                            epoch: oauth_epoch,
                            result: res,
                        });
                    });
                if let Err(e) = spawned {
                    self.controller.on_ogs_auth_finished(Err(e.to_string()));
                }
            } else {
                self.controller.on_ogs_auth_finished(Err(crate::i18n::tr_bi(
                    lang,
                    "UI 消息总线未就绪",
                    "UI message bus not ready",
                )));
            }
        }

        // 3. Authenticated active correspondence games list (read-only).
        if self.controller.ogs.pending_active_games_fetch {
            self.controller.ogs.pending_active_games_fetch = false;
            if let Some(bus) = self.bus.clone() {
                let base_url = self.controller.config.ogs.base_url.clone();
                let mem_token = self.controller.ogs.session_token().map(ToOwned::to_owned);
                let token_env = self.controller.config.ogs.token_env.clone();
                let spawned = std::thread::Builder::new()
                    .name("ogs-active-games".into())
                    .spawn(move || {
                        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            let client = match mem_token {
                                Some(tok) => kata_engine::OgsClient::with_session_token(
                                    &base_url, tok,
                                ),
                                None => kata_engine::OgsClient::new(&base_url, token_env),
                            }
                            .map_err(|e| e.to_string())?;
                            client.list_active_games().map_err(|e| e.to_string())
                        }))
                        .unwrap_or_else(|_| {
                            Err(crate::i18n::tr_bi(
                                lang,
                                "OGS 活跃对局拉取线程异常退出",
                                "OGS active games fetch thread exited unexpectedly",
                            ))
                        });
                        bus.send(AppMsg::OgsActiveGamesFinished(res));
                    });
                if let Err(e) = spawned {
                    self.controller.ogs.loading = false;
                    self.controller.ogs.error = Some(e.to_string());
                }
            } else {
                self.controller.ogs.loading = false;
            }
        }
    }
    fn poll_cross_check_jobs(&mut self) {
        let Some(job) = self.controller.cross_check.pending_job.take() else {
            return;
        };
        let Some(bus) = self.bus.clone() else {
            self.controller.cross_check.running = false;
            self.controller.cross_check.error = Some("UI bus not ready".into());
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("kata-cross-check".into())
            .spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_cross_check_worker(&job)
                }))
                .unwrap_or_else(|_| Err("cross-check worker panicked".into()));
                bus.send(AppMsg::CrossCheckFinished {
                    epoch: job.epoch,
                    node_id: job.node_id,
                    profile_name: job.profile_name,
                    visits: job.visits,
                    result: outcome,
                });
            });
        if let Err(e) = spawned {
            self.controller.cross_check.running = false;
            self.controller.cross_check.error = Some(format!("failed to spawn worker: {e}"));
        }
    }
}

impl App for KataApp {
    fn update(&mut self, app: &mut AppControl<'_>) {
        if self.bus.is_none() {
            let bus = UiBus::new(self.tx.clone(), app.waker());
            let sink_bus = bus.clone();
            self.controller
                .attach_engine_epoch_sink(Arc::new(move |epoch, event| {
                    sink_bus.send(AppMsg::Engine { epoch, event });
                }));
            self.bus = Some(bus);
            self.controller.records.db_async_open = true;
            self.controller.records.db_async_l2_io = true;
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
                AppMsg::Engine { epoch, event } => {
                    self.controller.handle_engine_event_for_epoch(epoch, event);
                }
                AppMsg::Toast { message, is_error } => {
                    self.controller.status_message = message.clone();
                    self.controller.push_toast(crate::controller::ControllerToast {
                        key: None,
                        title: message,
                        description: None,
                        tone: if is_error {
                            crate::controller::ToastTone::Danger
                        } else {
                            crate::controller::ToastTone::Info
                        },
                        duration_secs: Some(4),
                    });
                }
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
                            dl.force_overwrite_binary = false;
                            dl.last_error = None;
                            dl.last_summary = Some(summary.clone());
                            self.ui.hardware_probe_started = false;
                            self.ui.hardware_probe_done = false;
                            self.controller.status_message = summary;
                        }
                        Err(err) => {
                            if matches!(err, kata_engine::EngineError::Cancelled) {
                                dl.last_error = None;
                                dl.last_summary = Some(crate::i18n::tr_ui(lang, "dl:cancelled"));
                                self.controller.status_message =
                                    crate::i18n::tr_ui(lang, "dl:cancelled-status");
                            } else {
                                let msg = err.to_string();
                                dl.last_summary = None;
                                dl.last_error = Some(msg.clone());
                                self.controller.status_message =
                                    crate::i18n::tr_ui(lang, "dl:failed").replace("{err}", &msg);
                            }
                        }
                    }
                }
                AppMsg::CoachChunk {
                    game_gen,
                    job_epoch,
                    node_id,
                    delta,
                    done,
                    error,
                    expected_coord,
                    prefill,
                } => {
                    self.controller
                        .on_coach_chunk(crate::controller::CoachChunkUpdate {
                            game_gen,
                            job_epoch,
                            node_id,
                            delta,
                            done,
                            error,
                            expected_coord,
                            prefill,
                        });
                }
                AppMsg::CompatCheckFinished(lines) => {
                    self.controller.coach.compat_running = false;
                    self.controller.coach.compat_lines = lines;
                }
                AppMsg::HardwareProbeFinished {
                    gpus,
                    backend_banner,
                } => {
                    self.ui.hardware_probe_done = true;
                    if !self.controller.config.ui_state.dismiss_gpu_accel_tip
                        && !self.ui.gpu_tip_status_shown
                        && let Some(rec) =
                            kata_engine::recommend_gpu_upgrade(&gpus, &backend_banner)
                    {
                        let lang = self.controller.config.general.parsed_lang();
                        let hint = crate::i18n::tr_ui(lang, "gpu_tip:status_hint")
                            .replace("{gpu}", &rec.gpu_name);
                        self.ui.gpu_tip_status_shown = true;
                        let st = &self.controller.status_message;
                        if st.is_empty()
                            || *st == crate::i18n::tr_ui(lang, "engine_setup:status_missing")
                            || !st.to_ascii_lowercase().contains("error")
                        {
                            self.controller.status_message = hint;
                        }
                    }
                    self.ui.detected_gpus = gpus;
                    self.ui.katago_backend_banner = backend_banner;
                }
                AppMsg::UpdateCheckFinished(res) => {
                    let lang = self.controller.config.general.parsed_lang();
                    self.controller.coach.update_running = false;
                    let cur = env!("CARGO_PKG_VERSION");
                    if res.is_ok() {
                        let now_ms = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0);
                        self.controller.config.general.last_update_check_ms = now_ms;
                        self.controller.persist_config();
                    }
                    self.controller.coach.update_status = Some(match res {
                        Ok(info) if info.has_update => crate::i18n::tr_ui(lang, "update:available")
                            .replace("{latest}", &info.latest_version)
                            .replace("{cur}", cur),
                        Ok(_) => {
                            crate::i18n::tr_ui(lang, "update:up_to_date").replace("{cur}", cur)
                        }
                        Err(err) => crate::i18n::tr_ui(lang, "update:failed").replace("{err}", &err),
                    });
                }
                AppMsg::OgsFetchFinished(res) => {
                    self.controller.on_ogs_fetch_finished(res);
                }
                AppMsg::ResourcePackFinished(res) => {
                    self.controller.on_resource_pack_finished(res);
                }
                AppMsg::OgsAuthFinished { epoch, result } => {
                    self.controller
                        .on_ogs_auth_finished_with_epoch(epoch, result.map(|wrapped| wrapped.0));
                }
                AppMsg::OgsActiveGamesFinished(res) => {
                    self.controller.on_ogs_active_games_finished(res);
                }
                AppMsg::CoachProbeFinished(res) => {
                    self.controller.coach.probe_running = false;
                    self.controller.coach.probe_is_error = res.is_err();
                    match res {
                        Ok((summary, models)) => {
                            self.controller.coach.probe_status = Some(summary.clone());
                            if !models.is_empty() {
                                self.controller.coach.discovered_models = models;
                            }
                            self.controller.set_status_pub(summary);
                        }
                        Err(err) => {
                            let direct_key = self.controller.config.coach.api_key.trim();
                            let scrubbed = if direct_key.len() >= 4 {
                                err.replace(direct_key, "***")
                            } else {
                                err
                            };
                            let safe = kata_engine::redact_secrets(&scrubbed);
                            self.controller.coach.probe_status = Some(safe.clone());
                            self.controller.set_status_pub(safe);
                        }
                    }
                }
                AppMsg::FoxSearchBatch {
                    epoch,
                    user,
                    entries,
                    done,
                    truncated,
                    error,
                } => {
                    self.controller
                        .fox_on_search_batch(epoch, user, entries, done, truncated, error);
                }
                AppMsg::FoxDownloadProgress {
                    epoch,
                    done,
                    total,
                    skipped,
                    failed,
                    saved_game,
                    saved_chessids,
                    open_after,
                    finished,
                    error,
                } => {
                    self.controller.fox_on_download_progress(
                        epoch,
                        done,
                        total,
                        skipped,
                        failed,
                        saved_game,
                        saved_chessids,
                        open_after,
                        finished,
                        error,
                    );
                }
                AppMsg::DbOpened {
                    epoch,
                    seeded,
                    result,
                } => {
                    self.controller.on_db_opened(epoch, seeded, result);
                }
                AppMsg::DbL2GameLoaded {
                    epoch,
                    game_id,
                    result,
                } => {
                    self.controller.on_l2_game_loaded(epoch, game_id, result);
                }
                AppMsg::DbL2GameFinalized {
                    epoch,
                    game_id,
                    ok,
                } => {
                    self.controller.on_l2_game_finalized(epoch, game_id, ok);
                }
                AppMsg::DbImportFinished {
                    epoch,
                    report,
                    is_migration,
                    is_dojo,
                    error,
                } => {
                    self.controller
                        .on_db_import_finished(epoch, report, is_migration, is_dojo, error);
                }
                AppMsg::DbLocationOpFinished {
                    epoch,
                    mode,
                    source,
                    result_dir,
                    report,
                    error,
                } => {
                    self.controller.on_db_location_op_finished(
                        epoch,
                        mode,
                        source,
                        result_dir,
                        report,
                        error,
                    );
                }
                AppMsg::DbStyleCalibrated(result) => {
                    self.controller.on_db_style_calibrated(result);
                }
                AppMsg::TranslationFinished {
                    epoch,
                    game_gen,
                    game_id,
                    target_lang,
                    result,
                } => {
                    self.controller.on_translation_finished(
                        epoch,
                        game_gen,
                        game_id,
                        target_lang,
                        result,
                    );
                }
                AppMsg::DesktopShortcutFinished { silent, result } => {
                    if let Some(h) = self.shortcut_thread.take() {
                        let _ = h.join();
                    }
                    let lang = self.controller.config.general.parsed_lang();
                    let ds = &mut self.ui.modals.desktop_shortcut;
                    ds.running = false;
                    match result {
                        Ok(path) => {
                            let msg = kata_core::i18n::tr_format(
                                lang,
                                "shortcut:created_ok",
                                &[(
                                    "path",
                                    kata_core::i18n::FmtArg::Text(path.display().to_string()),
                                )],
                            );
                            ds.last_error = None;
                            ds.last_summary = Some(msg.clone());
                            if !silent {
                                self.controller.status_message = msg;
                            }
                        }
                        Err(err) => {
                            let msg = kata_core::i18n::tr_format(
                                lang,
                                "shortcut:create_err",
                                &[("err", kata_core::i18n::FmtArg::Text(err))],
                            );
                            ds.last_summary = None;
                            ds.last_error = Some(msg.clone());
                            if !silent {
                                self.controller.status_message = msg;
                            }
                        }
                    }
                }
                AppMsg::CrossCheckFinished {
                    epoch,
                    node_id,
                    profile_name,
                    visits,
                    result,
                } => {
                    if epoch != self.controller.cross_check.epoch {
                        continue;
                    }
                    self.controller.cross_check.running = false;
                    self.controller.cross_check.node_id = Some(node_id);
                    self.controller.cross_check.profile_name = profile_name.clone();
                    self.controller.cross_check.visits = visits;
                    match result {
                        Ok((wr, score, moves)) => {
                            self.controller.cross_check.winrate = Some(wr);
                            self.controller.cross_check.score_lead = Some(score);
                            self.controller.cross_check.top_moves = moves;
                            self.controller.cross_check.error = None;
                            let lang = self.controller.config.general.parsed_lang();
                            self.controller.status_message = crate::i18n::tr_bi(
                                lang,
                                &format!("第二引擎「{profile_name}」复核完成"),
                                &format!("Cross-check complete ({profile_name})"),
                            );
                        }
                        Err(err) => {
                            self.controller.cross_check.error = Some(err.clone());
                            let lang = self.controller.config.general.parsed_lang();
                            self.controller.status_message = crate::i18n::tr_bi(
                                lang,
                                &format!("第二引擎复核失败: {err}"),
                                &format!("Cross-check failed: {err}"),
                            );
                        }
                    }
                }
            }
        }
        if let Some(silent) = self.ui.modals.desktop_shortcut.create_requested.take()
            && !self.ui.modals.desktop_shortcut.running
            && let Some(bus) = self.bus.clone()
        {
            if let Some(prev) = self.shortcut_thread.take() {
                if prev.is_finished() {
                    let _ = prev.join();
                } else {
                    self.shortcut_thread = Some(prev);
                }
            }
            let lang = self.controller.config.general.parsed_lang();
            self.ui.modals.desktop_shortcut.running = true;
            self.ui.modals.desktop_shortcut.last_error = None;
            let bus_err = bus.clone();
            match std::thread::Builder::new()
                .name("desktop-shortcut".into())
                .spawn(move || {
                    let result = crate::desktop_shortcut::create_or_update_shortcuts(lang);
                    bus.send(AppMsg::DesktopShortcutFinished { silent, result });
                }) {
                Ok(handle) => self.shortcut_thread = Some(handle),
                Err(e) => bus_err.send(AppMsg::DesktopShortcutFinished {
                    silent,
                    result: Err(format!("failed to spawn desktop-shortcut thread: {e}")),
                }),
            }
        }
        self.poll_cross_check_jobs();
        if app.windows().is_empty() {
            app.quit();
        }
        self.poll_db_l2_io();
        self.controller.poll_db_l2_backfill_watchdog();
        self.controller.poll_assessment_watchdog();
        self.flush_pending_sounds();
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        apply_windows_rsrc_icon(ui);
        let theme_key = (
            self.controller.config.ui_state.dark_mode,
            self.controller.config.ui_state.accent_seed,
        );
        if self.cached_theme_key != Some(theme_key) {
            ui.set_theme(build_theme(theme_key.0, theme_key.1));
            self.cached_theme_key = Some(theme_key);
        }
        let lang_now = self.controller.config.general.parsed_lang();
        if self.cached_title_lang != Some(lang_now) {
            ui.set_title(Self::app_window_title(lang_now));
            self.cached_title_lang = Some(lang_now);
        }
        ui.set_toast_position(cpui::ToastPosition::TopCenter);
        ui.set_toast_insets(cpui::Edges {
            top: 48.0,
            ..cpui::Edges::default()
        });

        // Track the client size for the `restoresize` write-back on close.
        self.window_px = Some(ui.window_size());

        // 1. File dialogs / drag-drop plumbing (unconditional polling first).
        self.poll_file_dialogs(ui);
        if self.controller.assessment.open_report_requested {
            self.controller.assessment.open_report_requested = false;
            self.ui.modals.assessment.tab = 3;
            self.ui.modals.request(modals::ModalId::Assessment);
        }

        // 2. Load a command-line SGF once, on the first frame, honoring the
        // user's `load_sgf_rewind` preference (default `false`: final move).
        if let Some(path) = self.start_sgf.take() {
            self.controller
                .dispatch(crate::actions::UserAction::LoadSgfFileWithOptions {
                    path,
                    fast_analysis: true,
                    rewind: self.controller.config.general.load_sgf_rewind,
                });
        }

        // 3. Escape guard: record modal and open popup menu state BEFORE rendering.
        let modal_was_open = MODAL_IDS.iter().any(|id| ui.is_dialog_open(*id));
        let blocking_modal_open = MODAL_IDS
            .iter()
            .any(|&id| id != modals::DLG_COMPACT_STUDIO && ui.is_dialog_open(id));
        let popup_menu_was_open = self.ui.popup_menu_open || self.ui.tree.context_menu_open;
        self.ui.popup_menu_open = false;
        self.ui.tree.context_menu_open = false;

        // Open the one-time desktop shortcut prompt only after onboarding finishes
        // and no other modal is active.
        if self.ui.modals.desktop_shortcut.prompt_pending
            && !self.controller.onboarding.active
            && !modal_was_open
            && !self.ui.modals.has_pending()
        {
            self.ui.modals.desktop_shortcut.prompt_pending = false;
            self.ui.modals.request(modals::ModalId::DesktopShortcut);
        }

        // 4. Global shortcuts (skipped while a modal/menu is open / typing).
        crate::shortcuts::handle(
            ui,
            &mut self.controller,
            &mut self.ui,
            modal_was_open || popup_menu_was_open,
        );

        // Sync modal state before ticking clocks/PV animations so opening a
        // blocking sheet/dialog or onboarding tour immediately pauses play clocks
        // and countdown beeps (the compact <900px studio drawer replaces the
        // always-visible right panel, so it must NOT pause clocks or replay).
        self.controller.ui_modal_open =
            blocking_modal_open || self.ui.modals.has_pending() || self.controller.onboarding.active;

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
        let win_w = ui.window_size().0;
        let compact_single_col = win_w < COMPACT_SIDEBAR_BREAKPOINT;
        if (!compact_single_col || zen != 0) && ui.is_dialog_open(modals::DLG_COMPACT_STUDIO) {
            ui.close_dialog(modals::DLG_COMPACT_STUDIO);
        }
        let bvm_key = (
            self.controller.board_rev,
            self.controller.game.game_gen,
            self.controller.dojo.board_mode,
            self.controller.edit.active,
            self.controller.edit.tool,
            self.controller.guess.active,
            self.controller.assessment.board_exam_active,
            self.controller.display_mode,
            self.controller.mode,
            self.controller.config.ui_state.winrate_perspective_current,
            self.controller.config.general.parsed_lang(),
        );
        if self.board_vm_key != Some(bvm_key) {
            self.board_vm = Arc::new(BoardViewModel::build(&self.controller));
            self.board_vm_key = Some(bvm_key);
        }
        let vm = Arc::clone(&self.board_vm);
        let background = ui.theme().background;
        let mut sidebar_w = self.sidebar_w;
        self.controller.begin_deferred_frame();
        self.ui.onboarding_anchors.clear();
        ui.container(Style::column().w_fill().h_fill().bg(background))
            .children(|ui| {
                if zen < 2 {
                    controls::top_bar(ui, &mut self.controller, &mut self.ui);
                }
                if zen == 0 && !compact_single_col {
                    let effective_sidebar_w =
                        sidebar_w.clamp(340.0, (win_w - 5.0 - 480.0).clamp(340.0, 480.0));
                    let left_pane_w = (win_w - effective_sidebar_w - 5.0).max(480.0);
                    ui.resizable(&mut sidebar_w)
                        .size_second()
                        .min(340.0)
                        .max(480.0)
                        .min_rest(480.0)
                        .first(|ui| {
                            // Left area: the board with the playback bar directly
                            // below it (standard analysis layout).
                            ui.column().w_fill().h_fill().children(|ui| {
                                crate::views::board::declare(
                                    ui,
                                    &mut self.controller,
                                    &vm,
                                    &mut self.ui.board,
                                );
                                controls::playback::playback_bar(
                                    ui,
                                    &mut self.controller,
                                    &mut self.ui,
                                    left_pane_w,
                                );
                            });
                        })
                        .second(|ui| {
                            controls::studio::studio_panel(ui, &mut self.controller, &mut self.ui);
                        });
                } else if zen == 1 || (zen == 0 && compact_single_col) {
                    let left_pane_w = win_w;
                    self.ui.board.table_hover_pv = None;
                    // Board + playback spanning the whole window (zen 1 or compact < 900px).
                    ui.column().w_fill().h_fill().children(|ui| {
                        crate::views::board::declare(
                            ui,
                            &mut self.controller,
                            &vm,
                            &mut self.ui.board,
                        );
                        controls::playback::playback_bar(
                            ui,
                            &mut self.controller,
                            &mut self.ui,
                            left_pane_w,
                        );
                    });
                } else {
                    // Board only, centered and enlarged.
                    self.ui.board.table_hover_pv = None;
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
                                    &vm,
                                    &mut self.ui.board,
                                );
                            });
                    });
                }
                if zen < 2 {
                    controls::status_bar(ui, &mut self.controller);
                }
                modals::declare_all(ui, &mut self.controller, &mut self.ui);
                let board_rect = self.ui.board.rect;
                crate::views::onboarding::anchor(&mut self.ui, "board", board_rect);
                crate::views::onboarding::overlay(ui, &mut self.controller, &mut self.ui);
            });
        self.sidebar_w = sidebar_w;
        // Flush deferred UI actions BEFORE polling worker launchers so clicks
        // (e.g. FoxWQ "Review"/"Download"/"Search") start immediately this frame.
        let dispatched = self.controller.end_deferred_frame();
        if dispatched > 0 {
            ui.request_repaint();
        }
        self.poll_download_requests();
        self.poll_hardware_probe();
        self.poll_fetch_list_requests();
        self.poll_coach_jobs();
        self.poll_coach_probe();
        self.poll_compat_check();
        self.poll_update_check();
        self.poll_resource_pack_downloads();
        self.poll_ogs_jobs();
        self.poll_fox_jobs();
        self.poll_db_l2_io();
        self.controller.poll_db_l2_backfill_watchdog();
        self.controller.poll_assessment_watchdog();
        self.flush_pending_sounds();
        let toasts = self.controller.take_pending_toasts();
        let had_toasts = !toasts.is_empty();
        for toast in toasts {
            let mut t = ui.toast(toast.title);
            if let Some(desc) = toast.description {
                t = t.description(desc);
            }
            t = match toast.tone {
                crate::controller::ToastTone::Info => t.primary(),
                crate::controller::ToastTone::Success => t.success(),
                crate::controller::ToastTone::Warning => t.warning(),
                crate::controller::ToastTone::Danger => t.danger(),
            };
            if let Some(key) = toast.key {
                t = t.key(key);
            }
            if let Some(secs) = toast.duration_secs {
                t = t.duration(Duration::from_secs(secs));
            }
            drop(t);
        }
        if had_toasts {
            ui.request_repaint();
        }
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
            && w >= MIN_WINDOW_W
            && h >= MIN_WINDOW_H
        {
            self.controller.config.ui_state.size = vec![w.round() as u32, h.round() as u32];
        }
        // Persist settings and shut the engine down cleanly (P0-9).
        self.controller.persist_config();
        if let Some(engine) = &self.controller.engine {
            engine.shutdown();
        }
        self.controller.engine = None;
        self.coach_shutdown
            .store(true, std::sync::atomic::Ordering::Release);
        if let Some(cancel) = self.controller.coach.cancel.take() {
            cancel.store(true, std::sync::atomic::Ordering::Release);
        }
        if let Some(cancel) = self.controller.ogs.oauth_cancel.take() {
            cancel.store(true, std::sync::atomic::Ordering::Release);
        }
        self.controller.fox.cancel_all_threads();
        self.controller.coach.running = false;
        self.controller.coach.pending_job = None;
        self.evict_cached_llama_nonblocking();
        // Briefly wait for an in-flight shortcut worker so `.lnk` writes finish cleanly.
        if let Some(handle) = self.shortcut_thread.take() {
            let deadline = Instant::now() + Duration::from_millis(1500);
            while !handle.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(25));
            }
            if handle.is_finished() {
                let _ = handle.join();
            }
        }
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

#[cfg(windows)]
fn apply_windows_rsrc_icon(ui: &Ui<'_>) {
    use cpui::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicIsize, Ordering};

    const IMAGE_ICON: u32 = 1;
    const LR_SHARED: u32 = 0x8000;
    const WM_SETICON: u32 = 0x0080;
    const ICON_SMALL: usize = 0;
    const ICON_BIG: usize = 1;
    const SM_CXICON: i32 = 11;
    const SM_CYICON: i32 = 12;
    const SM_CXSMICON: i32 = 49;
    const SM_CYSMICON: i32 = 50;
    const APP_ICON_RES_ID: *const u16 = 1usize as *const u16;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(lp_module_name: *const u16) -> *mut c_void;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn LoadImageW(
            hinst: *mut c_void,
            name: *const u16,
            img_type: u32,
            cx: i32,
            cy: i32,
            fu_load: u32,
        ) -> *mut c_void;
        fn GetSystemMetrics(n_index: i32) -> i32;
        fn SendMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
    }

    static APPLIED_ICON_HWND: AtomicIsize = AtomicIsize::new(0);

    let Ok(handle) = ui.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = win32.hwnd.get();
    if APPLIED_ICON_HWND.load(Ordering::Relaxed) == hwnd {
        return;
    }
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        if !hinst.is_null() {
            let hbig = LoadImageW(
                hinst,
                APP_ICON_RES_ID,
                IMAGE_ICON,
                GetSystemMetrics(SM_CXICON),
                GetSystemMetrics(SM_CYICON),
                LR_SHARED,
            );
            if !hbig.is_null() {
                SendMessageW(hwnd, WM_SETICON, ICON_BIG, hbig as isize);
            }
            let hsmall = LoadImageW(
                hinst,
                APP_ICON_RES_ID,
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_SHARED,
            );
            if !hsmall.is_null() {
                SendMessageW(hwnd, WM_SETICON, ICON_SMALL, hsmall as isize);
            }
        }
    }
    APPLIED_ICON_HWND.store(hwnd, Ordering::Relaxed);
}

#[cfg(not(windows))]
fn apply_windows_rsrc_icon(_ui: &Ui<'_>) {}

fn run_cross_check_worker(
    job: &crate::controller::PendingCrossCheckJob,
) -> Result<(f64, f64, Vec<crate::controller::CrossCheckMove>), String> {
    let (tx, rx) = std::sync::mpsc::channel::<kata_engine::EngineEvent>();
    let sink: kata_engine::EngineEventSink = Arc::new(move |ev| {
        let _ = tx.send(ev);
    });
    let engine = kata_engine::create_engine(&job.config, sink).map_err(|e| e.to_string())?;
    let mut opts = kata_engine::QueryOptions::standard();
    opts.visits = Some(job.visits);
    opts.priority = kata_core::PRIORITY_EXTRA_ANALYSIS;
    let send_res = engine.request_analysis(&job.tree, job.node_id, opts, None);
    if let Err(e) = send_res {
        engine.shutdown();
        return Err(e.to_string());
    }
    let deadline = Instant::now() + Duration::from_secs(25);
    let mut final_res: Result<(f64, f64, Vec<crate::controller::CrossCheckMove>), String> =
        Err("timeout waiting for secondary engine".into());
    while Instant::now() < deadline {
        let remain = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(remain.min(Duration::from_millis(200))) {
            Ok(kata_engine::EngineEvent::AnalysisResult {
                response, partial, ..
            }) => {
                if !partial {
                    let (wr, score) = if let Some(root) = response.root_info.as_ref() {
                        (root.winrate, root.score_lead)
                    } else if let Some(top) = response.move_infos.first() {
                        (top.winrate, top.score_lead)
                    } else {
                        final_res = Err("secondary engine returned empty analysis".into());
                        break;
                    };
                    let moves: Vec<_> = response
                        .move_infos
                        .iter()
                        .take(3)
                        .map(|m| crate::controller::CrossCheckMove {
                            move_gtp: m.move_gtp.clone(),
                            winrate: m.winrate,
                            score_lead: m.score_lead,
                            visits: m.visits,
                        })
                        .collect();
                    final_res = Ok((wr, score, moves));
                    break;
                }
            }
            Ok(kata_engine::EngineEvent::EngineError { message, .. }) => {
                final_res = Err(message);
                break;
            }
            Ok(_) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                final_res = Err("secondary engine disconnected".into());
                break;
            }
        }
    }
    engine.shutdown();
    drop(engine);
    final_res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_app_window_title_locale_mapping() {
        for lang in Lang::ALL {
            let title = KataApp::app_window_title(lang);
            match lang {
                Lang::ZhCn => assert!(title.starts_with("烂柯棋道 v"), "{title}"),
                Lang::ZhTw => assert!(title.starts_with("爛柯棋道 v"), "{title}"),
                _ => {
                    assert!(title.starts_with("LanKe v"), "{lang:?}: {title}");
                    assert!(title.is_ascii(), "{lang:?} must be ASCII: {title}");
                }
            }
        }
    }

    #[test]
    fn test_app_ui_updates_window_title_on_lang_switch() {
        let mut cfg = Config::default();
        cfg.engine.katago = "/nonexistent/katago".into();
        cfg.general.lang = "zh-CN".into();
        let mut app = KataApp::new(cfg, None);
        let mut target = cpui::Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
        let mut ctx = cpui::Context::new(build_theme(false, 0));

        let out_zh = ctx.frame(&mut target, &mut app);
        assert_eq!(
            out_zh.title.as_deref(),
            Some(KataApp::app_window_title(Lang::ZhCn).as_str())
        );

        app.controller.config.general.lang = "en".into();
        let out_en = ctx.frame(&mut target, &mut app);
        assert_eq!(
            out_en.title.as_deref(),
            Some(KataApp::app_window_title(Lang::En).as_str())
        );
    }

    #[test]
    fn test_desktop_shortcut_prompt_waits_for_onboarding() {
        struct Probe {
            app: KataApp,
            shortcut_open: bool,
        }
        impl App for Probe {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                self.app.ui(ui);
                self.shortcut_open = ui.is_dialog_open(modals::DLG_DESKTOP_SHORTCUT);
            }
        }

        let mut cfg = Config::default();
        cfg.engine.katago = "/nonexistent/katago".into();
        let mut app = KataApp::new(cfg, None);
        app.controller.onboarding.active = true;
        app.ui.modals.desktop_shortcut.prompt_pending = true;
        let mut probe = Probe {
            app,
            shortcut_open: false,
        };

        let mut target = cpui::Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
        let mut ctx = cpui::Context::new(build_theme(false, 0));

        ctx.frame(&mut target, &mut probe);
        assert!(
            probe.app.ui.modals.desktop_shortcut.prompt_pending,
            "prompt should wait while onboarding is active"
        );
        assert!(!probe.shortcut_open);

        probe.app.controller.onboarding.active = false;
        ctx.frame(&mut target, &mut probe);
        ctx.frame(&mut target, &mut probe);
        assert!(
            !probe.app.ui.modals.desktop_shortcut.prompt_pending,
            "prompt should be consumed once onboarding ends"
        );
        assert!(
            probe.shortcut_open,
            "desktop shortcut dialog should open after onboarding"
        );
    }

    #[test]
    fn test_hover_does_not_bump_tree_view_rev() {
        let mut cfg = Config::default();
        cfg.engine.katago = "/nonexistent/katago".into();
        let mut ctrl = AppController::new(cfg);
        let b0 = ctrl.board_rev;
        let t0 = ctrl.tree_view_rev;
        ctrl.set_hover_coord(Some(kata_core::Coord::new(3, 3)));
        assert!(ctrl.board_rev > b0);
        assert_eq!(ctrl.tree_view_rev, t0, "hover must not invalidate tree/report cache");

        ctrl.dispatch(crate::actions::UserAction::PlayIntersection(
            kata_core::Coord::new(3, 3),
        ));
        ctrl.dispatch(crate::actions::UserAction::PlayIntersection(
            kata_core::Coord::new(15, 15),
        ));
        let t1 = ctrl.tree_view_rev;
        let cur = ctrl.game.current;
        ctrl.dispatch(crate::actions::UserAction::ToggleCollapseBranch(cur));
        assert!(ctrl.tree_view_rev > t1, "collapse must invalidate tree cache");
    }

    #[test]
    fn app_icon_bitmap_and_window_options_are_configured() {
        let icon = KataApp::load_app_icon_bitmap().expect("bundled appicon.png must decode");
        assert_eq!(icon.size(), (256, 256));
        assert!(
            icon.rgba().as_chunks::<4>().0.iter().any(|px| px[3] > 0),
            "app icon must contain visible pixels"
        );
        let mut cfg = Config::default();
        cfg.engine.katago = "/nonexistent/katago".into();
        let app = KataApp::new(cfg, None);
        let opts = app.main_window_options();
        assert!(opts.icon.is_some());
        assert_eq!(opts.app_id.as_deref(), Some(crate::desktop_shortcut::APP_ID));
    }
}
