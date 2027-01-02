//! Streaming LLM coach client (RapaceGo-style LoGos / OpenAI-compatible).
//!
//! FROZEN CROSS-CRATE CONTRACT — the types and trait below are consumed by
//! `kata-ai::coach::service::CoachPipeline` and must not change signature
//! without bumping every caller. Track A2 implements `LocalLlamaProcess`,
//! `OpenAiCompatClient`, `redact_secrets`, and the SSE plumbing below this
//! block.
//!
//! Security rules (Phase A Wave 1 spec, red line 4):
//! * API keys are read ONLY from the environment variable named by
//!   `CoachConfig::api_key_env`; they are never persisted.
//! * `OpenAiCompatClient` must reject plaintext `http://` for non-loopback
//!   hosts (`127.0.0.1` / `localhost` / `::1` are exempt).
//! * `redact_secrets` masks whole `Bearer <tok>` / `sk-<tok>` /
//!   `api_key=<tok>` runs BEFORE any delimiter splitting, so a comma-joined
//!   argv or log line can never leak a suffix.

use std::sync::atomic::AtomicBool;

/// One streaming completion request. `prefill` is appended to the prompt as
/// an assistant-side conditional opener (e.g. 「如果黑棋下在C3，」) so the
/// model continues instead of re-answering; `cache_prompt` enables prefix
/// caching for batch reviews.
#[derive(Debug, Clone)]
pub struct CoachRequest {
    pub system_prompt: String,
    pub user_prompt: String,
    pub prefill: String,
    pub temperature: f64,
    pub max_tokens: u32,
    pub cache_prompt: bool,
}

impl CoachRequest {
    pub fn new(system_prompt: impl Into<String>, user_prompt: impl Into<String>) -> Self {
        Self {
            system_prompt: system_prompt.into(),
            user_prompt: user_prompt.into(),
            prefill: String::new(),
            temperature: 0.35,
            max_tokens: 512,
            cache_prompt: true,
        }
    }
}

/// One incremental streaming delta (`delta`), or the final flush (`done`).
#[derive(Debug, Clone)]
pub struct CoachChunk {
    pub delta: String,
    pub done: bool,
}

/// Transport-agnostic streaming completion interface implemented by
/// [`LocalLlamaProcess`] (local `llama-server`, loopback only) and
/// [`OpenAiCompatClient`] (any OpenAI-compatible HTTPS endpoint).
pub trait CoachTransport: Send + Sync {
    /// Probe the backend once (`/health` or a minimal completion) without
    /// starting a generation.
    fn health_check(&self) -> Result<(), crate::error::EngineError>;

    /// Stream one completion, invoking `on_chunk` per incremental delta.
    /// Cooperative cancellation via `cancel`; when set mid-stream the call
    /// returns `Err(EngineError::Cancelled)`. On success returns the full
    /// concatenated text (prefill excluded unless the backend echoes it).
    fn stream_completion(
        &self,
        req: &CoachRequest,
        cancel: &AtomicBool,
        on_chunk: &mut dyn FnMut(CoachChunk),
    ) -> Result<String, crate::error::EngineError>;
}

// ---------------------------------------------------------------------------
// Track A2 implementation (everything below the frozen contract block).
// ---------------------------------------------------------------------------

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::error::EngineError;
use kata_core::{CoachApiMode, CoachConfig};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Poll interval while waiting for llama-server `/health` to answer.
const HEALTH_POLL_INTERVAL: Duration = Duration::from_millis(500);
/// Upper bound on waiting for the model to load into (V)RAM — the reference
/// allows 3 minutes for the ~4.4 GB LoGos weight on slow disks.
const HEALTH_STARTUP_DEADLINE: Duration = Duration::from_secs(180);
/// Total budget for streaming one completion body. The cooperative `cancel`
/// flag is the interactive path; this is only the hang escape hatch
/// (ureq's body budget is not restarted per read).
const STREAM_BODY_BUDGET: Duration = Duration::from_secs(600);

/// Build a short-timeout agent for one-shot health probes.
fn health_agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(2)))
        .timeout_global(Some(Duration::from_secs(3)))
        .build();
    ureq::Agent::new_with_config(config)
}

/// Cached streaming agent used for completions (keeps HTTP/TLS pools warm).
fn stream_agent() -> ureq::Agent {
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    AGENT
        .get_or_init(|| {
            let config = ureq::Agent::config_builder()
                .timeout_connect(Some(Duration::from_secs(10)))
                .timeout_recv_response(Some(Duration::from_secs(60)))
                .timeout_recv_body(Some(STREAM_BODY_BUDGET))
                .http_status_as_error(false)
                .max_redirects(0)
                .build();
            ureq::Agent::new_with_config(config)
        })
        .clone()
}

/// Cached short-timeout agent for `/models` probes.
fn probe_agent() -> ureq::Agent {
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    AGENT
        .get_or_init(|| {
            let config = ureq::Agent::config_builder()
                .timeout_connect(Some(Duration::from_secs(5)))
                .timeout_global(Some(Duration::from_secs(10)))
                .http_status_as_error(false)
                .max_redirects(0)
                .build();
            ureq::Agent::new_with_config(config)
        })
        .clone()
}

/// Serialize a JSON request body. The workspace ureq build does not enable
/// ureq's `json` feature (`send_json` is feature-gated), so bodies are
/// serialized here and sent with an explicit `Content-Type`.
fn json_body(value: &serde_json::Value) -> Result<Vec<u8>, EngineError> {
    serde_json::to_vec(value).map_err(EngineError::Json)
}

/// One managed `llama-server` subprocess serving completions over loopback
/// HTTP. Security: the server is always bound to `127.0.0.1` — never an
/// externally reachable interface. Stderr is drained into a bounded ring
/// buffer so startup crashes (OOM, port conflict, bad GGUF) surface real
/// diagnostics instead of just an exit code.
#[derive(Debug)]
pub struct LocalLlamaProcess {
    port: u16,
    child: Mutex<Option<LlamaChild>>,
    stderr_tail: std::sync::Arc<Mutex<Vec<String>>>,
}

#[derive(Debug)]
struct LlamaChild {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl LocalLlamaProcess {
    /// Spawn `llama-server -m <model> --host 127.0.0.1 --port <port>` and
    /// block until `/health` answers 200 (models take 10-60 s to load; the
    /// deadline is [`HEALTH_STARTUP_DEADLINE`]).
    pub fn start(cfg: &CoachConfig) -> Result<Self, EngineError> {
        let server = crate::local::expand_home(&cfg.llama_server_path);
        let server = server.trim();
        if server.is_empty() {
            return Err(EngineError::InvalidConfig(
                "coach llama_server_path 为空：请先在设置里选择 llama-server 可执行文件".into(),
            ));
        }
        let model = crate::local::expand_home(&cfg.model_path);
        let model = model.trim();
        if model.is_empty() {
            return Err(EngineError::InvalidConfig(
                "coach model_path 为空：请先选择 LoGos .gguf 权重文件".into(),
            ));
        }
        let model_path = PathBuf::from(model);
        if !model_path.is_file() {
            return Err(EngineError::InvalidConfig(format!(
                "coach 权重文件不存在: {}",
                model_path.display()
            )));
        }
        let server_path = PathBuf::from(server);
        // Explicit paths are validated up front; bare command names
        // ("llama-server") resolve through PATH at spawn time.
        if server_path
            .parent()
            .is_some_and(|p| !p.as_os_str().is_empty())
            && !crate::local::is_executable(&server_path)
        {
            return Err(EngineError::ExecutableNotFound(server.to_string()));
        }

        let mut command = Command::new(&server_path);
        command
            .arg("-m")
            .arg(&model_path)
            .arg("--host")
            .arg("127.0.0.1")
            .arg("--port")
            .arg(cfg.port.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        command.creation_flags(CREATE_NO_WINDOW);
        let mut child = command.spawn().map_err(|e| {
            EngineError::Transport(format!("启动 llama-server 失败 `{server}`: {e}"))
        })?;
        let stdin = child.stdin.take();
        let stderr_tail = std::sync::Arc::new(Mutex::new(Vec::new()));
        if let Some(stderr) = child.stderr.take() {
            let tail = std::sync::Arc::clone(&stderr_tail);
            let _ = std::thread::Builder::new()
                .name("llama-stderr".into())
                .spawn(move || {
                    let reader = BufReader::new(stderr);
                    for line in reader.lines().map_while(Result::ok) {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        let mut guard = tail.lock().unwrap_or_else(|e| e.into_inner());
                        if guard.len() >= 20 {
                            guard.remove(0);
                        }
                        guard.push(trimmed.chars().take(240).collect());
                    }
                });
        }
        let process = Self {
            port: cfg.port,
            child: Mutex::new(Some(LlamaChild { child, stdin })),
            stderr_tail,
        };
        process.wait_until_healthy()?;
        Ok(process)
    }

    fn completion_url(&self) -> String {
        format!("http://127.0.0.1:{}/completion", self.port)
    }

    fn health_url(&self) -> String {
        format!("http://127.0.0.1:{}/health", self.port)
    }

    /// Poll `/health` until it answers 200, the child dies, or the startup
    /// deadline expires. On deadline the child is KILLED (not left running)
    /// so an immediate retry works — same policy as the reference.
    fn wait_until_healthy(&self) -> Result<(), EngineError> {
        let deadline = Instant::now() + HEALTH_STARTUP_DEADLINE;
        loop {
            self.ensure_child_alive()?;
            if self.probe_health() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                self.kill_child();
                return Err(EngineError::Transport(format!(
                    "讲解模型加载超时（{} 秒内 /health 未就绪）：请检查 .gguf 权重是否完整、\
                     显存是否足够",
                    HEALTH_STARTUP_DEADLINE.as_secs()
                )));
            }
            std::thread::sleep(HEALTH_POLL_INTERVAL);
        }
    }

