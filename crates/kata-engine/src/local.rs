//! Upstream-Source: katrain/core/engine.py (local process management)
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! Local KataGo subprocess transport (`katrain/core/engine.py` process half).
//!
//! * `EngineBackend::Local`: direct argv spawn — `[exe, "analysis", "-model", model,
//!   ("-human-model", human), "-config", cfg, "-override-config", "homeDataDir=..."]` —
//!   so user-supplied paths are never re-parsed by a shell (`engine.py:150-164`).
//! * `EngineBackend::Custom`: `sh -c <altcommand>` (Unix) / `cmd /C <altcommand>` (Windows).
//! * Dedicated stdout/stderr reader threads detect KataGo `Uncaught exception` / `what()`
//!   crashes and clean vs unexpected exit codes, emitting `TransportEvent::Disconnected`.

use kata_core::{EngineBackend, EngineConfig};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use crate::error::EngineError;
use crate::transport::{EngineTransport, TransportEvent};

/// KataGo exit code for "process could not load required DLLs" (0xC0000135).
const WINDOWS_MISSING_DLL: u32 = 0xC000_0135;
/// Marker for internal KataGo C++ exceptions (`constants.py: KATAGO_EXCEPTION`).
const KATAGO_EXCEPTION_CODE: &str = "KATAGO-INTERNAL-ERROR";

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

struct Session {
    child: Arc<Mutex<Child>>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    dead: Arc<AtomicBool>,
    /// Set by `stop()` before killing the child so the reader threads suppress the
    /// misleading "engine died" report for an intentional shutdown.
    intentional: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

/// Transport driving a local KataGo analysis subprocess.
pub struct LocalProcessTransport {
    argv: Vec<String>,
    shell: bool,
    human_model_configured: Option<bool>,
    session: Mutex<Option<Session>>,
}

impl LocalProcessTransport {
    pub fn from_config(config: &EngineConfig) -> Result<Self, EngineError> {
        let backend = config.resolve_backend();
        let (argv, shell, human_model) = if backend == EngineBackend::Custom {
            let cmd = config.altcommand.trim().to_string();
            if cmd.is_empty() {
                return Err(EngineError::InvalidConfig(
                    "custom engine backend selected but altcommand is empty".into(),
                ));
            }
            (vec![cmd], true, None)
        } else {
            let exe = find_katago(&config.katago)?;
            let model_resolved = resolve_default_model(&config.model);
            let cfg_resolved = resolve_default_config(&config.config);
            let mut argv = vec![
                exe.to_string_lossy().into_owned(),
                "analysis".to_string(),
                "-model".to_string(),
                model_resolved,
            ];
            let human = resolve_default_human_model(&config.humanlike_model);
            let human_configured = if human.trim().is_empty() {
                false
            } else if Path::new(&human).is_file() {
                argv.push("-human-model".to_string());
                argv.push(human.clone());
                true
            } else {
                false // upstream logs "Human model not found"; surfaced via startup stderr later
            };
            argv.push("-config".to_string());
            argv.push(cfg_resolved);
            argv.push("-override-config".to_string());
            argv.push(format!(
                "homeDataDir={}",
                lanke_data_dir().to_string_lossy()
            ));
            (argv, false, Some(human_configured))
        };
        Ok(Self {
            argv,
            shell,
            human_model_configured: human_model,
            session: Mutex::new(None),
        })
    }

    /// Resolved command line (for diagnostics and tests).
    pub fn command_line(&self) -> String {
        if self.shell {
            self.argv.first().cloned().unwrap_or_default()
        } else {
            self.argv.join(" ")
        }
    }
}

impl EngineTransport for LocalProcessTransport {
    fn engine_type(&self) -> &'static str {
        "local"
    }

    fn human_model_configured(&self) -> Option<bool> {
        self.human_model_configured
    }

    fn start(&self, events_tx: Sender<TransportEvent>) -> Result<(), EngineError> {
        self.stop();

        let mut command = if self.shell {
            let script = self.argv.first().cloned().unwrap_or_default();
            if cfg!(windows) {
                let mut c = Command::new("cmd");
                c.arg("/C").arg(&script);
                c
            } else {
                let mut c = Command::new("sh");
                c.arg("-c").arg(&script);
                c
            }
        } else {
            let mut c = Command::new(&self.argv[0]);
            c.args(&self.argv[1..]);
            c
        };
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);
        suppress_windows_error_dialogs();
        apply_linux_appimage_env(&mut command);

        let mut child = command.spawn().map_err(|e| {
            EngineError::Transport(format!(
                "failed to start engine `{}`: {e}",
                self.command_line()
            ))
        })?;
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");

        let child = Arc::new(Mutex::new(child));
        let stdin_shared = Arc::new(Mutex::new(Some(stdin)));
        let dead = Arc::new(AtomicBool::new(false));
        let intentional = Arc::new(AtomicBool::new(false));
        let last_error_stderr = Arc::new(Mutex::new(None));
        let stderr_done = Arc::new(AtomicBool::new(false));

        let stdout_thread = spawn_stdout_reader(
            stdout,
            events_tx.clone(),
            Arc::clone(&child),
            Arc::clone(&dead),
            Arc::clone(&intentional),
            Arc::clone(&last_error_stderr),
            Arc::clone(&stderr_done),
        );
        let stderr_thread = spawn_stderr_reader(
            stderr,
            events_tx.clone(),
            Arc::clone(&dead),
            last_error_stderr,
            stderr_done,
        );

        let _ = events_tx.send(TransportEvent::StatusChanged {
            status: crate::events::EngineStatus::Ready,
            message: format!("engine started: {}", self.command_line()),
        });

        *self.session.lock().expect("engine session lock") = Some(Session {
            child,
            stdin: stdin_shared,
            dead,
            intentional,
            threads: vec![stdout_thread, stderr_thread],
        });
        Ok(())
    }

    fn send_line(&self, line: &str) -> Result<(), EngineError> {
        let stdin = {
            let guard = self.session.lock().expect("engine session lock");
            match guard.as_ref() {
                Some(s) => Arc::clone(&s.stdin),
                None => return Err(EngineError::NotRunning),
            }
        };
        let mut guard = stdin.lock().expect("engine stdin lock");
        let Some(pipe) = guard.as_mut() else {
            return Err(EngineError::NotRunning);
        };
        pipe.write_all(line.as_bytes())
            .and_then(|_| pipe.write_all(b"\n"))
            .and_then(|_| pipe.flush())
            .map_err(|e| EngineError::Transport(format!("failed to write to engine stdin: {e}")))
    }

    fn stop(&self) {
        let session = self.session.lock().expect("engine session lock").take();
        let Some(session) = session else { return };
        // Mark the stop intentional FIRST so the reader threads do not report the kill as an
        // unexpected engine death, then close stdin, kill and reap the child.
        session.intentional.store(true, Ordering::Release);
        *session.stdin.lock().expect("engine stdin lock") = None;
        {
            let mut child = session.child.lock().expect("engine child lock");
            let _ = child.kill();
            let _ = child.wait(); // reap to avoid a zombie katago
        }
        // P1 self-join guard: stop() can be reached from a reader thread via a
        // reentrant event sink; joining the current thread would panic.
        let current = std::thread::current().id();
        for t in session.threads {
            if t.thread().id() != current {
                let _ = t.join();
            }
        }
    }

    fn is_alive(&self) -> bool {
        let guard = self.session.lock().expect("engine session lock");
        match guard.as_ref() {
            Some(s) => !s.dead.load(Ordering::Acquire),
            None => false,
        }
    }
}

impl Drop for LocalProcessTransport {
    fn drop(&mut self) {
        self.stop();
    }
}

struct SetTrueOnDrop(Arc<AtomicBool>);

impl Drop for SetTrueOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

