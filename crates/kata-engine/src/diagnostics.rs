//! Hardware and weight-generation self-checks (RapaceGo `main.js` parity).
//!
//! * [`classify_weight_version_error`] recognizes KataGo's three
//!   weight-vs-engine generation errors from stderr lines (reference:
//!   `.ref/RapaceGo/main.js:1149-1164`, `weightVersionComplain` — the
//!   engine's own wording is surfaced because the engine then exits with a
//!   generic status that never reveals the cause).
//! * [`probe_katago_backend`] runs `<exe> version` (exit code is NOT
//!   trusted: the reference measured exit 1 with valid output on stdout)
//!   and [`probe_llama_devices`] runs `<exe> --list-devices` for the
//!   LoGos/llama-server build (reference `main.js:1938-2151`).
//! * [`detect_system_gpus`] enumerates display adapters read-only across
//!   Linux (`/sys/class/drm`), macOS (`system_profiler`), and Windows
//!   (`Get-CimInstance Win32_VideoController`), sorted NVIDIA > AMD >
//!   Apple > Intel so callers can recommend the right KataGo/llama build.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::error::EngineError;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Poll granularity for the probe timeout loops.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Why a KataGo engine rejected a weight file (generation mismatch).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeightVersionError {
    /// Weight needs a newer engine ("requires a newer KataGo version").
    TooNew,
    /// Weight predates everything the engine supports ("extremely old
    /// version of KataGo").
    TooOld,
    /// Not a KataGo weight at all ("invalid version, you probably specified
    /// the wrong file").
    Invalid,
}

/// Classify one stderr line as a weight-generation error, case-insensitively
/// (substring match). Real KataGo wordings (from the reference):
/// * "This neural net requires a newer KataGo version. …" -> `TooNew`
/// * "This neural net is from an extremely old version of KataGo …" -> `TooOld`
/// * "This neural net is an invalid version, you probably specified the
///   wrong file. …" -> `Invalid`
///
/// Unknown lines return `None` — never guess (a false alarm is worse than
/// silence).
pub fn classify_weight_version_error(stderr_line: &str) -> Option<WeightVersionError> {
    let lower = stderr_line.to_lowercase();
    if lower.contains("requires a newer") || lower.contains("too new") {
        Some(WeightVersionError::TooNew)
    } else if lower.contains("extremely old")
        || lower.contains("too old")
        || lower.contains("older version")
        || lower.contains("old version")
    {
        Some(WeightVersionError::TooOld)
    } else if lower.contains("invalid version")
        || (lower.contains("invalid") && lower.contains("wrong file"))
    {
        Some(WeightVersionError::Invalid)
    } else {
        None
    }
}

/// Run `<exe> version` and return the trimmed output (backend banner, e.g.
/// "KataGo v1.19.0 … Using OpenCL backend").
///
/// The exit code is deliberately ignored — the reference measured exit
/// status 1 with perfectly valid version output. Output prefers stdout and
/// falls back to stderr (some builds print the banner there). Bounded by a
/// 15 s timeout that kills a hung probe instead of blocking the UI.
pub fn probe_katago_backend(exe: &Path) -> Result<String, EngineError> {
    let (stdout, stderr) = run_capture_with_timeout(exe, &["version"], Duration::from_secs(15))?;
    let out = if stdout.trim().is_empty() {
        stderr
    } else {
        stdout
    };
    Ok(out.trim().to_string())
}

/// Run `<exe> --list-devices` and collect the non-empty output lines
/// (llama-server prints e.g. `CUDA0: NVIDIA GeForce RTX 4070 Laptop GPU
/// (8187 MiB, 7068 MiB free)`). 20 s timeout, mirroring the reference.
pub fn probe_llama_devices(exe: &Path) -> Result<Vec<String>, EngineError> {
    let (stdout, stderr) =
        run_capture_with_timeout(exe, &["--list-devices"], Duration::from_secs(20))?;
    let out = if stdout.trim().is_empty() {
        stderr
    } else {
        stdout
    };
    Ok(out
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect())
}

