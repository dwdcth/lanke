//! Automatic KataGo binary, model, and config downloader with CN IP detection
//! and GitHub mirror fallback.
//!
//! * Checks `KATAGO_GITHUB_MIRROR` first (`none`/`direct`/`off` disables mirrors,
//!   any other non-empty URL is prepended as a custom proxy prefix).
//! * Otherwise probes `api.ip.sb/geoip` and `www.cloudflare.com/cdn-cgi/trace`
//!   with a short timeout: CN IPs try `[gh-proxy.com, ghproxy.net, direct]`;
//!   non-CN IPs (and probe failures) try `[direct, gh-proxy.com, ghproxy.net]`.
//! * Streams downloads to a `.part` temp file with cancellation support,
//!   bounded size guards, and atomic rename; extracts `.zip` archives with
//!   strict Zip Slip and symlink rejection.
//! * Writes a built-in `analysis_config.cfg` matching LanKe defaults without
//!   any network request.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::error::EngineError;
use crate::local::is_executable;
use crate::remote::ensure_crypto_provider;

/// Environment variable overriding automatic mirror selection.
pub const GITHUB_MIRROR_ENV: &str = "KATAGO_GITHUB_MIRROR";

/// Verified GitHub release proxy prefixes tried in order when in CN (or as
/// fallback outside CN).
pub const DEFAULT_GITHUB_MIRRORS: &[&str] = &["https://gh-proxy.com", "https://ghproxy.net"];

/// Default model ID in [`MODEL_CATALOG`].
pub const DEFAULT_MODEL_ID: &str = "b10c384";

/// Default small transformer model (~37 MB).
pub const DEFAULT_MODEL_FILENAME: &str = "b10c384h6nbttflrs.bin.gz";
pub const DEFAULT_MODEL_URL: &str =
    "https://github.com/lightvector/KataGo/releases/download/v1.17.1/b10c384h6nbttflrs.bin.gz";

/// Optional Human SL model (~95 MB; KataGo v1.15.0).
pub const HUMAN_SL_MODEL_FILENAME: &str = "b18c384nbt-humanv0.bin.gz";
pub const HUMAN_SL_MODEL_URL: &str =
    "https://github.com/lightvector/KataGo/releases/download/v1.15.0/b18c384nbt-humanv0.bin.gz";

/// Selectable main neural network model descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelAsset {
    pub id: &'static str,
    pub label: &'static str,
    pub filename: &'static str,
    pub url: &'static str,
    pub size_mb: u32,
    pub uses_github_mirror: bool,
}

/// Verified multi-tier KataGo model catalog (`lightvector/KataGo` v1.17.1 release assets).
pub const MODEL_CATALOG: &[ModelAsset] = &[
    ModelAsset {
        id: "b10c384",
        label: "b10c384 轻量快速 (~37 MB, 默认)",
        filename: "b10c384h6nbttflrs.bin.gz",
        url: "https://github.com/lightvector/KataGo/releases/download/v1.17.1/b10c384h6nbttflrs.bin.gz",
        size_mb: 37,
        uses_github_mirror: true,
    },
    ModelAsset {
        id: "b10c512",
        label: "b10c512 均衡推荐 (~90 MB)",
        filename: "b10c512h8nbt3tflrs-fson-silu-rsnh.bin.gz",
        url: "https://github.com/lightvector/KataGo/releases/download/v1.17.1/b10c512h8nbt3tflrs-fson-silu-rsnh.bin.gz",
        size_mb: 90,
        uses_github_mirror: true,
    },
    ModelAsset {
        id: "b11c768",
        label: "b11c768 高棋力 (~202 MB)",
        filename: "b11c768h12nbt3tflrs-fson-silu.bin.gz",
        url: "https://github.com/lightvector/KataGo/releases/download/v1.17.1/b11c768h12nbt3tflrs-fson-silu.bin.gz",
        size_mb: 202,
        uses_github_mirror: true,
    },
    ModelAsset {
        id: "b18c384nbt",
        label: "kata1-b18c384nbt 经典18b (~93 MB, 直连)",
        filename: "kata1-b18c384nbt-s9996604416-d4316597426.bin.gz",
        url: "https://media.katagotraining.org/uploaded/networks/models/kata1/kata1-b18c384nbt-s9996604416-d4316597426.bin.gz",
        size_mb: 93,
        uses_github_mirror: false,
    },
];

/// Look up a model asset by ID, falling back to [`default_model_asset`] when empty.
pub fn model_asset_by_id(id: &str) -> Option<&'static ModelAsset> {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return Some(default_model_asset());
    }
    MODEL_CATALOG.iter().find(|m| m.id == trimmed)
}

/// Default model asset (`b10c384`).
pub fn default_model_asset() -> &'static ModelAsset {
    &MODEL_CATALOG[0]
}

/// Default config filename written locally (zero download required).
pub const DEFAULT_CONFIG_FILENAME: &str = "analysis_config.cfg";

/// Default Hugging Face mirror prefix tried first for coach models in CN.
pub const HF_MIRROR_PREFIX: &str = "https://hf-mirror.com";

/// Non-commercial coach (natural-language explanation) model descriptor
/// (RapaceGo LoGos-7B parity). These are Dynamic-quantization GGUF builds of
/// LoGos-7B hosted on Hugging Face; unlike [`ModelAsset`] they are NOT
/// KataGo neural nets and never go through GitHub proxies.
///
/// LICENSE: the LoGos-7B weights are CC BY-NC 4.0 — every entry must carry
/// `license_notice: "CC BY-NC 4.0（仅限非商业开源学习研究）"` so the UI can
/// surface the non-commercial terms before download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoachModelEntry {
    pub id: &'static str,
    pub label: &'static str,
    pub filename: &'static str,
    /// `https://huggingface.co/dwdcth/LoGos-7B-Dynamic-GGUF/resolve/main/<file>`
    pub url: &'static str,
    /// Approximate download size (bpw x ~7B params + headers, rounded);
    /// informational only — the real size comes from the HTTP response.
    pub size_mb: u32,
    /// Always `CC BY-NC 4.0（仅限非商业开源学习研究）` (red line: the
    /// non-commercial grant must travel with every LoGos reference).
    pub license_notice: &'static str,
}

/// Selectable LoGos-7B Dynamic GGUF quants. `Dyn-4.8bpw` is the recommended
/// default (~4.4 GB, matches the size RapaceGo ships); 3.8bpw trades quality
/// for smaller download, 5.8bpw is the quality tier for roomier GPUs.
pub const COACH_MODEL_CATALOG: &[CoachModelEntry] = &[
    CoachModelEntry {
        id: "logos-7b-dyn-4.8bpw",
        label: "LoGos-7B Dyn-4.8bpw 推荐 (~4.4 GB)",
        filename: "LoGos-7B-Dyn-4.8bpw.gguf",
        url: "https://huggingface.co/dwdcth/LoGos-7B-Dynamic-GGUF/resolve/main/LoGos-7B-Dyn-4.8bpw.gguf",
        // 7B params x 4.8 bpw ≈ 4.2 GiB + embeddings/headers ≈ 4.4 GB
        size_mb: 4400,
        license_notice: "CC BY-NC 4.0（仅限非商业开源学习研究）",
    },
    CoachModelEntry {
        id: "logos-7b-dyn-3.8bpw",
        label: "LoGos-7B Dyn-3.8bpw 轻量 (~3.6 GB)",
        filename: "LoGos-7B-Dyn-3.8bpw.gguf",
        url: "https://huggingface.co/dwdcth/LoGos-7B-Dynamic-GGUF/resolve/main/LoGos-7B-Dyn-3.8bpw.gguf",
        size_mb: 3600,
        license_notice: "CC BY-NC 4.0（仅限非商业开源学习研究）",
    },
    CoachModelEntry {
        id: "logos-7b-dyn-5.8bpw",
        label: "LoGos-7B Dyn-5.8bpw 高质量 (~5.4 GB)",
        filename: "LoGos-7B-Dyn-5.8bpw.gguf",
        url: "https://huggingface.co/dwdcth/LoGos-7B-Dynamic-GGUF/resolve/main/LoGos-7B-Dyn-5.8bpw.gguf",
        size_mb: 5400,
        license_notice: "CC BY-NC 4.0（仅限非商业开源学习研究）",
    },
];

/// Look up a coach model by ID (`None` for unknown IDs — callers fall back to
/// the recommended first entry themselves).
pub fn coach_model_by_id(id: &str) -> Option<&'static CoachModelEntry> {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return COACH_MODEL_CATALOG.first();
    }
    COACH_MODEL_CATALOG.iter().find(|m| m.id == trimmed)
}

/// Optional non-commercial learning resource pack (joseki dictionary / tsumego
/// pack) surfaced with explicit license & attribution requirements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourcePackEntry {
    pub id: &'static str,
    pub label: &'static str,
    pub kind: &'static str,
    pub url: &'static str,
    pub download_urls: &'static [&'static str],
    pub filename: &'static str,
    pub require_attribution: bool,
    pub license_notice: &'static str,
    pub attribution_url: &'static str,
}

