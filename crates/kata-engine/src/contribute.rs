//! Upstream-Source: katrain/core/contribute_engine.py
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! KataGo Contribute distributed-training subprocess driver
//! (`katrain/core/contribute_engine.py`, 313 lines).
//!
//! * Spawns `katago contribute` directly as an argv array (never a shell), so
//!   user paths with spaces are not re-parsed (`contribute_engine.py:77-87`).
//! * stdout thread parses the JSON game lines (`logGamesAsJson=true`) into
//!   [`ContributeGameInfo`] + [`kata_core::AnalysisResponse`], maintaining the
//!   move/visit/upload counters and the lazy `start_time`
//!   (`contribute_engine.py:250-313`).
//! * stderr thread recognizes the KataGo server-error signatures and stops
//!   after reporting them (`contribute_engine.py:225-248`).
//! * SECURITY: `ContributeConfig.password` must never reach logs, stderr,
//!   events or status strings. Layer 1: the password lives in the 0o600
//!   runtime credentials file, not the argv. Layer 2: [`Self::on_event`]
//!   wraps the user sink with [`sanitize_contribute_event`], replacing every
//!   literal occurrence of the password with `***`. Layer 3: places that
//!   render the command line go through [`sanitize_contribute_command`]
//!   (rewrites the `-override-config` `password=…` entry to `password=***`)
//!   after the per-argument literal redaction in [`command_for_display`].

//! * SECURITY (P0, REVIEW_FIXES Wave 3): username/password NEVER travel in
//!   the argv. They are written to a runtime override config file
//!   (`<data_dir>/contribute_credentials.cfg`, mode 0o600 on Unix) passed as a
//!   second `-config` argument (KataGo merges config files in order, later
//!   files overriding earlier ones), and the file is removed on `stop()`/drop.
//!   This kills both the `/proc/<pid>/cmdline` argv leak and the
//!   comma-injection breakage of the upstream comma-joined
//!   `-override-config` payload. As defense in depth, the engine keeps the
//!   password in memory and rewrites every outgoing string (events, display
//!   command, errors) with the literal `password → "***"` BEFORE any
//!   comma-splitting in [`sanitize_contribute_command`].

use kata_core::{AnalysisResponse, ContributeConfig};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::error::EngineError;
use crate::local::{find_katago, resolve_resource};

/// Bundled upstream `katrain/KataGo/contribute_config.cfg`.
pub const EMBEDDED_CONTRIBUTE_CONFIG: &str = include_str!("../assets/contribute_config.cfg");
/// `KataGoContributeEngine.DEFAULT_MAX_GAMES` (`contribute_engine.py:22`).
pub const CONTRIBUTE_DEFAULT_MAX_GAMES: u32 = 8;
/// `KataGoContributeEngine.SHOW_RESULT_TIME` (`contribute_engine.py:24`).
pub const CONTRIBUTE_SHOW_RESULT_TIME: f64 = 5.0;
/// `KataGoContributeEngine.GIVE_UP_AFTER` (`contribute_engine.py:25`).
pub const CONTRIBUTE_GIVE_UP_AFTER: f64 = 120.0;

/// stderr signatures that mark a KataGo server error
/// (`contribute_engine.py:232-235`).
const SERVER_ERROR_SIGNATURES: &[&str] = &[
    "not status code 200 OK",
    "Server returned error",
    "Uncaught exception:",
];

/// Bounded wait between `forcequit` and the `kill()` fallback in [`KataGoContributeEngine::stop`].
const FORCEQUIT_GRACE: Duration = Duration::from_secs(3);

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Parsed game state of one distributed-training game line
/// (`contribute_engine.py:259-283` builds the equivalent SGF properties).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ContributeGameInfo {
    pub game_id: String,
    pub board_x: u8,
    pub board_y: u8,
    /// ("B"|"W", gtp 坐标) 初始棋子（initialStones）
    pub initial_stones: Vec<(String, String)>,
    /// ("B"|"W", gtp 着法) 依序全部着法（moves）
    pub moves: Vec<(String, String)>,
    pub komi: f64,
    /// KataGo rules 原始 JSON 对象（用于 RU=json 语义）
    pub rules: serde_json::Value,
    pub black_player: String,
    pub white_player: String,
    pub turn_number: usize,
    pub root_visits: u64,
}

// Frozen Wave-1 signature (Track 1D compiles against it verbatim): the
// GameUpdate payload stays unboxed despite its size.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum ContributeEvent {
    GameUpdate {
        info: ContributeGameInfo,
        analysis: AnalysisResponse,
    },
    GameUploaded,
    ServerError(String),
    /// Sanitized startup failure (never contains the password).
    StartFailed(String),
    StderrLine(String),
    StdoutLine(String),
    Died {
        exit_code: Option<i32>,
    },
    Paused(bool),
}

pub type ContributeEventSink = std::sync::Arc<dyn Fn(ContributeEvent) + Send + Sync>;

/// Shared mutable state of one spawned `katago contribute` process.
struct ContributeSession {
    child: Arc<Mutex<Child>>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    /// Pipe EOF observed: the process is gone.
    dead: Arc<AtomicBool>,
    /// Deliberate `stop()`: suppress the death report like upstream
    /// `shutdown()` clearing `katago_process` before terminating
    /// (`contribute_engine.py:193-203`).
    intentional: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

/// Starts and communicates with the KataGo contribute program
/// (upstream `KataGoContributeEngine`).
pub struct KataGoContributeEngine {
    argv: Vec<String>,
    session: Option<ContributeSession>,
    paused: bool,
    /// Sanitizing wrapper around the user sink (never contains the password
    /// in its payloads).
    on_event: ContributeEventSink,
    /// The password, kept in memory ONLY for literal `***` redaction of
    /// outgoing strings (P0: never printed, never in argv).
    secret: String,
    /// Runtime 0o600 override config file carrying username/password
    /// (`<data_dir>/contribute_credentials.cfg`).
    credentials_path: PathBuf,
    /// Exact bytes of [`Self::credentials_path`]; re-written by every
    /// `start()` after a `stop()` deleted the file.
    credentials_content: String,
    move_count: Arc<AtomicU64>,
    visits_count: Arc<AtomicU64>,
    uploaded_games_count: Arc<AtomicU64>,
    /// Lazily set on the first game update (`self.start_time = self.start_time or
    /// time.time() - 1`, `contribute_engine.py:291`).
    start_time: Arc<Mutex<Option<Instant>>>,
}

impl KataGoContributeEngine {
    /// Build the engine WITHOUT spawning (`new` only assembles the argv; the
    /// upstream constructor's trailing `self.start()` stays explicit here).
    ///
    /// `data_dir` is the KaTrain data folder (`~/.katrain` in production);
    /// tests inject a temp directory. It backs `-base-dir <data_dir>/katago_contribute`
    /// and `homeDataDir` (upstream hardcodes `~/.katrain/katago_contribute`,
    /// `contribute_engine.py:30,74`).
    ///
    /// P0 credential hardening: username/password (and the other contribute
    /// overrides, so no value is ever comma-joined) are written to
    /// `<data_dir>/contribute_credentials.cfg` with mode 0o600 (Unix) and
    /// passed as a second `-config`; the argv itself is secret-free.
    pub fn new(
        config: &ContributeConfig,
        data_dir: &Path,
        on_event: ContributeEventSink,
    ) -> Result<Self, EngineError> {
        // Upstream `get_engine_path(self.config.get("katago"))`
        // (`contribute_engine.py:53-55`): an explicit path when configured, else
        // the shared auto-detection from `local.rs` (env vars, bundle dirs, PATH).
        // Upstream stays silently unstarted when nothing is found; the Rust side
        // surfaces the error explicitly so callers can show setup guidance.
        let exe = if config.katago.trim().is_empty() {
            find_katago("")?
        } else {
            find_katago(&config.katago)?
        };
        let cfg_path = resolve_contribute_config(&config.config, data_dir)?;
        // P1 (REVIEW_FIXES): KataGo looks the cacert bundle up next to the
        // executable — pass the exe's DIRECTORY, not the exe path itself
        // (`contribute_engine.py:57`: `os.path.split(exe)[0]`).
        let exe_dir = exe.parent().unwrap_or_else(|| Path::new("."));
        let secret = config.password.clone();
        // Wrap the user sink so every outgoing string payload is scrubbed of
        // the literal password BEFORE it reaches any listener.
        let user_sink = on_event;
        let sink_secret = secret.clone();
        let on_event: ContributeEventSink = Arc::new(move |ev| {
            user_sink(sanitize_contribute_event(ev, &sink_secret));
        });
        ensure_cacert(exe_dir, data_dir, &on_event);
        let credentials_path = contribute_credentials_path(data_dir);
        let credentials_content = contribute_credentials_content(config, data_dir)?;
        write_credentials_file(&credentials_path, &credentials_content)?;
        let argv = build_contribute_argv(config, data_dir, &exe, &cfg_path);
        Ok(Self {
            argv,
            session: None,
            paused: false,
            on_event,
            secret,
            credentials_path,
            credentials_content,
            move_count: Arc::new(AtomicU64::new(0)),
            visits_count: Arc::new(AtomicU64::new(0)),
            uploaded_games_count: Arc::new(AtomicU64::new(0)),
            start_time: Arc::new(Mutex::new(None)),
        })
    }