/// Spawn `exe args`, capture stdout+stderr lossily, and enforce `timeout`
/// by polling `try_wait` until a deadline (kill on expiry). Returns
/// `(stdout, stderr)` regardless of the child's exit status — probes read
/// banner text, and `katago version` legitimately exits non-zero.
fn run_capture_with_timeout(
    exe: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<(String, String), EngineError> {
    // Explicit paths must exist and be executable; bare names ("katago")
    // resolve through PATH at spawn time.
    if exe.parent().is_some_and(|p| !p.as_os_str().is_empty()) && !crate::local::is_executable(exe)
    {
        return Err(EngineError::ExecutableNotFound(exe.display().to_string()));
    }
    let mut command = Command::new(exe);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    crate::local::suppress_windows_error_dialogs();
    crate::local::apply_linux_appimage_env(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| EngineError::Transport(format!("failed to run `{}`: {e}", exe.display())))?;

    // Drain both pipes on helper threads so a chatty child cannot fill the
    // OS pipe buffer and deadlock the timeout poll below.
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let stdout_handle = std::thread::spawn(move || read_pipe_lossy(&mut stdout_pipe));
    let stderr_handle = std::thread::spawn(move || read_pipe_lossy(&mut stderr_pipe));

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait(); // reap the killed child
                    return Err(EngineError::Transport(format!(
                        "`{} {}` did not finish within {} s",
                        exe.display(),
                        args.join(" "),
                        timeout.as_secs()
                    )));
                }
                std::thread::sleep(POLL_INTERVAL);
            }
            Err(e) => return Err(EngineError::Io(e)),
        }
    }
    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    Ok((stdout, stderr))
}

fn read_pipe_lossy<R: Read>(pipe: &mut Option<R>) -> String {
    let mut bytes = Vec::new();
    if let Some(reader) = pipe.as_mut() {
        let _ = reader.read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Display adapter vendor, ordered by how much a dedicated KataGo/llama
/// build can extract from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Apple,
    Intel,
    Other,
}

/// One enumerated GPU with the backend family recommended for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuDevice {
    pub vendor: GpuVendor,
    pub name: String,
    /// Human-readable backend recommendation, e.g. "CUDA (TensorRT/OpenCL)".
    pub backend_hint: String,
}

/// Lower rank = higher priority (NVIDIA > AMD > Apple > Intel > Other);
/// the reference picks the primary GPU with the same ordering.
fn vendor_rank(vendor: GpuVendor) -> u8 {
    match vendor {
        GpuVendor::Nvidia => 0,
        GpuVendor::Amd => 1,
        GpuVendor::Apple => 2,
        GpuVendor::Intel => 3,
        GpuVendor::Other => 4,
    }
}

/// Sort GPUs by vendor priority (stable within one vendor). Exposed so the
/// ordering rule itself is unit-testable.
pub fn sort_gpus(devices: &mut [GpuDevice]) {
    devices.sort_by_key(|d| vendor_rank(d.vendor));
}

/// Backend recommendation for a vendor (reference `BACKEND_HINTS` /
/// `downloadsForBrand`: advice follows the GPU, not the installed build).
fn backend_hint_for(vendor: GpuVendor) -> &'static str {
    match vendor {
        GpuVendor::Nvidia => "CUDA (TensorRT/OpenCL)",
        GpuVendor::Amd => "ROCm/Vulkan",
        GpuVendor::Apple => "Metal",
        GpuVendor::Intel => "OpenCL",
        GpuVendor::Other => "OpenCL",
    }
}

fn gpu_device(vendor: GpuVendor, name: String) -> GpuDevice {
    GpuDevice {
        vendor,
        backend_hint: backend_hint_for(vendor).to_string(),
        name,
    }
}

/// Recommendation to switch from OpenCL/CPU to CUDA/TensorRT on NVIDIA GPUs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuUpgradeRecommendation {
    pub gpu_name: String,
    pub current_backend: String,
    pub suggested_asset_id: &'static str,
    pub suggested_model_id: &'static str,
}

