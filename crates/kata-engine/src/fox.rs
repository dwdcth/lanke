//! Clean-room pure-HTTPS client for public FoxWQ (野狐围棋) game lookup and SGF
//! download.
//!
//! Written 100% from scratch in idiomatic Rust using only public FoxWQ HTTPS
//! endpoints (`newframe.foxwq.com`, `h5.foxwq.com`, `www.foxwq.com`). Does NOT
//! copy or derive from any third-party FoxWQ downloader.
//!
//! Security & politeness invariants:
//! - Production endpoints are strictly hardcoded to `https://` (no plaintext HTTP).
//! - Redirects are disabled (`max_redirects(0)`).
//! - Response bodies are hard-capped at [`FOX_MAX_BODY_BYTES`] (4 MiB).
//! - `uid` and `chessid` inputs are strictly validated against allowlisted ASCII charsets.
//! - Errors pass through [`redact_secrets`].

use std::io::Read as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::coach_client::redact_secrets;
use crate::error::EngineError;

/// Hard upper bound on any HTTP response body fetched from FoxWQ (4 MiB).
pub const FOX_MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const FOX_MAX_RETRIES: usize = 3;

/// Sleep for `dur` in short slices so cancellation flags stop the worker immediately.
/// Returns `true` if the full sleep completed, `false` if `cancel` fired.
pub fn sleep_interruptible(dur: Duration, cancel: &AtomicBool) -> bool {
    let step = Duration::from_millis(50);
    let mut remaining = dur;
    while !remaining.is_zero() {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        let slice = remaining.min(step);
        std::thread::sleep(slice);
        remaining = remaining.saturating_sub(slice);
    }
    !cancel.load(Ordering::Relaxed)
}

/// Polite per-request delay (`350ms..=530ms` with pseudo-random jitter) to reduce
/// burst load on public FoxWQ endpoints.
pub fn fox_polite_delay(attempt_idx: usize) -> Duration {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    let mixed = nanos
        .wrapping_mul(6364136223846793005)
        .wrapping_add((attempt_idx as u64).wrapping_mul(1442695040888963407));
    let jitter_ms = mixed % 181;
    Duration::from_millis(350 + jitter_ms)
}

/// Returns `true` when an error string represents a FoxWQ HTTP 429 rate-limit response.
pub fn is_fox_rate_limited_error(msg: &str) -> bool {
    msg.contains("rate limited (HTTP 429)") || msg.contains("HTTP 429")
}

fn parse_retry_after_secs(val: &str) -> Option<u64> {
    val.trim().parse::<u64>().ok().map(|s| s.clamp(1, 30))
}

const DEFAULT_USER_BASE: &str = "https://newframe.foxwq.com";
const DEFAULT_H5_BASE: &str = "https://h5.foxwq.com";
const DEFAULT_WEB_BASE: &str = "https://www.foxwq.com";

/// Public FoxWQ player profile summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoxUser {
    pub uid: String,
    pub username: String,
    pub english_name: String,
    pub dan: i32,
    pub total_win: u64,
    pub total_loss: u64,
}

/// Public FoxWQ game listing entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoxGameEntry {
    pub chessid: String,
    pub black_uid: String,
    pub white_uid: String,
    pub black_name: String,
    pub white_name: String,
    pub black_rank: String,
    pub white_rank: String,
    pub winner: i32,
    pub result_text: String,
    pub move_count: u32,
    pub end_time: String,
    pub title: String,
}

/// Validate a FoxWQ numeric user id (1..=20 ASCII digits).
pub fn validate_fox_uid(raw: &str) -> Result<&str, EngineError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 20 || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(EngineError::Protocol(format!(
            "invalid FoxWQ uid: {:?}",
            redact_secrets(trimmed)
        )));
    }
    Ok(trimmed)
}

/// Validate a FoxWQ game identifier (1..=64 ASCII `[A-Za-z0-9_-]`).
pub fn validate_fox_chessid(raw: &str) -> Result<&str, EngineError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(EngineError::Protocol(format!(
            "invalid FoxWQ chessid: {:?}",
            redact_secrets(trimmed)
        )));
    }
    Ok(trimmed)
}