    /// Full argv — secret-free by construction (credentials travel in the
    /// 0o600 runtime config file); safe to log.
    pub fn command_argv(&self) -> Vec<String> {
        self.argv.clone()
    }

    /// Sanitized command line, safe for logs and dialogs.
    ///
    /// The literal password is replaced with `***` in every argument FIRST
    /// (so a comma inside the password can never survive as a stray fragment
    /// of the later comma-split), then the structural
    /// [`sanitize_contribute_command`] pass runs as defense in depth.
    pub fn command_for_display(&self) -> String {
        let redacted: Vec<String> = self
            .argv
            .iter()
            .map(|arg| redact_secret(arg, &self.secret))
            .collect();
        sanitize_contribute_command(&redacted)
    }

    /// (Re-)write the runtime credentials file before a spawn. The content is
    /// fixed at construction; only the file's existence needs restoring.
    fn ensure_credentials_file(&self) -> Result<(), EngineError> {
        write_credentials_file(&self.credentials_path, &self.credentials_content)
    }

    /// Spawn the contribute subprocess (`contribute_engine.py:151-176`).
    /// Returns `false` (and emits `StartFailed`, sanitized) when spawning fails.
    pub fn start(&mut self) -> bool {
        if self.is_running() {
            return true;
        }
        // join any leftover reader threads from a previous run
        self.join_session_threads();
        // restore the credentials file a previous stop() deleted
        if let Err(e) = self.ensure_credentials_file() {
            (self.on_event)(ContributeEvent::StartFailed(format!(
                "Starting Kata failed: could not write credentials file: {e}"
            )));
            return false;
        }

        let mut command = Command::new(&self.argv[0]);
        command.args(&self.argv[1..]);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // stop command box popups on win/pyinstaller-style launches
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);

        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(e) => {
                (self.on_event)(ContributeEvent::StartFailed(format!(
                    "Starting Kata failed: {}: {e}",
                    self.command_for_display()
                )));
                return false;
            }
        };
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");

        // `self.paused = False` on a successful start (`contribute_engine.py:172`).
        self.paused = false;

        let child = Arc::new(Mutex::new(child));
        let stdin = Arc::new(Mutex::new(Some(stdin)));
        let dead = Arc::new(AtomicBool::new(false));
        let died_reported = Arc::new(AtomicBool::new(false));
        let intentional = Arc::new(AtomicBool::new(false));
        let server_error = Arc::new(AtomicBool::new(false));

        let stdout_thread = spawn_contribute_stdout_reader(
            stdout,
            Arc::clone(&self.on_event),
            Arc::clone(&child),
            Arc::clone(&dead),
            Arc::clone(&died_reported),
            Arc::clone(&intentional),
            Arc::clone(&server_error),
            Arc::clone(&self.move_count),
            Arc::clone(&self.visits_count),
            Arc::clone(&self.uploaded_games_count),
            Arc::clone(&self.start_time),
        );
        let stderr_thread = spawn_contribute_stderr_reader(
            stderr,
            Arc::clone(&self.on_event),
            Arc::clone(&child),
            Arc::clone(&dead),
            Arc::clone(&died_reported),
            Arc::clone(&intentional),
            Arc::clone(&server_error),
        );