/// Pure recommendation logic parameterized by OS/arch for unit testing.
pub fn recommend_gpu_upgrade_for(
    os: &str,
    arch: &str,
    gpus: &[GpuDevice],
    backend_banner: &str,
) -> Option<GpuUpgradeRecommendation> {
    let suggested_asset_id = crate::download::cuda_upgrade_asset_id(os, arch)?;
    let nvidia = gpus.iter().find(|g| g.vendor == GpuVendor::Nvidia)?;
    let lower = backend_banner.to_ascii_lowercase();
    if lower.contains("cuda") || lower.contains("tensorrt") || lower.contains("trt") {
        return None;
    }
    let current_backend = if lower.contains("opencl") {
        "OpenCL"
    } else if lower.contains("eigen") || lower.contains("cpu") {
        "Eigen CPU"
    } else if lower.contains("directml") {
        "DirectML"
    } else {
        "OpenCL / CPU"
    }
    .to_string();
    Some(GpuUpgradeRecommendation {
        gpu_name: nvidia.name.clone(),
        current_backend,
        suggested_asset_id,
        suggested_model_id: "b11c768",
    })
}

/// Check whether the current machine should be advised to upgrade to CUDA/TensorRT.
pub fn recommend_gpu_upgrade(
    gpus: &[GpuDevice],
    backend_banner: &str,
) -> Option<GpuUpgradeRecommendation> {
    recommend_gpu_upgrade_for(
        std::env::consts::OS,
        std::env::consts::ARCH,
        gpus,
        backend_banner,
    )
}

/// Detect OpenCL / missing-DLL startup failures where Eigen AVX2 CPU fallback helps.
pub fn is_opencl_failure(message: &str, code: Option<&str>) -> bool {
    let msg = message.to_ascii_lowercase();
    let cd = code.unwrap_or("").to_ascii_lowercase();
    let hay = format!("{msg} {cd}");
    if hay.contains("cuda")
        || hay.contains("cudnn")
        || hay.contains("tensorrt")
        || hay.contains("nvinfer")
    {
        return false;
    }
    [
        "0xc0000135",
        "-1073741515",
        "opencl",
        "cl_platform_not_found",
        "clgetplatformids",
        "clcreatecontext",
        "no opencl",
        "missing dll",
    ]
    .iter()
    .any(|needle| hay.contains(needle))
}

/// Read-only GPU vendor classification from a marketing name
/// ("NVIDIA GeForce RTX 4070", "Apple M2", "AMD Radeon 780M", …).
/// Only the macOS (`system_profiler` "Chipset Model") and Windows
/// (`Win32_VideoController` name) backends report marketing names.
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn vendor_from_name(name: &str) -> GpuVendor {
    let lower = name.to_lowercase();
    if lower.contains("nvidia")
        || lower.contains("geforce")
        || lower.contains("quadro")
        || lower.contains("rtx")
    {
        GpuVendor::Nvidia
    } else if lower.contains("amd") || lower.contains("radeon") {
        GpuVendor::Amd
    } else if lower.contains("apple") {
        GpuVendor::Apple
    } else if lower.contains("intel") || lower.contains("iris") || lower.contains("arc") {
        GpuVendor::Intel
    } else {
        GpuVendor::Other
    }
}

/// Enumerate this machine's GPUs. Purely read-only, never panics and never
/// returns `Err`: any detection failure silently yields an empty (or
/// partial) list — diagnostics must not take the app down with them.
/// On Apple-silicon macOS at least one integrated Apple GPU entry is
/// guaranteed. Results are sorted by [`sort_gpus`].
pub fn detect_system_gpus() -> Vec<GpuDevice> {
    let mut gpus = platform_gpus();
    #[cfg(target_os = "macos")]
    if gpus.is_empty() {
        // Apple Silicon always has an integrated GPU even when
        // system_profiler could not be parsed; Metal is the only backend.
        gpus.push(gpu_device(
            GpuVendor::Apple,
            "Integrated Apple GPU".to_string(),
        ));
    }
    sort_gpus(&mut gpus);
    gpus
}