fn spawn_stdout_reader(
    stdout: std::process::ChildStdout,
    events_tx: Sender<TransportEvent>,
    child: Arc<Mutex<Child>>,
    dead: Arc<AtomicBool>,
    intentional: Arc<AtomicBool>,
    last_error_stderr: Arc<Mutex<Option<String>>>,
    stderr_done: Arc<AtomicBool>,
) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("kata-engine-stdout".into())
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) => break,
                    Ok(_) => {
                        // lossy: KataGo may emit non-UTF-8 bytes in banners
                        let line = String::from_utf8_lossy(&buf).trim().to_string();
                        if line.is_empty() {
                            continue;
                        }
                        if is_katago_exception(&line) {
                            dead.store(true, Ordering::Release);
                            let _ = events_tx.send(TransportEvent::Disconnected {
                                reason: format!("KataGo engine failed: {line}"),
                                code: Some(KATAGO_EXCEPTION_CODE.to_string()),
                                allow_recovery: true,
                            });
                            return;
                        }
                        let _ = events_tx.send(TransportEvent::JsonLine(line));
                    }
                    Err(_) => break,
                }
            }
            if false {
                // (placeholder removed with the old lines() iterator branch)
            }
            if intentional.load(Ordering::Acquire) {
                // Deliberate shutdown: do not report the kill as an engine death.
                dead.store(true, Ordering::Release);
                return;
            }
            report_exit(&child, &dead, &events_tx, &last_error_stderr, &stderr_done);
        })
        .expect("spawn stdout reader")
}

fn spawn_stderr_reader(
    stderr: std::process::ChildStderr,
    events_tx: Sender<TransportEvent>,
    dead: Arc<AtomicBool>,
    last_error_stderr: Arc<Mutex<Option<String>>>,
    stderr_done: Arc<AtomicBool>,
) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("kata-engine-stderr".into())
        .spawn(move || {
            let _done_guard = SetTrueOnDrop(stderr_done);
            let mut reader = BufReader::new(stderr);
            let mut buf = Vec::new();
            let mut tuning_reported = false;
            let mut ready_reported = false;
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) => break,
                    Ok(_) => {
                        // lossy: engine banners may contain non-UTF-8 bytes
                        let trimmed = String::from_utf8_lossy(&buf).trim().to_string();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if is_katago_exception(&trimmed) {
                            dead.store(true, Ordering::Release);
                            let _ = events_tx.send(TransportEvent::Disconnected {
                                reason: format!("KataGo engine failed: {trimmed}"),
                                code: Some(KATAGO_EXCEPTION_CODE.to_string()),
                                allow_recovery: true,
                            });
                            return;
                        }
                        // First-start GPU tuning (OpenCL/TensorRT) looks like a
                        // hang to users; surface it once as a friendly status.
                        if !tuning_reported && trimmed.to_ascii_lowercase().contains("tuning") {
                            tuning_reported = true;
                            let _ = events_tx.send(TransportEvent::StatusChanged {
                                status: crate::events::EngineStatus::Starting,
                                message: "GPU tuning in progress (first startup only), engine warming up...".to_string(),
                            });
                        }
                        // KataGo prints this once the engine is ready to serve
                        if !ready_reported
                            && trimmed.contains("ready to begin handling requests")
                        {
                            ready_reported = true;
                            let _ = events_tx.send(TransportEvent::StatusChanged {
                                status: crate::events::EngineStatus::Ready,
                                message: "engine ready".to_string(),
                            });
                        }
                        let is_opencl = crate::diagnostics::is_opencl_failure(&trimmed, None);
                        let is_weight_err =
                            crate::diagnostics::classify_weight_version_error(&trimmed).is_some();
                        let lower = trimmed.to_ascii_lowercase();
                        if is_opencl || is_weight_err {
                            *last_error_stderr.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some(trimmed.clone());
                        } else if lower.contains("error") || lower.contains("failed") {
                            let mut slot =
                                last_error_stderr.lock().unwrap_or_else(|e| e.into_inner());
                            let preserve = slot.as_deref().is_some_and(|prev| {
                                crate::diagnostics::is_opencl_failure(prev, None)
                                    || crate::diagnostics::classify_weight_version_error(prev)
                                        .is_some()
                            });
                            if !preserve {
                                *slot = Some(trimmed.clone());
                            }
                        }
                        let _ = events_tx.send(TransportEvent::StderrLine(annotate_stderr_line(
                            &trimmed,
                        )));
                    }
                    Err(_) => return,
                }
            }
            dead.store(true, Ordering::Release);
        })
        .expect("spawn stderr reader")
}

/// `check_alive` (`engine.py:246-263`): translate the child exit status into a
/// `TransportEvent::Disconnected` with the appropriate recovery advice.
fn report_exit(
    child: &Arc<Mutex<Child>>,
    dead: &Arc<AtomicBool>,
    events_tx: &Sender<TransportEvent>,
    last_error_stderr: &Arc<Mutex<Option<String>>>,
    stderr_done: &Arc<AtomicBool>,
) {
    dead.store(true, Ordering::Release);
    // the child may not be reaped YET when the pipe closes first: poll with
    // short bounded retries (releasing the lock between sleeps)
    let mut status = None;
    for _ in 0..50 {
        status = child
            .lock()
            .expect("engine child lock")
            .try_wait()
            .ok()
            .flatten();
        if status.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let mut stderr_err = last_error_stderr
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    // Avoid stdout/stderr EOF race on exit status 1: wait briefly for the stderr
    // reader thread to finish capturing an OpenCL or weight-version error line.
    if status.and_then(|s| s.code()) == Some(1) && stderr_err.is_none() {
        for _ in 0..20 {
            if stderr_done.load(Ordering::Acquire) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        stderr_err = last_error_stderr
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
    }
    let (reason, code, allow_recovery) = match status.map(|s| (s.code(), unix_signal(&s))) {
        Some((Some(code), _)) if (code as u32) == WINDOWS_MISSING_DLL => (
            format!("KataGo engine failed to start: missing DLL (0x{WINDOWS_MISSING_DLL:08X})"),
            Some(format!("{code}")),
            true,
        ),
        Some((Some(1), _)) => {
            if let Some(msg) = stderr_err.filter(|m| {
                crate::diagnostics::is_opencl_failure(m, None)
                    || crate::diagnostics::classify_weight_version_error(m).is_some()
            }) {
                (msg, Some("1".to_string()), true)
            } else {
                (
                    "engine exited with status 1 (deliberate exit)".to_string(),
                    Some("1".to_string()),
                    false,
                )
            }
        }
        Some((Some(code), _)) => (
            format!("engine died unexpectedly (status {code})"),
            Some(format!("{code}")),
            true,
        ),
        Some((None, Some(sig))) => (
            format!("engine killed by signal {sig}"),
            Some(format!("signal:{sig}")),
            true,
        ),
        _ => ("engine stdout closed".to_string(), None, true),
    };
    let _ = events_tx.send(TransportEvent::Disconnected {
        reason,
        code,
        allow_recovery,
    });
}

#[cfg(unix)]
fn unix_signal(status: &std::process::ExitStatus) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    status.signal()
}

#[cfg(not(unix))]
fn unix_signal(_status: &std::process::ExitStatus) -> Option<i32> {
    None
}

fn is_katago_exception(line: &str) -> bool {
    line.contains("Uncaught exception") || line.contains("what()")
}

/// Annotate one forwarded stderr line: weight-generation errors (RapaceGo
/// `main.js:619-670` parity) keep the engine's original wording and gain a
/// clear Chinese hint, because the engine then exits with a generic status
/// that never reveals the real cause.
fn annotate_stderr_line(line: &str) -> String {
    match crate::diagnostics::classify_weight_version_error(line) {
        Some(err) => format!("{line} —— {}", weight_version_hint(err)),
        None => line.to_string(),
    }
}

/// User-facing Chinese hint for each weight-generation error class.
pub(crate) fn weight_version_hint(err: crate::diagnostics::WeightVersionError) -> String {
    use crate::diagnostics::WeightVersionError;
    match err {
        WeightVersionError::TooNew => "权重文件版本比当前 KataGo 更新，请升级 KataGo 可执行文件\
             （https://github.com/lightvector/KataGo/releases），\
             或改用与当前引擎同时代的权重"
            .to_string(),
        WeightVersionError::TooOld => {
            "权重文件版本过旧，当前 KataGo 已不再支持，请更换较新的权重文件".to_string()
        }
        WeightVersionError::Invalid => "该文件不是有效的 KataGo 权重（可能选错了文件），\
             权重文件应以 .bin.gz 或 .bin 结尾"
            .to_string(),
    }
}

/// LanKe data folder (`~/.lanke`).
pub fn lanke_data_dir() -> PathBuf {
    kata_core::Config::default_data_dir()
}

/// Legacy KaTrain data folder (`~/.katrain`), kept strictly for one-time
/// migration and read-only asset fallback. Probes `dirs::home_dir()`, `HOME`,
/// and `USERPROFILE` so Windows installs that honored `HOME` in v1.x still
/// find legacy assets.
pub fn legacy_katrain_data_dir() -> PathBuf {
    kata_core::Config::legacy_data_dir()
}

/// Environment variables checked when auto-detecting the KataGo binary.
pub const KATAGO_ENV_VARS: &[&str] = &["KATAGO_PATH", "KATAGO_BIN", "KATAGO"];

/// Expand a leading `~` / `~/` using `dirs::home_dir()`.
pub fn expand_home(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return dirs::home_dir()
            .map(|h| h.to_string_lossy().into_owned())
            .unwrap_or_else(|| trimmed.to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return dirs::home_dir()
            .map(|h| h.join(rest).to_string_lossy().into_owned())
            .unwrap_or_else(|| trimmed.to_string());
    }
    trimmed.to_string()
}

/// First existing file pointed to by any of `env_vars` (supports `~/` expansion).
pub fn env_file_override(env_vars: &[&str]) -> Option<PathBuf> {
    for var in env_vars {
        let Some(val) = std::env::var_os(var) else {
            continue;
        };
        let raw = val.to_string_lossy();
        let expanded = expand_home(&raw);
        if expanded.is_empty() {
            continue;
        }
        let path = PathBuf::from(&expanded);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

/// Resource search base directories: executable directory, macOS `.app`
/// `Contents/Resources/` (when running from a bundle), and current directory.
pub fn resource_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(exe_dir) = current_exe_dir() {
        // When launched from `Foo.app/Contents/MacOS/lanke`, also probe
        // `Foo.app/Contents/Resources/`.
        if exe_dir.file_name().and_then(|n| n.to_str()) == Some("MacOS")
            && let Some(contents) = exe_dir.parent()
            && contents.file_name().and_then(|n| n.to_str()) == Some("Contents")
        {
            dirs.push(contents.join("Resources"));
        }
        dirs.push(exe_dir);
    }
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd);
    }
    dirs
}