pub const RESOURCE_PACK_CATALOG: &[ResourcePackEntry] = &[
    ResourcePackEntry {
        id: "kogo-joseki",
        label: "Kogo's Joseki Dictionary（经典定式辞典，按需导入）",
        kind: "joseki-sgf",
        url: "https://www.waterfire.us/joseki.htm",
        download_urls: &[
            "https://waterfire.us/Kogo%27s%20Joseki%20Dictionary.sgf",
        ],
        filename: "kogo-joseki.sgf",
        require_attribution: true,
        license_notice: "非商业社区条款：保留 SGF 原始版权头与署名回链",
        attribution_url: "https://www.waterfire.us/joseki.htm",
    },
    ResourcePackEntry {
        id: "kata-rs-starter-joseki",
        label: "烂柯棋道内置基础定式起步树",
        kind: "joseki-builtin",
        url: "",
        download_urls: &[],
        filename: "",
        require_attribution: false,
        license_notice: "CC0-1.0（公有领域原创基础定式）",
        attribution_url: "",
    },
    ResourcePackEntry {
        id: "kata-rs-starter-tsumego",
        label: "烂柯棋道内置入门死活/手筋/官子题（6 题）",
        kind: "dojo-builtin",
        url: "",
        download_urls: &[],
        filename: "",
        require_attribution: false,
        license_notice: "CC0-1.0（公有领域原创入门题）",
        attribution_url: "",
    },
];

/// Hard cap for downloaded SGF resource packs (16 MiB).
pub const MAX_RESOURCE_PACK_BYTES: u64 = 16 * 1024 * 1024;

/// Look up an optional learning resource pack by id.
pub fn resource_pack_by_id(id: &str) -> Option<&'static ResourcePackEntry> {
    let trimmed = id.trim();
    RESOURCE_PACK_CATALOG.iter().find(|p| p.id == trimmed)
}

/// Download an SGF resource pack from ordered candidate URLs, verifying it
/// starts with `(` and (when `require_attribution`) preserves copyright /
/// attribution header markers. Writes atomically via a `.part` temp file.
pub fn download_resource_pack_from_urls(
    urls: &[String],
    dest_path: &Path,
    require_attribution: bool,
) -> Result<PathBuf, EngineError> {
    if urls.is_empty() {
        return Err(EngineError::InvalidConfig(
            "该资源包没有可用的直链下载地址".into(),
        ));
    }
    ensure_crypto_provider();
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            EngineError::Transport(format!(
                "无法创建资源包目录 `{}`: {e}",
                parent.display()
            ))
        })?;
    }
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let part_path = temp_part_path(dest_path);
    let mut errors = Vec::new();
    for url in urls {
        let resp = match agent
            .get(url)
            .header("User-Agent", concat!("LanKe/", env!("CARGO_PKG_VERSION")))
            .call()
        {
            Ok(r) => r,
            Err(e) => {
                errors.push(format!("{url}: {e}"));
                continue;
            }
        };
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            errors.push(format!("{url}: HTTP {status}"));
            continue;
        }
        if let Some(len) = resp.body().content_length()
            && len > MAX_RESOURCE_PACK_BYTES
        {
            errors.push(format!("{url}: 文件超过 16 MiB 安全上限 ({len})"));
            continue;
        }
        let mut reader = resp
            .into_body()
            .into_reader()
            .take(MAX_RESOURCE_PACK_BYTES + 1);
        let mut bytes = Vec::new();
        if let Err(e) = reader.read_to_end(&mut bytes) {
            errors.push(format!("{url}: 读取失败: {e}"));
            continue;
        }
        if bytes.len() as u64 > MAX_RESOURCE_PACK_BYTES {
            errors.push(format!("{url}: 响应超过 16 MiB 安全上限"));
            continue;
        }
        let text = kata_core::sgf::decode_sgf_bytes(&bytes);
        let trimmed = text.trim_start_matches('\u{feff}').trim_start();
        if !trimmed.starts_with('(') {
            errors.push(format!("{url}: 内容不是有效的 SGF（未以 '(' 开头）"));
            continue;
        }
        if require_attribution && !verify_attribution_header(&text) {
            errors.push(format!("{url}: 缺少版权/署名头（kogo/copyright/waterfire/cc0）"));
            continue;
        }
        if let Err(e) = fs::write(&part_path, text.as_bytes()) {
            let _ = fs::remove_file(&part_path);
            return Err(EngineError::Transport(format!("写入临时文件失败: {e}")));
        }
        fs::rename(&part_path, dest_path).map_err(|e| {
            let _ = fs::remove_file(&part_path);
            EngineError::Transport(format!("原子落盘失败: {e}"))
        })?;
        return Ok(dest_path.to_path_buf());
    }
    Err(EngineError::Transport(format!(
        "资源包下载失败 ({})",
        errors.join("; ")
    )))
}

/// Download a cataloged [`ResourcePackEntry`] into `dest_dir`, expanding GitHub
/// raw links through CN mirrors when `is_cn` is true or `custom_mirror` is set.
pub fn download_resource_pack(
    entry: &ResourcePackEntry,
    dest_dir: &Path,
    is_cn: bool,
    custom_mirror: Option<&str>,
) -> Result<PathBuf, EngineError> {
    if entry.download_urls.is_empty() || entry.filename.trim().is_empty() {
        return Err(EngineError::InvalidConfig(format!(
            "资源包 `{}` 为内置资源，无需下载",
            entry.id
        )));
    }
    let mut candidates = Vec::new();
    for raw in entry.download_urls {
        candidates.extend(github_candidate_urls(raw, is_cn, custom_mirror));
    }
    let dest = dest_dir.join(entry.filename);
    download_resource_pack_from_urls(&candidates, &dest, entry.require_attribution)
}

/// Verify an imported KJD SGF preserves copyright/attribution header info.
pub fn verify_attribution_header(sgf: &str) -> bool {
    let lower = sgf.to_ascii_lowercase();
    lower.contains("kogo") || lower.contains("copyright") || lower.contains("waterfire") || lower.contains("cc0")
}

/// Whether `url` points at huggingface.co and can be served by hf-mirror.
fn is_huggingface_url(url: &str) -> bool {
    url.starts_with("https://huggingface.co/")
}

/// Build ordered candidate download URLs for a coach model (Hugging Face
/// semantics, mirroring [`github_candidate_urls`]):
/// * `custom_mirror` = `Some("none" | "direct" | "off")` -> direct only.
/// * `custom_mirror` = `Some("https://example.com")` -> `[mirror/raw, raw]`.
/// * `is_cn = true` -> `[hf-mirror.com/raw, raw]`.
/// * `is_cn = false` -> `[raw]` (HF is reachable directly outside CN; no
///   automatic mirror fallback for HF, unlike GitHub).
///
/// Non-Hugging Face URLs always download directly.
pub fn coach_model_candidate_urls(
    entry: &CoachModelEntry,
    is_cn: bool,
    custom_mirror: Option<&str>,
) -> Vec<String> {
    if !is_huggingface_url(entry.url) {
        return vec![entry.url.to_string()];
    }
    if let Some(mirror) = custom_mirror.map(str::trim).filter(|m| !m.is_empty()) {
        if matches!(
            mirror.to_ascii_lowercase().as_str(),
            "none" | "direct" | "off"
        ) {
            return vec![entry.url.to_string()];
        }
        let prefix = mirror.trim_end_matches('/');
        return vec![format!("{prefix}/{}", entry.url), entry.url.to_string()];
    }
    if is_cn {
        vec![
            format!("{HF_MIRROR_PREFIX}/{}", entry.url),
            entry.url.to_string(),
        ]
    } else {
        vec![entry.url.to_string()]
    }
}

/// Upper bound on a single downloaded or extracted file (512 MiB) to guard
/// against runaway responses or zip bombs.
const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
/// Upper bound on GeoIP probe responses.
const MAX_PROBE_BYTES: u64 = 64 * 1024;
/// Timeout for each GeoIP probe endpoint.
const GEOIP_TIMEOUT: Duration = Duration::from_secs(3);
/// Streaming copy chunk size.
const CHUNK_SIZE: usize = 64 * 1024;
/// Minimum existing model size to treat as already downloaded (1 MiB).
const MIN_EXISTING_MODEL_BYTES: u64 = 1024 * 1024;

/// Built-in default KataGo analysis config for LanKe.
pub const DEFAULT_ANALYSIS_CONFIG: &str = r#"# Default KataGo analysis configuration for LanKe (烂柯棋道)

# Report winrates as BLACK (required by LanKe).
reportAnalysisWinratesAs = BLACK

# Do not assume passing ends the game under Tromp-Taylor scoring.
conservativePass = true

# Default search limits when omitted by an individual query.
maxVisits = 500

# Threading and batching defaults (balanced for interactive analysis).
numAnalysisThreads = 12
numSearchThreads = 8
nnMaxBatchSize = 96

# Neural net cache and symmetry randomization.
nnCacheSizePowerOfTwo = 20
nnMutexPoolSizePowerOfTwo = 16
nnRandomize = true
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    RawExecutable,
    Zip,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KatagoAsset {
    pub id: &'static str,
    pub label: &'static str,
    pub url: &'static str,
    pub archive: ArchiveKind,
    pub exe_name: &'static str,
}