        self.session = Some(ContributeSession {
            child,
            stdin,
            dead,
            intentional,
            threads: vec![stdout_thread, stderr_thread],
        });
        true
    }

    /// Hard stop (`shutdown`, `contribute_engine.py:193-203`): `forcequit` on
    /// stdin, a bounded graceful wait, then `kill()` as the last resort, and
    /// join both reader threads. The credentials file is deleted so the
    /// password never rests on disk between runs (P0).
    ///
    /// NOTE: Rust's stable `std::process::Child` has no SIGTERM API (it would
    /// need `libc` + `unsafe`), so the upstream `terminate()` rung of the
    /// ladder is covered by `forcequit` + the bounded wait before `kill()`.
    pub fn stop(&mut self) {
        if let Some(session) = self.session.take() {
            // deliberate shutdown: reader threads must not report a "died" event
            session.intentional.store(true, Ordering::Release);
            write_stdin_line(&session.stdin, "forcequit");
            // P1: drop the stdin pipe FIRST so a katago waiting on stdin EOF
            // also exits promptly (and a blocked writer sees the closed pipe).
            *session.stdin.lock().expect("contribute stdin lock") = None;
            {
                let mut child = session.child.lock().expect("contribute child lock");
                if child.try_wait().ok().flatten().is_none() {
                    let deadline = Instant::now() + FORCEQUIT_GRACE;
                    while Instant::now() < deadline {
                        if child.try_wait().ok().flatten().is_some() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    if child.try_wait().ok().flatten().is_none() {
                        let _ = child.kill();
                    }
                    let _ = child.wait(); // reap to avoid a zombie katago
                }
            }
            // P1 self-join guard: stop() may be reached from a reader thread
            // through the event sink; joining the current thread would panic.
            let current = std::thread::current().id();
            for t in session.threads {
                if t.thread().id() != current {
                    let _ = t.join();
                }
            }
        }
        let _ = std::fs::remove_file(&self.credentials_path);
    }

    /// Respond to esc (`graceful_shutdown`, `contribute_engine.py:205-210`):
    /// `quit` on stdin lets the running games finish and upload first.
    pub fn graceful_stop(&mut self) {
        if let Some(session) = &self.session {
            write_stdin_line(&session.stdin, "quit");
        }
        (self.on_event)(ContributeEvent::StderrLine(
            "Finishing games in progress and stopping contribution".to_string(),
        ));
    }

    /// `pause` / `resume` on stdin (`pause`, `contribute_engine.py:212-223`).
    /// Setting the state it already has is a no-op (upstream toggling called
    /// once per keypress is equivalently idempotent).
    pub fn set_paused(&mut self, paused: bool) {
        if self.paused == paused {
            return;
        }
        let Some(session) = &self.session else {
            return;
        };
        write_stdin_line(&session.stdin, if paused { "pause" } else { "resume" });
        self.paused = paused;
        (self.on_event)(ContributeEvent::Paused(paused));
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn is_running(&self) -> bool {
        match &self.session {
            Some(session) => !session.dead.load(Ordering::Acquire),
            None => false,
        }
    }

    pub fn uploaded_games_count(&self) -> u64 {
        self.uploaded_games_count.load(Ordering::Acquire)
    }

    pub fn visits_count(&self) -> u64 {
        self.visits_count.load(Ordering::Acquire)
    }

    pub fn move_count(&self) -> u64 {
        self.move_count.load(Ordering::Acquire)
    }

    /// Status text (`status`, `contribute_engine.py:142-143`): three lines plus
    /// the upstream trailing newline. Rates are 0.0 before `start_time` is set
    /// (division guard).
    pub fn format_status_string(&self, active_games: usize, finished_games: usize) -> String {
        let move_count = self.move_count.load(Ordering::Acquire);
        let visits_count = self.visits_count.load(Ordering::Acquire);
        let uploaded = self.uploaded_games_count.load(Ordering::Acquire);
        let elapsed = self
            .start_time
            .lock()
            .expect("contribute start_time lock")
            .map(|t| t.elapsed().as_secs_f64())
            .filter(|e| *e > 0.0);
        let (moves_per_min, visits_per_sec) = match elapsed {
            Some(e) => (60.0 * move_count as f64 / e, visits_count as f64 / e),
            None => (0.0, 0.0),
        };
        format!(
            "Contributing to distributed training\nGames: {uploaded} uploaded, {active_games} in \
             buffer, {finished_games} shown\n{move_count} moves played ({moves_per_min:.1}/min, \
             {visits_per_sec:.1} visits/s)\n"
        )
    }

    fn join_session_threads(&mut self) {
        if let Some(session) = self.session.take() {
            // P1 self-join guard (see `stop`).
            let current = std::thread::current().id();
            for t in session.threads {
                if t.thread().id() != current {
                    let _ = t.join();
                }
            }
            // P1: after the pipes closed the child must be gone — reap it so a
            // dead katago never lingers as a zombie. If it somehow still runs
            // (orphaned pipes), give it the same bounded grace then kill.
            let mut child = session.child.lock().expect("contribute child lock");
            if child.try_wait().ok().flatten().is_none() {
                let deadline = Instant::now() + FORCEQUIT_GRACE;
                while Instant::now() < deadline {
                    if child.try_wait().ok().flatten().is_some() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                if child.try_wait().ok().flatten().is_none() {
                    let _ = child.kill();
                }
                let _ = child.wait();
            }
        }
    }
}

impl Drop for KataGoContributeEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

fn write_stdin_line(stdin: &Arc<Mutex<Option<ChildStdin>>>, line: &str) {
    let mut guard = stdin.lock().expect("contribute stdin lock");
    if let Some(pipe) = guard.as_mut() {
        // best effort: the process may already be gone
        let _ = pipe.write_all(line.as_bytes());
        let _ = pipe.write_all(b"\n");
        let _ = pipe.flush();
    }
}

/// Resolve the `-config` path: an existing configured file wins; otherwise the
/// embedded [`EMBEDDED_CONTRIBUTE_CONFIG`] is written to
/// `<data_dir>/contribute_config.cfg` once and reused
/// (upstream `find_package_resource(self.config.get("config"))`).
pub(crate) fn resolve_contribute_config(
    config_path: &str,
    data_dir: &Path,
) -> Result<PathBuf, EngineError> {
    let resolved = resolve_resource(config_path);
    let candidate = PathBuf::from(resolved.trim());
    if !resolved.trim().is_empty() && candidate.is_file() {
        return Ok(candidate);
    }
    let dest = data_dir.join("contribute_config.cfg");
    if !dest.is_file() {
        std::fs::create_dir_all(data_dir).map_err(|e| {
            EngineError::Transport(format!(
                "failed to create data dir `{}`: {e}",
                data_dir.display()
            ))
        })?;
        std::fs::write(&dest, EMBEDDED_CONTRIBUTE_CONFIG).map_err(|e| {
            EngineError::Transport(format!("failed to write `{}`: {e}", dest.display()))
        })?;
    }
    Ok(dest)
}

/// M5-49 cacert handling (`contribute_engine.py:57-65`): KataGo needs a CA
/// bundle next to the executable; when it is missing, try copying the one the
/// user placed at `<data_dir>/cacert.pem`. We deliberately do NOT embed a
/// cacert asset — on macOS/Linux the system CA store works and Windows KataGo
/// builds ship their own — so a missing source only warns and never blocks
/// startup.
pub(crate) fn ensure_cacert(
    exe_dir: &Path,
    data_dir: &Path,
    on_event: &ContributeEventSink,
) -> bool {
    let dest = exe_dir.join("cacert.pem");
    if dest.is_file() {
        return true;
    }
    let src = data_dir.join("cacert.pem");
    match std::fs::copy(&src, &dest) {
        Ok(_) => true,
        Err(e) => {
            on_event(ContributeEvent::StderrLine(format!(
                "Could not copy cacert file ({e}), please add it manually to your katago.exe directory"
            )));
            false
        }
    }
}

/// File name (inside `data_dir`) of the runtime credential overrides
/// (P0: username/password and the other contribute settings live here, never
/// in the argv).
pub const CONTRIBUTE_CREDENTIALS_FILENAME: &str = "contribute_credentials.cfg";

/// `<data_dir>/contribute_credentials.cfg` — the second `-config` argument of
/// the contribute argv.
pub fn contribute_credentials_path(data_dir: &Path) -> PathBuf {
    data_dir.join(CONTRIBUTE_CREDENTIALS_FILENAME)
}

/// Config-file values cannot carry control characters (one `key = value` per
/// line). Everything else — commas, equals, unicode — round-trips fine, which
/// is exactly what the upstream comma-joined `-override-config` form could
/// not guarantee.
fn contribute_value_ok(value: &str) -> bool {
    !value.contains(['\n', '\r', '\0'])
}

/// Build the exact bytes of the runtime override config (pure): validation
/// plus formatting, shared by construction and tests.
fn contribute_credentials_content(
    config: &ContributeConfig,
    data_dir: &Path,
) -> Result<String, EngineError> {
    let max_games = if config.maxgames == 0 {
        CONTRIBUTE_DEFAULT_MAX_GAMES
    } else {
        config.maxgames
    };
    for (label, value) in [
        ("username", &config.username),
        ("password", &config.password),
    ] {
        if !contribute_value_ok(value) {
            return Err(EngineError::InvalidConfig(format!(
                "contribute {label} contains a control character (newline/NUL) and \
                 cannot be passed to katago"
            )));
        }
    }
    let home_data_dir = data_dir.to_string_lossy();
    if !contribute_value_ok(&home_data_dir) {
        return Err(EngineError::Transport(format!(
            "data dir `{}` contains a control character",
            data_dir.display()
        )));
    }
    Ok(format!(
        "# Runtime contribute overrides written by the engine; safe to delete.\n\
         username = {}\n\
         password = {}\n\
         maxSimultaneousGames = {}\n\
         includeOwnership = {}\n\
         logGamesAsJson = true\n\
         homeDataDir = {}\n",
        config.username, config.password, max_games, config.ownership, home_data_dir
    ))
}

/// Write the runtime override config carrying username/password and the other
/// contribute settings (P0 credential hardening — replaces the upstream
/// comma-joined `-override-config` payload, `contribute_engine.py:68-87`):
///
/// * mode 0o600 on Unix (Windows relies on the per-user profile ACLs);
/// * values containing `\n` / `\r` / `\0` are rejected up front — they could
///   not be represented in a line-based config file.
///
/// The file is deleted again by [`KataGoContributeEngine::stop`].
pub fn write_contribute_credentials(
    config: &ContributeConfig,
    data_dir: &Path,
) -> Result<PathBuf, EngineError> {
    let content = contribute_credentials_content(config, data_dir)?;
    let path = contribute_credentials_path(data_dir);
    write_credentials_file(&path, &content)?;
    Ok(path)
}

/// Create/overwrite `path` with `content` and restrict it to the owner
/// (0o600 on Unix). Shared by construction and re-`start()`.
fn write_credentials_file(path: &Path, content: &str) -> Result<(), EngineError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            EngineError::Transport(format!(
                "failed to create data dir `{}`: {e}",
                parent.display()
            ))
        })?;
    }
    std::fs::write(path, content).map_err(|e| {
        EngineError::Transport(format!("failed to write `{}`: {e}", path.display()))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(|e| {
            EngineError::Transport(format!(
                "failed to restrict permissions on `{}`: {e}",
                path.display()
            ))
        })?;
    }
    #[cfg(not(unix))]
    {
        // Windows: the file sits in the per-user data dir whose ACLs already
        // exclude other users; std has no finer-grained ACL control.
    }
    Ok(())
}