    fn ensure_child_alive(&self) -> Result<(), EngineError> {
        let mut guard = self.child.lock().expect("llama child lock");
        match guard.as_mut() {
            Some(session) => match session.child.try_wait() {
                Ok(Some(status)) => {
                    let tail = self
                        .stderr_tail
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let detail = if tail.is_empty() {
                        String::new()
                    } else {
                        format!(" | stderr: {}", tail.join(" / "))
                    };
                    Err(EngineError::InvalidConfig(format!(
                        "llama-server 启动后即退出（{status}）：请检查权重文件与显卡构建是否匹配{detail}"
                    )))
                }
                Ok(None) => Ok(()),
                Err(e) => Err(EngineError::Io(e)),
            },
            None => Err(EngineError::NotRunning),
        }
    }

    fn probe_health(&self) -> bool {
        health_agent()
            .get(&self.health_url())
            .call()
            .is_ok_and(|resp| resp.status().as_u16() == 200)
    }

    /// Terminate the managed server: drop stdin first (graceful), then kill
    /// and reap. Idempotent; safe from any thread (no self-join risk — no
    /// reader threads were ever spawned).
    fn kill_child(&self) {
        if let Some(mut session) = self.child.lock().expect("llama child lock").take() {
            drop(session.stdin.take());
            let _ = session.child.kill();
            let _ = session.child.wait();
        }
    }

    /// Stop the managed llama-server (idempotent).
    pub fn stop(&mut self) {
        self.kill_child();
    }

    /// Stop the managed llama-server through a shared `Arc` handle (idempotent).
    pub fn shutdown(&self) {
        self.kill_child();
    }
}

impl Drop for LocalLlamaProcess {
    fn drop(&mut self) {
        self.kill_child();
    }
}

impl CoachTransport for LocalLlamaProcess {
    fn health_check(&self) -> Result<(), EngineError> {
        if self.probe_health() {
            Ok(())
        } else {
            Err(EngineError::Transport(format!(
                "llama-server /health 探测失败（127.0.0.1:{}）",
                self.port
            )))
        }
    }

    fn stream_completion(
        &self,
        req: &CoachRequest,
        cancel: &AtomicBool,
        on_chunk: &mut dyn FnMut(CoachChunk),
    ) -> Result<String, EngineError> {
        let body = serde_json::json!({
            "prompt": build_llama_prompt(req),
            "temperature": req.temperature,
            "n_predict": req.max_tokens,
            "cache_prompt": req.cache_prompt,
            "stream": true,
        });
        let resp = stream_agent()
            .post(&self.completion_url())
            .header("Content-Type", "application/json")
            .send(json_body(&body)?)
            .map_err(|e| {
                EngineError::Transport(redact_secrets(&format!(
                    "llama-server /completion 请求失败: {e}"
                )))
            })?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let detail = extract_http_error_detail(resp);
            let msg = match detail {
                Some(d) => format!("llama-server /completion 返回 HTTP {status}: {d}"),
                None => format!("llama-server /completion 返回 HTTP {status}"),
            };
            return Err(EngineError::Transport(redact_secrets(&msg)));
        }
        let reader = BufReader::new(resp.into_body().into_reader());
        stream_sse(reader, cancel, on_chunk, parse_llama_sse_data)
    }
}

/// llama-server prompt: system block, blank line, user text, then the
/// `prefill` appended verbatim (assistant-side conditional opener — the
/// model continues the sentence instead of re-answering). The concatenated
/// completion returned by [`CoachTransport::stream_completion`] does NOT
/// include the prefill; callers re-attach it themselves.
fn build_llama_prompt(req: &CoachRequest) -> String {
    let mut prompt = String::new();
    if !req.system_prompt.trim().is_empty() {
        prompt.push_str(req.system_prompt.trim_end());
        prompt.push_str("\n\n");
    }
    prompt.push_str(req.user_prompt.trim_end());
    prompt.push_str(&req.prefill);
    prompt
}

/// Shared SSE pump: reads `data:`-framed JSON events line by line and
/// forwards content deltas through `on_chunk`; returns the concatenated
/// text. The cooperative `cancel` flag is checked between reads — a
/// cancelled stream aborts with `EngineError::Cancelled`. A final
/// `done: true` chunk is always emitted exactly once (from the terminal
/// event, or synthesized at EOF when the server never sent one).
const MAX_SSE_LINE_BYTES: usize = 1024 * 1024;

fn read_line_capped<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> Result<usize, EngineError> {
    buf.clear();
    let n = std::io::Read::take(reader, (max_bytes + 1) as u64)
        .read_until(b'\n', buf)
        .map_err(|e| EngineError::Transport(format!("读取流式响应失败: {e}")))?;
    if buf.len() > max_bytes {
        return Err(EngineError::Protocol("SSE 单行超出 1 MiB 限制".into()));
    }
    Ok(n)
}

fn stream_sse<R, P>(
    reader: BufReader<R>,
    cancel: &AtomicBool,
    on_chunk: &mut dyn FnMut(CoachChunk),
    parse: P,
) -> Result<String, EngineError>
where
    R: std::io::Read,
    P: Fn(&str) -> Option<(String, bool)>,
{
    let mut reader = reader;
    let mut full = String::new();
    let mut raw_buf = Vec::new();
    let mut done = false;
    loop {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(EngineError::Cancelled);
        }
        let n = read_line_capped(&mut reader, &mut raw_buf, MAX_SSE_LINE_BYTES)?;
        if n == 0 {
            break; // clean EOF ends the stream
        }
        let line = std::str::from_utf8(&raw_buf)
            .map_err(|_| EngineError::Protocol("SSE 流式响应包含非法 UTF-8 字节".into()))?;
        let Some((delta, event_done)) = parse(line.trim_end()) else {
            continue; // keep-alive comment, blank, or unparsable line
        };
        if !delta.is_empty() {
            full.push_str(&delta);
        }
        if !delta.is_empty() || event_done {
            on_chunk(CoachChunk {
                delta,
                done: event_done,
            });
        }
        if event_done {
            done = true;
            break;
        }
    }
    if !done {
        return Err(EngineError::Transport(
            "流式响应提前中断（未收到结束标记）".into(),
        ));
    }
    Ok(full)
}

