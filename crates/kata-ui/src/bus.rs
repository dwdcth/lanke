use kata_core::NodeId;
use kata_engine::download::{DownloadProgress, InstalledBundle};
use kata_engine::{EngineError, EngineEvent, ReleaseCheckResult};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

/// Wrapper guaranteeing OAuth access tokens are never printed by `Debug`.
pub struct RedactedToken(pub String);

impl std::fmt::Debug for RedactedToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RedactedToken(***)")
    }
}

#[derive(Debug)]
pub enum AppMsg {
    Engine {
        epoch: u64,
        event: EngineEvent,
    },
    Toast {
        message: String,
        is_error: bool,
    },
    DownloadProgress(DownloadProgress),
    DownloadFinished(Result<InstalledBundle, EngineError>),
    CoachChunk {
        game_gen: u64,
        job_epoch: u64,
        node_id: NodeId,
        delta: String,
        done: bool,
        error: Option<String>,
        expected_coord: Option<String>,
        prefill: Option<String>,
    },
    CompatCheckFinished(Vec<String>),
    UpdateCheckFinished(Result<ReleaseCheckResult, String>),
    OgsFetchFinished(Result<(String, String), String>),
    ResourcePackFinished(Result<PathBuf, String>),
    OgsAuthFinished {
        epoch: u64,
        result: Result<RedactedToken, String>,
    },
    OgsActiveGamesFinished(Result<Vec<kata_engine::OgsGameSummary>, String>),
    CoachProbeFinished(Result<(String, Vec<String>), String>),
    FoxSearchBatch {
        epoch: u64,
        user: Option<kata_engine::FoxUser>,
        entries: Vec<kata_engine::FoxGameEntry>,
        done: bool,
        truncated: bool,
        error: Option<String>,
    },
    FoxDownloadProgress {
        epoch: u64,
        done: usize,
        total: usize,
        skipped: usize,
        failed: usize,
        saved_game: Option<(u64, u16)>,
        saved_chessids: Vec<String>,
        open_after: bool,
        finished: bool,
        error: Option<String>,
    },
    DbOpened {
        epoch: u64,
        seeded: bool,
        result: Result<Arc<kata_db::GoDatabase>, String>,
    },
    DbL2GameLoaded {
        epoch: u64,
        game_id: u64,
        result: Option<(u16, kata_core::GameTree, Vec<kata_core::NodeId>)>,
    },
    DbL2GameFinalized {
        epoch: u64,
        game_id: u64,
        ok: bool,
    },
    DbImportFinished {
        epoch: u64,
        report: Option<kata_db::ImportReport>,
        is_migration: bool,
        is_dojo: bool,
        error: Option<String>,
    },
    DbLocationOpFinished {
        epoch: u64,
        mode: crate::controller::DbLocationOpMode,
        source: PathBuf,
        result_dir: PathBuf,
        report: Option<kata_db::MergeBundledReport>,
        error: Option<String>,
    },
    DbStyleCalibrated(Result<(), String>),
    TranslationFinished {
        epoch: u64,
        game_gen: u64,
        game_id: Option<u64>,
        target_lang: kata_core::Lang,
        result: Result<(kata_db::GameTranslation, kata_db::TranslationStats), String>,
    },
    DesktopShortcutFinished {
        silent: bool,
        result: Result<PathBuf, String>,
    },
    CrossCheckFinished {
        epoch: u64,
        node_id: NodeId,
        profile_name: String,
        visits: u32,
        result: Result<(f64, f64, Vec<crate::controller::CrossCheckMove>), String>,
    },
    HardwareProbeFinished {
        gpus: Vec<kata_engine::GpuDevice>,
        backend_banner: String,
    },
}

/// Engine-event → UI-thread bridge with wake coalescing.
///
/// High-frequency streaming analysis can enqueue dozens of results between
/// frames; waking the window for each one causes frame storms. `send` only
/// calls `waker.wake()` on the false → true edge of `wake_pending`; the app
/// clears the flag before draining the channel in `App::update`, so at most
/// one wakeup per frame is requested and no event can be left asleep.
#[derive(Clone)]
pub struct UiBus {
    tx: mpsc::Sender<AppMsg>,
    waker: cpui::Waker,
    wake_pending: Arc<AtomicBool>,
}

impl UiBus {
    pub fn new(tx: mpsc::Sender<AppMsg>, waker: cpui::Waker) -> Self {
        Self {
            tx,
            waker,
            wake_pending: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn send(&self, msg: AppMsg) {
        if self.tx.send(msg).is_err() {
            return;
        }
        // Only the first pending send needs to request a frame.
        if self
            .wake_pending
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            self.waker.wake();
        }
    }

    /// Clear the wake edge before draining the channel (see type comment).
    pub fn clear_wake(&self) {
        self.wake_pending.store(false, Ordering::Release);
    }
}