/// Standalone RFC 3986 percent-encoder so `fox` works even with `--no-default-features`.
fn pct_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Format FoxWQ integer `dan` encoding as standard rank string (e.g. `9P`, `9D`, `5K`).
pub fn format_fox_rank(dan: i32) -> String {
    if dan <= 0 {
        return String::new();
    }
    if dan >= 100 {
        format!("{}P", dan - 99)
    } else {
        let rank = dan - 17;
        if rank > 0 {
            format!("{rank}D")
        } else {
            format!("{}K", (-rank + 1).max(1))
        }
    }
}

/// Format FoxWQ numeric winner/point pair as standard SGF `RE` value.
pub fn format_fox_result(winner: i32, point: i64, _rule: i32) -> String {
    if winner == 0 {
        return "Draw".to_string();
    }
    let side = match winner {
        1 => "B",
        2 => "W",
        _ => return String::new(),
    };
    if point == -1 {
        format!("{side}+R")
    } else if point == -2 {
        format!("{side}+T")
    } else if point >= 0 {
        let whole = point / 100;
        let frac = point % 100;
        if frac == 0 {
            format!("{side}+{whole}")
        } else {
            let trimmed = format!("{frac:02}");
            let trimmed = trimmed.trim_end_matches('0');
            format!("{side}+{whole}.{trimmed}")
        }
    } else {
        format!("{side}+?")
    }
}

/// Deterministic, ASCII-safe filename passing `RecordLibrary::safe_record_name`.
pub fn safe_fox_filename(entry: &FoxGameEntry) -> String {
    let clean_id: String = entry
        .chessid
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(64)
        .collect();
    let date_digits: String = entry
        .end_time
        .chars()
        .filter(|c| c.is_ascii_digit())
        .take(8)
        .collect();
    if date_digits.len() == 8 {
        format!("fox_{date_digits}_{clean_id}.sgf")
    } else {
        format!("fox_{clean_id}.sgf")
    }
}

/// Validate and normalize a fetched FoxWQ SGF string, filling missing `PB`/`PW`/`RE`
/// tags on the root node from `entry` when available without altering existing tags.
pub fn normalize_fox_sgf(raw: &str, entry: Option<&FoxGameEntry>) -> Result<String, EngineError> {
    let stripped = raw.strip_prefix('\u{feff}').unwrap_or(raw).trim();
    if !stripped.starts_with('(') || !stripped.ends_with(')') || !stripped.contains(';') {
        return Err(EngineError::Protocol(
            "FoxWQ returned invalid SGF payload".to_string(),
        ));
    }
    let Some(meta) = entry else {
        return Ok(stripped.to_string());
    };
    let mut sgf = stripped.to_string();
    let mut additions = String::new();
    let header_end = find_root_node_end(&sgf).unwrap_or(sgf.len());
    let header = &sgf[..header_end];
    let escape = |v: &str| v.replace('\\', "\\\\").replace(']', "\\]");
    if !meta.black_name.trim().is_empty() && !header.contains("PB[") {
        additions.push_str(&format!("PB[{}]", escape(meta.black_name.trim())));
    }
    if !meta.white_name.trim().is_empty() && !header.contains("PW[") {
        additions.push_str(&format!("PW[{}]", escape(meta.white_name.trim())));
    }
    if !meta.result_text.trim().is_empty() && !header.contains("RE[") {
        additions.push_str(&format!("RE[{}]", escape(meta.result_text.trim())));
    }
    if !additions.is_empty()
        && let Some(pos) = sgf.find(';')
    {
        sgf.insert_str(pos + 1, &additions);
    }
    Ok(sgf)
}

fn find_root_node_end(sgf: &str) -> Option<usize> {
    let start = sgf.find(';')?;
    let bytes = sgf.as_bytes();
    let mut in_bracket = false;
    let mut escaped = false;
    for (idx, &b) in bytes.iter().enumerate().skip(start + 1) {
        if in_bracket {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b']' {
                in_bracket = false;
            }
        } else if b == b'[' {
            in_bracket = true;
        } else if b == b';' || b == b'(' || b == b')' {
            return Some(idx);
        }
    }
    Some(sgf.len())
}