/// Resolve a resource path like upstream `find_package_resource`: absolute/existing paths pass
/// through; bare relative names are additionally looked up next to the current executable (and
/// inside `Contents/Resources/` for macOS `.app` bundles).
pub fn resolve_resource(raw: &str) -> String {
    let expanded = expand_home(raw);
    let trimmed = expanded.trim();
    if trimmed.is_empty() {
        return trimmed.to_string();
    }
    let path = Path::new(trimmed);
    if path.is_file() || path.is_absolute() {
        return trimmed.to_string();
    }
    for dir in resource_search_dirs() {
        let candidate = dir.join(path);
        if candidate.is_file() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    trimmed.to_string()
}

fn current_exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

/// Directories probed for bundled KataGo engine binaries, models, and configs
/// (macOS `.app/Contents/Resources/KataGo` and portable `<exe_dir>/KataGo`).
/// Intentionally excludes `current_dir()`.
pub fn bundled_engine_dirs() -> Vec<PathBuf> {
    let Some(exe_dir) = current_exe_dir() else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    if exe_dir.file_name().and_then(|n| n.to_str()) == Some("MacOS")
        && let Some(contents) = exe_dir.parent()
        && contents.file_name().and_then(|n| n.to_str()) == Some("Contents")
    {
        let res = contents.join("Resources");
        dirs.push(res.join("KataGo"));
        dirs.push(res);
    }
    dirs.push(exe_dir.join("KataGo"));
    dirs.push(exe_dir);
    dirs
}

/// First sorted playing neural-net model inside `dirs` (excluding `.tmp.` and `"human"` models).
pub fn find_bundled_model_in(dirs: &[PathBuf]) -> Option<PathBuf> {
    find_model_in_dirs(dirs, false)
}

/// First sorted Human SL neural-net model inside `dirs` (excluding `.tmp.`).
pub fn find_bundled_human_model_in(dirs: &[PathBuf]) -> Option<PathBuf> {
    find_model_in_dirs(dirs, true)
}

fn find_model_in_dirs(dirs: &[PathBuf], want_human: bool) -> Option<PathBuf> {
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut matches: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                if !p.is_file() {
                    return false;
                }
                let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                    return false;
                };
                if name.contains(".tmp.") || !is_model_file(p) {
                    return false;
                }
                let is_human = name.to_ascii_lowercase().contains("human");
                is_human == want_human
            })
            .collect();
        matches.sort();
        if let Some(first) = matches.into_iter().next() {
            return Some(first);
        }
    }
    None
}

/// First bundled KataGo analysis config (`analysis_config.cfg`, then `analysis.cfg`) in `dirs`.
pub fn find_bundled_config_in(dirs: &[PathBuf]) -> Option<PathBuf> {
    for dir in dirs {
        for name in ["analysis_config.cfg", "analysis.cfg"] {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Locate a bundled playing model inside `bundled_engine_dirs()`.
pub fn find_bundled_model() -> Option<PathBuf> {
    find_bundled_model_in(&bundled_engine_dirs())
}

/// Locate a bundled Human SL model inside `bundled_engine_dirs()`.
pub fn find_bundled_human_model() -> Option<PathBuf> {
    find_bundled_human_model_in(&bundled_engine_dirs())
}

/// Locate a bundled analysis config inside `bundled_engine_dirs()`.
pub fn find_bundled_config() -> Option<PathBuf> {
    find_bundled_config_in(&bundled_engine_dirs())
}

/// Resolve playing model path: explicit -> `KATAGO_MODEL` -> bundled -> `~/.lanke` -> `~/.katrain`.
/// Strictly read-only.
pub fn resolve_default_model(explicit: &str) -> String {
    if !explicit.trim().is_empty() {
        return resolve_resource(explicit);
    }
    if let Some(p) = env_file_override(&["KATAGO_MODEL"]) {
        return p.to_string_lossy().into_owned();
    }
    if let Some(p) = find_bundled_model() {
        return p.to_string_lossy().into_owned();
    }
    if let Some(p) = find_bundled_model_in(&[lanke_data_dir(), legacy_katrain_data_dir()]) {
        return p.to_string_lossy().into_owned();
    }
    String::new()
}

/// Resolve Human SL model path: explicit -> `KATAGO_HUMAN_MODEL` -> bundled -> `~/.lanke` -> `~/.katrain`.
/// Strictly read-only.
pub fn resolve_default_human_model(explicit: &str) -> String {
    if !explicit.trim().is_empty() {
        return resolve_resource(explicit);
    }
    if let Some(p) = env_file_override(&["KATAGO_HUMAN_MODEL"]) {
        return p.to_string_lossy().into_owned();
    }
    if let Some(p) = find_bundled_human_model() {
        return p.to_string_lossy().into_owned();
    }
    if let Some(p) = find_bundled_human_model_in(&[lanke_data_dir(), legacy_katrain_data_dir()]) {
        return p.to_string_lossy().into_owned();
    }
    String::new()
}

/// Resolve analysis config path: explicit -> `KATAGO_CONFIG` -> bundled -> `~/.lanke` -> `~/.katrain`.
/// Strictly read-only.
pub fn resolve_default_config(explicit: &str) -> String {
    if !explicit.trim().is_empty() {
        return resolve_resource(explicit);
    }
    if let Some(p) = env_file_override(&["KATAGO_CONFIG"]) {
        return p.to_string_lossy().into_owned();
    }
    if let Some(p) = find_bundled_config() {
        return p.to_string_lossy().into_owned();
    }
    if let Some(p) = find_bundled_config_in(&[lanke_data_dir(), legacy_katrain_data_dir()]) {
        return p.to_string_lossy().into_owned();
    }
    String::new()
}

/// Returns `true` when `dir` looks like a valid `fjall` database directory.
pub fn is_valid_db_dir(dir: &Path) -> bool {
    dir.join("version").is_file() && dir.join("keyspaces").is_dir()
}

/// Locate a read-only bundled seed database inside the application bundle
/// (`Foo.app/Contents/Resources/db` on macOS or `<exe_dir>/db` for portable
/// builds). Intentionally never probes `current_dir()`.
pub fn find_bundled_seed_db() -> Option<PathBuf> {
    let exe_dir = current_exe_dir()?;
    if exe_dir.file_name().and_then(|n| n.to_str()) == Some("MacOS")
        && let Some(contents) = exe_dir.parent()
        && contents.file_name().and_then(|n| n.to_str()) == Some("Contents")
    {
        let mac_candidate = contents.join("Resources").join("db");
        if is_valid_db_dir(&mac_candidate) {
            return Some(mac_candidate);
        }
    }
    let sibling_candidate = exe_dir.join("db");
    if is_valid_db_dir(&sibling_candidate) {
        return Some(sibling_candidate);
    }
    None
}

/// Suppress blocking Windows OS DLL-error / crash message boxes so child
/// process load failures (e.g. missing `OpenCL.dll`) return exit code
/// `0xC0000135` cleanly for automatic fallback instead of stalling the user.
#[cfg(windows)]
pub fn suppress_windows_error_dialogs() {
    use std::sync::Once;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetErrorMode(mode: u32) -> u32;
    }
    const SEM_FAILCRITICALERRORS: u32 = 0x0001;
    const SEM_NOGPFAULTERRORBOX: u32 = 0x0002;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    });
}