/// Platform KataGo release assets (verified against upstream GitHub releases).
///
/// macOS uses standalone Metal+CoreML (arm64) and OpenCL (x86_64) binaries
/// hosted in `dwdcth/lanke` (`katago-v1.19.0-macos`).
/// Linux and Windows use `lightvector/KataGo` v1.19.0 zips.
pub fn available_katago_assets_for(os: &str, arch: &str) -> Vec<KatagoAsset> {
    match (os, arch) {
        ("macos", "aarch64") => vec![KatagoAsset {
            id: "macos-arm64-metal",
            label: "macOS Apple Silicon (Metal + CoreML, 免 Homebrew)",
            url: "https://github.com/dwdcth/lanke/releases/download/katago-v1.19.0-macos/katago-v1.19.0-metal-macos-arm64",
            archive: ArchiveKind::RawExecutable,
            exe_name: "katago",
        }],
        ("macos", "x86_64") => vec![KatagoAsset {
            id: "macos-x86_64-opencl",
            label: "macOS Intel (OpenCL, 免 Homebrew)",
            url: "https://github.com/dwdcth/lanke/releases/download/katago-v1.19.0-macos/katago-v1.19.0-opencl-macos-x86_64",
            archive: ArchiveKind::RawExecutable,
            exe_name: "katago",
        }],
        ("linux", "x86_64") => vec![
            KatagoAsset {
                id: "linux-x64-opencl",
                label: "Linux x86_64 (OpenCL GPU, 默认兼容)",
                url: "https://github.com/lightvector/KataGo/releases/download/v1.19.0/katago-v1.19.0-opencl-linux-x64.zip",
                archive: ArchiveKind::Zip,
                exe_name: "katago",
            },
            KatagoAsset {
                id: "linux-x64-cuda",
                label: "Linux x86_64 (CUDA 12.8 NVIDIA 独显)",
                url: "https://github.com/lightvector/KataGo/releases/download/v1.19.0/katago-v1.19.0-cuda12.8-cudnn9.8.0-linux-x64.zip",
                archive: ArchiveKind::Zip,
                exe_name: "katago",
            },
            KatagoAsset {
                id: "linux-x64-trt",
                label: "Linux x86_64 (TensorRT 10.9 NVIDIA 高速)",
                url: "https://github.com/lightvector/KataGo/releases/download/v1.19.0/katago-v1.19.0-trt10.9.0-cuda12.8-linux-x64.zip",
                archive: ArchiveKind::Zip,
                exe_name: "katago",
            },
            // M5-37: OpenCL build with big-board (>= 30 lanes) support
            // (upstream popups.py:585 "OpenCL v1.19.0 (bigger boards)")
            KatagoAsset {
                id: "linux-x64-opencl-bs50",
                label: "Linux x86_64 (OpenCL GPU, 大棋盘 ≥30 路)",
                url: "https://github.com/lightvector/KataGo/releases/download/v1.19.0/katago-v1.19.0-opencl-linux-x64+bs50.zip",
                archive: ArchiveKind::Zip,
                exe_name: "katago",
            },
            KatagoAsset {
                id: "linux-x64-eigenavx2",
                label: "Linux x86_64 (Eigen AVX2 CPU)",
                url: "https://github.com/lightvector/KataGo/releases/download/v1.19.0/katago-v1.19.0-eigenavx2-linux-x64.zip",
                archive: ArchiveKind::Zip,
                exe_name: "katago",
            },
            KatagoAsset {
                id: "linux-x64-eigen",
                label: "Linux x86_64 (Eigen 通用 CPU)",
                url: "https://github.com/lightvector/KataGo/releases/download/v1.19.0/katago-v1.19.0-eigen-linux-x64.zip",
                archive: ArchiveKind::Zip,
                exe_name: "katago",
            },
        ],
        ("windows", "x86_64") => vec![
            KatagoAsset {
                id: "windows-x64-opencl",
                label: "Windows x86_64 (OpenCL GPU, 默认兼容)",
                url: "https://github.com/lightvector/KataGo/releases/download/v1.19.0/katago-v1.19.0-opencl-windows-x64.zip",
                archive: ArchiveKind::Zip,
                exe_name: "katago.exe",
            },
            KatagoAsset {
                id: "windows-x64-cuda",
                label: "Windows x86_64 (CUDA 12.8 NVIDIA 独显)",
                url: "https://github.com/lightvector/KataGo/releases/download/v1.19.0/katago-v1.19.0-cuda12.8-cudnn9.8.0-windows-x64.zip",
                archive: ArchiveKind::Zip,
                exe_name: "katago.exe",
            },
            KatagoAsset {
                id: "windows-x64-trt",
                label: "Windows x86_64 (TensorRT 10.9 NVIDIA 高速)",
                url: "https://github.com/lightvector/KataGo/releases/download/v1.19.0/katago-v1.19.0-trt10.9.0-cuda12.8-windows-x64.zip",
                archive: ArchiveKind::Zip,
                exe_name: "katago.exe",
            },
            KatagoAsset {
                id: "windows-x64-directml",
                label: "Windows x86_64 (DirectML 通用 GPU)",
                url: "https://github.com/lightvector/KataGo/releases/download/v1.19.0/katago-v1.19.0-onnx1.24.4-directml-windows-x64.zip",
                archive: ArchiveKind::Zip,
                exe_name: "katago.exe",
            },
            // M5-37: big-board OpenCL variant (popups.py:579)
            KatagoAsset {
                id: "windows-x64-opencl-bs50",
                label: "Windows x86_64 (OpenCL GPU, 大棋盘 ≥30 路)",
                url: "https://github.com/lightvector/KataGo/releases/download/v1.19.0/katago-v1.19.0-opencl-windows-x64+bs50.zip",
                archive: ArchiveKind::Zip,
                exe_name: "katago.exe",
            },
            KatagoAsset {
                id: "windows-x64-eigenavx2",
                label: "Windows x86_64 (Eigen AVX2 CPU)",
                url: "https://github.com/lightvector/KataGo/releases/download/v1.19.0/katago-v1.19.0-eigenavx2-windows-x64.zip",
                archive: ArchiveKind::Zip,
                exe_name: "katago.exe",
            },
            KatagoAsset {
                id: "windows-x64-eigen",
                label: "Windows x86_64 (Eigen 通用 CPU)",
                url: "https://github.com/lightvector/KataGo/releases/download/v1.19.0/katago-v1.19.0-eigen-windows-x64.zip",
                archive: ArchiveKind::Zip,
                exe_name: "katago.exe",
            },
        ],
        _ => Vec::new(),
    }
}

/// Available KataGo assets for the current OS and CPU architecture.
pub fn available_katago_assets() -> Vec<KatagoAsset> {
    available_katago_assets_for(std::env::consts::OS, std::env::consts::ARCH)
}

/// Look up a platform KataGo asset by ID; empty ID returns the recommended default.
pub fn katago_asset_by_id(os: &str, arch: &str, id: &str) -> Option<KatagoAsset> {
    let assets = available_katago_assets_for(os, arch);
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return assets.into_iter().next();
    }
    assets.into_iter().find(|a| a.id == trimmed)
}

/// Eigen AVX2 CPU fallback asset ID for OpenCL failures on Windows/Linux x86_64.
pub fn eigen_fallback_asset_id(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("windows", "x86_64") => Some("windows-x64-eigenavx2"),
        ("linux", "x86_64") => Some("linux-x64-eigenavx2"),
        _ => None,
    }
}

/// CUDA upgrade asset ID for NVIDIA discrete GPU users on Windows/Linux x86_64.
pub fn cuda_upgrade_asset_id(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("windows", "x86_64") => Some("windows-x64-cuda"),
        ("linux", "x86_64") => Some("linux-x64-cuda"),
        _ => None,
    }
}

/// Recommended KataGo asset for `os`/`arch`, preferring Eigen AVX2 CPU on
/// Windows/Linux when no system OpenCL runtime/ICD is available.
pub fn recommended_katago_asset_with_opencl(
    os: &str,
    arch: &str,
    has_opencl: bool,
) -> Option<KatagoAsset> {
    if !has_opencl && arch == "x86_64" {
        if os == "windows" {
            return katago_asset_by_id("windows", "x86_64", "windows-x64-eigenavx2");
        }
        if os == "linux" {
            return katago_asset_by_id("linux", "x86_64", "linux-x64-eigenavx2");
        }
    }
    available_katago_assets_for(os, arch).into_iter().next()
}

/// Recommended KataGo asset for the current OS and CPU architecture.
pub fn recommended_katago_asset() -> Option<KatagoAsset> {
    recommended_katago_asset_with_opencl(
        std::env::consts::OS,
        std::env::consts::ARCH,
        crate::local::system_has_opencl(),
    )
}

/// One model offered by the katagotraining.org distributed-run API
/// (M5-38; upstream `MODEL_ENDPOINTS`, `popups.py:554-557,738-754`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteModelInfo {
    pub name: String,
    pub url: String,
}

/// katagotraining.org endpoints by `kind` (`popups.py:554-557`):
/// "newest" → latest training network, "strongest" → strongest rated network.
pub const KATAGOTRAINING_ENDPOINTS: &[(&str, &str)] = &[
    (
        "newest",
        "https://katagotraining.org/api/networks/newest_training/",
    ),
    (
        "strongest",
        "https://katagotraining.org/api/networks/get_strongest/",
    ),
];

/// Upper bound on a katagotraining.org API response (JSON metadata, no model bytes).
const MAX_MODEL_API_BYTES: u64 = 1024 * 1024;
/// Timeout for the katagotraining.org API call.
const MODEL_API_TIMEOUT: Duration = Duration::from_secs(10);