#[cfg(target_os = "linux")]
fn platform_gpus() -> Vec<GpuDevice> {
    // /sys/class/drm/cardN/device identifies PCI adapters: `vendor` holds
    // the PCI vendor id (0x10de NVIDIA, 0x1002/0x1022 AMD, 0x8086 Intel).
    // The human name is rarely available (`label`); fall back to PCI ids.
    let mut gpus = Vec::new();
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return gpus;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // top-level cardN only (card0-DP-1 connector dirs also live here)
        let Some(suffix) = name.strip_prefix("card") else {
            continue;
        };
        if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let device_dir = entry.path().join("device");
        let Some(vendor_id) = read_trimmed(device_dir.join("vendor")) else {
            continue; // not a PCI adapter (e.g. firmware framebuffer)
        };
        let vendor = match vendor_id.to_ascii_lowercase().as_str() {
            "0x10de" => GpuVendor::Nvidia,
            "0x1002" | "0x1022" => GpuVendor::Amd,
            "0x8086" => GpuVendor::Intel,
            _ => GpuVendor::Other,
        };
        let device_id =
            read_trimmed(device_dir.join("device")).unwrap_or_else(|| "0x????".to_string());
        let display = read_trimmed(device_dir.join("label"))
            .unwrap_or_else(|| format!("PCI {vendor_id}:{device_id}"));
        gpus.push(gpu_device(vendor, display));
    }
    gpus
}

#[cfg(target_os = "macos")]
fn platform_gpus() -> Vec<GpuDevice> {
    let Ok((stdout, _stderr)) = run_capture_with_timeout(
        Path::new("system_profiler"),
        &["SPDisplaysDataType"],
        Duration::from_secs(20),
    ) else {
        return Vec::new();
    };
    stdout
        .lines()
        .filter_map(|line| {
            let model = line.trim().strip_prefix("Chipset Model:")?.trim();
            if model.is_empty() {
                None
            } else {
                Some(gpu_device(vendor_from_name(model), model.to_string()))
            }
        })
        .collect()
}

#[cfg(target_os = "windows")]
fn platform_gpus() -> Vec<GpuDevice> {
    // `wmic` is removed on current Win11 builds; PowerShell CIM is the
    // always-available equivalent (the reference notes the same tradeoff).
    let Ok((stdout, _stderr)) = run_capture_with_timeout(
        Path::new("powershell"),
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Get-CimInstance Win32_VideoController | Select-Object -ExpandProperty Name",
        ],
        Duration::from_secs(20),
    ) else {
        return Vec::new();
    };
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|name| gpu_device(vendor_from_name(name), name.to_string()))
        .collect()
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn platform_gpus() -> Vec<GpuDevice> {
    Vec::new()
}