/// Build the `katago contribute` argv (P0-hardened form of
/// `contribute_engine.py:68-87`):
///
/// `[exe, "contribute", "-config", cfg_path, "-config", <credentials>, "-base-dir", base_dir]`
///
/// Every override setting — including username/password — travels in the
/// runtime credentials file (see [`write_contribute_credentials`]), passed as
/// a second `-config` (KataGo merges config files in order, later files
/// overriding earlier ones). The argv therefore contains no secrets and no
/// comma-joined `-override-config` payload that a comma inside a password or
/// path could split. Callers must pair this with
/// [`write_contribute_credentials`] so the referenced file exists.
pub fn build_contribute_argv(
    _config: &ContributeConfig,
    data_dir: &Path,
    exe: &Path,
    cfg_path: &Path,
) -> Vec<String> {
    let base_dir = data_dir.join("katago_contribute");
    vec![
        exe.to_string_lossy().into_owned(),
        "contribute".to_string(),
        "-config".to_string(),
        cfg_path.to_string_lossy().into_owned(),
        "-config".to_string(),
        contribute_credentials_path(data_dir)
            .to_string_lossy()
            .into_owned(),
        "-base-dir".to_string(),
        base_dir.to_string_lossy().into_owned(),
    ]
}

/// Replace every literal occurrence of `secret` with `***` (P0). An empty
/// secret is a no-op. Applied to all outgoing strings BEFORE any
/// comma-splitting so a comma inside the password can never survive as a
/// stray fragment.
pub fn redact_secret(text: &str, secret: &str) -> String {
    if secret.is_empty() {
        text.to_string()
    } else {
        text.replace(secret, "***")
    }
}

/// Scrub the free-form string payloads of a [`ContributeEvent`] of the
/// literal password (P0): everything a listener could print — stdout/stderr
/// echoes, server errors, startup failures — goes through this before the
/// user sink sees it. Payload-free variants pass through untouched.
pub fn sanitize_contribute_event(event: ContributeEvent, secret: &str) -> ContributeEvent {
    match event {
        ContributeEvent::StdoutLine(s) => ContributeEvent::StdoutLine(redact_secret(&s, secret)),
        ContributeEvent::StderrLine(s) => ContributeEvent::StderrLine(redact_secret(&s, secret)),
        ContributeEvent::ServerError(s) => ContributeEvent::ServerError(redact_secret(&s, secret)),
        ContributeEvent::StartFailed(s) => ContributeEvent::StartFailed(redact_secret(&s, secret)),
        other => other,
    }
}

/// Render an argv as one sanitized command line: the `-override-config`
/// payload's `password=…` entry becomes `password=***`; every other argument
/// (usernames, paths, `maxSimultaneousGames`, …) is preserved verbatim.
///
/// NOTE (P0): structural redaction alone cannot recognize a password that
/// itself contains a comma (`password=foo,bar` splits into `password=foo` +
/// the leaked fragment `bar`). Callers holding the secret must apply
/// [`redact_secret`] to each argument FIRST —
/// [`KataGoContributeEngine::command_for_display`] composes exactly that
/// order. The engine's real argv carries no password at all.
pub fn sanitize_contribute_command(argv: &[String]) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(argv.len());
    let mut expecting_override_value = false;
    for arg in argv {
        if expecting_override_value {
            expecting_override_value = false;
            let sanitized: Vec<String> = arg
                .split(',')
                .map(|kv| {
                    let key = kv.split('=').next().unwrap_or("").trim();
                    if key == "password" {
                        "password=***".to_string()
                    } else {
                        kv.to_string()
                    }
                })
                .collect();
            parts.push(sanitized.join(","));
        } else if arg == "-override-config" {
            expecting_override_value = true;
            parts.push(arg.clone());
        } else {
            parts.push(arg.clone());
        }
    }
    parts.join(" ")
}

/// stderr classification (`_read_stderr_thread`,
/// `contribute_engine.py:230-239`): a line matching one of the server-error
/// signatures yields the cleaned message (`what():` /
/// `Uncaught exception:` prefixes stripped); anything else is `None`.
pub fn classify_contribute_stderr(line: &str) -> Option<String> {
    let message = line.trim();
    if SERVER_ERROR_SIGNATURES.iter().any(|s| message.contains(s)) {
        Some(
            message
                .replace("what():", "")
                .replace("Uncaught exception:", "")
                .trim()
                .to_string(),
        )
    } else {
        None
    }
}

/// Parse one `logGamesAsJson` game line (`_read_stdout_thread`,
/// `contribute_engine.py:256-304`): JSON objects carrying a `gameId` become
/// `(ContributeGameInfo, AnalysisResponse)`; everything else (including JSON
/// without `gameId`) is `None`.
pub fn parse_contribute_game(line: &str) -> Option<(ContributeGameInfo, AnalysisResponse)> {
    let value: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    let game_id = value.get("gameId").and_then(|v| v.as_str())?.to_string();
    let info = ContributeGameInfo {
        game_id,
        board_x: value
            .get("boardXSize")
            .and_then(|v| v.as_u64())
            .unwrap_or(19) as u8,
        board_y: value
            .get("boardYSize")
            .and_then(|v| v.as_u64())
            .unwrap_or(19) as u8,
        initial_stones: parse_move_pairs(value.get("initialStones")),
        moves: parse_move_pairs(value.get("moves")),
        komi: value
            .pointer("/rules/komi")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
        rules: value
            .get("rules")
            .cloned()
            .unwrap_or(serde_json::Value::Null),
        black_player: value
            .get("blackPlayer")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        white_player: value
            .get("whitePlayer")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        turn_number: value
            .get("turnNumber")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize,
        root_visits: value
            .pointer("/rootInfo/visits")
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
    };
    let analysis: AnalysisResponse = serde_json::from_value(value).ok()?;
    Some((info, analysis))
}