/// Fetch the current distributed-training model info from katagotraining.org
/// (M5-38, upstream `_download_models` `popups.py:740-751`). `kind` is
/// `"newest"` or `"strongest"`. Network/parse failures return `Err` so callers
/// can fall back to the built-in [`MODEL_CATALOG`].
///
/// P2 REVIEW_FIXES: a malformed body (invalid JSON / unexpected top-level
/// structure) or a response touching [`MAX_MODEL_API_BYTES`] is a hard
/// `Err(EngineError::Transport)` — never a silent `Ok(vec![])` that would
/// read as "the server has no models".
pub fn fetch_katagotraining_models(kind: &str) -> Result<Vec<RemoteModelInfo>, EngineError> {
    let endpoint = KATAGOTRAINING_ENDPOINTS
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, url)| *url)
        .ok_or_else(|| {
            EngineError::InvalidConfig(format!(
                "unknown katagotraining model kind `{kind}` (expected \"newest\" or \"strongest\")"
            ))
        })?;
    ensure_crypto_provider();
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(MODEL_API_TIMEOUT))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let response = agent
        .get(endpoint)
        .call()
        .map_err(|e| EngineError::Transport(format!("request to {endpoint} failed: {e}")))?;
    // read one byte past the limit so an oversized body is detectable instead
    // of being silently truncated by `take`
    let mut reader = response
        .into_body()
        .into_reader()
        .take(MAX_MODEL_API_BYTES + 1);
    let mut body = String::new();
    reader
        .read_to_string(&mut body)
        .map_err(|e| EngineError::Transport(format!("reading {endpoint} response failed: {e}")))?;
    if body.trim().is_empty() {
        return Err(EngineError::Transport(format!(
            "empty response from {endpoint}"
        )));
    }
    parse_model_api_body(&body).map_err(|e| EngineError::Transport(format!("{endpoint}: {e}")))
}

/// P2 guard: apply the [`MAX_MODEL_API_BYTES`] limit to an already-read body
/// before parsing (the `take(MAX + 1)` reader in
/// [`fetch_katagotraining_models`] guarantees the body still carries the
/// excess byte instead of being silently truncated).
fn parse_model_api_body(body: &str) -> Result<Vec<RemoteModelInfo>, EngineError> {
    if body.len() as u64 > MAX_MODEL_API_BYTES {
        return Err(EngineError::Transport(format!(
            "katagotraining response exceeds the {MAX_MODEL_API_BYTES}-byte safety limit"
        )));
    }
    parse_katagotraining_response(body)
}

/// Parse a katagotraining.org networks API body into models (pure function,
/// M5-38). Upstream reads the single-object form's `model_file` field
/// (`popups.py:748`); an array of the same objects is accepted too. Entries
/// without a usable `model_file` are skipped, the rest are deduplicated and
/// sorted by name.
///
/// P2 REVIEW_FIXES: bodies that are not JSON at all, or whose top level is
/// neither an object nor an array, are `Err` — only well-formed payloads with
/// zero usable entries yield `Ok(vec![])`.
pub fn parse_katagotraining_response(body: &str) -> Result<Vec<RemoteModelInfo>, EngineError> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|e| EngineError::Transport(format!("invalid katagotraining JSON body: {e}")))?;
    let objects: Vec<&serde_json::Value> = match &value {
        serde_json::Value::Array(items) => items.iter().collect(),
        object @ serde_json::Value::Object(_) => vec![object],
        other => {
            return Err(EngineError::Transport(format!(
                "unexpected top-level structure in katagotraining JSON: {}",
                json_kind(other)
            )));
        }
    };
    let mut models: Vec<RemoteModelInfo> = objects
        .iter()
        .filter_map(|item| {
            let url = item.get("model_file")?.as_str()?.trim().to_string();
            if url.is_empty() {
                return None;
            }
            let name = item
                .get("name")
                .and_then(|n| n.as_str())
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| model_name_from_url(&url));
            Some(RemoteModelInfo { name, url })
        })
        .collect();
    models.sort_by(|a, b| a.name.cmp(&b.name));
    models.dedup_by(|a, b| a.url == b.url);
    Ok(models)
}

/// Short human name of a JSON value's top-level kind (error context only).
fn json_kind(value: &serde_json::Value) -> &'static str {
    match value {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "bool",
        serde_json::Value::Number(_) => "number",
        serde_json::Value::String(_) => "string",
        serde_json::Value::Array(_) => "array",
        serde_json::Value::Object(_) => "object",
    }
}

/// Derive a display name from a model URL's last path segment, dropping the
/// `.bin.gz` / `.txt.gz` suffix.
fn model_name_from_url(url: &str) -> String {
    let base = url.rsplit('/').next().unwrap_or(url);
    base.trim_end_matches(".bin.gz")
        .trim_end_matches(".txt.gz")
        .to_string()
}

/// Phase reported during bundle installation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadPhase {
    DetectingRegion,
    Downloading,
    Extracting,
    WritingConfig,
    Completed,
}

/// Progress snapshot emitted during download/install.
#[derive(Debug, Clone)]
pub struct DownloadProgress {
    pub item: String,
    pub step_index: usize,
    pub step_total: usize,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub mirror_label: String,
    pub phase: DownloadPhase,
    pub is_cn_ip: Option<bool>,
}

/// Options controlling one-click KataGo bundle installation.
#[derive(Debug, Clone)]
pub struct DownloadOptions {
    pub target_dir: PathBuf,
    /// Optional KataGo backend asset ID (None / empty uses [`recommended_katago_asset`]).
    pub katago_asset_id: Option<String>,
    /// Model ID from [`MODEL_CATALOG`] (empty selects [`DEFAULT_MODEL_ID`]).
    pub model_id: String,
    pub include_human_model: bool,
    pub overwrite: bool,
    /// Force replacing the existing `katago(.exe)` binary when switching backends.
    pub overwrite_binary: bool,
}

/// Paths installed (or reused) by [`install_katago_bundle`].
#[derive(Debug, Clone)]
pub struct InstalledBundle {
    pub katago: PathBuf,
    pub model: PathBuf,
    pub human_model: Option<PathBuf>,
    pub config: PathBuf,
    pub is_cn_ip: bool,
    pub mirror_used: String,
}

/// Parse `"country_code"` from an `https://api.ip.sb/geoip` JSON payload.
pub fn parse_country_code_from_ip_sb(body: &str) -> Option<String> {
    let val: serde_json::Value = serde_json::from_str(body).ok()?;
    let code = val.get("country_code")?.as_str()?.trim();
    if code.is_empty() {
        None
    } else {
        Some(code.to_ascii_uppercase())
    }
}

/// Parse `loc=XX` from a `https://www.cloudflare.com/cdn-cgi/trace` response.
pub fn parse_loc_from_cf_trace(body: &str) -> Option<String> {
    for line in body.lines() {
        if let Some(rest) = line.trim().strip_prefix("loc=") {
            let code = rest.trim();
            if !code.is_empty() {
                return Some(code.to_ascii_uppercase());
            }
        }
    }
    None
}

/// Read the optional `KATAGO_GITHUB_MIRROR` override from the environment.
pub fn read_mirror_override() -> Option<String> {
    std::env::var(GITHUB_MIRROR_ENV)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Whether `raw_url` points at GitHub and can be proxied by GitHub mirrors.
fn is_github_url(raw_url: &str) -> bool {
    raw_url.starts_with("https://github.com/")
        || raw_url.starts_with("https://raw.githubusercontent.com/")
}

/// Build ordered candidate download URLs for an asset URL.
///
/// Non-GitHub URLs (e.g. `media.katagotraining.org`) always download directly.
/// For GitHub URLs:
/// * `custom_mirror` = `Some("none" | "direct" | "off")` -> direct only.
/// * `custom_mirror` = `Some("https://example.com")` -> `[mirror/raw, raw]`.
/// * `is_cn = true` -> `[gh-proxy.com/raw, ghproxy.net/raw, raw]`.
/// * `is_cn = false` -> `[raw, gh-proxy.com/raw, ghproxy.net/raw]`.
pub fn github_candidate_urls(
    raw_url: &str,
    is_cn: bool,
    custom_mirror: Option<&str>,
) -> Vec<String> {
    if !is_github_url(raw_url) {
        return vec![raw_url.to_string()];
    }
    if let Some(mirror) = custom_mirror.map(str::trim).filter(|m| !m.is_empty()) {
        if matches!(
            mirror.to_ascii_lowercase().as_str(),
            "none" | "direct" | "off"
        ) {
            return vec![raw_url.to_string()];
        }
        let prefix = mirror.trim_end_matches('/');
        return vec![format!("{prefix}/{raw_url}"), raw_url.to_string()];
    }

    let mut candidates = Vec::with_capacity(DEFAULT_GITHUB_MIRRORS.len() + 1);
    if is_cn {
        for prefix in DEFAULT_GITHUB_MIRRORS {
            candidates.push(format!("{prefix}/{raw_url}"));
        }
        candidates.push(raw_url.to_string());
    } else {
        candidates.push(raw_url.to_string());
        for prefix in DEFAULT_GITHUB_MIRRORS {
            candidates.push(format!("{prefix}/{raw_url}"));
        }
    }
    candidates
}

/// Friendly display label describing whether a candidate URL is direct or a mirror.
pub fn mirror_label(candidate_url: &str, raw_url: &str) -> String {
    if candidate_url == raw_url {
        return if is_github_url(raw_url) {
            "GitHub 直连".to_string()
        } else {
            "官方直连".to_string()
        };
    }
    let prefix = candidate_url
        .strip_suffix(raw_url)
        .unwrap_or(candidate_url)
        .trim_end_matches('/');
    let without_scheme = prefix
        .strip_prefix("https://")
        .or_else(|| prefix.strip_prefix("http://"))
        .unwrap_or(prefix);
    let host = without_scheme.split('/').next().unwrap_or(without_scheme);
    if host.is_empty() {
        "GitHub 镜像".to_string()
    } else {
        host.to_string()
    }
}

/// Detect whether the current public IP is located in mainland China (`CN`).
/// Fails safe to `false` (direct first with automatic mirror fallback).
pub fn detect_is_china_ip() -> bool {
    ensure_crypto_provider();
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(GEOIP_TIMEOUT))
        .build();
    let agent = ureq::Agent::new_with_config(config);

    if let Some(body) = fetch_probe_text(&agent, "https://api.ip.sb/geoip")
        && let Some(code) = parse_country_code_from_ip_sb(&body)
    {
        return code == "CN";
    }
    if let Some(body) = fetch_probe_text(&agent, "https://www.cloudflare.com/cdn-cgi/trace")
        && let Some(code) = parse_loc_from_cf_trace(&body)
    {
        return code == "CN";
    }
    false
}

