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
            let model_raw = if config.model.trim().is_empty() {
                env_file_override(&["KATAGO_MODEL"])
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                config.model.clone()
            };
            let cfg_raw = if config.config.trim().is_empty() {
                env_file_override(&["KATAGO_CONFIG"])
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                config.config.clone()
            };
            let mut argv = vec![
                exe.to_string_lossy().into_owned(),
                "analysis".to_string(),
                "-model".to_string(),
                resolve_resource(&model_raw),
            ];
            let human_raw = if config.humanlike_model.trim().is_empty() {
                env_file_override(&["KATAGO_HUMAN_MODEL"])
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                config.humanlike_model.clone()
            };
            let human = resolve_resource(&human_raw);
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
            argv.push(resolve_resource(&cfg_raw));
            argv.push("-override-config".to_string());
            argv.push(format!(
                "homeDataDir={}",
                katrain_data_dir().to_string_lossy()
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

        let stdout_thread = spawn_stdout_reader(
            stdout,
            events_tx.clone(),
            Arc::clone(&child),
            Arc::clone(&dead),
            Arc::clone(&intentional),
        );
        let stderr_thread = spawn_stderr_reader(stderr, events_tx.clone(), Arc::clone(&dead));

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
        for t in session.threads {
            let _ = t.join();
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

fn spawn_stdout_reader(
    stdout: std::process::ChildStdout,
    events_tx: Sender<TransportEvent>,
    child: Arc<Mutex<Child>>,
    dead: Arc<AtomicBool>,
    intentional: Arc<AtomicBool>,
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
            report_exit(&child, &dead, &events_tx);
        })
        .expect("spawn stdout reader")
}

fn spawn_stderr_reader(
    stderr: std::process::ChildStderr,
    events_tx: Sender<TransportEvent>,
    dead: Arc<AtomicBool>,
) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("kata-engine-stderr".into())
        .spawn(move || {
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
                        let _ = events_tx.send(TransportEvent::StderrLine(trimmed));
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
    let (reason, code, allow_recovery) = match status.map(|s| (s.code(), unix_signal(&s))) {
        Some((Some(code), _)) if (code as u32) == WINDOWS_MISSING_DLL => (
            format!("KataGo engine failed to start: missing DLL (0x{WINDOWS_MISSING_DLL:08X})"),
            Some(format!("{code}")),
            true,
        ),
        Some((Some(1), _)) => (
            "engine exited with status 1 (deliberate exit)".to_string(),
            Some("1".to_string()),
            false,
        ),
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

/// KaTrain data folder (`~/.katrain`).
pub fn katrain_data_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".katrain")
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
        // When launched from `Foo.app/Contents/MacOS/kata-rs`, also probe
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

/// Locate the katago executable (`engine.py:83-107` + env/GUI-bundle enhancements):
/// 1. Explicit `config.katago` (supports `~/`, full paths, or bare command names on `PATH`);
/// 2. Environment variables (`KATAGO_PATH`, `KATAGO_BIN`, `KATAGO`);
/// 3. Bundled relative paths (`Contents/MacOS`, `Contents/Resources`, cwd);
/// 4. `PATH` search plus well-known Homebrew / MacPorts / `~/.local/bin` / `~/.katrain` dirs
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

    let exe_names: &[&str] = if cfg!(windows) {
        &[
            "katago.exe",
            "KataGo/katago.exe",
            "katrain/KataGo/katago.exe",
        ]
    } else if cfg!(target_os = "macos") {
        // upstream engine.py:88 also probes the bundled macos app name
        &["katago", "KataGo/katago", "katrain/KataGo/katago", "katago-osx"]
    } else {
        &["katago", "KataGo/katago", "katrain/KataGo/katago"]
    };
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
        .ok_or_else(|| EngineError::ExecutableNotFound("katago executable not found".into()))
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
        let found = find_katago_from_env_values(
            &[String::new(), exe.to_string_lossy().into_owned()],
            &[],
        );
        assert_eq!(found, Some(exe.clone()));

        // Bare command name in env var resolves through search_dirs.
        let found_bare = find_katago_from_env_values(
            &["my-katago".to_string()],
            std::slice::from_ref(&dir),
        );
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
}