/// Parse one llama-server SSE line into `(content_delta, done)`. Accepts
/// both `data: {json}` framing and bare JSON lines (older llama.cpp builds
/// emitted plain JSON lines); `data: [DONE]` terminates. `None` for
/// comments, blanks, and unparsable payloads (half-lines are skipped, not
/// fatal).
pub(crate) fn parse_llama_sse_data(line: &str) -> Option<(String, bool)> {
    let trimmed = line.trim();
    let payload = trimmed
        .strip_prefix("data:")
        .map(str::trim)
        .unwrap_or(trimmed);
    if payload == "[DONE]" {
        return Some((String::new(), true));
    }
    #[derive(serde::Deserialize)]
    struct LlamaSsePayload {
        #[serde(default)]
        content: Option<String>,
        #[serde(default)]
        stop: Option<bool>,
        #[serde(default)]
        error: Option<serde_json::Value>,
    }
    let value: LlamaSsePayload = serde_json::from_str(payload).ok()?;
    if value.error.is_some() {
        return None;
    }
    let content = value.content.unwrap_or_default();
    let done = value.stop.unwrap_or(false);
    Some((content, done))
}

/// Parse one OpenAI-compatible SSE line into `(content_delta, done)`.
/// Unlike llama-server, only `data:`-prefixed lines count; `data: [DONE]`
/// or a non-empty `choices[0].finish_reason` terminates. `None` for
/// everything else (including usage-only chunks without `choices`).
pub(crate) fn parse_openai_sse_data(line: &str) -> Option<(String, bool)> {
    let trimmed = line.trim();
    let payload = trimmed.strip_prefix("data:")?.trim();
    if payload == "[DONE]" {
        return Some((String::new(), true));
    }
    if payload.is_empty() {
        return None;
    }
    #[derive(serde::Deserialize)]
    struct Delta {
        #[serde(default)]
        content: Option<String>,
    }
    #[derive(serde::Deserialize)]
    struct Choice {
        #[serde(default)]
        delta: Option<Delta>,
        #[serde(default)]
        finish_reason: Option<String>,
    }
    #[derive(serde::Deserialize)]
    struct SseChunk {
        #[serde(default)]
        choices: Vec<Choice>,
    }
    let value: SseChunk = serde_json::from_str(payload).ok()?;
    let choice = value.choices.into_iter().next()?;
    let delta = choice.delta.and_then(|d| d.content).unwrap_or_default();
    let done = choice.finish_reason.is_some_and(|f| !f.is_empty());
    Some((delta, done))
}

/// Parse one OpenAI-compatible `/v1/completions` SSE line into `(text_delta, done)`.
pub(crate) fn parse_openai_completions_sse_data(line: &str) -> Option<(String, bool)> {
    let trimmed = line.trim();
    let payload = trimmed.strip_prefix("data:")?.trim();
    if payload == "[DONE]" {
        return Some((String::new(), true));
    }
    if payload.is_empty() {
        return None;
    }
    #[derive(serde::Deserialize)]
    struct Choice {
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        finish_reason: Option<String>,
    }
    #[derive(serde::Deserialize)]
    struct SseChunk {
        #[serde(default)]
        choices: Vec<Choice>,
    }
    let value: SseChunk = serde_json::from_str(payload).ok()?;
    let choice = value.choices.into_iter().next()?;
    let text = choice.text.unwrap_or_default();
    let done = choice.finish_reason.is_some_and(|f| !f.is_empty());
    Some((text, done))
}

const MAX_MODELS_RESPONSE_BYTES: u64 = 2 * 1024 * 1024;

/// Streaming client for any OpenAI-compatible `/chat/completions` or
/// `/completions` endpoint (supports decoupled deployment on `llama-server`,
/// `vLLM`, `SGLang`, `Ollama`, or cloud HTTPS APIs).
///
/// Security invariants:
/// * `api_key_env` empty means unauthenticated self-hosted mode (omits the
///   `Authorization` header); when set, the key is read ONLY from that env
///   var and never persisted, passed via argv, or printed in errors;
/// * plaintext `http://` is rejected for public hosts (loopback is always
///   allowed; RFC1918 private LAN IPv4s require `allow_lan_http = true`);
/// * [`std::fmt::Debug`] masks any key as `"***"`.
pub struct OpenAiCompatClient {
    base_url: String,
    api_key: Option<String>,
    api_model: String,
    api_mode: CoachApiMode,
    assistant_prefill: bool,
}

impl std::fmt::Debug for OpenAiCompatClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiCompatClient")
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "***"))
            .field("api_model", &self.api_model)
            .field("api_mode", &self.api_mode)
            .field("assistant_prefill", &self.assistant_prefill)
            .finish()
    }
}

pub use kata_core::is_valid_env_var_name;

impl OpenAiCompatClient {
    pub fn new(cfg: &CoachConfig) -> Result<Self, EngineError> {
        let base_url = validate_base_url_with_lan(&cfg.api_base_url, cfg.allow_lan_http)?;
        let api_model = cfg.api_model.trim().to_string();
        if api_model.is_empty() {
            return Err(EngineError::InvalidConfig(
                "coach api_model 为空：请填写服务端要求的模型 id".into(),
            ));
        }
        let api_key = resolve_coach_api_key(cfg)?;
        Ok(Self {
            base_url,
            api_key,
            api_model,
            api_mode: cfg.api_endpoint_mode,
            assistant_prefill: cfg.api_assistant_prefill,
        })
    }

    /// Construct a probe client for `/models` discovery without requiring
    /// `api_model` to be filled in first.
    pub fn for_probe(cfg: &CoachConfig) -> Result<Self, EngineError> {
        let base_url = validate_base_url_with_lan(&cfg.api_base_url, cfg.allow_lan_http)?;
        let api_key = resolve_coach_api_key(cfg)?;
        Ok(Self {
            base_url,
            api_key,
            api_model: cfg.api_model.trim().to_string(),
            api_mode: cfg.api_endpoint_mode,
            assistant_prefill: cfg.api_assistant_prefill,
        })
    }

    /// Scrub both the exact configured key (even for custom prefixes like
    /// `wk-...`) and standard credential patterns from an error string.
    fn redact_error(&self, text: &str) -> String {
        let exact = match self.api_key.as_deref() {
            Some(key) if key.len() >= 4 => text.replace(key, "***"),
            _ => text.to_string(),
        };
        redact_secrets(&exact)
    }

    /// Fetch available model IDs from `GET {base_url}/models`.
    pub fn list_models(&self) -> Result<Vec<String>, EngineError> {
        use std::io::Read as _;
        crate::remote::ensure_crypto_provider();
        let url = format!("{}/models", self.base_url);
        let agent = probe_agent();
        let mut req = agent.get(&url);
        if let Some(key) = &self.api_key {
            req = req.header("Authorization", format!("Bearer {key}"));
        }
        let resp = req
            .call()
            .map_err(|e| EngineError::Transport(self.redact_error(&format!("探测 {url} 失败: {e}"))))?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let detail = extract_http_error_detail(resp);
            let msg = match detail {
                Some(d) => format!("探测 {url} 返回 HTTP {status}: {d}"),
                None => format!("探测 {url} 返回 HTTP {status}"),
            };
            return Err(EngineError::Transport(self.redact_error(&msg)));
        }
        let mut reader = resp
            .into_body()
            .into_reader()
            .take(MAX_MODELS_RESPONSE_BYTES + 1);
        let mut bytes = Vec::new();
        reader
            .read_to_end(&mut bytes)
            .map_err(|e| EngineError::Transport(format!("读取 /models 响应失败: {e}")))?;
        if bytes.len() as u64 > MAX_MODELS_RESPONSE_BYTES {
            return Err(EngineError::Protocol("/models 响应超过 2 MiB 限制".into()));
        }
        let val: serde_json::Value = serde_json::from_slice(&bytes).map_err(EngineError::Json)?;
        let mut ids: Vec<String> = if let Some(arr) = val.get("data").and_then(|v| v.as_array()) {
            arr.iter()
                .filter_map(|item| item.get("id").and_then(|v| v.as_str()))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        } else if let Some(arr) = val.as_array() {
            arr.iter()
                .filter_map(|item| {
                    item.as_str()
                        .or_else(|| item.get("id").and_then(|v| v.as_str()))
                })
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        } else {
            Vec::new()
        };
        ids.sort();
        ids.dedup();
        Ok(ids)
    }
}