#[cfg(not(windows))]
pub fn suppress_windows_error_dialogs() {}

/// Probe whether system `OpenCL.dll` can be loaded on Windows without triggering
/// an OS popup or searching untrusted app/CWD directories. Always returns `true`
/// on non-Windows platforms.
#[cfg(windows)]
pub fn windows_has_opencl_dll() -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(
            lp_lib_file_name: *const u16,
            h_file: *mut core::ffi::c_void,
            dw_flags: u32,
        ) -> *mut core::ffi::c_void;
        fn FreeLibrary(h_lib_module: *mut core::ffi::c_void) -> i32;
    }
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
    suppress_windows_error_dialogs();
    const DLL: [u16; 11] = [
        b'O' as u16,
        b'p' as u16,
        b'e' as u16,
        b'n' as u16,
        b'C' as u16,
        b'L' as u16,
        b'.' as u16,
        b'd' as u16,
        b'l' as u16,
        b'l' as u16,
        0,
    ];
    unsafe {
        let handle = LoadLibraryExW(
            DLL.as_ptr(),
            core::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if handle.is_null() {
            false
        } else {
            let _ = FreeLibrary(handle);
            true
        }
    }
}

#[cfg(not(windows))]
pub fn windows_has_opencl_dll() -> bool {
    true
}

#[cfg(target_os = "linux")]
fn linux_dlopen_available(soname: &core::ffi::CStr) -> bool {
    const RTLD_LAZY: core::ffi::c_int = 1;
    unsafe extern "C" {
        fn dlopen(
            filename: *const core::ffi::c_char,
            flags: core::ffi::c_int,
        ) -> *mut core::ffi::c_void;
        fn dlclose(handle: *mut core::ffi::c_void) -> core::ffi::c_int;
    }
    unsafe {
        let handle = dlopen(soname.as_ptr(), RTLD_LAZY);
        if handle.is_null() {
            false
        } else {
            let _ = dlclose(handle);
            true
        }
    }
}

/// Returns `true` on Linux when running an official KataGo AppImage without
/// usable FUSE (`/dev/fuse` inaccessible or `libfuse.so.2` missing) and the
/// user has not already set `APPIMAGE_EXTRACT_AND_RUN`.
#[cfg(target_os = "linux")]
pub fn linux_needs_appimage_extract_and_run() -> bool {
    if std::env::var_os("APPIMAGE_EXTRACT_AND_RUN").is_some() {
        return false;
    }
    std::fs::File::open("/dev/fuse").is_err() || !linux_dlopen_available(c"libfuse.so.2")
}

#[cfg(not(target_os = "linux"))]
pub fn linux_needs_appimage_extract_and_run() -> bool {
    false
}

/// Inject `APPIMAGE_EXTRACT_AND_RUN=1` when Linux lacks usable FUSE so
/// bundled AppImage KataGo binaries still launch cleanly.
#[cfg(target_os = "linux")]
pub fn apply_linux_appimage_env(cmd: &mut Command) {
    if linux_needs_appimage_extract_and_run() {
        cmd.env("APPIMAGE_EXTRACT_AND_RUN", "1");
    }
}

#[cfg(not(target_os = "linux"))]
pub fn apply_linux_appimage_env(_cmd: &mut Command) {}

fn dir_has_icd_file(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let p = entry.path();
        p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("icd"))
    })
}

/// Pure helper checking whether OpenCL ICD vendor descriptors exist on Linux.
pub fn linux_has_opencl_icd_in(vendor_dirs: &[PathBuf], env_override: Option<&Path>) -> bool {
    if let Some(p) = env_override {
        if p.is_file() {
            return true;
        }
        if p.is_dir() {
            return dir_has_icd_file(p);
        }
        return false;
    }
    vendor_dirs.iter().any(|d| dir_has_icd_file(d))
}

/// Cross-platform read-only check for a usable system OpenCL runtime/ICD.
/// Windows probes `System32\OpenCL.dll` via `LoadLibraryExW`; Linux checks
/// `OCL_ICD_VENDORS` and standard OpenCL vendor `.icd` directories.
pub fn system_has_opencl() -> bool {
    #[cfg(windows)]
    {
        windows_has_opencl_dll()
    }
    #[cfg(target_os = "linux")]
    {
        let env_override = std::env::var_os("OCL_ICD_VENDORS")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let dirs = [
            PathBuf::from("/etc/OpenCL/vendors"),
            PathBuf::from("/usr/share/OpenCL/vendors"),
        ];
        if !linux_has_opencl_icd_in(&dirs, env_override.as_deref()) {
            return false;
        }
        // Verify at least one advertised vendor ICD library is actually loadable
        // (avoids false positives when an old GPU driver left a stale *.icd file).
        linux_any_icd_loadable(&dirs, env_override.as_deref())
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        true
    }
}

#[cfg(target_os = "linux")]
fn linux_any_icd_loadable(vendor_dirs: &[PathBuf], env_override: Option<&Path>) -> bool {
    let mut icd_files: Vec<PathBuf> = Vec::new();
    let collect_dir = |dir: &Path, out: &mut Vec<PathBuf>| {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("icd"))
                {
                    out.push(p);
                }
            }
        }
    };
    if let Some(p) = env_override {
        if p.is_file() {
            icd_files.push(p.to_path_buf());
        } else if p.is_dir() {
            collect_dir(p, &mut icd_files);
        }
    } else {
        for d in vendor_dirs {
            collect_dir(d, &mut icd_files);
        }
    }
    for icd in icd_files {
        let Ok(content) = std::fs::read_to_string(&icd) else {
            continue;
        };
        let Some(lib_name) = content.lines().map(str::trim).find(|l| !l.is_empty()) else {
            continue;
        };
        if let Ok(c_name) = std::ffi::CString::new(lib_name)
            && linux_dlopen_available(&c_name)
        {
            return true;
        }
    }
    false
}