/// `[["B","D4"],["W","Q16"]]` → `Vec<(player, gtp)>`.
fn parse_move_pairs(value: Option<&serde_json::Value>) -> Vec<(String, String)> {
    value
        .and_then(|v| v.as_array())
        .map(|pairs| {
            pairs
                .iter()
                .filter_map(|item| {
                    let pair = item.as_array()?;
                    let player = pair.first()?.as_str()?.to_string();
                    let coord = pair.get(1)?.as_str()?.to_string();
                    Some((player, coord))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// stdout reader thread (`_read_stdout_thread`, `contribute_engine.py:250-313`).
#[allow(clippy::too_many_arguments)]
fn spawn_contribute_stdout_reader(
    stdout: ChildStdout,
    on_event: ContributeEventSink,
    child: Arc<Mutex<Child>>,
    dead: Arc<AtomicBool>,
    died_reported: Arc<AtomicBool>,
    intentional: Arc<AtomicBool>,
    server_error: Arc<AtomicBool>,
    move_count: Arc<AtomicU64>,
    visits_count: Arc<AtomicU64>,
    uploaded_games_count: Arc<AtomicU64>,
    start_time: Arc<Mutex<Option<Instant>>>,
) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("kata-contribute-stdout".into())
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) => break,
                    Ok(_) => {
                        // lossy: KataGo banners may contain non-UTF-8 bytes
                        let line = String::from_utf8_lossy(&buf).trim().to_string();
                        if line.is_empty() {
                            continue;
                        }
                        if line.starts_with('{') {
                            match parse_contribute_game(&line) {
                                Some((info, analysis)) => {
                                    // lazy start_time, backdated one second like upstream
                                    if let Ok(mut guard) = start_time.lock()
                                        && guard.is_none()
                                    {
                                        *guard = Some(Instant::now() - Duration::from_secs(1));
                                    }
                                    let visits =
                                        analysis.root_info.as_ref().map(|r| r.visits).unwrap_or(0);
                                    move_count.fetch_add(1, Ordering::AcqRel);
                                    visits_count.fetch_add(visits, Ordering::AcqRel);
                                    on_event(ContributeEvent::GameUpdate { info, analysis });
                                }
                                // upstream logs the parse exception at ERROR
                                None => {
                                    on_event(ContributeEvent::StdoutLine(format!(
                                        "Exception in parsing or processing JSON: {line}"
                                    )));
                                }
                            }
                        } else if line.contains("uploaded sgf") {
                            uploaded_games_count.fetch_add(1, Ordering::AcqRel);
                            on_event(ContributeEvent::GameUploaded);
                        } else {
                            on_event(ContributeEvent::StdoutLine(line));
                        }
                    }
                    Err(_) => break,
                }
            }
            report_contribute_exit(
                &child,
                &dead,
                &died_reported,
                &intentional,
                &server_error,
                &on_event,
            );
        })
        .expect("spawn contribute stdout reader")
}

/// stderr reader thread (`_read_stderr_thread`,
/// `contribute_engine.py:225-248`): reports the first server error and then
/// DRAINS the pipe to EOF instead of returning (P1 REVIEW_FIXES): a KataGo
/// that keeps writing after the error would otherwise fill the OS pipe
/// buffer, block forever and deadlock the child — while the shared
/// `server_error` flag already suppresses the later `Died` report exactly
/// like upstream's early return. Remaining lines are discarded (upstream
/// logs only the first message).
fn spawn_contribute_stderr_reader(
    stderr: std::process::ChildStderr,
    on_event: ContributeEventSink,
    child: Arc<Mutex<Child>>,
    dead: Arc<AtomicBool>,
    died_reported: Arc<AtomicBool>,
    intentional: Arc<AtomicBool>,
    server_error: Arc<AtomicBool>,
) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("kata-contribute-stderr".into())
        .spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut buf = Vec::new();
            let mut server_error_reported = false;
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) => break,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&buf).trim().to_string();
                        if line.is_empty() {
                            continue;
                        }
                        if !server_error_reported
                            && let Some(message) = classify_contribute_stderr(&line)
                        {
                            server_error_reported = true;
                            server_error.store(true, Ordering::Release);
                            on_event(ContributeEvent::ServerError(message));
                            continue; // keep draining; see the doc comment above
                        }
                        if !server_error_reported {
                            on_event(ContributeEvent::StderrLine(line));
                        }
                    }
                    Err(_) => break,
                }
            }
            report_contribute_exit(
                &child,
                &dead,
                &died_reported,
                &intentional,
                &server_error,
                &on_event,
            );
        })
        .expect("spawn contribute stderr reader")
}