impl CoachTransport for OpenAiCompatClient {
    fn health_check(&self) -> Result<(), EngineError> {
        self.list_models().map(|_| ())
    }

    fn stream_completion(
        &self,
        req: &CoachRequest,
        cancel: &AtomicBool,
        on_chunk: &mut dyn FnMut(CoachChunk),
    ) -> Result<String, EngineError> {
        crate::remote::ensure_crypto_provider();
        let agent = stream_agent();
        let (url, body, use_completions) = match self.api_mode {
            CoachApiMode::Completions => (
                format!("{}/completions", self.base_url),
                serde_json::json!({
                    "model": self.api_model,
                    "prompt": build_llama_prompt(req),
                    "temperature": req.temperature,
                    "max_tokens": req.max_tokens,
                    "cache_prompt": req.cache_prompt,
                    "stream": true,
                }),
                true,
            ),
            CoachApiMode::ChatCompletions => {
                let mut messages = vec![
                    serde_json::json!({"role": "system", "content": req.system_prompt}),
                    serde_json::json!({"role": "user", "content": req.user_prompt}),
                ];
                let mut payload = serde_json::json!({
                    "model": self.api_model,
                    "temperature": req.temperature,
                    "max_tokens": req.max_tokens,
                    "stream": true,
                });
                if self.assistant_prefill && !req.prefill.is_empty() {
                    messages.push(serde_json::json!({"role": "assistant", "content": req.prefill}));
                    payload["continue_final_message"] = serde_json::json!(true);
                    payload["add_generation_prompt"] = serde_json::json!(false);
                }
                payload["messages"] = serde_json::Value::Array(messages);
                (
                    format!("{}/chat/completions", self.base_url),
                    payload,
                    false,
                )
            }
        };
        let mut http_req = agent
            .post(&url)
            .header("Content-Type", "application/json");
        if let Some(key) = &self.api_key {
            http_req = http_req.header("Authorization", format!("Bearer {key}"));
        }
        let resp = http_req
            .send(json_body(&body)?)
            .map_err(|e| {
                EngineError::Transport(self.redact_error(&format!("OpenAI 接口请求失败: {e}")))
            })?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let detail = extract_http_error_detail(resp);
            let msg = match detail {
                Some(d) => format!("OpenAI 接口返回 HTTP {status}（{url}）: {d}"),
                None => format!("OpenAI 接口返回 HTTP {status}（{url}）"),
            };
            return Err(EngineError::Transport(self.redact_error(&msg)));
        }
        let reader = BufReader::new(resp.into_body().into_reader());
        if use_completions {
            stream_sse(reader, cancel, on_chunk, parse_openai_completions_sse_data)
        } else {
            stream_sse(reader, cancel, on_chunk, parse_openai_sse_data)
        }
    }
}

/// Check if `host` is an RFC1918 private LAN IPv4 address.
fn is_private_lan_ipv4(host: &str) -> bool {
    let Ok(ip) = host.parse::<std::net::Ipv4Addr>() else {
        return false;
    };
    let [a, b, _, _] = ip.octets();
    a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168)
}

/// Normalize and validate an OpenAI-compatible base URL:
/// * must carry an `http://` / `https://` scheme and host (no userinfo/query/fragment);
/// * plaintext `http://` is allowed for loopback hosts, or RFC1918 private LAN
///   IPv4s when `allow_lan_http` is enabled;
/// * public domains/IPs always require `https://`.
fn validate_base_url_with_lan(raw: &str, allow_lan_http: bool) -> Result<String, EngineError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(EngineError::InvalidConfig(
            "coach api_base_url 为空：请填写 OpenAI 兼容服务地址".into(),
        ));
    }
    let is_https = starts_with_ignore_case(trimmed, "https://");
    if !is_https && !starts_with_ignore_case(trimmed, "http://") {
        return Err(EngineError::InvalidConfig(format!(
            "coach api_base_url 缺少 http(s):// 前缀: {trimmed}"
        )));
    }
    if let Some(after) = strip_scheme(trimmed)
        && (after.contains('@') || after.contains('?') || after.contains('#'))
    {
        return Err(EngineError::InvalidConfig(format!(
            "coach api_base_url 不允许包含 userinfo / query / fragment: {trimmed}"
        )));
    }
    let Some(host) = host_of(trimmed) else {
        return Err(EngineError::InvalidConfig(
            "coach api_base_url 缺少主机名".into(),
        ));
    };
    if !is_https && !is_loopback_host(trimmed) && !(allow_lan_http && is_private_lan_ipv4(host)) {
        return Err(EngineError::InvalidConfig(format!(
            "coach api_base_url 使用明文 http:// 且主机非回环地址（内网 IP 需开启局域网 HTTP），公网必须使用 https://: {trimmed}"
        )));
    }
    Ok(trimmed.trim_end_matches('/').to_string())
}

#[cfg(test)]
fn validate_base_url(raw: &str) -> Result<String, EngineError> {
    validate_base_url_with_lan(raw, false)
}

/// Case-insensitive ASCII prefix test that never panics on multibyte input.
fn starts_with_ignore_case(haystack: &str, prefix: &str) -> bool {
    haystack.len() >= prefix.len()
        && haystack
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

/// Strip an `http(s)://` prefix if present.
fn strip_scheme(url: &str) -> Option<&str> {
    for scheme in ["https://", "http://"] {
        if starts_with_ignore_case(url, scheme) {
            return Some(&url[scheme.len()..]);
        }
    }
    None
}

/// Host component of a URL's authority (bracketed IPv6 aware).
fn host_of(url: &str) -> Option<&str> {
    let after_scheme = strip_scheme(url)?;
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return None;
    }
    let host = if let Some(inner) = authority.strip_prefix('[') {
        inner.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    if host.is_empty() { None } else { Some(host) }
}

/// Whether the host component of `url` is a loopback address
/// (`127.0.0.1` / `localhost` / `::1`, bracketed or bare). URLs without a
/// scheme (relative paths) count as loopback; malformed absolute URLs
/// (scheme but no host) parse-fail to `false` so callers take the strict
/// https-only branch.
pub fn is_loopback_host(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return false;
    }
    if strip_scheme(trimmed).is_none() {
        return true; // no scheme: relative path, local by definition
    }
    host_of(trimmed).is_some_and(|host| {
        matches!(
            host.to_ascii_lowercase().as_str(),
            "127.0.0.1" | "localhost" | "::1"
        )
    })
}

/// Extract a short, single-line error snippet (<= 160 chars) from a non-2xx
/// HTTP response body (reads at most 512 bytes). Callers must pass the result
/// through [`OpenAiCompatClient::redact_error`].
fn extract_http_error_detail(resp: ureq::http::Response<ureq::Body>) -> Option<String> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    let _ = resp.into_body().into_reader().take(512).read_to_end(&mut bytes);
    if bytes.is_empty() {
        return None;
    }
    let raw = String::from_utf8_lossy(&bytes);
    let extracted = serde_json::from_str::<serde_json::Value>(&raw)
        .ok()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| e.get("message"))
                .and_then(|m| m.as_str())
                .or_else(|| v.get("message").and_then(|m| m.as_str()))
                .map(str::to_string)
        })
        .unwrap_or_else(|| raw.into_owned());
    let compact: String = extracted
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if compact.is_empty() {
        None
    } else {
        Some(compact.chars().take(160).collect())
    }
}