/// Ordered bundled KataGo executable names for `os`, preferring the bundled
/// Eigen AVX2 CPU binary on Windows/Linux when OpenCL is unavailable.
pub fn bundled_katago_exe_names(os: &str, opencl_available: bool) -> &'static [&'static str] {
    match (os, opencl_available) {
        ("windows", true) => &[
            "katago.exe",
            "KataGo/katago.exe",
            "lanke/KataGo/katago.exe",
            "katago-eigen.exe",
            "KataGo/katago-eigen.exe",
            "lanke/KataGo/katago-eigen.exe",
        ],
        ("windows", false) => &[
            "katago-eigen.exe",
            "KataGo/katago-eigen.exe",
            "lanke/KataGo/katago-eigen.exe",
            "katago.exe",
            "KataGo/katago.exe",
            "lanke/KataGo/katago.exe",
        ],
        ("linux", true) => &[
            "katago",
            "KataGo/katago",
            "lanke/KataGo/katago",
            "katago-eigen",
            "KataGo/katago-eigen",
            "lanke/KataGo/katago-eigen",
        ],
        ("linux", false) => &[
            "katago-eigen",
            "KataGo/katago-eigen",
            "lanke/KataGo/katago-eigen",
            "katago",
            "KataGo/katago",
            "lanke/KataGo/katago",
        ],
        ("macos", _) => &[
            "katago",
            "KataGo/katago",
            "lanke/KataGo/katago",
            "katago-osx",
        ],
        _ => &[
            "katago",
            "KataGo/katago",
            "lanke/KataGo/katago",
            "katago-eigen",
            "KataGo/katago-eigen",
            "lanke/KataGo/katago-eigen",
        ],
    }
}

/// Locate a bundled Eigen AVX2 CPU fallback executable inside `dirs`.
pub fn find_bundled_eigen_katago_in(dirs: &[PathBuf], os: &str) -> Option<PathBuf> {
    let name = if os == "windows" {
        "katago-eigen.exe"
    } else {
        "katago-eigen"
    };
    for dir in dirs {
        let candidate = dir.join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Locate a bundled Eigen AVX2 CPU fallback executable inside `bundled_engine_dirs()`.
pub fn find_bundled_eigen_katago() -> Option<PathBuf> {
    find_bundled_eigen_katago_in(&bundled_engine_dirs(), std::env::consts::OS)
}

/// Convert a discovered Eigen fallback path into a portable config value when
/// it resides in a standard bundle `KataGo/` subfolder (or clear to `""` when
/// `OpenCL.dll` is absent so `find_katago("")` picks Eigen automatically).
fn portable_eigen_config_value(eigen_exe: &Path, bundled_dirs: &[PathBuf], os: &str, opencl_available: bool) -> String {
    if !opencl_available && bundled_dirs.iter().any(|d| eigen_exe.parent() == Some(d.as_path())) {
        return String::new();
    }
    let exe_name = if os == "windows" {
        "katago-eigen.exe"
    } else {
        "katago-eigen"
    };
    if eigen_exe.file_name().and_then(|n| n.to_str()) == Some(exe_name)
        && eigen_exe
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            == Some("KataGo")
        && bundled_dirs.iter().any(|d| eigen_exe.parent() == Some(d.as_path()))
    {
        return format!("KataGo/{exe_name}");
    }
    eigen_exe.to_string_lossy().into_owned()
}

/// Locate an Eigen AVX2 CPU fallback for `explicit` (handles empty config, saved
/// bundled paths, and sibling `katago-eigen(.exe)` next to the configured exe).
/// Returns `(resolved_path, portable_config_value)`.
pub fn find_eigen_fallback_for_config(explicit: &str) -> Option<(PathBuf, String)> {
    let bundled = bundled_engine_dirs();
    let os = std::env::consts::OS;
    let has_ocl = system_has_opencl();
    if explicit.trim().is_empty() {
        let p = find_bundled_eigen_katago_in(&bundled, os)?;
        let val = portable_eigen_config_value(&p, &bundled, os, has_ocl);
        return Some((p, val));
    }
    let resolved = find_katago(explicit).ok()?;
    if let Some(parent) = resolved.parent() {
        let sibling_name = if os == "windows" {
            "katago-eigen.exe"
        } else {
            "katago-eigen"
        };
        let sibling = parent.join(sibling_name);
        if sibling != resolved && is_executable(&sibling) {
            let val = portable_eigen_config_value(&sibling, &bundled, os, has_ocl);
            return Some((sibling, val));
        }
        let canon_parent = parent.canonicalize().unwrap_or_else(|_| parent.to_path_buf());
        let in_bundle = bundled
            .iter()
            .any(|d| d.canonicalize().unwrap_or_else(|_| d.clone()) == canon_parent);
        if in_bundle && let Some(p) = find_bundled_eigen_katago_in(&bundled, os) {
            let val = portable_eigen_config_value(&p, &bundled, os, has_ocl);
            return Some((p, val));
        }
    }
    None
}

/// Locate the katago executable (`engine.py:83-107` + env/GUI-bundle enhancements):
/// 1. Explicit `config.katago` (supports `~/`, full paths, or bare command names on `PATH`);
/// 2. Environment variables (`KATAGO_PATH`, `KATAGO_BIN`, `KATAGO`);
/// 3. Bundled relative paths (`Contents/MacOS`, `Contents/Resources`, cwd);
/// 4. `PATH` search plus well-known Homebrew / MacPorts / `~/.local/bin` / `~/.lanke` / `~/.katrain` dirs
///    (crucial on macOS when launched from Finder where `PATH` is stripped to `/usr/bin:/bin`).
pub fn find_katago(explicit: &str) -> Result<PathBuf, EngineError> {
    let expanded = expand_home(explicit);
    let explicit = expanded.trim();
    if !explicit.is_empty() {
        let path = Path::new(explicit);
        if path.parent().is_some_and(|p| !p.as_os_str().is_empty()) {
            if is_executable(path) {
                return Ok(path.to_path_buf());
            }
            if !path.is_absolute() {
                for dir in resource_search_dirs() {
                    let candidate = dir.join(path);
                    if is_executable(&candidate) {
                        return Ok(candidate);
                    }
                }
            }
            return Err(EngineError::ExecutableNotFound(explicit.to_string()));
        }
        // Bare name: search PATH + well-known install directories.
        return search_path_for(explicit).ok_or_else(|| {
            EngineError::ExecutableNotFound(format!("{explicit} not found on PATH"))
        });
    }

    // Check dedicated environment variables before scanning bundle/PATH.
    let env_vals: Vec<String> = KATAGO_ENV_VARS
        .iter()
        .filter_map(|v| std::env::var_os(v).map(|s| s.to_string_lossy().into_owned()))
        .collect();
    if let Some(found) = find_katago_from_env_values(&env_vals, &known_search_dirs()) {
        return Ok(found);
    }

    let exe_names = bundled_katago_exe_names(std::env::consts::OS, system_has_opencl());
    for dir in resource_search_dirs() {
        for name in exe_names {
            let candidate = dir.join(name);
            if is_executable(&candidate) {
                return Ok(candidate);
            }
        }
    }
    let fallback = if cfg!(windows) {
        "katago.exe"
    } else {
        "katago"
    };
    search_path_for(fallback)
        .ok_or_else(|| EngineError::ExecutableNotFound("not found in PATH or bundled folders".into()))
}

/// Resolve the first valid executable from a list of env-var values (pure, testable).
pub fn find_katago_from_env_values(values: &[String], search_dirs: &[PathBuf]) -> Option<PathBuf> {
    for raw in values {
        let expanded = expand_home(raw);
        let trimmed = expanded.trim();
        if trimmed.is_empty() {
            continue;
        }
        let path = Path::new(trimmed);
        if path.parent().is_some_and(|p| !p.as_os_str().is_empty()) {
            if is_executable(path) {
                return Some(path.to_path_buf());
            }
        } else if let Some(found) = search_in_paths(trimmed, search_dirs) {
            return Some(found);
        }
    }
    None
}

/// `PATH` entries plus well-known Homebrew / MacPorts / user install dirs.
pub fn known_search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if cfg!(target_os = "macos") {
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
        dirs.push(PathBuf::from("/opt/local/bin"));
    } else if cfg!(windows) {
        dirs.push(PathBuf::from(r"C:\Program Files\KataGo"));
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local_app_data).join("KataGo"));
        }
    } else if cfg!(unix) {
        dirs.push(PathBuf::from("/usr/local/bin"));
    }
    if let Some(home) = dirs::home_dir() {
        dirs.push(home.join(".local").join("bin"));
        dirs.push(home.join(".lanke"));
        dirs.push(home.join(".katrain"));
    }
    dirs
}