fn ensure_crypto_provider() {
    crate::remote::ensure_crypto_provider();
}

/// Clean-room HTTP client targeting public FoxWQ HTTPS endpoints.
pub struct FoxClient {
    user_base: String,
    h5_base: String,
    web_base: String,
    agent: ureq::Agent,
}

impl Default for FoxClient {
    fn default() -> Self {
        Self::new()
    }
}

impl FoxClient {
    pub fn new() -> Self {
        Self::build(
            DEFAULT_USER_BASE.to_string(),
            DEFAULT_H5_BASE.to_string(),
            DEFAULT_WEB_BASE.to_string(),
            Duration::from_secs(15),
        )
    }

    #[cfg(test)]
    pub fn with_endpoints_for_test(
        user_base: String,
        h5_base: String,
        web_base: String,
    ) -> Self {
        Self::build(user_base, h5_base, web_base, Duration::from_secs(5))
    }

    fn build(user_base: String, h5_base: String, web_base: String, timeout: Duration) -> Self {
        ensure_crypto_provider();
        let config = ureq::Agent::config_builder()
            .timeout_connect(Some(timeout.min(Duration::from_secs(10))))
            .timeout_global(Some(timeout))
            .http_status_as_error(false)
            .max_redirects(0)
            .build();
        Self {
            user_base,
            h5_base,
            web_base,
            agent: ureq::Agent::new_with_config(config),
        }
    }

    fn get_text(&self, url: &str) -> Result<String, EngineError> {
        self.get_text_with_retry(url, None, 0)
    }