/// Resolve the coach API key: prefer direct `cfg.api_key` when non-empty,
/// otherwise fall back to reading the env var named by `cfg.api_key_env`.
fn resolve_coach_api_key(cfg: &CoachConfig) -> Result<Option<String>, EngineError> {
    let direct = cfg.api_key.trim();
    if !direct.is_empty() {
        return Ok(Some(direct.to_string()));
    }
    resolve_optional_api_key(&cfg.api_key_env)
}

/// Read an optional API key from the env var named `env_name`. Empty
/// `env_name` means unauthenticated self-hosted deployment (`Ok(None)`).
/// Errors mention only valid variable NAMES — never a key value.
fn resolve_optional_api_key(env_name: &str) -> Result<Option<String>, EngineError> {
    let name = env_name.trim();
    if name.is_empty() {
        return Ok(None);
    }
    match std::env::var(name) {
        Ok(value) if !value.trim().is_empty() => Ok(Some(value.trim().to_string())),
        Ok(_) if is_valid_env_var_name(name) => {
            Err(EngineError::InvalidConfig(format!("环境变量 {name} 为空")))
        }
        Ok(_) => Err(EngineError::InvalidConfig(
            "检测到「密钥环境变量」中填写的不是合法环境变量名（疑似直接粘贴了 API 密钥），请切换到「直接填写密钥」粘贴"
                .into(),
        )),
        Err(std::env::VarError::NotPresent) => {
            if is_valid_env_var_name(name) {
                Err(EngineError::InvalidConfig(format!(
                    "环境变量 {name} 未设置（请配置后重启应用）"
                )))
            } else {
                Err(EngineError::InvalidConfig(
                    "检测到「密钥环境变量」中填写的不是合法环境变量名（疑似直接粘贴了 API 密钥），请切换到「直接填写密钥」粘贴"
                        .into(),
                ))
            }
        }
        Err(std::env::VarError::NotUnicode(_)) if is_valid_env_var_name(name) => {
            Err(EngineError::InvalidConfig(format!(
                "环境变量 {name} 含非 UTF-8 内容"
            )))
        }
        Err(std::env::VarError::NotUnicode(_)) => Err(EngineError::InvalidConfig(
            "检测到「密钥环境变量」中填写的不是合法环境变量名（疑似直接粘贴了 API 密钥），请切换到「直接填写密钥」粘贴"
                .into(),
        )),
    }
}