fn search_path_for(name: &str) -> Option<PathBuf> {
    search_in_paths(name, &known_search_dirs())
}

/// First executable `name` found among `dirs` (kept separate for testability).
pub fn search_in_paths(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter().map(|d| d.join(name)).find(|p| is_executable(p))
}

pub(crate) fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// One locally discovered KataGo asset (M5-41; upstream
/// `BaseConfigPopup.check_models` / `check_katas`, `popups.py:590-712`):
/// `source` is the scanned directory it was found in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredAsset {
    pub path: std::path::PathBuf,
    pub source: String,
}

/// Scan every root (non-recursive) for files accepted by `matcher`
/// (M5-41 core, pure over the filesystem):
/// * a root that is a FILE scans its parent directory (upstream
///   `os.path.split` on configured paths, `popups.py:627-628`); a root that
///   is MISSING contributes nothing — scanning the parent of a nonexistent
///   path would list unrelated files (P2 REVIEW_FIXES);
/// * scanned directories and results are deduplicated by canonical path when
///   `canonicalize` succeeds (falling back to the literal path), so symlinked
///   roots (e.g. `/tmp` → `/private/tmp`) never yield duplicate entries;
/// * `.tmp.`-marked names (partial downloads) are ignored (upstream filter);
/// * results are sorted by path.
fn discover_in_roots<F: Fn(&Path) -> bool>(roots: &[PathBuf], matcher: F) -> Vec<DiscoveredAsset> {
    // canonical identity of an already-scanned directory
    let mut scanned: Vec<PathBuf> = Vec::new();
    let mut assets: Vec<DiscoveredAsset> = Vec::new();
    for root in roots {
        let dir = if root.is_dir() {
            Some(root.clone())
        } else if root.is_file() {
            root.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_path_buf)
        } else {
            // P2: missing root — do not fall through to its parent
            continue;
        };
        let Some(dir) = dir else { continue };
        let canonical_dir = dir.canonicalize().unwrap_or_else(|_| dir.clone());
        if !dir.is_dir() || scanned.contains(&canonical_dir) {
            continue;
        }
        scanned.push(canonical_dir);
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.contains(".tmp."))
            {
                continue;
            }
            if matcher(&path) {
                assets.push(DiscoveredAsset {
                    path,
                    source: dir.to_string_lossy().into_owned(),
                });
            }
        }
    }
    assets.sort_by(|a, b| a.path.cmp(&b.path));
    // dedupe by canonical identity (symlinked roots may list the same file
    // through two literal paths); `retain` keeps the first, sorted literal
    let mut seen: Vec<PathBuf> = Vec::new();
    assets.retain(|asset| {
        let key = asset
            .path
            .canonicalize()
            .unwrap_or_else(|_| asset.path.clone());
        if seen.contains(&key) {
            false
        } else {
            seen.push(key);
            true
        }
    });
    assets
}

/// `katago*` executable file, archives excluded (upstream `check_katas`
/// glob `katago*` + `not f.endswith(".zip")`, `popups.py:693-698`).
/// P2 REVIEW_FIXES: on Windows only `.exe` / `.bat` / `.cmd` extensions are
/// launchable — a bare `katago` file would be listed but never run.
fn is_katago_binary(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    let base_ok = lower.starts_with("katago") && !lower.ends_with(".zip") && is_executable(path);
    #[cfg(windows)]
    {
        base_ok
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "exe" | "bat" | "cmd"))
    }
    #[cfg(not(windows))]
    {
        base_ok
    }
}

/// Model network file: `.bin.gz` / `.txt.gz` / `.bin`
/// (upstream `check_models` glob `*.bin.gz` / `*.txt.gz`, `popups.py:633-638`;
/// P2 REVIEW_FIXES: `.txt.gz` added, and the old `.bin.txt` acceptance
/// dropped — it is not in the upstream glob and mislists plain text files
/// like `notes.bin.txt`; the uncompressed `.bin` form is kept since KataGo
/// loads it directly).
fn is_model_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".bin.gz") || lower.ends_with(".txt.gz") || lower.ends_with(".bin")
}

/// Locate katago binaries on this machine (M5-41): the `KATAGO_PATH` /
/// `KATAGO_BIN` / `KATAGO` environment variables (same list as
/// [`KATAGO_ENV_VARS`] used by [`find_katago`]), then the shared search
/// directories from [`known_search_dirs`] (PATH entries, Homebrew/MacPorts,
/// `~/.local/bin`, `~/.lanke`, `~/.katrain`).
pub fn discover_local_binaries() -> Vec<DiscoveredAsset> {
    let mut roots: Vec<PathBuf> = Vec::new();
    for var in KATAGO_ENV_VARS {
        if let Some(val) = std::env::var_os(var) {
            let expanded = expand_home(&val.to_string_lossy());
            if !expanded.trim().is_empty() {
                roots.push(PathBuf::from(expanded.trim()));
            }
        }
    }
    roots.extend(bundled_engine_dirs());
    roots.extend(known_search_dirs());
    discover_in_roots(&roots, is_katago_binary)
}