fn fetch_probe_text(agent: &ureq::Agent, url: &str) -> Option<String> {
    let resp = agent.get(url).call().ok()?;
    let mut reader = resp.into_body().into_reader().take(MAX_PROBE_BYTES);
    let mut text = String::new();
    reader.read_to_string(&mut text).ok()?;
    Some(text)
}

fn build_download_agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_global(None)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(15)))
        .timeout_recv_body(Some(Duration::from_secs(600)))
        .build();
    ureq::Agent::new_with_config(config)
}

/// Build an adaptive `analysis_config.cfg` tuned to the host CPU thread count
/// and whether a CPU (Eigen) backend is selected.
pub fn adaptive_analysis_config(cpu_threads: usize, is_cpu_backend: bool) -> String {
    let cores = cpu_threads.max(1);
    let (analysis_threads, search_threads, batch_size, cache_pow) = if is_cpu_backend {
        let search = (cores / 2).clamp(2, 6);
        let analysis = (cores / search).clamp(1, 2);
        (analysis, search, 16, 18)
    } else if cores <= 8 {
        (2, 4, 32, 18)
    } else if cores <= 16 {
        (4, 6, 64, 19)
    } else {
        (6, 6, 64, 20)
    };
    format!(
        "# Default KataGo analysis configuration for LanKe (adaptive for {cores} CPU threads, cpu_backend={is_cpu_backend})\n\
         \n\
         # Report winrates as BLACK (required by LanKe).\n\
         reportAnalysisWinratesAs = BLACK\n\
         \n\
         # Do not assume passing ends the game under Tromp-Taylor scoring.\n\
         conservativePass = true\n\
         \n\
         # Default search limits when omitted by an individual query.\n\
         maxVisits = 500\n\
         \n\
         # Threading and batching defaults (adaptive for host hardware).\n\
         numAnalysisThreads = {analysis_threads}\n\
         numSearchThreads = {search_threads}\n\
         nnMaxBatchSize = {batch_size}\n\
         \n\
         # Neural net cache and symmetry randomization.\n\
         nnCacheSizePowerOfTwo = {cache_pow}\n\
         nnMutexPoolSizePowerOfTwo = 16\n\
         nnRandomize = true\n"
    )
}

/// Write an adaptive `analysis_config.cfg` to `path` atomically for a GPU backend.
pub fn write_default_analysis_config(path: &Path) -> Result<(), EngineError> {
    write_default_analysis_config_for(path, false)
}

/// Write an adaptive `analysis_config.cfg` to `path` atomically for either a CPU (`eigen`) or GPU backend.
pub fn write_default_analysis_config_for(path: &Path, is_cpu: bool) -> Result<(), EngineError> {
    let cores = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(4);
    write_analysis_config_str(path, &adaptive_analysis_config(cores, is_cpu))
}

fn write_analysis_config_str(path: &Path, content: &str) -> Result<(), EngineError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            EngineError::Transport(format!(
                "failed to create config dir `{}`: {e}",
                parent.display()
            ))
        })?;
    }
    let tmp = path.with_extension("cfg.part");
    fs::write(&tmp, content)
        .map_err(|e| EngineError::Transport(format!("failed to write `{}`: {e}", tmp.display())))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        EngineError::Transport(format!("failed to install `{}`: {e}", path.display()))
    })?;
    Ok(())
}

/// Download `raw_url` to `dest` by trying candidate mirrors in order.
/// Returns the label of the mirror that succeeded.
pub fn download_to_path<F>(
    raw_url: &str,
    dest: &Path,
    is_cn: bool,
    custom_mirror: Option<&str>,
    cancel: &AtomicBool,
    mut on_chunk: F,
) -> Result<String, EngineError>
where
    F: FnMut(u64, Option<u64>, &str),
{
    ensure_crypto_provider();
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            EngineError::Transport(format!(
                "failed to create download dir `{}`: {e}",
                parent.display()
            ))
        })?;
    }

    let agent = build_download_agent();
    let candidates = github_candidate_urls(raw_url, is_cn, custom_mirror);
    let part_path = temp_part_path(dest);
    let mut errors = Vec::new();

    for candidate in &candidates {
        if cancel.load(Ordering::Acquire) {
            let _ = fs::remove_file(&part_path);
            return Err(EngineError::Cancelled);
        }
        let label = mirror_label(candidate, raw_url);
        match stream_single_url(&agent, candidate, &part_path, &label, cancel, &mut on_chunk) {
            Ok(()) => {
                fs::rename(&part_path, dest).map_err(|e| {
                    let _ = fs::remove_file(&part_path);
                    EngineError::Transport(format!(
                        "failed to move downloaded file to `{}`: {e}",
                        dest.display()
                    ))
                })?;
                return Ok(label);
            }
            Err(err) => {
                let _ = fs::remove_file(&part_path);
                if cancel.load(Ordering::Acquire) {
                    return Err(EngineError::Cancelled);
                }
                errors.push(format!("{label}: {err}"));
            }
        }
    }

    Err(EngineError::Transport(format!(
        "所有下载源均失败 ({})",
        errors.join("; ")
    )))
}

fn temp_part_path(dest: &Path) -> PathBuf {
    let mut name = dest
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_default();
    name.push(".part");
    dest.with_file_name(name)
}

fn stream_single_url<F>(
    agent: &ureq::Agent,
    url: &str,
    part_path: &Path,
    mirror: &str,
    cancel: &AtomicBool,
    on_chunk: &mut F,
) -> Result<(), String>
where
    F: FnMut(u64, Option<u64>, &str),
{
    let resp = agent.get(url).call().map_err(|e| e.to_string())?;
    let total = resp.body().content_length();
    if let Some(len) = total
        && len > MAX_DOWNLOAD_BYTES
    {
        return Err(format!("文件过大 ({len} bytes)"));
    }

    let mut reader = resp.into_body().into_reader();
    let mut file = File::create(part_path).map_err(|e| format!("创建临时文件失败: {e}"))?;
    let mut buf = vec![0u8; CHUNK_SIZE];
    let mut downloaded: u64 = 0;
    let mut last_emit = Instant::now();
    on_chunk(0, total, mirror);

    loop {
        if cancel.load(Ordering::Acquire) {
            // internal String error; the caller (`download_to_path`) re-checks
            // `cancel` and converts this into `EngineError::Cancelled`
            return Err("下载已取消".into());
        }
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("读取失败: {e}"))?;
        if n == 0 {
            break;
        }
        downloaded = downloaded
            .checked_add(n as u64)
            .ok_or_else(|| "文件大小溢出".to_string())?;
        if downloaded > MAX_DOWNLOAD_BYTES {
            return Err("下载内容超过安全上限".into());
        }
        file.write_all(&buf[..n])
            .map_err(|e| format!("写入失败: {e}"))?;
        if last_emit.elapsed() >= Duration::from_millis(80) {
            on_chunk(downloaded, total, mirror);
            last_emit = Instant::now();
        }
    }
    if downloaded == 0 {
        return Err("下载内容为空".into());
    }
    file.flush().map_err(|e| format!("刷盘失败: {e}"))?;
    on_chunk(downloaded, total.or(Some(downloaded)), mirror);
    Ok(())
}