/// Mask credential-shaped substrings in one whole-string pass (no regex —
/// a hand-rolled byte scanner):
/// * `Bearer <token>` (keyword case-insensitive; token = non-whitespace
///   run) -> `Bearer ***`
/// * `sk-<token>` where the token starts with >= 8 alphanumeric characters
///   (word boundary required before `sk-`, so `risk-management` survives)
///   -> `sk-***`
/// * `api_key=<token>` (key name case-insensitive; value runs to
///   whitespace / `,` / `;` / `&` / end) -> original name + `=***`
///
/// CALLER OBLIGATION: run this on the WHOLE message BEFORE any
/// comma/whitespace splitting — masking after a split leaks token suffixes
/// into the neighboring segments.
pub fn redact_secrets(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if let Some(next) = bearer_token_end(bytes, i) {
            out.extend_from_slice(b"Bearer ***");
            i = next;
        } else if let Some(next) = sk_token_end(bytes, i) {
            out.extend_from_slice(b"sk-***");
            i = next;
        } else if let Some(next) = api_key_value_end(bytes, i) {
            out.extend_from_slice(&bytes[i..i + "api_key".len()]);
            out.extend_from_slice(b"=***");
            i = next;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    // Mask boundaries always sit on ASCII bytes, which never split a UTF-8
    // multibyte sequence; lossy conversion is belt-and-braces.
    String::from_utf8_lossy(&out).into_owned()
}

/// ASCII case-insensitive pattern match for `pattern` starting at `at`.
fn matches_at_ignore_case(bytes: &[u8], at: usize, pattern: &[u8]) -> bool {
    bytes.len() >= at + pattern.len() && bytes[at..at + pattern.len()].eq_ignore_ascii_case(pattern)
}

/// Bytes that extend a word: masking must not start (or continue) across
/// these when testing the `sk-` boundary.
fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// `Bearer <token>` starting at `i` — returns the index after the token
/// (the token is a non-whitespace run, so trailing commas are consumed into
/// the mask; over-masking is safe, under-masking is not).
fn bearer_token_end(bytes: &[u8], i: usize) -> Option<usize> {
    if !matches_at_ignore_case(bytes, i, b"bearer") {
        return None;
    }
    let mut j = i + "bearer".len();
    if j >= bytes.len() || !bytes[j].is_ascii_whitespace() {
        return None; // "Bearers"/"Bearer," — no token follows
    }
    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    let token_start = j;
    while j < bytes.len() && !bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if j == token_start {
        return None; // "Bearer   <end>" — nothing to mask
    }
    Some(j)
}

/// `sk-<token>` starting at `i` — returns the index after the token. The
/// token must begin with >= 8 alphanumeric characters; the continuation
/// (`[A-Za-z0-9_-]`) is fully consumed so a hyphenated key cannot leak a
/// suffix.
fn sk_token_end(bytes: &[u8], i: usize) -> Option<usize> {
    if !matches_at_ignore_case(bytes, i, b"sk-") {
        return None;
    }
    if i > 0 && is_word_byte(bytes[i - 1]) {
        return None; // the "sk-" inside "risk-management" / "task-…"
    }
    let alnum_start = i + "sk-".len();
    let mut j = alnum_start;
    while j < bytes.len() && bytes[j].is_ascii_alphanumeric() {
        j += 1;
    }
    if j - alnum_start < 8 {
        return None; // real tokens are >= 8 alphanumeric characters
    }
    while j < bytes.len() && is_word_byte(bytes[j]) {
        j += 1;
    }
    Some(j)
}

/// `api_key=<value>` starting at `i` (name case-insensitive) — returns the
/// index after the value (value runs to whitespace / `,` / `;` / `&`).
fn api_key_value_end(bytes: &[u8], i: usize) -> Option<usize> {
    const NAME: &[u8] = b"api_key";
    if !matches_at_ignore_case(bytes, i, NAME) {
        return None;
    }
    let eq = i + NAME.len();
    if eq >= bytes.len() || bytes[eq] != b'=' {
        return None;
    }
    if i > 0 && is_word_byte(bytes[i - 1]) {
        return None;
    }
    let mut j = eq + 1;
    let value_start = j;
    while j < bytes.len()
        && !bytes[j].is_ascii_whitespace()
        && !matches!(bytes[j], b',' | b';' | b'&')
    {
        j += 1;
    }
    if j == value_start {
        return None; // "api_key=" with nothing after — nothing to leak
    }
    Some(j)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};

    // ---- redact_secrets -------------------------------------------------

    #[test]
    fn redact_masks_bearer_tokens_with_comma_suffix() {
        // token run is non-whitespace: the trailing comma is consumed into
        // the mask (over-masking is safe, under-masking is not)
        assert_eq!(
            redact_secrets("Authorization: Bearer abc123XYZ, then more"),
            "Authorization: Bearer *** then more"
        );
        // keyword is case-insensitive; output normalizes to "Bearer ***"
        assert_eq!(redact_secrets("bearer secrettoken"), "Bearer ***");
        // "Bearer" not followed by whitespace stays untouched
        assert_eq!(redact_secrets("Bearers of arms"), "Bearers of arms");
        // no second token to leak after the first
        assert_eq!(redact_secrets("Bearer  tok1 tok2"), "Bearer *** tok2");
    }

    #[test]
    fn redact_masks_sk_tokens_with_boundary_guard() {
        assert_eq!(redact_secrets("key sk-abcdefgh1234 end"), "key sk-*** end");
        assert_eq!(redact_secrets("sk-12345678"), "sk-***");
        // hyphenated continuation is fully consumed
        assert_eq!(
            redact_secrets("token: sk-abcdefgh-XYZ tail"),
            "token: sk-*** tail"
        );
        // < 8 alphanumeric characters -> not a key
        assert_eq!(redact_secrets("sk-abc"), "sk-abc");
        // boundary guard: the "sk-" inside these words must NOT match
        assert_eq!(redact_secrets("risk-management"), "risk-management");
        assert_eq!(redact_secrets("task-12345678"), "task-12345678");
        // multibyte text passes through byte-safely around the mask
        assert_eq!(redact_secrets("黑棋 sk-abcdefgh 白棋"), "黑棋 sk-*** 白棋");
    }

    #[test]
    fn redact_masks_api_key_values_case_insensitively() {
        assert_eq!(
            redact_secrets("api_key=supersecret1 done"),
            "api_key=*** done"
        );
        // original key-name casing is preserved, value masked
        assert_eq!(
            redact_secrets("API_KEY=supersecret1; x=1"),
            "API_KEY=***; x=1"
        );
        // URL query context: '&' terminates the value
        assert_eq!(
            redact_secrets("?api_key=abc&other=1"),
            "?api_key=***&other=1"
        );
        // only the literal name matches; underscore-prefixed variants stay
        assert_eq!(redact_secrets("my_api_key=x"), "my_api_key=x");
        // empty value: nothing to mask
        assert_eq!(redact_secrets("api_key= end"), "api_key= end");
    }

    #[test]
    fn redact_handles_mixed_and_clean_text() {
        let mixed = "Bearer tok123 sk-abcdefgh api_key=zzz9 none";
        assert_eq!(redact_secrets(mixed), "Bearer *** sk-*** api_key=*** none");
        assert_eq!(
            redact_secrets("just a normal log line"),
            "just a normal log line"
        );
        assert_eq!(redact_secrets(""), "");
    }

    // ---- URL classification ----------------------------------------------

    #[test]
    fn is_loopback_host_classifies_urls() {
        assert!(is_loopback_host("http://127.0.0.1:8137/health"));
        assert!(is_loopback_host("http://localhost:8137"));
        assert!(is_loopback_host("http://[::1]:8137/"));
        assert!(is_loopback_host("https://LOCALHOST/x"));
        assert!(is_loopback_host("/relative/path"));
        assert!(!is_loopback_host("https://example.com/v1"));
        assert!(!is_loopback_host("http://192.168.1.5:8080"));
        assert!(!is_loopback_host("http://"));
        assert!(!is_loopback_host(""));
    }

    #[test]
    fn validate_base_url_enforces_https_off_loopback() {
        assert_eq!(
            validate_base_url("https://api.example.com/v1").unwrap(),
            "https://api.example.com/v1"
        );
        assert_eq!(
            validate_base_url("http://127.0.0.1:8080/v1/").unwrap(),
            "http://127.0.0.1:8080/v1"
        );
        assert_eq!(
            validate_base_url("http://localhost:1234").unwrap(),
            "http://localhost:1234"
        );
        assert!(validate_base_url("http://api.example.com/v1").is_err());
        assert!(validate_base_url("api.example.com/v1").is_err());
        assert!(validate_base_url("").is_err());
        assert!(validate_base_url("https://").is_err());
    }

    // ---- SSE parsers ------------------------------------------------------

    #[test]
    fn parse_llama_sse_data_variants() {
        assert_eq!(
            parse_llama_sse_data("data: {\"content\":\"你好\"}"),
            Some(("你好".into(), false))
        );
        assert_eq!(
            parse_llama_sse_data("data: {\"content\":\"完\",\"stop\":true,\"stop_type\":\"eos\"}"),
            Some(("完".into(), true))
        );
        assert_eq!(
            parse_llama_sse_data("data: [DONE]"),
            Some((String::new(), true))
        );
        // legacy llama.cpp builds emitted bare JSON lines
        assert_eq!(
            parse_llama_sse_data("{\"content\":\"legacy line\"}"),
            Some(("legacy line".into(), false))
        );
        // events without content are valid no-op deltas
        assert_eq!(
            parse_llama_sse_data("data: {}"),
            Some((String::new(), false))
        );
        // comments, blanks, and half-lines are skipped, not fatal
        assert_eq!(parse_llama_sse_data(": keep-alive"), None);
        assert_eq!(parse_llama_sse_data(""), None);
        assert_eq!(parse_llama_sse_data("data: not-json"), None);
    }

    #[test]
    fn parse_openai_sse_data_variants() {
        assert_eq!(
            parse_openai_sse_data("data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"}}]}"),
            Some(("Hi".into(), false))
        );
        // role-only chunk: a valid event with an empty delta
        assert_eq!(
            parse_openai_sse_data("data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}"),
            Some((String::new(), false))
        );
        // finish_reason terminates the stream
        assert_eq!(
            parse_openai_sse_data(
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}"
            ),
            Some((String::new(), true))
        );
        assert_eq!(
            parse_openai_sse_data("data: [DONE]"),
            Some((String::new(), true))
        );
        // only data: lines count; malformed payloads and usage-only chunks
        // (no choices array) are ignored
        assert_eq!(parse_openai_sse_data("{\"choices\":[]}"), None);
        assert_eq!(parse_openai_sse_data("data: not-json"), None);
        assert_eq!(parse_openai_sse_data(""), None);
        assert_eq!(
            parse_openai_sse_data("data: {\"usage\":{\"total_tokens\":42}}"),
            None
        );
    }

    // ---- prompt composition ------------------------------------------------

    #[test]
    fn prompts_compose_system_user_prefill() {
        let mut req = CoachRequest::new("sys ", "user");
        req.prefill = "如果黑棋下在C3，".into();
        assert_eq!(build_llama_prompt(&req), "sys\n\nuser如果黑棋下在C3，");
        // empty system prompt collapses cleanly
        let mut no_system = CoachRequest::new("", "user");
        no_system.prefill = "p".into();
        assert_eq!(build_llama_prompt(&no_system), "userp");
    }

    // ---- construction-time validation (no process spawn, no env mutation) ---

    #[test]
    fn local_llama_start_validates_paths() {
        let config_with = |server: &str, model: String| CoachConfig {
            llama_server_path: server.to_string(),
            model_path: model,
            ..CoachConfig::default()
        };

        // empty server path
        assert!(matches!(
            LocalLlamaProcess::start(&config_with("", "/some/model.gguf".into())),
            Err(EngineError::InvalidConfig(_))
        ));
        // empty model path
        assert!(matches!(
            LocalLlamaProcess::start(&config_with("/bin/true", String::new())),
            Err(EngineError::InvalidConfig(_))
        ));
        // model file missing
        assert!(matches!(
            LocalLlamaProcess::start(&config_with(
                "/bin/true",
                "/definitely/not/here.gguf".into()
            )),
            Err(EngineError::InvalidConfig(_))
        ));

        // model exists but the explicit server path does not
        let dir = std::env::temp_dir().join(format!(
            "kata-engine-coach-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let model = dir.join("model.gguf");
        std::fs::write(&model, b"gguf").expect("write model");
        assert!(matches!(
            LocalLlamaProcess::start(&config_with(
                "/definitely/not/here/llama-server",
                model.to_string_lossy().into_owned()
            )),
            Err(EngineError::ExecutableNotFound(_))
        ));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn openai_new_validates_config_without_touching_secrets() {
        let config_with = |base_url: &str, api_model: &str, api_key_env: &str| CoachConfig {
            api_base_url: base_url.to_string(),
            api_model: api_model.to_string(),
            api_key_env: api_key_env.to_string(),
            ..CoachConfig::default()
        };
        // empty base URL
        assert!(matches!(
            OpenAiCompatClient::new(&config_with("", "m", "K")),
            Err(EngineError::InvalidConfig(_))
        ));
        // plaintext http off-loopback
        assert!(matches!(
            OpenAiCompatClient::new(&config_with("http://api.example.com/v1", "m", "K")),
            Err(EngineError::InvalidConfig(_))
        ));
        // https is fine; then the empty model id fires
        assert!(matches!(
            OpenAiCompatClient::new(&config_with("https://api.example.com/v1", "", "K")),
            Err(EngineError::InvalidConfig(_))
        ));
        // model id set; empty api_key_env is allowed for unauthenticated self-hosted endpoints
        let unauth =
            OpenAiCompatClient::new(&config_with("https://api.example.com/v1", "logos-7b", ""))
                .expect("optional empty api_key_env allowed");
        assert!(format!("{unauth:?}").contains("None"));
        // a named var that is never set still errors cleanly with NAME only
        let err = OpenAiCompatClient::new(&config_with(
            "https://api.example.com/v1",
            "logos-7b",
            "KATA_COACH_TEST_KEY_DEFINITELY_UNSET",
        ))
        .unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("KATA_COACH_TEST_KEY_DEFINITELY_UNSET"),
            "{msg}"
        );
        assert!(!msg.contains("Bearer"), "{msg}");
        // LAN HTTP policy: rejected by default, allowed for RFC1918 only when opted in
        assert!(validate_base_url_with_lan("http://192.168.1.50:8080/v1", false).is_err());
        assert!(validate_base_url_with_lan("http://192.168.1.50:8080/v1", true).is_ok());
        assert!(validate_base_url_with_lan("http://10.0.0.5:8000/v1", true).is_ok());
        assert!(validate_base_url_with_lan("http://8.8.8.8:8000/v1", true).is_err());
        assert!(validate_base_url_with_lan("http://api.example.com/v1", true).is_err());
        assert!(validate_base_url_with_lan("https://user@api.example.com/v1", true).is_err());
    }

    #[test]
    fn openai_debug_masks_the_key() {
        let client = OpenAiCompatClient {
            base_url: "https://api.example.com/v1".into(),
            api_key: Some("super-secret-key-123456".into()),
            api_model: "logos-7b".into(),
            api_mode: CoachApiMode::ChatCompletions,
            assistant_prefill: false,
        };
        let rendered = format!("{client:?}");
        assert!(rendered.contains("\"***\""), "{rendered}");
        assert!(!rendered.contains("super-secret"), "{rendered}");
    }

    // ---- end-to-end streaming over a loopback SSE server -------------------

    /// Read one HTTP request (headers + Content-Length body); returns the
    /// header block for assertions.
    fn read_http_request(stream: &mut TcpStream) -> String {
        let mut buf: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 2048];
        loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&buf[..pos]).into_owned();
                let mut content_length = 0usize;
                for line in head.lines() {
                    if let Some((k, v)) = line.split_once(':')
                        && k.trim().eq_ignore_ascii_case("content-length")
                    {
                        content_length = v.trim().parse().unwrap_or(0);
                    }
                }
                if buf.len() >= pos + 4 + content_length {
                    return head;
                }
            }
            let n = stream.read(&mut chunk).expect("read request");
            if n == 0 {
                return String::from_utf8_lossy(&buf).into_owned();
            }
            buf.extend_from_slice(&chunk[..n]);
        }
    }

    #[test]
    fn openai_stream_completion_over_loopback_sse() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().expect("addr").port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let head = read_http_request(&mut stream);
            let sse = concat!(
                "HTTP/1.1 200 OK\r\n",
                "Content-Type: text/event-stream\r\n",
                "Connection: close\r\n\r\n",
                "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"你好\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"，白3\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
                "data: [DONE]\n\n",
            );
            stream.write_all(sse.as_bytes()).expect("write sse");
            stream.flush().expect("flush");
            head
        });

        let client = OpenAiCompatClient {
            base_url: format!("http://127.0.0.1:{port}/v1"),
            api_key: Some("test-key-1234567890".into()),
            api_model: "logos-7b-test".into(),
            api_mode: CoachApiMode::ChatCompletions,
            assistant_prefill: false,
        };
        let mut req = CoachRequest::new("你是围棋老师", "讲解这手棋");
        req.prefill = "如果黑棋下在C3，".into();
        let cancel = AtomicBool::new(false);
        let mut chunks: Vec<CoachChunk> = Vec::new();
        let full = client
            .stream_completion(&req, &cancel, &mut |c| chunks.push(c))
            .expect("stream completes");

        assert_eq!(full, "你好，白3");
        let head = server.join().expect("server thread");
        assert!(
            head.starts_with("POST /v1/chat/completions HTTP/1.1"),
            "{head}"
        );
        // header NAMES are lowercased on the wire (HTTP/1.1
        // case-insensitivity); the value must match exactly
        assert!(
            head.to_ascii_lowercase()
                .contains("authorization: bearer test-key-1234567890"),
            "{head}"
        );
        // chunk sequence: two content deltas, terminal done chunk
        assert_eq!(chunks.len(), 3, "{chunks:?}");
        assert_eq!(chunks[0].delta, "你好");
        assert!(!chunks[0].done);
        assert_eq!(chunks[1].delta, "，白3");
        assert!(!chunks[1].done);
        assert_eq!(chunks[2].delta, "");
        assert!(chunks[2].done);
    }

    #[test]
    fn llama_stream_completion_concatenates_deltas() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().expect("addr").port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let _head = read_http_request(&mut stream);
            let sse = concat!(
                "HTTP/1.1 200 OK\r\n",
                "Content-Type: text/event-stream\r\n",
                "Connection: close\r\n\r\n",
                "data: {\"content\":\"如果黑棋\"}\n\n",
                "data: {\"content\":\"下在C3\",\"stop\":true}\n\n",
            );
            stream.write_all(sse.as_bytes()).expect("write sse");
            stream.flush().expect("flush");
        });

        // construct without spawning: the transport talks HTTP only, so a
        // `None` child is a valid "externally managed server" state
        let process = LocalLlamaProcess {
            port,
            child: Mutex::new(None),
            stderr_tail: std::sync::Arc::new(Mutex::new(Vec::new())),
        };
        let req = CoachRequest::new("sys", "user");
        let cancel = AtomicBool::new(false);
        let mut chunks: Vec<CoachChunk> = Vec::new();
        let full = process
            .stream_completion(&req, &cancel, &mut |c| chunks.push(c))
            .expect("stream completes");
        assert_eq!(full, "如果黑棋下在C3");
        assert_eq!(chunks.len(), 2, "{chunks:?}");
        assert_eq!(chunks[0].delta, "如果黑棋");
        assert!(!chunks[0].done);
        assert_eq!(chunks[1].delta, "下在C3");
        assert!(chunks[1].done);
        server.join().expect("server thread");
    }

    #[test]
    fn llama_stream_completion_cancels_mid_stream() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().expect("addr").port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let _head = read_http_request(&mut stream);
            let header =
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
            stream.write_all(header.as_bytes()).expect("write head");
            stream
                .write_all("data: {\"content\":\"如果黑棋\"}\n\n".as_bytes())
                .expect("write first event");
            stream.flush().expect("flush");
            // the cancel path must fire before this second event arrives
            std::thread::sleep(Duration::from_millis(600));
            let _ = stream.write_all("data: {\"content\":\"下在C3\",\"stop\":true}\n\n".as_bytes());
            let _ = stream.flush();
        });

        let process = LocalLlamaProcess {
            port,
            child: Mutex::new(None),
            stderr_tail: std::sync::Arc::new(Mutex::new(Vec::new())),
        };
        let req = CoachRequest::new("sys", "user");
        let cancel = AtomicBool::new(false);
        let mut seen: Vec<String> = Vec::new();
        let result = process.stream_completion(&req, &cancel, &mut |c| {
            seen.push(c.delta.clone());
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        assert!(matches!(result, Err(EngineError::Cancelled)));
        assert_eq!(seen, vec!["如果黑棋".to_string()]);
        server.join().expect("server thread");
    }

    #[test]
    fn openai_completions_and_chat_prefill_and_list_models() {
        // 1. /v1/completions exact prefill without Authorization header
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind completions");
        let port = listener.local_addr().expect("addr").port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buf = Vec::new();
            let mut chunk = [0u8; 2048];
            loop {
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&buf[..pos]).into_owned();
                    let cl = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.trim()
                                .eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    if buf.len() >= pos + 4 + cl {
                        let req_body = String::from_utf8_lossy(&buf[pos + 4..]).into_owned();
                        let sse = concat!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
                            "data: {\"choices\":[{\"text\":\"黑棋抢占大场\"}]}\n\n",
                            "data: {\"choices\":[{\"text\":\"\",\"finish_reason\":\"stop\"}]}\n\n",
                            "data: [DONE]\n\n",
                        );
                        stream.write_all(sse.as_bytes()).unwrap();
                        return (head, req_body);
                    }
                }
                let n = stream.read(&mut chunk).unwrap();
                if n == 0 {
                    return (String::new(), String::new());
                }
                buf.extend_from_slice(&chunk[..n]);
            }
        });
        let client = OpenAiCompatClient {
            base_url: format!("http://127.0.0.1:{port}/v1"),
            api_key: None,
            api_model: "LoGos-7B".into(),
            api_mode: CoachApiMode::Completions,
            assistant_prefill: false,
        };
        let mut req = CoachRequest::new("sys", "usr");
        req.prefill = "如果黑棋下在Q16，".into();
        let mut out = Vec::new();
        let text = client
            .stream_completion(&req, &AtomicBool::new(false), &mut |c| out.push(c))
            .expect("completions ok");
        let (head, body) = server.join().unwrap();
        assert_eq!(text, "黑棋抢占大场");
        assert!(head.starts_with("POST /v1/completions HTTP/1.1"), "{head}");
        assert!(!head.to_ascii_lowercase().contains("authorization:"), "{head}");
        assert!(body.contains("如果黑棋下在Q16，"), "{body}");

        // 2. /v1/chat/completions with assistant_prefill extension
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind chat prefill");
        let port = listener.local_addr().expect("addr").port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buf = Vec::new();
            let mut chunk = [0u8; 2048];
            loop {
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&buf[..pos]).into_owned();
                    let cl = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.trim()
                                .eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    if buf.len() >= pos + 4 + cl {
                        let req_body = String::from_utf8_lossy(&buf[pos + 4..]).into_owned();
                        let sse = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"好棋\"}}]}\n\ndata: [DONE]\n\n";
                        stream.write_all(sse.as_bytes()).unwrap();
                        return req_body;
                    }
                }
                let n = stream.read(&mut chunk).unwrap();
                if n == 0 {
                    return String::new();
                }
                buf.extend_from_slice(&chunk[..n]);
            }
        });
        let client = OpenAiCompatClient {
            base_url: format!("http://127.0.0.1:{port}/v1"),
            api_key: None,
            api_model: "LoGos-7B".into(),
            api_mode: CoachApiMode::ChatCompletions,
            assistant_prefill: true,
        };
        let text = client
            .stream_completion(&req, &AtomicBool::new(false), &mut |_| {})
            .expect("chat prefill ok");
        let body = server.join().unwrap();
        assert_eq!(text, "好棋");
        assert!(body.contains("\"role\":\"assistant\""), "{body}");
        assert!(body.contains("\"continue_final_message\":true"), "{body}");
        assert!(body.contains("\"add_generation_prompt\":false"), "{body}");

        // 3. list_models discovery
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind models");
        let port = listener.local_addr().expect("addr").port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let _ = read_http_request(&mut stream);
            let payload = r#"{"data":[{"id":"qwen2.5-7b"},{"id":"LoGos-7B"}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
            stream.write_all(resp.as_bytes()).unwrap();
        });
        let probe = OpenAiCompatClient::for_probe(&CoachConfig {
            api_base_url: format!("http://127.0.0.1:{port}/v1"),
            ..CoachConfig::default()
        })
        .expect("for_probe ok");
        let models = probe.list_models().expect("list_models ok");
        assert_eq!(models, vec!["LoGos-7B".to_string(), "qwen2.5-7b".to_string()]);
        server.join().unwrap();
    }

    #[test]
    fn stream_sse_errors_on_premature_eof_without_terminal_marker() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind eof");
        let port = listener.local_addr().expect("addr").port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let _head = read_http_request(&mut stream);
            let sse = concat!(
                "HTTP/1.1 200 OK\r\n",
                "Content-Type: text/event-stream\r\n",
                "Connection: close\r\n\r\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"半截\"}}]}\n\n",
            );
            stream.write_all(sse.as_bytes()).expect("write truncated sse");
            stream.flush().expect("flush");
        });

        let client = OpenAiCompatClient {
            base_url: format!("http://127.0.0.1:{port}/v1"),
            api_key: None,
            api_model: "logos-7b-test".into(),
            api_mode: CoachApiMode::ChatCompletions,
            assistant_prefill: false,
        };
        let req = CoachRequest::new("sys", "user");
        let res = client.stream_completion(&req, &AtomicBool::new(false), &mut |_| {});
        assert!(
            matches!(res, Err(EngineError::Transport(_))),
            "expected Transport error on truncated SSE, got {res:?}"
        );
        server.join().expect("server thread");
    }

    #[test]
    fn direct_api_key_auth_and_env_var_safety() {
        assert!(is_valid_env_var_name("DEEPSEEK_API_KEY"));
        assert!(is_valid_env_var_name("_LOCAL_KEY_2"));
        assert!(!is_valid_env_var_name(""));
        assert!(!is_valid_env_var_name("123_KEY"));
        assert!(!is_valid_env_var_name("wk-fake-secret-99999999"));

        // Raw key accidentally placed in api_key_env must NOT be echoed back.
        let err = resolve_optional_api_key("wk-fake-secret-99999999").unwrap_err();
        let msg = err.to_string();
        assert!(!msg.contains("wk-fake-secret"), "{msg}");
        assert!(msg.contains("直接填写密钥"), "{msg}");

        // Direct api_key works without setting any env var, sends Bearer header,
        // and masks custom prefixes in Debug and redact_error.
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind direct key");
        let port = listener.local_addr().expect("addr").port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let head = read_http_request(&mut stream);
            let payload = r#"{"data":[{"id":"agnes-3.0-flash"}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
            stream.write_all(resp.as_bytes()).unwrap();
            head
        });
        let cfg = CoachConfig {
            api_base_url: format!("http://127.0.0.1:{port}/v1"),
            api_model: "agnes-3.0-flash".into(),
            api_key: "wk-fake-secret-99999999".into(),
            ..CoachConfig::default()
        };
        let client = OpenAiCompatClient::new(&cfg).expect("direct key client");
        assert!(format!("{client:?}").contains("\"***\""));
        assert!(!format!("{client:?}").contains("wk-fake-secret"));
        let scrubbed = client.redact_error("echo wk-fake-secret-99999999 failed");
        assert_eq!(scrubbed, "echo *** failed");

        let probe = OpenAiCompatClient::for_probe(&cfg).expect("direct key probe");
        let models = probe.list_models().expect("list_models");
        assert_eq!(models, vec!["agnes-3.0-flash".to_string()]);
        let head = server.join().unwrap();
        assert!(
            head.to_ascii_lowercase()
                .contains("authorization: bearer wk-fake-secret-99999999"),
            "{head}"
        );
    }

    #[test]
    fn stream_sse_rejects_oversized_single_line() {
        let oversized = vec![b'a'; MAX_SSE_LINE_BYTES + 32];
        let reader = BufReader::new(std::io::Cursor::new(oversized));
        let res = stream_sse(reader, &AtomicBool::new(false), &mut |_| {}, |_| None);
        assert!(
            matches!(res, Err(EngineError::Protocol(_))),
            "expected Protocol error for >1MiB SSE line, got {res:?}"
        );
    }

    #[test]
    fn parse_llama_sse_data_rejects_error_payloads() {
        assert!(parse_llama_sse_data(r#"{"error":{"message":"slot full"}}"#).is_none());
        assert!(parse_llama_sse_data(r#"data: {"error":"context exceeded"}"#).is_none());
        assert_eq!(
            parse_llama_sse_data(r#"data: {"content":"hi","stop":false}"#),
            Some(("hi".to_string(), false))
        );
        assert_eq!(
            parse_llama_sse_data(r#"data: {"stop":true}"#),
            Some((String::new(), true))
        );
    }
}