/// Emit `Died { exit_code }` once (`check_alive`,
/// `contribute_engine.py:178-191`): the exit code comes from `try_wait`
/// (bounded retries — the pipe may close slightly before the child is
/// reaped), deliberate stops and already-reported server errors stay silent
/// (upstream `if code != 1 and not self.server_error`).
fn report_contribute_exit(
    child: &Arc<Mutex<Child>>,
    dead: &Arc<AtomicBool>,
    died_reported: &Arc<AtomicBool>,
    intentional: &Arc<AtomicBool>,
    server_error: &Arc<AtomicBool>,
    on_event: &ContributeEventSink,
) {
    dead.store(true, Ordering::Release);
    if intentional.load(Ordering::Acquire)
        || server_error.load(Ordering::Acquire)
        || died_reported.swap(true, Ordering::AcqRel)
    {
        return;
    }
    let mut status = None;
    for _ in 0..50 {
        status = child
            .lock()
            .expect("contribute child lock")
            .try_wait()
            .ok()
            .flatten();
        if status.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    on_event(ContributeEvent::Died {
        exit_code: status.and_then(|s| s.code()),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "kata-engine-contribute-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn noop_sink() -> ContributeEventSink {
        Arc::new(|_| {})
    }

    fn engine_with_counters(
        moves: u64,
        visits: u64,
        uploaded: u64,
        start_time: Option<Instant>,
    ) -> KataGoContributeEngine {
        KataGoContributeEngine {
            argv: vec!["katago".to_string()],
            session: None,
            paused: false,
            on_event: noop_sink(),
            secret: String::new(),
            credentials_path: PathBuf::from("/nonexistent/contribute_credentials.cfg"),
            credentials_content: String::new(),
            move_count: Arc::new(AtomicU64::new(moves)),
            visits_count: Arc::new(AtomicU64::new(visits)),
            uploaded_games_count: Arc::new(AtomicU64::new(uploaded)),
            start_time: Arc::new(Mutex::new(start_time)),
        }
    }

    #[test]
    fn sanitize_redacts_password_and_keeps_the_rest() {
        let argv: Vec<String> = [
            "/opt/katago/katago",
            "contribute",
            "-config",
            "/home/u/.katrain/contribute_config.cfg",
            "-base-dir",
            "/home/u/.katrain/katago_contribute",
            "-override-config",
            "username=someone,password=sup3r-s3cret,maxSimultaneousGames=8,includeOwnership=false,logGamesAsJson=true,homeDataDir=/home/u/.katrain",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let out = sanitize_contribute_command(&argv);
        assert!(!out.contains("sup3r-s3cret"), "leaked: {out}");
        assert!(out.contains("password=***"), "missing mask: {out}");
        assert!(out.contains("username=someone"), "got: {out}");
        assert!(out.contains("maxSimultaneousGames=8"), "got: {out}");
        assert!(out.contains("includeOwnership=false"), "got: {out}");
        assert!(
            out.contains("/opt/katago/katago contribute -config"),
            "got: {out}"
        );
        // no -override-config: nothing to redact, argv untouched
        let plain: Vec<String> = ["katago".to_string(), "analysis".to_string()].to_vec();
        assert_eq!(sanitize_contribute_command(&plain), "katago analysis");
        // password listed mid-string only redacts the password entry
        let empty_pw: Vec<String> = [
            "katago".into(),
            "-override-config".into(),
            "password=,username=x".into(),
        ]
        .to_vec();
        let out2 = sanitize_contribute_command(&empty_pw);
        assert!(out2.contains("password=***"), "got: {out2}");
        assert!(out2.contains("username=x"), "got: {out2}");
    }

    #[test]
    fn classify_contribute_stderr_signatures() {
        // all three signatures hit
        assert_eq!(
            classify_contribute_stderr(
                "Error: Response body was not status code 200 OK: 403 Forbidden"
            )
            .as_deref(),
            Some("Error: Response body was not status code 200 OK: 403 Forbidden")
        );
        assert_eq!(
            classify_contribute_stderr("Server returned error: game data too large").as_deref(),
            Some("Server returned error: game data too large")
        );
        // prefix cleaning: what(): / Uncaught exception: stripped. NOTE: like
        // the upstream `replace(...)` + `strip()`, only the marker itself is
        // removed — interior spacing where it stood is preserved.
        assert_eq!(
            classify_contribute_stderr(
                "terminate called after throwing what(): not status code 200 OK"
            )
            .as_deref(),
            Some("terminate called after throwing  not status code 200 OK")
        );
        assert_eq!(
            classify_contribute_stderr("Uncaught exception: Server returned error: rate limited")
                .as_deref(),
            Some("Server returned error: rate limited")
        );
        // non-server stderr stays unclassified
        assert_eq!(classify_contribute_stderr("Started contributing"), None);
        assert_eq!(classify_contribute_stderr(""), None);
        assert_eq!(classify_contribute_stderr("{\"gameId\":\"x\"}"), None);
    }

    #[test]
    fn parse_contribute_game_maps_all_fields() {
        let line = r#"{"gameId":"abc-123","boardXSize":19,"boardYSize":19,
            "initialStones":[["B","D4"],["W","Q16"]],
            "moves":[["B","C3"],["W","D17"],["B","pass"]],
            "rules":{"komi":7.5,"ko":"SIMPLE","suicide":false},
            "blackPlayer":"kata1","whitePlayer":"kata2",
            "turnNumber":42,
            "rootInfo":{"currentPlayer":"B","visits":1234,"winrate":0.51},
            "moveInfos":[{"move":"Q4","visits":100,"order":0,"winrate":0.5,"scoreLead":1.0,"pv":["Q4","D4"]}],
            "initialPlayer":"B"}"#;
        let (info, analysis) = parse_contribute_game(line).expect("parses");
        assert_eq!(info.game_id, "abc-123");
        assert_eq!((info.board_x, info.board_y), (19, 19));
        assert_eq!(
            info.initial_stones,
            vec![
                ("B".to_string(), "D4".to_string()),
                ("W".to_string(), "Q16".to_string())
            ]
        );
        assert_eq!(info.moves.len(), 3);
        assert_eq!(info.moves[2], ("B".to_string(), "pass".to_string()));
        assert_eq!(info.komi, 7.5);
        assert_eq!(info.rules["ko"], serde_json::json!("SIMPLE"));
        assert_eq!(info.black_player, "kata1");
        assert_eq!(info.white_player, "kata2");
        assert_eq!(info.turn_number, 42);
        assert_eq!(info.root_visits, 1234);
        // AnalysisResponse side
        assert_eq!(analysis.turn_number, 42);
        assert_eq!(analysis.root_info.as_ref().unwrap().visits, 1234);
        assert_eq!(analysis.move_infos.len(), 1);
        assert_eq!(analysis.move_infos[0].move_gtp, "Q4");
        assert_eq!(
            analysis.move_infos[0].pv,
            vec!["Q4".to_string(), "D4".to_string()]
        );
    }

    #[test]
    fn parse_contribute_game_requires_game_id() {
        // plain analysis response without gameId → None
        assert!(parse_contribute_game(r#"{"id":"QUERY:1","turnNumber":1}"#).is_none());
        // non-JSON → None
        assert!(parse_contribute_game("katago v1.19.0").is_none());
        assert!(parse_contribute_game("").is_none());
        // gameId present but minimal fields still parse with lenient defaults
        let (info, analysis) = parse_contribute_game(r#"{"gameId":"g1"}"#).expect("parses");
        assert_eq!(info.game_id, "g1");
        assert_eq!(info.komi, 0.0);
        assert!(info.rules.is_null());
        assert_eq!(info.root_visits, 0);
        assert_eq!(analysis.turn_number, 0);
    }

    #[test]
    fn format_status_string_matches_upstream_layout() {
        // start_time unset: rates guard against division by zero
        let engine = engine_with_counters(12, 2400, 3, None);
        assert_eq!(
            engine.format_status_string(2, 1),
            "Contributing to distributed training\nGames: 3 uploaded, 2 in buffer, 1 shown\n12 moves played (0.0/min, 0.0 visits/s)\n"
        );
        // zero active/finished games
        assert_eq!(
            engine.format_status_string(0, 0),
            "Contributing to distributed training\nGames: 3 uploaded, 0 in buffer, 0 shown\n12 moves played (0.0/min, 0.0 visits/s)\n"
        );
    }

    #[test]
    fn format_status_string_computes_rates() {
        // 60 moves / 600 visits over ~120s → ~30/min and ~5 visits/s (tolerances
        // absorb the microseconds between snapshot and assertion).
        let engine =
            engine_with_counters(60, 600, 0, Some(Instant::now() - Duration::from_secs(120)));
        let status = engine.format_status_string(1, 0);
        let tail = status.split("moves played (").nth(1).expect("rate tail");
        let moves_per_min = tail
            .split('/')
            .next()
            .and_then(|v| v.trim().parse::<f64>().ok())
            .expect("moves/min parsed");
        let visits_per_sec = tail
            .split(", ")
            .nth(1)
            .and_then(|rest| rest.split(' ').next())
            .and_then(|v| v.parse::<f64>().ok())
            .expect("visits/s parsed");
        assert!((moves_per_min - 30.0).abs() < 0.5, "got {moves_per_min}");
        assert!((visits_per_sec - 5.0).abs() < 0.1, "got {visits_per_sec}");
    }

    #[test]
    fn build_contribute_argv_is_secret_free() {
        let dir = temp_dir("argv");
        let exe = dir.join("katago");
        let cfg = dir.join("contribute_config.cfg");
        let config = ContributeConfig {
            katago: String::new(),
            username: "someone".into(),
            password: "hunter2".into(),
            maxgames: 0, // → DEFAULT 8 (lives in the credentials file)
            ownership: true,
            ..ContributeConfig::default()
        };
        let argv = build_contribute_argv(&config, &dir, &exe, &cfg);
        assert_eq!(argv[0], exe.to_string_lossy());
        assert_eq!(argv[1], "contribute");
        assert_eq!(argv[2], "-config");
        assert_eq!(argv[3], cfg.to_string_lossy());
        // P0: the second -config is the runtime credentials file
        assert_eq!(argv[4], "-config");
        assert_eq!(argv[5], contribute_credentials_path(&dir).to_string_lossy());
        assert_eq!(argv[6], "-base-dir");
        assert_eq!(argv[7], dir.join("katago_contribute").to_string_lossy());
        // NO secrets and NO comma-joined -override-config payload anywhere
        assert_eq!(argv.len(), 8);
        assert!(!argv.iter().any(|a| a.contains("hunter2")), "{argv:?}");
        assert!(!argv.iter().any(|a| a.contains("password")), "{argv:?}");
        assert!(!argv.iter().any(|a| a.contains(',')), "{argv:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn write_contribute_credentials_file_mode_and_validation() {
        let dir = temp_dir("creds");
        let config = ContributeConfig {
            username: "someone".into(),
            // P0 regression input: comma inside the password — fine in a
            // config file (it only ever broke the comma-joined argv form)
            password: "foo,bar".into(),
            maxgames: 0,
            ownership: true,
            ..ContributeConfig::default()
        };
        let path = write_contribute_credentials(&config, &dir).expect("write credentials");
        assert_eq!(path, dir.join(CONTRIBUTE_CREDENTIALS_FILENAME));
        let content = std::fs::read_to_string(&path).expect("read credentials");
        assert!(content.contains("username = someone"), "{content}");
        assert!(content.contains("password = foo,bar"), "{content}");
        assert!(content.contains("maxSimultaneousGames = 8"), "{content}");
        assert!(content.contains("includeOwnership = true"), "{content}");
        assert!(content.contains("logGamesAsJson = true"), "{content}");
        assert!(
            content.contains(&format!("homeDataDir = {}", dir.to_string_lossy())),
            "{content}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).expect("stat").permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "credentials must be owner-only");
        }
        // control characters are rejected up front
        let bad = ContributeConfig {
            password: "line\nbreak".into(),
            ..config.clone()
        };
        assert!(matches!(
            write_contribute_credentials(&bad, &dir),
            Err(EngineError::InvalidConfig(_))
        ));
        let bad2 = ContributeConfig {
            username: "u\r".into(),
            ..config
        };
        assert!(matches!(
            write_contribute_credentials(&bad2, &dir),
            Err(EngineError::InvalidConfig(_))
        ));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn resolve_config_writes_embedded_once_and_reuses_existing() {
        let dir = temp_dir("cfg");
        let path = resolve_contribute_config("", &dir).expect("resolve");
        assert_eq!(path, dir.join("contribute_config.cfg"));
        let written = std::fs::read_to_string(&path).expect("read");
        assert_eq!(written, EMBEDDED_CONTRIBUTE_CONFIG);
        assert!(written.contains("logGamesAsJson = true"));

        // existing file wins and is NOT overwritten
        std::fs::write(&path, "# custom\n").expect("write custom");
        let again = resolve_contribute_config("", &dir).expect("resolve again");
        assert_eq!(again, path);
        assert_eq!(std::fs::read_to_string(&again).unwrap(), "# custom\n");

        // configured existing path passes through untouched
        let custom = dir.join("my.cfg");
        std::fs::write(&custom, "serverUrl = https://x/\n").expect("write custom cfg");
        let explicit = resolve_contribute_config(custom.to_str().unwrap(), &dir).expect("resolve");
        assert_eq!(explicit, custom);

        // non-existing configured path falls back to the embedded file
        let fallback =
            resolve_contribute_config("/definitely/not/here.cfg", &dir).expect("resolve");
        assert_eq!(fallback, path);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn ensure_cacert_copies_from_data_dir_or_warns() {
        let dir = temp_dir("cacert");
        let exe_dir = dir.join("bin");
        std::fs::create_dir_all(&exe_dir).expect("mkdir");

        let events = Arc::new(Mutex::new(Vec::<ContributeEvent>::new()));
        let sink_events = Arc::clone(&events);
        let sink: ContributeEventSink = Arc::new(move |ev| {
            sink_events.lock().unwrap().push(ev);
        });

        // no source → warning, not fatal
        assert!(!ensure_cacert(&exe_dir, &dir, &sink));
        let logged = events.lock().unwrap();
        match logged.last() {
            Some(ContributeEvent::StderrLine(msg)) => {
                assert!(msg.contains("Could not copy cacert file"), "got: {msg}");
            }
            other => panic!("expected StderrLine warning, got {other:?}"),
        }
        drop(logged);

        // source present → copied next to the exe
        std::fs::write(dir.join("cacert.pem"), b"FAKE CA BUNDLE").expect("write source");
        assert!(ensure_cacert(&exe_dir, &dir, &sink));
        assert_eq!(
            std::fs::read(exe_dir.join("cacert.pem")).unwrap(),
            b"FAKE CA BUNDLE"
        );
        // already there → no-op success
        assert!(ensure_cacert(&exe_dir, &dir, &sink));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn new_resolves_explicit_exe_and_sanitizes_display() {
        let dir = temp_dir("new");
        let exe = dir.join("katago");
        std::fs::write(&exe, b"#!/bin/sh\nexit 0\n").expect("write script");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        let config = ContributeConfig {
            katago: exe.to_string_lossy().into_owned(),
            username: "someone".into(),
            password: "hunter2".into(),
            ..ContributeConfig::default()
        };
        let mut engine =
            KataGoContributeEngine::new(&config, &dir, noop_sink()).expect("engine builds");
        // new() must NOT spawn
        assert!(!engine.is_running());
        let argv = engine.command_argv();
        assert_eq!(argv[0], exe.to_string_lossy());
        assert_eq!(argv[1], "contribute");
        // P0: no secret anywhere in argv or the display form
        assert!(!argv.iter().any(|a| a.contains("hunter2")), "{argv:?}");
        let display = engine.command_for_display();
        assert!(!display.contains("hunter2"), "leaked: {display}");
        // start() failed spawn → false + StartFailed (sanitized)
        let events = Arc::new(Mutex::new(Vec::<ContributeEvent>::new()));
        let sink_events = Arc::clone(&events);
        engine.on_event = Arc::new(move |ev| {
            sink_events.lock().unwrap().push(ev);
        });
        // point argv[0] at a path that cannot spawn (a directory)
        engine.argv[0] = dir.to_string_lossy().into_owned();
        assert!(!engine.start());
        let logged = events.lock().unwrap();
        match logged.first() {
            Some(ContributeEvent::StartFailed(msg)) => {
                assert!(!msg.contains("hunter2"), "leaked: {msg}");
            }
            other => panic!("expected StartFailed, got {other:?}"),
        }
        engine.stop();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// P0 regression: a comma inside the password used to split the
    /// comma-joined `-override-config` payload — the fragment after the comma
    /// survived BOTH the argv and the structural sanitizer. With the runtime
    /// credentials file plus layered literal redaction neither `foo,bar` nor
    /// the stray `bar` may appear in any outgoing string.
    #[test]
    fn comma_password_never_leaks_in_command_or_errors() {
        let dir = temp_dir("pwcomma");
        let exe = dir.join("katago");
        std::fs::write(&exe, b"#!/bin/sh\nexit 0\n").expect("write script");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        let config = ContributeConfig {
            katago: exe.to_string_lossy().into_owned(),
            username: "someone".into(),
            password: "foo,bar".into(),
            ..ContributeConfig::default()
        };
        let events = Arc::new(Mutex::new(Vec::<ContributeEvent>::new()));
        let sink_events = Arc::clone(&events);
        let sink: ContributeEventSink = Arc::new(move |ev| {
            sink_events.lock().unwrap().push(ev);
        });
        let mut engine = KataGoContributeEngine::new(&config, &dir, sink).expect("engine builds");

        // argv + display: secret-free by construction
        let argv = engine.command_argv();
        assert!(!argv.iter().any(|a| a.contains("foo,bar")), "{argv:?}");
        assert!(!argv.iter().any(|a| a.contains("password")), "{argv:?}");
        let display = engine.command_for_display();
        assert!(!display.contains("foo,bar"), "leaked: {display}");
        assert!(!display.contains("bar"), "fragment leaked: {display}");

        // defense in depth: even a legacy -override-config argv (e.g. injected
        // by older callers) must be scrubbed — literal redaction runs BEFORE
        // the comma split inside the sanitizer
        engine.argv = vec![
            "katago".into(),
            "contribute".into(),
            "-override-config".into(),
            "username=someone,password=foo,bar,maxSimultaneousGames=8,logGamesAsJson=true".into(),
        ];
        let display = engine.command_for_display();
        assert!(!display.contains("foo,bar"), "leaked: {display}");
        assert!(!display.contains("bar"), "fragment leaked: {display}");
        assert!(display.contains("password=***"), "got: {display}");

        // spawn failure message: contains the (already safe) display command,
        // the event wrapper redacts on top. The construction-time cacert
        // warning may sit in the log too — it must equally stay secret-free.
        engine.argv[0] = dir.to_string_lossy().into_owned();
        assert!(!engine.start());
        let logged = events.lock().unwrap();
        let mut saw_start_failed = false;
        for ev in logged.iter() {
            match ev {
                ContributeEvent::StartFailed(msg) => {
                    saw_start_failed = true;
                    assert!(!msg.contains("foo,bar"), "leaked: {msg}");
                    assert!(!msg.contains("bar"), "fragment leaked: {msg}");
                }
                ContributeEvent::StderrLine(msg) => {
                    assert!(!msg.contains("foo,bar"), "leaked: {msg}");
                    assert!(!msg.contains("bar"), "fragment leaked: {msg}");
                }
                other => panic!("unexpected event: {other:?}"),
            }
        }
        assert!(saw_start_failed, "StartFailed missing: {logged:?}");
        // credentials file existed during the run and is cleaned up by stop()
        engine.stop();
        assert!(
            !contribute_credentials_path(&dir).exists(),
            "credentials file must be removed on stop"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// P0 end-to-end: a katago that echoes the password on stdout/stderr must
    /// not get it back out through the events (literal redaction wrapper).
    #[cfg(unix)]
    #[test]
    fn stdout_stderr_events_redact_literal_password() {
        let dir = temp_dir("redact");
        let exe = dir.join("katago");
        std::fs::write(
            &exe,
            b"#!/bin/sh\necho 'connecting as someone with foo,bar' >&2\necho 'banner mentions foo,bar'\nsleep 0.4\n",
        )
        .expect("write script");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let config = ContributeConfig {
            katago: exe.to_string_lossy().into_owned(),
            username: "someone".into(),
            password: "foo,bar".into(),
            ..ContributeConfig::default()
        };
        let events = Arc::new(Mutex::new(Vec::<ContributeEvent>::new()));
        let sink_events = Arc::clone(&events);
        let sink: ContributeEventSink = Arc::new(move |ev| {
            sink_events.lock().unwrap().push(ev);
        });
        let mut engine = KataGoContributeEngine::new(&config, &dir, sink).expect("engine builds");
        assert!(engine.start());

        // wait for the Died report (both reader threads saw EOF)
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let done = events
                .lock()
                .unwrap()
                .iter()
                .any(|ev| matches!(ev, ContributeEvent::Died { .. }));
            if done {
                break;
            }
            assert!(Instant::now() < deadline, "engine never died: {:?}", {
                let guard = events.lock().unwrap();
                guard.iter().map(|e| format!("{e:?}")).collect::<Vec<_>>()
            });
            std::thread::sleep(Duration::from_millis(25));
        }
        engine.stop();

        let logged = events.lock().unwrap();
        let mut saw_stderr = false;
        let mut saw_stdout = false;
        for ev in logged.iter() {
            let payload = match ev {
                ContributeEvent::StderrLine(m) => {
                    saw_stderr = true;
                    m
                }
                ContributeEvent::StdoutLine(m) => {
                    saw_stdout = true;
                    m
                }
                ContributeEvent::ServerError(m) | ContributeEvent::StartFailed(m) => m,
                ContributeEvent::Died { .. } => continue,
                other => panic!("unexpected event: {other:?}"),
            };
            assert!(!payload.contains("foo,bar"), "leaked: {payload}");
            assert!(!payload.contains("bar"), "fragment leaked: {payload}");
        }
        assert!(saw_stderr, "stderr line missing: {logged:?}");
        assert!(saw_stdout, "stdout line missing: {logged:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// P1 regression: after the first server-error signature the stderr reader
    /// must keep DRAINING the pipe — a child writing more than the OS pipe
    /// buffer (~64 KiB) after the error would otherwise block forever. The
    /// sentinel file is only touched when the child got its whole stderr out.
    #[cfg(unix)]
    #[test]
    fn server_error_drains_stderr_until_child_finishes() {
        let dir = temp_dir("drain");
        let sentinel = dir.join("drained");
        let exe = dir.join("katago");
        let script = format!(
            "#!/bin/sh\necho 'Server returned error: rate limited' >&2\nyes xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx | head -c 262144 >&2\ntouch {}\n",
            sentinel.to_string_lossy()
        );
        std::fs::write(&exe, script).expect("write script");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let config = ContributeConfig {
            katago: exe.to_string_lossy().into_owned(),
            username: "someone".into(),
            password: "foo,bar".into(),
            ..ContributeConfig::default()
        };
        let events = Arc::new(Mutex::new(Vec::<ContributeEvent>::new()));
        let sink_events = Arc::clone(&events);
        let sink: ContributeEventSink = Arc::new(move |ev| {
            sink_events.lock().unwrap().push(ev);
        });
        let mut engine = KataGoContributeEngine::new(&config, &dir, sink).expect("engine builds");
        assert!(engine.start());

        // the ServerError event must arrive (sanitized)…
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let hit = events
                .lock()
                .unwrap()
                .iter()
                .any(|ev| matches!(ev, ContributeEvent::ServerError(_)));
            if hit {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "no ServerError: {:?}",
                events.lock().unwrap().len()
            );
            std::thread::sleep(Duration::from_millis(25));
        }
        // …and the child must be able to finish writing 256 KiB of stderr
        let deadline = Instant::now() + Duration::from_secs(10);
        while !sentinel.exists() {
            assert!(
                Instant::now() < deadline,
                "stderr was not drained to EOF; child stuck on a full pipe"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        // no Died report rides along after a server error (upstream parity)
        assert!(
            !events
                .lock()
                .unwrap()
                .iter()
                .any(|ev| matches!(ev, ContributeEvent::Died { .. })),
            "Died must stay suppressed after ServerError"
        );
        engine.stop();
        let _ = std::fs::remove_dir_all(dir);
    }

    /// P1 regression: the cacert bundle lands in the exe's DIRECTORY, not in a
    /// `katago/cacert.pem` path carved out of the executable file itself.
    #[cfg(unix)]
    #[test]
    fn ensure_cacert_lands_next_to_the_exe_directory() {
        let dir = temp_dir("cacertdir");
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).expect("mkdir bin");
        let exe = bin.join("katago");
        std::fs::write(&exe, b"#!/bin/sh\nexit 0\n").expect("write script");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        std::fs::write(dir.join("cacert.pem"), b"FAKE CA BUNDLE").expect("write source");
        let config = ContributeConfig {
            katago: exe.to_string_lossy().into_owned(),
            ..ContributeConfig::default()
        };
        let mut engine = KataGoContributeEngine::new(&config, &dir, noop_sink()).expect("engine");
        assert!(
            bin.join("cacert.pem").is_file(),
            "cacert must be copied next to the exe"
        );
        assert_eq!(
            std::fs::read(bin.join("cacert.pem")).unwrap(),
            b"FAKE CA BUNDLE"
        );
        engine.stop();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn new_rejects_missing_explicit_exe() {
        let err = KataGoContributeEngine::new(
            &ContributeConfig {
                katago: "/definitely/not/here/katago".into(),
                ..ContributeConfig::default()
            },
            Path::new("/tmp"),
            noop_sink(),
        )
        .err()
        .expect("missing exe must fail");
        assert!(matches!(err, EngineError::ExecutableNotFound(_)));
    }
}