    fn get_text_with_retry(
        &self,
        url: &str,
        cancel: Option<&AtomicBool>,
        max_retries: usize,
    ) -> Result<String, EngineError> {
        for attempt in 0..=max_retries {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(EngineError::Protocol("FoxWQ request cancelled".into()));
            }
            let call_res = self
                .agent
                .get(url)
                .header("User-Agent", "Mozilla/5.0 (compatible; LanKe/0.1)")
                .call();
            let resp = match call_res {
                Ok(r) => r,
                Err(e) => {
                    let msg = format!("FoxWQ request failed: {}", redact_secrets(&e.to_string()));
                    if attempt < max_retries
                        && let Some(c) = cancel
                    {
                        let backoff = Duration::from_secs(1u64 << attempt.min(2));
                        if !sleep_interruptible(backoff, c) {
                            return Err(EngineError::Protocol("FoxWQ request cancelled".into()));
                        }
                        continue;
                    }
                    return Err(EngineError::Protocol(msg));
                }
            };
            let status = resp.status().as_u16();
            if status == 429 || matches!(status, 502..=504) {
                let retry_after = resp
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(parse_retry_after_secs);
                if attempt < max_retries
                    && let Some(c) = cancel
                {
                    let backoff = retry_after
                        .map(Duration::from_secs)
                        .unwrap_or_else(|| Duration::from_secs(1u64 << attempt.min(2)));
                    if !sleep_interruptible(backoff, c) {
                        return Err(EngineError::Protocol("FoxWQ request cancelled".into()));
                    }
                    continue;
                }
                if status == 429 {
                    return Err(EngineError::Protocol(
                        "FoxWQ rate limited (HTTP 429)".into(),
                    ));
                }
                return Err(EngineError::Protocol(format!(
                    "FoxWQ endpoint returned HTTP {status}"
                )));
            }
            if !(200..300).contains(&status) {
                return Err(EngineError::Protocol(format!(
                    "FoxWQ endpoint returned HTTP {status}"
                )));
            }
            let mut reader = resp
                .into_body()
                .into_reader()
                .take((FOX_MAX_BODY_BYTES + 1) as u64);
            let mut buf = Vec::new();
            reader.read_to_end(&mut buf).map_err(|e| {
                EngineError::Protocol(format!("FoxWQ read error: {}", redact_secrets(&e.to_string())))
            })?;
            if buf.len() > FOX_MAX_BODY_BYTES {
                return Err(EngineError::Protocol(format!(
                    "FoxWQ response exceeds {} bytes limit",
                    FOX_MAX_BODY_BYTES
                )));
            }
            return Ok(kata_core::decode_text_bytes(&buf));
        }
        Err(EngineError::Protocol("FoxWQ request failed after retries".into()))
    }

    /// Look up a FoxWQ player by nickname or numeric UID.
    pub fn query_user(&self, query: &str) -> Result<FoxUser, EngineError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Err(EngineError::Protocol(
                "FoxWQ search query must not be empty".to_string(),
            ));
        }
        if validate_fox_uid(trimmed).is_ok() {
            let url = format!(
                "{}/cgi/QueryUserInfoPanel?srcuid=0&dstuid={trimmed}",
                self.user_base
            );
            // P2-17: propagate transport/HTTP errors instead of fabricating a fake 0W/0L user.
            let body = self.get_text(&url)?;
            if let Ok(val) = serde_json::from_str::<Value>(&body)
                && val_i64(&val, "result") == Some(0)
                && let Some(user) = parse_user_json(&val)
                && !user.uid.is_empty()
            {
                return Ok(user);
            }
            // Fall back only when the server explicitly answered without profile details.
            return Ok(FoxUser {
                uid: trimmed.to_string(),
                username: format!("UID {trimmed}"),
                english_name: String::new(),
                dan: 0,
                total_win: 0,
                total_loss: 0,
            });
        }
        let url = format!(
            "{}/cgi/QueryUserInfoPanel?srcuid=0&username={}",
            self.user_base,
            pct_encode(trimmed)
        );
        let body = self.get_text(&url)?;
        let val: Value = serde_json::from_str(&body)
            .map_err(|e| EngineError::Protocol(format!("FoxWQ user JSON parse error: {e}")))?;
        if val_i64(&val, "result") != Some(0) {
            return Err(EngineError::Protocol(format!(
                "FoxWQ player not found: {trimmed}"
            )));
        }
        let user = parse_user_json(&val).ok_or_else(|| {
            EngineError::Protocol(format!("FoxWQ player record missing uid for: {trimmed}"))
        })?;
        Ok(user)
    }

    /// Fetch the player's latest (~100) public games from FoxWQ H5 endpoint.
    pub fn fetch_latest(&self, uid: &str) -> Result<Vec<FoxGameEntry>, EngineError> {
        let valid_uid = validate_fox_uid(uid)?;
        let url = format!(
            "{}/yehuDiamond/chessbook_local/YHWQFetchChessList?srcuid=0&dstuid={valid_uid}&type=1&lastcode=0&searchkey=&uin={valid_uid}",
            self.h5_base
        );
        let body = self.get_text(&url)?;
        let val: Value = serde_json::from_str(&body)
            .map_err(|e| EngineError::Protocol(format!("FoxWQ chesslist JSON error: {e}")))?;
        let Some(list) = val.get("chesslist").and_then(Value::as_array) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::with_capacity(list.len());
        for item in list {
            if let Some(entry) = parse_chesslist_entry(item) {
                out.push(entry);
            }
        }
        Ok(out)
    }

    /// Fetch one paginated history search page from `www.foxwq.com/qipu.html`.
    /// Returns `(entries, has_more)`.
    pub fn fetch_qipu_search_page(
        &self,
        keyword: &str,
        page: u32,
    ) -> Result<(Vec<FoxGameEntry>, bool), EngineError> {
        self.fetch_qipu_search_page_inner(keyword, page, None, 0)
    }

    /// Retry/backoff variant of [`Self::fetch_qipu_search_page`] honoring cancellation.
    pub fn fetch_qipu_search_page_with_retry(
        &self,
        keyword: &str,
        page: u32,
        cancel: &AtomicBool,
    ) -> Result<(Vec<FoxGameEntry>, bool), EngineError> {
        self.fetch_qipu_search_page_inner(keyword, page, Some(cancel), FOX_MAX_RETRIES)
    }

    fn fetch_qipu_search_page_inner(
        &self,
        keyword: &str,
        page: u32,
        cancel: Option<&AtomicBool>,
        max_retries: usize,
    ) -> Result<(Vec<FoxGameEntry>, bool), EngineError> {
        let page_num = page.max(1);
        let url = format!(
            "{}/qipu.html?keyword={}&p={page_num}",
            self.web_base,
            pct_encode(keyword.trim())
        );
        let html = self.get_text_with_retry(&url, cancel, max_retries)?;
        Ok(parse_qipu_html(&html, page_num))
    }

    /// Fetch a single public SGF record by validated `chessid`.
    pub fn fetch_sgf(&self, chessid: &str) -> Result<String, EngineError> {
        self.fetch_sgf_inner(chessid, None, 0)
    }

    /// Retry/backoff variant of [`Self::fetch_sgf`] honoring cancellation and HTTP 429/5xx.
    pub fn fetch_sgf_with_retry(
        &self,
        chessid: &str,
        cancel: &AtomicBool,
    ) -> Result<String, EngineError> {
        self.fetch_sgf_inner(chessid, Some(cancel), FOX_MAX_RETRIES)
    }

    fn fetch_sgf_inner(
        &self,
        chessid: &str,
        cancel: Option<&AtomicBool>,
        max_retries: usize,
    ) -> Result<String, EngineError> {
        let valid_id = validate_fox_chessid(chessid)?;
        let url = format!(
            "{}/yehuDiamond/chessbook_local/YHWQFetchChess?chessid={valid_id}",
            self.h5_base
        );
        let body = self.get_text_with_retry(&url, cancel, max_retries)?;
        let val: Value = serde_json::from_str(&body)
            .map_err(|e| EngineError::Protocol(format!("FoxWQ SGF JSON error: {e}")))?;
        if let Some(code) = val_i64(&val, "result")
            && code != 0
        {
            return Err(EngineError::Protocol(format!(
                "FoxWQ SGF fetch failed with result={code}"
            )));
        }
        let raw_sgf = val
            .get("chess")
            .and_then(Value::as_str)
            .ok_or_else(|| EngineError::Protocol("FoxWQ response missing chess SGF".to_string()))?;
        normalize_fox_sgf(raw_sgf, None)
    }
}