/// Safely extract a KataGo `.zip` archive into `target_dir`.
///
/// Rejects path traversal (`..` / absolute paths / drive prefixes), symlinks,
/// and excessive total uncompressed size. Strips the parent directory of
/// `exe_name` inside the archive so the executable and companion DLLs/configs
/// land together in `target_dir`.
pub fn extract_zip_safely(
    zip_path: &Path,
    target_dir: &Path,
    exe_name: &str,
) -> Result<PathBuf, EngineError> {
    fs::create_dir_all(target_dir).map_err(|e| {
        EngineError::Transport(format!(
            "failed to create target dir `{}`: {e}",
            target_dir.display()
        ))
    })?;
    let file = File::open(zip_path).map_err(|e| {
        EngineError::Transport(format!("failed to open zip `{}`: {e}", zip_path.display()))
    })?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| {
        EngineError::Transport(format!("invalid zip `{}`: {e}", zip_path.display()))
    })?;

    // First pass: validate every entry and locate the parent directory of `exe_name`.
    let mut exe_prefix: Option<PathBuf> = None;
    let mut declared_total: u64 = 0;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| EngineError::Transport(format!("zip entry error: {e}")))?;
        if entry.is_symlink() {
            return Err(EngineError::Transport(format!(
                "refusing symlink in zip: {}",
                entry.name()
            )));
        }
        if let Some(mode) = entry.unix_mode()
            && (mode & 0o170000) == 0o120000
        {
            return Err(EngineError::Transport(format!(
                "refusing unix symlink in zip: {}",
                entry.name()
            )));
        }
        let enclosed = entry.enclosed_name().ok_or_else(|| {
            EngineError::Transport(format!("refusing unsafe path in zip: {}", entry.name()))
        })?;
        // Double-check components for absolute/parent traversal.
        if enclosed
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(EngineError::Transport(format!(
                "refusing non-normal path in zip: {}",
                entry.name()
            )));
        }
        declared_total = declared_total
            .checked_add(entry.size())
            .ok_or_else(|| EngineError::Transport("zip size overflow".into()))?;
        if declared_total > MAX_DOWNLOAD_BYTES {
            return Err(EngineError::Transport(
                "zip exceeds safety size limit".into(),
            ));
        }
        if !entry.is_dir()
            && enclosed
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(exe_name))
        {
            exe_prefix = Some(enclosed.parent().map(Path::to_path_buf).unwrap_or_default());
        }
    }

    let prefix = exe_prefix.ok_or_else(|| {
        EngineError::Transport(format!("zip archive did not contain `{exe_name}`"))
    })?;

    // Second pass: extract files under `prefix` into `target_dir`.
    let mut extracted_total: u64 = 0;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| EngineError::Transport(format!("zip entry error: {e}")))?;
        if entry.is_dir() {
            continue;
        }
        let Some(enclosed) = entry.enclosed_name() else {
            return Err(EngineError::Transport("unsafe zip entry path".into()));
        };
        let rel = if prefix.as_os_str().is_empty() {
            enclosed.as_path()
        } else if let Ok(stripped) = enclosed.strip_prefix(&prefix) {
            stripped
        } else {
            continue;
        };
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out_path = target_dir.join(rel);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                EngineError::Transport(format!("failed to create `{}`: {e}", parent.display()))
            })?;
        }
        let remaining = MAX_DOWNLOAD_BYTES.saturating_sub(extracted_total);
        let mut limited = (&mut entry).take(remaining.saturating_add(1));
        let mut out_file = File::create(&out_path).map_err(|e| {
            EngineError::Transport(format!("failed to create `{}`: {e}", out_path.display()))
        })?;
        let copied = io::copy(&mut limited, &mut out_file).map_err(|e| {
            let _ = fs::remove_file(&out_path);
            EngineError::Transport(format!("failed to extract `{}`: {e}", out_path.display()))
        })?;
        extracted_total = extracted_total.saturating_add(copied);
        if extracted_total > MAX_DOWNLOAD_BYTES {
            let _ = fs::remove_file(&out_path);
            return Err(EngineError::Transport(
                "extracted zip contents exceed safety size limit".into(),
            ));
        }
    }

    let exe_path = target_dir.join(exe_name);
    if !exe_path.is_file() {
        return Err(EngineError::Transport(format!(
            "extracted executable missing at `{}`",
            exe_path.display()
        )));
    }
    set_executable(&exe_path)?;
    Ok(exe_path)
}

#[cfg(unix)]
fn set_executable(path: &Path) -> Result<(), EngineError> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .map_err(|e| EngineError::Transport(format!("failed to chmod `{}`: {e}", path.display())))
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) -> Result<(), EngineError> {
    Ok(())
}