// only used by the Linux `/sys/class/drm` enumeration above — keep it from
// becoming dead code (and a cross-target warning) on other platforms
#[cfg(target_os = "linux")]
fn read_trimmed(path: std::path::PathBuf) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_matches_real_katago_wordings() {
        assert_eq!(
            classify_weight_version_error(
                "This neural net requires a newer KataGo version. Obtain a newer KataGo at https://github.com/lightvector/KataGo/releases"
            ),
            Some(WeightVersionError::TooNew)
        );
        assert_eq!(
            classify_weight_version_error(
                "This neural net is an invalid version, you probably specified the wrong file. Supposed model version: 15, supported: 8"
            ),
            Some(WeightVersionError::Invalid)
        );
        assert_eq!(
            classify_weight_version_error(
                "This neural net is from an extremely old version of KataGo and is no longer supported by the engine."
            ),
            Some(WeightVersionError::TooOld)
        );
    }

    #[test]
    fn classify_is_case_insensitive_and_tolerates_aliases() {
        assert_eq!(
            classify_weight_version_error("THIS NEURAL NET REQUIRES A NEWER KATAGO VERSION"),
            Some(WeightVersionError::TooNew)
        );
        assert_eq!(
            classify_weight_version_error("weight format too new for engine"),
            Some(WeightVersionError::TooNew)
        );
        assert_eq!(
            classify_weight_version_error("model file is an OLDER VERSION, unsupported"),
            Some(WeightVersionError::TooOld)
        );
    }

    #[test]
    fn classify_ignores_normal_engine_lines() {
        assert_eq!(classify_weight_version_error(""), None);
        assert_eq!(
            classify_weight_version_error("Loaded model in 3.21 seconds"),
            None
        );
        assert_eq!(classify_weight_version_error("Begin tuning"), None);
        assert_eq!(
            classify_weight_version_error("ready to begin handling requests"),
            None
        );
        // "folder" contains "older" but must not trip the TooOld branch
        assert_eq!(
            classify_weight_version_error("config not found in folder"),
            None
        );
    }

    #[test]
    fn sort_gpus_orders_by_vendor_priority() {
        let mut gpus = vec![
            gpu_device(GpuVendor::Intel, "Intel UHD".into()),
            gpu_device(GpuVendor::Other, "Basic Render".into()),
            gpu_device(GpuVendor::Amd, "AMD Radeon".into()),
            gpu_device(GpuVendor::Nvidia, "RTX 4070".into()),
            gpu_device(GpuVendor::Apple, "Apple M2".into()),
        ];
        sort_gpus(&mut gpus);
        let vendors: Vec<GpuVendor> = gpus.iter().map(|g| g.vendor).collect();
        assert_eq!(
            vendors,
            vec![
                GpuVendor::Nvidia,
                GpuVendor::Amd,
                GpuVendor::Apple,
                GpuVendor::Intel,
                GpuVendor::Other
            ]
        );
        // backend hints follow the vendor
        assert_eq!(gpus[0].backend_hint, "CUDA (TensorRT/OpenCL)");
        assert_eq!(gpus[1].backend_hint, "ROCm/Vulkan");
        assert_eq!(gpus[2].backend_hint, "Metal");
        assert_eq!(gpus[3].backend_hint, "OpenCL");
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn vendor_from_name_covers_common_adapters() {
        assert_eq!(
            vendor_from_name("NVIDIA GeForce RTX 4070"),
            GpuVendor::Nvidia
        );
        assert_eq!(vendor_from_name("AMD Radeon 780M Graphics"), GpuVendor::Amd);
        assert_eq!(vendor_from_name("Apple M2 Pro"), GpuVendor::Apple);
        assert_eq!(vendor_from_name("Intel Iris Xe Graphics"), GpuVendor::Intel);
        assert_eq!(
            vendor_from_name("Microsoft Basic Render Driver"),
            GpuVendor::Other
        );
    }

    #[test]
    fn probes_reject_missing_executables() {
        let err = probe_katago_backend(Path::new("/definitely/not/here/katago")).unwrap_err();
        assert!(matches!(err, EngineError::ExecutableNotFound(_)));
        let err = probe_llama_devices(Path::new("/definitely/not/here/llama-server")).unwrap_err();
        assert!(matches!(err, EngineError::ExecutableNotFound(_)));
    }

    #[cfg(unix)]
    #[test]
    fn probe_katago_backend_captures_output_regardless_of_exit_status() {
        // `echo version` prints the banner and exits 0; `false`-style probes
        // (exit 1 with output) are exercised via /bin/sh below.
        let out = probe_katago_backend(Path::new("/bin/echo")).expect("echo runs");
        assert_eq!(out, "version");
        // exit status is ignored: sh prints to stdout then exits 3
        let script = write_probe_script("printf 'KataGo v9.9.9\\n'; exit 3");
        let out = probe_katago_backend(&script).expect("script runs");
        assert!(out.contains("KataGo v9.9.9"), "got: {out}");
    }

    #[cfg(unix)]
    #[test]
    fn probe_llama_devices_collects_nonempty_lines() {
        let script = write_probe_script(
            "printf 'Available devices:\\n  CUDA0: RTX 4070 (8187 MiB)\\n\\n  CPU\\n'; exit 0",
        );
        let devices = probe_llama_devices(&script).expect("script runs");
        // lines are trimmed: indentation from llama-server's device list is dropped
        assert_eq!(
            devices,
            vec![
                "Available devices:".to_string(),
                "CUDA0: RTX 4070 (8187 MiB)".to_string(),
                "CPU".to_string(),
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn probe_timeout_kills_hung_child() {
        let start = Instant::now();
        let err =
            run_capture_with_timeout(Path::new("/bin/sleep"), &["30"], Duration::from_millis(300))
                .unwrap_err();
        assert!(
            matches!(err, EngineError::Transport(ref msg) if msg.contains("did not finish")),
            "{err}"
        );
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "must kill, not wait"
        );
    }

    #[cfg(unix)]
    fn write_probe_script(body: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "kata-engine-diag-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let script = dir.join("probe.sh");
        std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).expect("write script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        script
    }

    #[test]
    fn gpu_upgrade_recommendation_matrix() {
        let nvidia = vec![gpu_device(GpuVendor::Nvidia, "NVIDIA GeForce RTX 4070".into())];
        let apple = vec![gpu_device(GpuVendor::Apple, "Apple M2 Pro".into())];
        let intel = vec![gpu_device(GpuVendor::Intel, "Intel Iris Xe".into())];

        let rec = recommend_gpu_upgrade_for(
            "windows",
            "x86_64",
            &nvidia,
            "KataGo v1.19.0 Using OpenCL backend",
        )
        .expect("NVIDIA + OpenCL recommends CUDA");
        assert_eq!(rec.current_backend, "OpenCL");
        assert_eq!(rec.suggested_asset_id, "windows-x64-cuda");
        assert_eq!(rec.suggested_model_id, "b11c768");

        let rec_linux = recommend_gpu_upgrade_for(
            "linux",
            "x86_64",
            &nvidia,
            "KataGo v1.19.0 Using Eigen AVX2 CPU backend",
        )
        .expect("Linux NVIDIA + Eigen recommends CUDA");
        assert_eq!(rec_linux.current_backend, "Eigen CPU");
        assert_eq!(rec_linux.suggested_asset_id, "linux-x64-cuda");

        assert!(recommend_gpu_upgrade_for(
            "windows",
            "x86_64",
            &nvidia,
            "KataGo v1.19.0 Using CUDA backend",
        )
        .is_none());
        assert!(recommend_gpu_upgrade_for(
            "linux",
            "x86_64",
            &nvidia,
            "Using TensorRT backend",
        )
        .is_none());
        assert!(recommend_gpu_upgrade_for("macos", "aarch64", &apple, "Using Metal backend").is_none());
        assert!(recommend_gpu_upgrade_for("windows", "x86_64", &intel, "Using OpenCL backend").is_none());
    }

    #[test]
    fn is_opencl_failure_matches_known_patterns() {
        assert!(is_opencl_failure("missing DLL (0xC0000135)", Some("-1073741515")));
        assert!(is_opencl_failure("OpenCL.dll not found", None));
        assert!(is_opencl_failure("CL_PLATFORM_NOT_FOUND_KHR", None));
        assert!(is_opencl_failure("clGetPlatformIDs failed", None));
        assert!(is_opencl_failure("no OpenCL GPU devices", None));
        assert!(is_opencl_failure("startup failed", Some("0xC0000135")));
        assert!(!is_opencl_failure("connection refused", Some("1")));
        assert!(!is_opencl_failure("model file corrupted", None));
        assert!(!is_opencl_failure("CUDA cublas64_12.dll missing DLL (0xC0000135)", Some("-1073741515")));
    }
}