fn val_str(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn val_i64(v: &Value, key: &str) -> Option<i64> {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_i64(),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn parse_user_json(val: &Value) -> Option<FoxUser> {
    let uid = val_str(val, "uid");
    if uid.is_empty() || validate_fox_uid(&uid).is_err() {
        return None;
    }
    Some(FoxUser {
        uid,
        username: val_str(val, "username"),
        english_name: val_str(val, "englishname"),
        dan: val_i64(val, "dan").unwrap_or(0) as i32,
        total_win: val_i64(val, "totalwin").unwrap_or(0).max(0) as u64,
        total_loss: val_i64(val, "totallost").unwrap_or(0).max(0) as u64,
    })
}

fn parse_chesslist_entry(item: &Value) -> Option<FoxGameEntry> {
    let chessid = val_str(item, "chessid");
    if validate_fox_chessid(&chessid).is_err() {
        return None;
    }
    let black_name = {
        let nick = val_str(item, "blacknick");
        if nick.is_empty() {
            val_str(item, "blackenname")
        } else {
            nick
        }
    };
    let white_name = {
        let nick = val_str(item, "whitenick");
        if nick.is_empty() {
            val_str(item, "whiteenname")
        } else {
            nick
        }
    };
    let winner = val_i64(item, "winner").unwrap_or(-1) as i32;
    let point = val_i64(item, "point").unwrap_or(-99);
    let rule = val_i64(item, "rule").unwrap_or(0) as i32;
    let end_time = {
        let end = val_str(item, "endtime");
        if end.is_empty() {
            val_str(item, "starttime")
        } else {
            end
        }
    };
    Some(FoxGameEntry {
        chessid,
        black_uid: val_str(item, "blackuid"),
        white_uid: val_str(item, "whiteuid"),
        black_name,
        white_name,
        black_rank: format_fox_rank(val_i64(item, "blackdan").unwrap_or(0) as i32),
        white_rank: format_fox_rank(val_i64(item, "whitedan").unwrap_or(0) as i32),
        winner,
        result_text: format_fox_result(winner, point, rule),
        move_count: val_i64(item, "movenum").unwrap_or(0).max(0) as u32,
        end_time,
        title: val_str(item, "title"),
    })
}

fn floor_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    // P2-16: replace `&amp;` last so `&amp;lt;` decodes once to `&lt;`.
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .trim()
        .to_string()
}

fn extract_chessid_from_href(href: &str) -> Option<String> {
    let idx = href.find("chessid=")?;
    let rest = &href[idx + "chessid=".len()..];
    let end = rest
        .find(['&', '"', '\'', '#', ' ', '>'])
        .unwrap_or(rest.len());
    let candidate = &rest[..end];
    validate_fox_chessid(candidate).ok().map(str::to_string)
}

fn split_players_from_title(title: &str) -> (String, String) {
    let lower = title.to_ascii_lowercase();
    if let Some(pos) = lower.find(" vs ") {
        let left = title[..pos].trim().to_string();
        let right = title[pos + 4..].trim().to_string();
        if !left.is_empty() && !right.is_empty() {
            return (left, right);
        }
    }
    if let Some(pos) = lower.find("vs") {
        let left = title[..pos].trim().to_string();
        let right = title[pos + 2..].trim().to_string();
        if !left.is_empty() && !right.is_empty() {
            return (left, right);
        }
    }
    (title.trim().to_string(), String::new())
}

fn parse_qipu_html(html: &str, page: u32) -> (Vec<FoxGameEntry>, bool) {
    let mut entries = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = html[cursor..].find("qipu-title") {
        let start = cursor + rel;
        let window_end = floor_char_boundary(html, start.saturating_add(1200));
        let snippet = &html[start..window_end];
        cursor = start + "qipu-title".len();
        let Some(href_rel) = snippet.find("href=") else {
            continue;
        };
        let href_slice = &snippet[href_rel + 5..];
        let quote = match href_slice.as_bytes().first() {
            Some(b'"') => '"',
            Some(b'\'') => '\'',
            _ => continue,
        };
        let href_rest = &href_slice[1..];
        let Some(href_end) = href_rest.find(quote) else {
            continue;
        };
        let href = &href_rest[..href_end];
        let Some(chessid) = extract_chessid_from_href(href) else {
            continue;
        };
        let Some(link_open_end) = href_rest[href_end..].find('>') else {
            continue;
        };
        let text_start = href_end + link_open_end + 1;
        let link_text_slice = &href_rest[text_start..];
        let title_end = link_text_slice
            .find("</a>")
            .unwrap_or_else(|| floor_char_boundary(link_text_slice, 200));
        let title = strip_html_tags(&link_text_slice[..title_end]);
        let end_time = snippet
            .find("qipu-time")
            .and_then(|t_pos| {
                let tail = &snippet[t_pos..];
                let gt = tail.find('>')?;
                let inner = &tail[gt + 1..];
                let lt = inner.find('<')?;
                Some(strip_html_tags(&inner[..lt]))
            })
            .unwrap_or_default();
        let (black_name, white_name) = split_players_from_title(&title);
        if !entries.iter().any(|e: &FoxGameEntry| e.chessid == chessid) {
            entries.push(FoxGameEntry {
                chessid,
                black_uid: String::new(),
                white_uid: String::new(),
                black_name,
                white_name,
                black_rank: String::new(),
                white_rank: String::new(),
                winner: -1,
                result_text: String::new(),
                move_count: 0,
                end_time,
                title,
            });
        }
    }
    let next = page + 1;
    let has_more = !entries.is_empty()
        && (html.contains(&format!("p={next}\""))
            || html.contains(&format!("p={next}'"))
            || html.contains(&format!("p={next}&"))
            || html.contains("下一页"));
    (entries, has_more)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::net::TcpListener;
    use std::thread;

    fn spawn_mock_server(responses: Vec<(String, String)>) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            for (_, body) in responses {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut req_buf = [0u8; 4096];
                let _ = stream.read(&mut req_buf);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        (format!("http://{addr}"), handle)
    }

    #[test]
    fn rank_and_result_formatting() {
        assert_eq!(format_fox_rank(108), "9P");
        assert_eq!(format_fox_rank(100), "1P");
        assert_eq!(format_fox_rank(26), "9D");
        assert_eq!(format_fox_rank(18), "1D");
        assert_eq!(format_fox_rank(17), "1K");
        assert_eq!(format_fox_rank(1), "17K");
        assert_eq!(format_fox_rank(0), "");

        assert_eq!(format_fox_result(1, -1, 1), "B+R");
        assert_eq!(format_fox_result(2, -2, 1), "W+T");
        assert_eq!(format_fox_result(1, 250, 0), "B+2.5");
        assert_eq!(format_fox_result(2, 100, 1), "W+1");
        assert_eq!(format_fox_result(0, 0, 1), "Draw");
    }

    #[test]
    fn validation_and_filenames_reject_injection() {
        assert_eq!(validate_fox_uid("408617").unwrap(), "408617");
        assert!(validate_fox_uid("").is_err());
        assert!(validate_fox_uid("123&a=1").is_err());
        assert!(validate_fox_uid("../123").is_err());

        assert_eq!(validate_fox_chessid("1700001234567890").unwrap(), "1700001234567890");
        assert!(validate_fox_chessid("../evil").is_err());
        assert!(validate_fox_chessid("abc&x=1").is_err());
        assert!(validate_fox_chessid("").is_err());

        let entry = FoxGameEntry {
            chessid: "12345_ab".into(),
            black_uid: String::new(),
            white_uid: String::new(),
            black_name: "Alice".into(),
            white_name: "Bob".into(),
            black_rank: "9D".into(),
            white_rank: "9D".into(),
            winner: 1,
            result_text: "B+R".into(),
            move_count: 150,
            end_time: "2025-03-14 20:00:00".into(),
            title: String::new(),
        };
        assert_eq!(safe_fox_filename(&entry), "fox_20250314_12345_ab.sgf");
        let sgf = normalize_fox_sgf("(;GM[1]FF[4]SZ[19];B[pd])", Some(&entry)).unwrap();
        assert!(sgf.contains("PB[Alice]"));
        assert!(sgf.contains("PW[Bob]"));
        assert!(sgf.contains("RE[B+R]"));
        assert!(normalize_fox_sgf("not-sgf", None).is_err());
    }

    #[test]
    fn mock_endpoints_end_to_end() {
        let user_json = r#"{"result":0,"uid":"408617","username":"潜伏","englishname":"Qianfu","dan":27,"totalwin":1643,"totallost":828}"#.to_string();
        let list_json = r#"{"result":0,"chesslist":[{"chessid":"998877","blackuid":"408617","whiteuid":"123","blacknick":"潜伏","whitenick":"对手","blackdan":27,"whitedan":26,"winner":1,"point":-1,"rule":1,"movenum":180,"endtime":"2025-01-02 12:00:00"}]}"#.to_string();
        let html = r#"<div class="item"><h4 class="qipu-title"><a href="/qipu/newlist/id/1.html?chessid=556677">潜伏 VS 高手</a></h4><span class="qipu-time">2024-12-01</span></div><a href="/qipu.html?keyword=x&p=2">下一页</a>"#.to_string();
        let sgf_json = r#"{"result":0,"chess":"(;GM[1]FF[4]SZ[19]PB[潜伏]PW[对手];B[dd];W[pp])"}"#.to_string();

        let (base, handle) = spawn_mock_server(vec![
            ("user".into(), user_json),
            ("list".into(), list_json),
            ("html".into(), html),
            ("sgf".into(), sgf_json),
        ]);
        let client = FoxClient::with_endpoints_for_test(base.clone(), base.clone(), base);
        let user = client.query_user("潜伏").expect("query_user");
        assert_eq!(user.uid, "408617");
        assert_eq!(user.total_win, 1643);

        let games = client.fetch_latest(&user.uid).expect("fetch_latest");
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].chessid, "998877");
        assert_eq!(games[0].result_text, "B+R");
        assert_eq!(games[0].black_rank, "10D");

        let (page, has_more) = client.fetch_qipu_search_page("潜伏", 1).expect("search_page");
        assert!(has_more);
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].chessid, "556677");
        assert_eq!(page[0].black_name, "潜伏");
        assert_eq!(page[0].white_name, "高手");

        let sgf = client.fetch_sgf("998877").expect("fetch_sgf");
        assert!(sgf.starts_with("(;GM[1]"));
        handle.join().unwrap();
    }

    #[test]
    fn oversized_response_is_rejected() {
        let huge = "a".repeat(FOX_MAX_BODY_BYTES + 128);
        let (base, handle) = spawn_mock_server(vec![("huge".into(), huge)]);
        let client = FoxClient::with_endpoints_for_test(base.clone(), base.clone(), base);
        let err = client.fetch_latest("12345").unwrap_err();
        assert!(err.to_string().contains("exceeds"));
        handle.join().unwrap();
    }

    #[test]
    fn cjk_boundaries_entities_has_more_and_uid_error_propagation() {
        // CJK text crossing byte offsets 200 and 1200 must never panic.
        let cjk_pad = "棋".repeat(500);
        let html = format!(
            r#"<h4 class="qipu-title"><a href="/x?chessid=123456">潜伏 VS {cjk_pad}"#
        );
        let (entries, has_more) = parse_qipu_html(&html, 1);
        assert_eq!(entries.len(), 1);
        assert!(!has_more);

        // `&amp;lt;` decodes once to `&lt;`, never `<`.
        assert_eq!(strip_html_tags("&amp;lt;tag&amp;gt;"), "&lt;tag&gt;");

        // Page 1 must NOT treat `p=20` as `p=2`.
        let p20_html = r#"<h4 class="qipu-title"><a href="/x?chessid=112233">A vs B</a></h4><a href="/qipu.html?p=20">20</a>"#;
        let (_, has_more_20) = parse_qipu_html(p20_html, 1);
        assert!(!has_more_20);

        // Closed port -> query_user on numeric UID propagates transport error.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_addr = listener.local_addr().unwrap();
        drop(listener);
        let dead_base = format!("http://{dead_addr}");
        let client = FoxClient::with_endpoints_for_test(dead_base.clone(), dead_base.clone(), dead_base);
        assert!(client.query_user("408617").is_err());
    }

    #[test]
    fn rate_limit_helpers_and_gbk_response_decoding() {
        use std::io::Write as _;

        // Polite delay bounds: 350..=530ms.
        for i in 0..16 {
            let d = fox_polite_delay(i);
            assert!(d >= Duration::from_millis(350) && d <= Duration::from_millis(530), "{d:?}");
        }
        // Interruptible sleep aborts immediately when cancel is true.
        let cancel = AtomicBool::new(true);
        let t0 = std::time::Instant::now();
        assert!(!sleep_interruptible(Duration::from_secs(5), &cancel));
        assert!(t0.elapsed() < Duration::from_millis(500));

        assert!(is_fox_rate_limited_error("FoxWQ rate limited (HTTP 429)"));
        assert!(!is_fox_rate_limited_error("FoxWQ endpoint returned HTTP 500"));

        // GBK response body decoded cleanly through shared kata_core::decode_text_bytes.
        // {"result":0,"chess":"(;GM[1]FF[4]PB[围棋名人]PW[申真谞];B[pd])"} encoded in GBK.
        let gbk_bytes: Vec<u8> = vec![
            123, 34, 114, 101, 115, 117, 108, 116, 34, 58, 48, 44, 34, 99, 104, 101, 115, 115, 34,
            58, 34, 40, 59, 71, 77, 91, 49, 93, 70, 70, 91, 52, 93, 80, 66, 91, 206, 167, 198, 229,
            195, 251, 200, 203, 93, 80, 87, 91, 201, 234, 213, 230, 215, 160, 93, 59, 66, 91, 112,
            100, 93, 41, 34, 125,
        ];
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req = [0u8; 1024];
                let _ = stream.read(&mut req);
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    gbk_bytes.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&gbk_bytes);
            }
        });
        let base = format!("http://{addr}");
        let client = FoxClient::with_endpoints_for_test(base.clone(), base.clone(), base);
        let sgf = client.fetch_sgf("123456").unwrap();
        assert!(sgf.contains("围棋名人") && sgf.contains("申真谞"), "got: {sgf}");
        handle.join().unwrap();
    }
}