/// One-click install of KataGo executable + default model + optional Human SL
/// model + built-in `analysis_config.cfg` into `opts.target_dir`.
pub fn install_katago_bundle<F>(
    opts: &DownloadOptions,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<InstalledBundle, EngineError>
where
    F: FnMut(DownloadProgress),
{
    let asset = match opts.katago_asset_id.as_deref().map(str::trim) {
        Some(id) if !id.is_empty() => {
            katago_asset_by_id(std::env::consts::OS, std::env::consts::ARCH, id).ok_or_else(|| {
                EngineError::InvalidConfig(format!("未知的 KataGo 引擎后端选项: {id}"))
            })?
        }
        _ => recommended_katago_asset().ok_or_else(|| {
            EngineError::Transport(format!(
                "当前平台 ({}/{}) 暂不支持自动下载，请手动指定 KataGo 路径",
                std::env::consts::OS,
                std::env::consts::ARCH
            ))
        })?,
    };
    let model_asset = model_asset_by_id(&opts.model_id)
        .ok_or_else(|| EngineError::InvalidConfig(format!("未知的模型选项: {}", opts.model_id)))?;

    fs::create_dir_all(&opts.target_dir).map_err(|e| {
        EngineError::Transport(format!("无法创建目录 `{}`: {e}", opts.target_dir.display()))
    })?;

    let step_total = if opts.include_human_model { 4 } else { 3 };
    let custom_mirror = read_mirror_override();

    on_progress(DownloadProgress {
        item: "检测网络区域".to_string(),
        step_index: 0,
        step_total,
        downloaded: 0,
        total: None,
        mirror_label: String::new(),
        phase: DownloadPhase::DetectingRegion,
        is_cn_ip: None,
    });

    let is_cn = if let Some(ref m) = custom_mirror {
        !matches!(m.to_ascii_lowercase().as_str(), "none" | "direct" | "off")
    } else {
        detect_is_china_ip()
    };
    let mut mirror_used = if let Some(ref m) = custom_mirror {
        if matches!(m.to_ascii_lowercase().as_str(), "none" | "direct" | "off") {
            "GitHub 直连".to_string()
        } else {
            mirror_label(
                &format!("{}/{DEFAULT_MODEL_URL}", m.trim_end_matches('/')),
                DEFAULT_MODEL_URL,
            )
        }
    } else if is_cn {
        "gh-proxy.com".to_string()
    } else {
        "GitHub 直连".to_string()
    };

    // 1. KataGo binary
    let katago_path = opts.target_dir.join(asset.exe_name);
    if opts.overwrite || opts.overwrite_binary || !is_executable(&katago_path) {
        match asset.archive {
            ArchiveKind::RawExecutable => {
                mirror_used = download_to_path(
                    asset.url,
                    &katago_path,
                    is_cn,
                    custom_mirror.as_deref(),
                    cancel,
                    |downloaded, total, mirror| {
                        on_progress(DownloadProgress {
                            item: "KataGo 引擎".to_string(),
                            step_index: 1,
                            step_total,
                            downloaded,
                            total,
                            mirror_label: mirror.to_string(),
                            phase: DownloadPhase::Downloading,
                            is_cn_ip: Some(is_cn),
                        });
                    },
                )?;
                set_executable(&katago_path)?;
            }
            ArchiveKind::Zip => {
                let zip_path = opts.target_dir.join(format!("{}.zip", asset.id));
                mirror_used = download_to_path(
                    asset.url,
                    &zip_path,
                    is_cn,
                    custom_mirror.as_deref(),
                    cancel,
                    |downloaded, total, mirror| {
                        on_progress(DownloadProgress {
                            item: "KataGo 引擎".to_string(),
                            step_index: 1,
                            step_total,
                            downloaded,
                            total,
                            mirror_label: mirror.to_string(),
                            phase: DownloadPhase::Downloading,
                            is_cn_ip: Some(is_cn),
                        });
                    },
                )?;
                on_progress(DownloadProgress {
                    item: "解压 KataGo 引擎".to_string(),
                    step_index: 1,
                    step_total,
                    downloaded: 0,
                    total: None,
                    mirror_label: mirror_used.clone(),
                    phase: DownloadPhase::Extracting,
                    is_cn_ip: Some(is_cn),
                });
                let extract_res = extract_zip_safely(&zip_path, &opts.target_dir, asset.exe_name);
                let _ = fs::remove_file(&zip_path);
                extract_res?;
            }
        }
    }

    // 2. Selected main neural network model
    let model_path = opts.target_dir.join(model_asset.filename);
    if opts.overwrite || !is_existing_model(&model_path) {
        let item_label = format!("主模型 ({})", model_asset.id);
        mirror_used = download_to_path(
            model_asset.url,
            &model_path,
            is_cn,
            custom_mirror.as_deref(),
            cancel,
            |downloaded, total, mirror| {
                on_progress(DownloadProgress {
                    item: item_label.clone(),
                    step_index: 2,
                    step_total,
                    downloaded,
                    total,
                    mirror_label: mirror.to_string(),
                    phase: DownloadPhase::Downloading,
                    is_cn_ip: Some(is_cn),
                });
            },
        )?;
    }

    // 3. Optional Human SL model
    let human_model = if opts.include_human_model {
        let hp = opts.target_dir.join(HUMAN_SL_MODEL_FILENAME);
        if opts.overwrite || !is_existing_model(&hp) {
            mirror_used = download_to_path(
                HUMAN_SL_MODEL_URL,
                &hp,
                is_cn,
                custom_mirror.as_deref(),
                cancel,
                |downloaded, total, mirror| {
                    on_progress(DownloadProgress {
                        item: "人类风格模型 (b18)".to_string(),
                        step_index: 3,
                        step_total,
                        downloaded,
                        total,
                        mirror_label: mirror.to_string(),
                        phase: DownloadPhase::Downloading,
                        is_cn_ip: Some(is_cn),
                    });
                },
            )?;
        }
        Some(hp)
    } else {
        None
    };

    // 4. Built-in analysis_config.cfg (no network needed)
    let config_path = opts.target_dir.join(DEFAULT_CONFIG_FILENAME);
    if opts.overwrite || !config_path.is_file() {
        on_progress(DownloadProgress {
            item: "写入默认配置文件".to_string(),
            step_index: step_total,
            step_total,
            downloaded: 0,
            total: None,
            mirror_label: mirror_used.clone(),
            phase: DownloadPhase::WritingConfig,
            is_cn_ip: Some(is_cn),
        });
        let is_cpu_asset = asset.id.contains("eigen");
        let cores = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(4);
        write_analysis_config_str(&config_path, &adaptive_analysis_config(cores, is_cpu_asset))?;
    }

    on_progress(DownloadProgress {
        item: "安装完成".to_string(),
        step_index: step_total,
        step_total,
        downloaded: 0,
        total: None,
        mirror_label: mirror_used.clone(),
        phase: DownloadPhase::Completed,
        is_cn_ip: Some(is_cn),
    });

    Ok(InstalledBundle {
        katago: katago_path,
        model: model_path,
        human_model,
        config: config_path,
        is_cn_ip: is_cn,
        mirror_used,
    })
}

fn is_existing_model(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() >= MIN_EXISTING_MODEL_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "kata-engine-dl-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn parse_ip_sb_country_code() {
        assert_eq!(
            parse_country_code_from_ip_sb(r#"{"country_code":"cn","ip":"1.2.3.4"}"#),
            Some("CN".to_string())
        );
        assert_eq!(
            parse_country_code_from_ip_sb(r#"{"country_code":"SG"}"#),
            Some("SG".to_string())
        );
        assert_eq!(parse_country_code_from_ip_sb("{}"), None);
        assert_eq!(parse_country_code_from_ip_sb("not-json"), None);
    }

    #[test]
    fn parse_cf_trace_loc() {
        let sample = "fl=123\nh=www.cloudflare.com\nloc=CN\ntls=TLSv1.3\n";
        assert_eq!(parse_loc_from_cf_trace(sample), Some("CN".to_string()));
        assert_eq!(parse_loc_from_cf_trace("loc=sg\n"), Some("SG".to_string()));
        assert_eq!(parse_loc_from_cf_trace("fl=123\n"), None);
    }

    #[test]
    fn github_candidate_urls_respects_region_and_override() {
        let raw = "https://github.com/lightvector/KataGo/releases/download/v1.19.0/a.zip";
        let cn = github_candidate_urls(raw, true, None);
        assert_eq!(cn[0], format!("https://gh-proxy.com/{raw}"));
        assert_eq!(cn[1], format!("https://ghproxy.net/{raw}"));
        assert_eq!(cn[2], raw);

        let global = github_candidate_urls(raw, false, None);
        assert_eq!(global[0], raw);
        assert_eq!(global[1], format!("https://gh-proxy.com/{raw}"));
        assert_eq!(global[2], format!("https://ghproxy.net/{raw}"));

        let custom = github_candidate_urls(raw, false, Some("https://mirror.example.com/"));
        assert_eq!(
            custom,
            vec![format!("https://mirror.example.com/{raw}"), raw.to_string()]
        );

        let direct = github_candidate_urls(raw, true, Some("direct"));
        assert_eq!(direct, vec![raw.to_string()]);
        assert_eq!(
            github_candidate_urls(raw, true, Some("NONE")),
            vec![raw.to_string()]
        );
    }

    #[test]
    fn mirror_label_formats_direct_and_mirrors() {
        let raw = "https://github.com/a/b";
        assert_eq!(mirror_label(raw, raw), "GitHub 直连");
        assert_eq!(
            mirror_label("https://gh-proxy.com/https://github.com/a/b", raw),
            "gh-proxy.com"
        );
        assert_eq!(
            mirror_label(
                "https://custom.local:8443/proxy/https://github.com/a/b",
                raw
            ),
            "custom.local:8443"
        );
        let non_gh = "https://media.katagotraining.org/uploaded/networks/models/kata1/m.bin.gz";
        assert_eq!(mirror_label(non_gh, non_gh), "官方直连");
        assert_eq!(
            github_candidate_urls(non_gh, true, None),
            vec![non_gh.to_string()]
        );
        assert_eq!(
            github_candidate_urls(non_gh, true, Some("https://mirror.example.com")),
            vec![non_gh.to_string()]
        );
    }

    #[test]
    fn model_catalog_contains_expected_tiers() {
        assert!(MODEL_CATALOG.len() >= 4);
        assert_eq!(default_model_asset().id, DEFAULT_MODEL_ID);
        assert_eq!(model_asset_by_id("").unwrap().id, DEFAULT_MODEL_ID);
        assert_eq!(model_asset_by_id("b10c512").unwrap().size_mb, 90);
        assert_eq!(model_asset_by_id("b11c768").unwrap().size_mb, 202);
        assert!(!model_asset_by_id("b18c384nbt").unwrap().uses_github_mirror);
        assert!(model_asset_by_id("nonexistent").is_none());
    }

    #[test]
    fn coach_model_catalog_is_fully_licensed() {
        // Red line: every LoGos entry must carry the non-commercial notice.
        assert!(COACH_MODEL_CATALOG.len() >= 3);
        for entry in COACH_MODEL_CATALOG {
            assert!(
                entry.license_notice.contains("CC BY-NC"),
                "{} missing license",
                entry.id
            );
            assert!(
                entry.url.starts_with(
                    "https://huggingface.co/dwdcth/LoGos-7B-Dynamic-GGUF/resolve/main/"
                )
            );
            assert!(entry.filename.ends_with(".gguf"));
            assert!(entry.size_mb > 0);
        }
        // empty/unknown lookups fall back to / reject cleanly
        assert_eq!(coach_model_by_id("").unwrap().id, "logos-7b-dyn-4.8bpw");
        assert_eq!(
            coach_model_by_id("logos-7b-dyn-3.8bpw").unwrap().filename,
            "LoGos-7B-Dyn-3.8bpw.gguf"
        );
        assert!(coach_model_by_id("no-such-quant").is_none());
    }

    #[test]
    fn coach_model_candidate_urls_respect_region_and_override() {
        let entry = coach_model_by_id("").unwrap();
        let raw = entry.url;

        // non-CN: direct only (no automatic HF mirror fallback)
        let global = coach_model_candidate_urls(entry, false, None);
        assert_eq!(global, vec![raw.to_string()]);

        // CN: hf-mirror.com first, direct fallback
        let cn = coach_model_candidate_urls(entry, true, None);
        assert_eq!(
            cn,
            vec![format!("{HF_MIRROR_PREFIX}/{raw}"), raw.to_string()]
        );

        // custom prefix mirror wins over region detection
        let custom = coach_model_candidate_urls(entry, true, Some("https://mirror.example.com/"));
        assert_eq!(
            custom,
            vec![format!("https://mirror.example.com/{raw}"), raw.to_string()]
        );

        // opt-out values force direct even in CN
        for off in ["none", "direct", "OFF"] {
            assert_eq!(
                coach_model_candidate_urls(entry, true, Some(off)),
                vec![raw.to_string()]
            );
        }
    }

    #[test]
    fn platform_assets_cover_macos_linux_windows() {
        let mac_arm = available_katago_assets_for("macos", "aarch64");
        assert_eq!(mac_arm.len(), 1);
        assert_eq!(mac_arm[0].archive, ArchiveKind::RawExecutable);
        assert!(mac_arm[0].url.contains("macos-arm64"));

        let mac_x64 = available_katago_assets_for("macos", "x86_64");
        assert_eq!(mac_x64.len(), 1);
        assert!(mac_x64[0].url.contains("macos-x86_64"));

        let linux = available_katago_assets_for("linux", "x86_64");
        assert!(linux.len() >= 6);
        assert_eq!(linux[0].id, "linux-x64-opencl");
        assert_eq!(linux[0].archive, ArchiveKind::Zip);
        assert!(katago_asset_by_id("linux", "x86_64", "linux-x64-cuda").is_some());
        assert!(katago_asset_by_id("linux", "x86_64", "linux-x64-trt").is_some());
        assert_eq!(
            eigen_fallback_asset_id("linux", "x86_64"),
            Some("linux-x64-eigenavx2")
        );
        assert_eq!(
            cuda_upgrade_asset_id("linux", "x86_64"),
            Some("linux-x64-cuda")
        );

        let win = available_katago_assets_for("windows", "x86_64");
        assert!(win.len() >= 7);
        assert_eq!(win[0].id, "windows-x64-opencl");
        assert_eq!(win[0].exe_name, "katago.exe");
        assert!(katago_asset_by_id("windows", "x86_64", "windows-x64-cuda").is_some());
        assert!(katago_asset_by_id("windows", "x86_64", "windows-x64-trt").is_some());
        assert!(katago_asset_by_id("windows", "x86_64", "windows-x64-directml").is_some());
        assert_eq!(
            eigen_fallback_asset_id("windows", "x86_64"),
            Some("windows-x64-eigenavx2")
        );
        assert_eq!(
            cuda_upgrade_asset_id("windows", "x86_64"),
            Some("windows-x64-cuda")
        );
        assert_eq!(eigen_fallback_asset_id("macos", "aarch64"), None);
        assert_eq!(cuda_upgrade_asset_id("macos", "aarch64"), None);

        assert_eq!(
            recommended_katago_asset_with_opencl("windows", "x86_64", false)
                .expect("fallback asset")
                .id,
            "windows-x64-eigenavx2"
        );
        assert_eq!(
            recommended_katago_asset_with_opencl("windows", "x86_64", true)
                .expect("opencl asset")
                .id,
            "windows-x64-opencl"
        );
        assert_eq!(
            recommended_katago_asset_with_opencl("linux", "x86_64", false)
                .expect("linux fallback asset")
                .id,
            "linux-x64-eigenavx2"
        );
        assert_eq!(
            recommended_katago_asset_with_opencl("linux", "x86_64", true)
                .expect("linux opencl asset")
                .id,
            "linux-x64-opencl"
        );
    }

    #[test]
    fn bs50_big_board_opencl_variants_present() {
        // M5-37 (popups.py:574-588): win/linux OpenCL lists carry a `+bs50`
        // variant for boards >= 30 lanes, same release/version pattern.
        for os in ["linux", "windows"] {
            let assets = available_katago_assets_for(os, "x86_64");
            let bs50: Vec<&KatagoAsset> =
                assets.iter().filter(|a| a.id.ends_with("bs50")).collect();
            assert_eq!(bs50.len(), 1, "{os}: {assets:?}");
            let bs50 = bs50[0];
            assert!(bs50.url.ends_with("+bs50.zip"), "got {}", bs50.url);
            assert!(bs50.url.contains("opencl"), "got {}", bs50.url);
            assert_eq!(bs50.archive, ArchiveKind::Zip);
            assert_eq!(bs50.exe_name, assets[0].exe_name);
            // plain OpenCL entry still present and distinct
            assert!(
                assets
                    .iter()
                    .any(|a| a.id.ends_with("opencl") && !a.id.ends_with("bs50")),
                "{os}: plain opencl missing"
            );
        }
        // no bs50 for macOS (Metal builds support big boards natively)
        let mac = available_katago_assets_for("macos", "aarch64");
        assert!(mac.iter().all(|a| !a.url.contains("bs50")));
    }

    #[test]
    fn parse_katagotraining_response_single_object_and_array() {
        // M5-38: upstream reads ["model_file"] from a single JSON object
        // (popups.py:748). Name prefers an explicit `name` field.
        let single = r#"{
            "id": 5914,
            "name": "kata1-b18c384nbt-s9999305025",
            "model_file": "https://media.katagotraining.org/uploaded/networks/models/kata1/kata1-b18c384nbt-s9999305025-d4251092423.bin.gz",
            "training_run": "kata1"
        }"#;
        let models = parse_katagotraining_response(single).expect("parses");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].name, "kata1-b18c384nbt-s9999305025");
        assert!(
            models[0]
                .url
                .starts_with("https://media.katagotraining.org/")
        );

        // array form + name derived from the URL basename when absent
        let arr = r#"[
            {"model_file": "https://media.katagotraining.org/m/kata1-b40c384-s1.bin.gz"},
            {"name": "", "model_file": "https://media.katagotraining.org/m/kata1-b6c96-s2.bin.gz"},
            {"error": "no model here"}
        ]"#;
        let models = parse_katagotraining_response(arr).expect("parses");
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].name, "kata1-b40c384-s1", "sorted by name");
        assert_eq!(models[1].name, "kata1-b6c96-s2", "derived from basename");

        // P2 REVIEW_FIXES: malformed bodies are hard errors — a silent
        // Ok(vec![]) would read as "server has no models"
        assert!(matches!(
            parse_katagotraining_response("not json"),
            Err(EngineError::Transport(_))
        ));
        assert!(matches!(
            parse_katagotraining_response("null"),
            Err(EngineError::Transport(_))
        ));
        assert!(matches!(
            parse_katagotraining_response("42"),
            Err(EngineError::Transport(_))
        ));
        assert!(matches!(
            parse_katagotraining_response(r#""text""#),
            Err(EngineError::Transport(_))
        ));
        // well-formed objects whose entries lack a usable model_file stay Ok
        assert!(
            parse_katagotraining_response(r#"{"model_file": 42}"#)
                .expect("parses")
                .is_empty()
        );
        assert!(
            parse_katagotraining_response(r#"{"model_file": "  "}"#)
                .expect("parses")
                .is_empty()
        );
        // oversized bodies are rejected by the byte guard before parsing:
        // one byte past the limit is already fatal (P2)
        let oversized = "x".repeat(MAX_MODEL_API_BYTES as usize + 1);
        assert!(matches!(
            parse_model_api_body(&oversized),
            Err(EngineError::Transport(ref msg)) if msg.contains("safety limit")
        ));
        // …while a body at exactly the limit flows through to JSON parsing
        let at_limit = " ".repeat(MAX_MODEL_API_BYTES as usize);
        assert!(matches!(
            parse_model_api_body(&at_limit),
            Err(EngineError::Transport(ref msg)) if msg.contains("invalid katagotraining JSON")
        ));
    }

    #[test]
    fn write_default_analysis_config_creates_file() {
        let dir = temp_dir("cfg");
        let cfg_path = dir.join("analysis_config.cfg");
        write_default_analysis_config(&cfg_path).expect("write config");
        let text = fs::read_to_string(&cfg_path).expect("read config");
        assert!(text.contains("reportAnalysisWinratesAs = BLACK"));
        assert!(text.contains("conservativePass = true"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn extract_zip_safely_extracts_nested_katago_and_siblings() {
        let dir = temp_dir("zip-ok");
        let zip_path = dir.join("katago.zip");
        {
            let file = File::create(&zip_path).expect("create zip");
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("pkg/katago.exe", opts).unwrap();
            zw.write_all(b"exe-bytes").unwrap();
            zw.start_file("pkg/libopencl.dll", opts).unwrap();
            zw.write_all(b"dll-bytes").unwrap();
            zw.finish().unwrap();
        }
        let out_dir = dir.join("out");
        let exe = extract_zip_safely(&zip_path, &out_dir, "katago.exe").expect("extract");
        assert_eq!(exe, out_dir.join("katago.exe"));
        assert_eq!(fs::read(out_dir.join("katago.exe")).unwrap(), b"exe-bytes");
        assert_eq!(
            fs::read(out_dir.join("libopencl.dll")).unwrap(),
            b"dll-bytes"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn extract_zip_safely_rejects_zip_slip() {
        let dir = temp_dir("zip-slip");
        let zip_path = dir.join("evil.zip");
        {
            let file = File::create(&zip_path).expect("create zip");
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("../escape.txt", opts).unwrap();
            zw.write_all(b"nope").unwrap();
            zw.start_file("katago", opts).unwrap();
            zw.write_all(b"bin").unwrap();
            zw.finish().unwrap();
        }
        let out_dir = dir.join("out");
        let err = extract_zip_safely(&zip_path, &out_dir, "katago").unwrap_err();
        assert!(matches!(err, EngineError::Transport(_)));
        assert!(!dir.join("escape.txt").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn download_resource_pack_validates_sgf_attribution_and_size() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;

        fn spawn_once(code: u16, body: String) -> String {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            std::thread::spawn(move || {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    while reader.read_line(&mut line).unwrap_or(0) > 0 {
                        if line.trim().is_empty() {
                            break;
                        }
                        line.clear();
                    }
                    let reply = format!(
                        "HTTP/1.1 {code} OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(reply.as_bytes());
                }
            });
            format!("http://{addr}/kogo.sgf")
        }

        let dir = temp_dir("res-pack");
        let dest = dir.join("kogo.sgf");

        // Rejects non-SGF HTML payload.
        let html_url = spawn_once(200, "<html>not sgf</html>".into());
        assert!(download_resource_pack_from_urls(&[html_url], &dest, true).is_err());
        assert!(!dest.exists());

        // Rejects SGF missing attribution header.
        let stripped_url = spawn_once(200, "(;GM[1]FF[4]SZ[19];B[pd])".into());
        assert!(download_resource_pack_from_urls(&[stripped_url], &dest, true).is_err());
        assert!(!dest.exists());

        // Accepts valid attributed SGF and writes atomically.
        let ok_sgf = "(;GM[1]FF[4]SZ[19]GC[Kogo's Joseki Dictionary - waterfire.us];B[pd];W[qf])";
        let ok_url = spawn_once(200, ok_sgf.into());
        let saved = download_resource_pack_from_urls(&[ok_url], &dest, true).expect("download ok");
        assert_eq!(saved, dest);
        assert_eq!(fs::read_to_string(&dest).unwrap(), ok_sgf);
        assert!(!temp_part_path(&dest).exists());
        assert!(resource_pack_by_id("kogo-joseki").is_some());

        let _ = fs::remove_dir_all(dir);
    }
}