/// Locate model network files on this machine (M5-41): the `KATAGO_MODEL` /
/// `KATAGO_HUMAN_MODEL` variables, bundled `KataGo/` directories, the LanKe
/// data folder with its distributed-training model subdirectories
/// (`~/.lanke/katago_contribute/kata1/models`, `~/.lanke/kata1/models`,
/// `~/.lanke/models`), legacy `~/.katrain/...` read-only fallback, then the
/// shared search directories.
pub fn discover_local_models() -> Vec<DiscoveredAsset> {
    let mut roots: Vec<PathBuf> = Vec::new();
    for var in ["KATAGO_MODEL", "KATAGO_HUMAN_MODEL"] {
        if let Some(val) = std::env::var_os(var) {
            let expanded = expand_home(&val.to_string_lossy());
            if !expanded.trim().is_empty() {
                roots.push(PathBuf::from(expanded.trim()));
            }
        }
    }
    roots.extend(bundled_engine_dirs());
    if let Some(home) = dirs::home_dir() {
        for folder in [".lanke", ".katrain"] {
            let data = home.join(folder);
            roots.push(data.join("katago_contribute").join("kata1").join("models"));
            roots.push(data.join("kata1").join("models"));
            roots.push(data.join("models"));
            roots.push(data);
        }
    }
    roots.extend(known_search_dirs());
    discover_in_roots(&roots, is_model_file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "kata-engine-local-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn search_in_paths_finds_executable() {
        let dir = temp_dir("search");
        let exe = dir.join("fakekatago");
        std::fs::write(&exe, b"#!/bin/sh\nexit 0\n").expect("write script");
        make_executable(&exe);
        let found = search_in_paths("fakekatago", &[dir.clone(), dir.join("nope")]);
        assert_eq!(found, Some(exe));
        assert_eq!(search_in_paths("other", std::slice::from_ref(&dir)), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    fn make_executable(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    #[cfg(not(unix))]
    fn make_executable(_path: &Path) {}

    #[test]
    fn explicit_missing_exe_is_rejected() {
        let err = find_katago("/definitely/not/here/katago").unwrap_err();
        assert!(matches!(err, EngineError::ExecutableNotFound(_)));
    }

    #[test]
    fn env_override_values_resolve_paths_and_bare_names() {
        let dir = temp_dir("env");
        let exe = dir.join("my-katago");
        std::fs::write(&exe, b"#!/bin/sh\nexit 0\n").expect("write");
        make_executable(&exe);

        // Full path in env var wins over empty entries.
        let found =
            find_katago_from_env_values(&[String::new(), exe.to_string_lossy().into_owned()], &[]);
        assert_eq!(found, Some(exe.clone()));

        // Bare command name in env var resolves through search_dirs.
        let found_bare =
            find_katago_from_env_values(&["my-katago".to_string()], std::slice::from_ref(&dir));
        assert_eq!(found_bare, Some(exe));

        // Non-existent env value is skipped cleanly.
        assert_eq!(
            find_katago_from_env_values(&["/no/such/katago".to_string()], &[]),
            None
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn argv_for_local_backend() {
        let dir = temp_dir("argv");
        let exe = dir.join("katago");
        std::fs::write(&exe, b"bin").expect("write");
        let model = dir.join("model.bin");
        std::fs::write(&model, b"model").expect("write");
        let cfg = dir.join("analysis.cfg");
        std::fs::write(&cfg, b"cfg").expect("write");
        let human = dir.join("human.bin");
        std::fs::write(&human, b"human").expect("write");

        let config = EngineConfig {
            katago: exe.to_string_lossy().into_owned(),
            model: model.to_string_lossy().into_owned(),
            humanlike_model: human.to_string_lossy().into_owned(),
            config: cfg.to_string_lossy().into_owned(),
            ..EngineConfig::default()
        };
        make_executable(&exe);
        let transport = LocalProcessTransport::from_config(&config).expect("transport builds");
        assert_eq!(transport.engine_type(), "local");
        assert_eq!(transport.human_model_configured(), Some(true));
        let line = transport.command_line();
        assert!(line.contains(" analysis -model "), "got: {line}");
        assert!(line.contains("-human-model"), "got: {line}");
        assert!(line.contains("-config "), "got: {line}");
        assert!(
            line.contains("-override-config homeDataDir="),
            "got: {line}"
        );
        assert!(!line.contains(" -c "), "no shell wrapping: {line}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_human_model_downgrades_cleanly() {
        let dir = temp_dir("nohuman");
        let exe = dir.join("katago");
        std::fs::write(&exe, b"bin").expect("write");
        make_executable(&exe);
        let config = EngineConfig {
            katago: exe.to_string_lossy().into_owned(),
            model: String::new(),
            humanlike_model: dir.join("absent.bin").to_string_lossy().into_owned(),
            config: String::new(),
            ..EngineConfig::default()
        };
        let transport = LocalProcessTransport::from_config(&config).expect("transport builds");
        assert_eq!(transport.human_model_configured(), Some(false));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn custom_backend_uses_shell_command() {
        let config = EngineConfig {
            backend: "custom".into(),
            altcommand: "python fake_katago.py --port 8080".into(),
            ..EngineConfig::default()
        };
        let transport = LocalProcessTransport::from_config(&config).expect("transport builds");
        assert_eq!(
            transport.command_line(),
            "python fake_katago.py --port 8080"
        );
        let empty = EngineConfig {
            backend: "custom".into(),
            ..EngineConfig::default()
        };
        assert!(matches!(
            LocalProcessTransport::from_config(&empty),
            Err(EngineError::InvalidConfig(_))
        ));
    }

    #[test]
    fn exception_lines_detected() {
        assert!(is_katago_exception(
            "Uncaught exception in thread: std::runtime_error"
        ));
        assert!(is_katago_exception(
            "terminate called ... what():  bad alloc"
        ));
        assert!(!is_katago_exception("{\"id\":\"QUERY:1\"}"));
    }

    #[test]
    fn is_model_file_accepts_known_network_extensions() {
        // name-based check, case-insensitive (upstream glob parity)
        assert!(is_model_file(Path::new("kata1-b18c384nbt.bin.gz")));
        assert!(is_model_file(Path::new("kata1-b40c384-s1.txt.gz")));
        assert!(is_model_file(Path::new("g170-b15.bin")));
        assert!(is_model_file(Path::new("weights.BIN")));
        assert!(is_model_file(Path::new("weights.BIN.GZ")));
        // archives, notes, and bare directory names are not model networks
        assert!(!is_model_file(Path::new("katago.zip")));
        assert!(!is_model_file(Path::new("notes.txt")));
        assert!(!is_model_file(Path::new("some/directory")));
        assert!(!is_model_file(Path::new("b10c384.bin.txt")));
    }

    #[test]
    fn weight_version_hints_are_distinct_and_actionable() {
        use crate::diagnostics::WeightVersionError;
        let too_new = weight_version_hint(WeightVersionError::TooNew);
        assert!(too_new.contains("升级 KataGo"), "{too_new}");
        let too_old = weight_version_hint(WeightVersionError::TooOld);
        assert!(too_old.contains("更换较新的权重"), "{too_old}");
        let invalid = weight_version_hint(WeightVersionError::Invalid);
        assert!(invalid.contains(".bin.gz"), "{invalid}");
    }

    #[test]
    fn stderr_lines_gain_weight_generation_hints() {
        // normal lines pass through untouched
        assert_eq!(
            annotate_stderr_line("Loaded model in 3.21s"),
            "Loaded model in 3.21s"
        );
        // each real KataGo wording keeps its original text and gains a hint
        let too_new = annotate_stderr_line(
            "This neural net requires a newer KataGo version. Obtain a newer KataGo at https://github.com/lightvector/KataGo/releases",
        );
        assert!(
            too_new.starts_with("This neural net requires a newer"),
            "{too_new}"
        );
        assert!(
            too_new.contains("—— 权重文件版本比当前 KataGo 更新"),
            "{too_new}"
        );
        let too_old = annotate_stderr_line(
            "This neural net is from an extremely old version of KataGo and is no longer supported by the engine.",
        );
        assert!(too_old.contains("—— 权重文件版本过旧"), "{too_old}");
        let invalid = annotate_stderr_line(
            "This neural net is an invalid version, you probably specified the wrong file.",
        );
        assert!(
            invalid.contains("—— 该文件不是有效的 KataGo 权重"),
            "{invalid}"
        );
    }

    #[test]
    fn discover_in_roots_finds_binaries_and_dedupes() {
        let dir = temp_dir("discover-bin");
        let katago = dir.join("katago");
        std::fs::write(&katago, b"bin").expect("write");
        let custom = dir.join("katago-custom-bs50");
        std::fs::write(&custom, b"bin").expect("write");
        std::fs::write(dir.join("katago.zip"), b"zip").expect("write archive");
        std::fs::write(dir.join("other-engine"), b"bin").expect("write");
        #[cfg(unix)]
        {
            make_executable(&katago);
            make_executable(&custom);
        }
        // non-executable katago-named file is skipped on unix
        std::fs::write(dir.join("katago-notexec"), b"bin").expect("write");

        // file root → scans the parent; overlapping roots deduplicated
        let roots = vec![
            katago.clone(),
            dir.clone(),
            dir.join("missing"),
            dir.clone(),
        ];
        let found = discover_in_roots(&roots, is_katago_binary);
        let paths: Vec<&PathBuf> = found.iter().map(|a| &a.path).collect();
        if cfg!(unix) {
            assert_eq!(paths, vec![&katago, &custom], "found: {found:?}");
        } else {
            // windows: every matching name counts as executable
            let names: Vec<String> = found
                .iter()
                .map(|a| a.path.file_name().unwrap().to_string_lossy().into_owned())
                .collect();
            assert!(names.contains(&"katago".to_string()), "found: {found:?}");
            assert!(
                names.contains(&"katago-custom-bs50".to_string()),
                "found: {found:?}"
            );
            assert!(!names.iter().any(|n| n.ends_with(".zip")));
        }
        // source label is the scanned directory, output sorted by path
        assert!(found.iter().all(|a| a.source == dir.to_string_lossy()));
        let mut sorted = found.clone();
        sorted.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(found, sorted);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn discover_in_roots_finds_models_with_tmp_filter() {
        let dir = temp_dir("discover-model");
        let m1 = dir.join("kata1-b18c384nbt.bin.gz");
        std::fs::write(&m1, b"model").expect("write");
        // P2: `.txt.gz` is part of the upstream glob (`*.txt.gz`)
        let m2 = dir.join("kata1-b40c384-s1.txt.gz");
        std::fs::write(&m2, b"model").expect("write");
        let m3 = dir.join("g170-b15.bin");
        std::fs::write(&m3, b"model").expect("write");
        // skipped: wrong extension and partial-download temp files
        std::fs::write(dir.join("notes.txt"), b"x").expect("write");
        // P2: `*.bin.txt` is NOT in the upstream glob — a text note must not
        // be mislisted as a model network
        std::fs::write(dir.join("b10c384.bin.txt"), b"x").expect("write");
        std::fs::write(dir.join("partial.bin.gz.abc.tmp.123"), b"x").expect("write");
        std::fs::write(dir.join("model.tmp.download"), b"x").expect("write");

        let found = discover_in_roots(std::slice::from_ref(&dir), is_model_file);
        let paths: Vec<&PathBuf> = found.iter().map(|a| &a.path).collect();
        // already sorted by path: g… < kata1-b18… < kata1-b40…
        assert_eq!(paths, vec![&m3, &m1, &m2], "found: {found:?}");
        // duplicate root appears once
        let twice = discover_in_roots(&[dir.clone(), dir.clone()], is_model_file);
        assert_eq!(twice.len(), 3);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn discover_in_roots_ignores_missing_roots_parent() {
        // P2: a configured-but-nonexistent path must not fall through to its
        // parent — that would list unrelated files the user never pointed at.
        let dir = temp_dir("discover-missing");
        let model = dir.join("kata1-b18c384nbt.bin.gz");
        std::fs::write(&model, b"model").expect("write");
        let found = discover_in_roots(
            &[dir.join("definitely").join("not").join("here")],
            is_model_file,
        );
        assert!(found.is_empty(), "found: {found:?}");
        // …while an existing FILE root still scans its parent (upstream parity)
        let via_file = discover_in_roots(std::slice::from_ref(&model), is_model_file);
        assert_eq!(via_file.len(), 1);
        assert_eq!(via_file[0].path, model);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn discover_in_roots_dedupes_symlinked_roots_and_results() {
        // P2: the same directory reachable through a symlinked root must be
        // scanned once and its files listed once.
        let dir = temp_dir("discover-symlink");
        let real = dir.join("real");
        let link = dir.join("link");
        std::fs::create_dir_all(&real).expect("mkdir");
        std::fs::write(real.join("kata1-b18c384nbt.bin.gz"), b"model").expect("write");
        std::os::unix::fs::symlink(&real, &link).expect("symlink");

        let found = discover_in_roots(&[real.clone(), link.clone()], is_model_file);
        assert_eq!(found.len(), 1, "symlink duplicate: {found:?}");

        // a root pointing AT a file through a symlink also collapses with the
        // literal parent scan
        let via_link =
            discover_in_roots(&[real, link.join("kata1-b18c384nbt.bin.gz")], is_model_file);
        assert_eq!(via_link.len(), 1, "symlink duplicate: {via_link:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    // NOTE: `discover_local_binaries()` / `discover_local_models()` are thin
    // wrappers over `discover_in_roots` + env/known dirs and are intentionally
    // NOT smoke-tested here: scrubbing `KATAGO_*` env vars is `unsafe` in
    // edition 2024 and reading the real home directory is off-limits for tests.

    #[test]
    fn bundled_model_human_and_config_discovery() {
        let root = temp_dir("bundled-discovery");
        let empty = root.join("empty");
        let kg = root.join("Contents").join("Resources").join("KataGo");
        std::fs::create_dir_all(&empty).expect("mkdir empty");
        std::fs::create_dir_all(&kg).expect("mkdir kg");

        let main_model = kg.join("b10c512h8nbt3tflrs-fson-silu-rsnh.bin.gz");
        let human_model = kg.join("b18c384nbt-humanv0.bin.gz");
        let tmp_model = kg.join("aaa.bin.gz.tmp.1");
        let cfg_short = kg.join("analysis.cfg");
        let cfg_long = kg.join("analysis_config.cfg");

        std::fs::write(&main_model, b"main").unwrap();
        std::fs::write(&human_model, b"human").unwrap();
        std::fs::write(&tmp_model, b"tmp").unwrap();
        std::fs::write(&cfg_short, b"short").unwrap();
        std::fs::write(&cfg_long, b"long").unwrap();

        let dirs = vec![empty, kg];
        assert_eq!(find_bundled_model_in(&dirs), Some(main_model));
        assert_eq!(find_bundled_human_model_in(&dirs), Some(human_model));
        // Prefers analysis_config.cfg over analysis.cfg inside the same dir.
        assert_eq!(find_bundled_config_in(&dirs), Some(cfg_long));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn bundled_katago_exe_names_and_eigen_discovery() {
        let win_ocl = bundled_katago_exe_names("windows", true);
        assert_eq!(win_ocl[0], "katago.exe");
        assert!(win_ocl.contains(&"KataGo/katago-eigen.exe"));

        let win_no_ocl = bundled_katago_exe_names("windows", false);
        assert_eq!(win_no_ocl[0], "katago-eigen.exe");
        assert_eq!(win_no_ocl[1], "KataGo/katago-eigen.exe");
        assert!(win_no_ocl.contains(&"KataGo/katago.exe"));

        let dir = temp_dir("bundled-eigen");
        let eigen_win = dir.join("katago-eigen.exe");
        std::fs::write(&eigen_win, b"eigen").unwrap();
        make_executable(&eigen_win);
        assert_eq!(
            find_bundled_eigen_katago_in(std::slice::from_ref(&dir), "windows"),
            Some(eigen_win)
        );
        assert_eq!(
            find_bundled_eigen_katago_in(std::slice::from_ref(&dir), "linux"),
            None
        );

        let kg_dir = dir.join("KataGo");
        std::fs::create_dir_all(&kg_dir).unwrap();
        let ocl_exe = kg_dir.join("katago.exe");
        let eigen_kg = kg_dir.join("katago-eigen.exe");
        std::fs::write(&ocl_exe, b"ocl").unwrap();
        std::fs::write(&eigen_kg, b"eigen").unwrap();
        make_executable(&ocl_exe);
        make_executable(&eigen_kg);

        assert_eq!(
            portable_eigen_config_value(&eigen_kg, std::slice::from_ref(&kg_dir), "windows", true),
            "KataGo/katago-eigen.exe"
        );
        assert_eq!(
            portable_eigen_config_value(&eigen_kg, std::slice::from_ref(&kg_dir), "windows", false),
            ""
        );
        if cfg!(windows) {
            let found = find_eigen_fallback_for_config(&ocl_exe.to_string_lossy());
            assert_eq!(found.map(|(p, _)| p), Some(eigen_kg));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn linux_opencl_icd_and_exe_ordering() {
        let linux_ocl = bundled_katago_exe_names("linux", true);
        assert_eq!(linux_ocl[0], "katago");
        assert!(linux_ocl.contains(&"KataGo/katago-eigen"));

        let linux_no_ocl = bundled_katago_exe_names("linux", false);
        assert_eq!(linux_no_ocl[0], "katago-eigen");
        assert_eq!(linux_no_ocl[1], "KataGo/katago-eigen");
        assert!(linux_no_ocl.contains(&"KataGo/katago"));

        let root = temp_dir("linux-icd");
        let empty = root.join("empty");
        let populated = root.join("vendors");
        let icd_file = populated.join("nvidia.icd");
        std::fs::create_dir_all(&empty).unwrap();
        std::fs::create_dir_all(&populated).unwrap();
        assert!(!linux_has_opencl_icd_in(std::slice::from_ref(&empty), None));
        std::fs::write(&icd_file, b"libnvidia-opencl.so.1\n").unwrap();
        assert!(linux_has_opencl_icd_in(&[empty.clone(), populated.clone()], None));
        assert!(linux_has_opencl_icd_in(&[], Some(&icd_file)));
        assert!(!linux_has_opencl_icd_in(
            std::slice::from_ref(&populated),
            Some(&empty)
        ));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn lanke_data_dir_and_bundled_exe_names_rebranded() {
        assert!(lanke_data_dir().ends_with(".lanke"));
        assert!(legacy_katrain_data_dir().ends_with(".katrain"));
        for os in ["windows", "linux", "macos", "other"] {
            for opencl in [true, false] {
                let names = bundled_katago_exe_names(os, opencl);
                assert!(
                    names.iter().all(|n| !n.contains("katrain/")),
                    "found legacy katrain/ exe path for ({os}, {opencl}): {names:?}"
                );
            }
        }
    }
}
