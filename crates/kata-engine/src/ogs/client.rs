//! OGS REST client with strict HTTPS enforcement, env-only bearer tokens,
//! streaming response size caps, and 429 exponential backoff retry.

use std::io::Read as _;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::EngineError;
use crate::coach_client::redact_secrets;

use super::pkce::validate_ogs_base_url;

/// Hard upper bound on any HTTP response body fetched from OGS (4 MiB).
pub const OGS_MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const MAX_RETRY_ATTEMPTS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OgsGameSummary {
    pub id: u64,
    pub name: String,
    pub width: u8,
    pub height: u8,
    pub rules: String,
    pub komi: String,
    pub black_player: String,
    pub white_player: String,
    pub ended: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OgsActiveGameState {
    pub id: u64,
    pub current_player: u64,
    pub phase: String,
    pub moves_count: usize,
}

/// HTTP client targeting an OGS-compatible endpoint.
///
/// Security invariants:
/// - Non-loopback endpoints MUST use `https://`.
/// - Bearer tokens are NEVER stored in the struct or config — they are read on
///   demand from the environment variable named in `token_env`.
/// - Custom `Debug` omits/masks token values.
pub struct OgsClient {
    base_url: String,
    token_env: String,
    timeout: Duration,
    backoff_base: Duration,
    agent: ureq::Agent,
}

impl std::fmt::Debug for OgsClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let token_state = if self.token_env.trim().is_empty() {
            "none"
        } else {
            "env-configured(***)"
        };
        f.debug_struct("OgsClient")
            .field("base_url", &self.base_url)
            .field("token_env", &self.token_env)
            .field("token", &token_state)
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl OgsClient {
    pub fn new(base_url: &str, token_env: impl Into<String>) -> Result<Self, EngineError> {
        Self::with_timing(
            base_url,
            token_env,
            Duration::from_secs(15),
            Duration::from_millis(250),
        )
    }

    pub fn with_timing(
        base_url: &str,
        token_env: impl Into<String>,
        timeout: Duration,
        backoff_base: Duration,
    ) -> Result<Self, EngineError> {
        let validated = validate_ogs_base_url(base_url)?;
        let config = ureq::Agent::config_builder()
            .timeout_connect(Some(timeout.min(Duration::from_secs(10))))
            .timeout_global(Some(timeout))
            .http_status_as_error(false)
            .max_redirects(0)
            .build();
        Ok(Self {
            base_url: validated,
            token_env: token_env.into().trim().to_string(),
            timeout,
            backoff_base,
            agent: ureq::Agent::new_with_config(config),
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn bearer_token(&self) -> Result<String, EngineError> {
        if self.token_env.is_empty() {
            return Err(EngineError::Protocol(
                "OGS token_env is not configured".into(),
            ));
        }
        let val = std::env::var(&self.token_env).map_err(|_| {
            EngineError::Protocol(format!(
                "OGS token environment variable '{}' is unset",
                self.token_env
            ))
        })?;
        let trimmed = val.trim().to_string();
        if trimmed.is_empty() {
            return Err(EngineError::Protocol(format!(
                "OGS token environment variable '{}' is empty",
                self.token_env
            )));
        }
        Ok(trimmed)
    }

    fn read_capped_text(&self, resp: ureq::http::Response<ureq::Body>) -> Result<String, EngineError> {
        let mut reader = resp.into_body().into_reader().take((OGS_MAX_BODY_BYTES + 1) as u64);
        let mut buf = Vec::new();
        reader
            .read_to_end(&mut buf)
            .map_err(|e| EngineError::Transport(redact_secrets(&format!("OGS read failed: {e}"))))?;
        if buf.len() > OGS_MAX_BODY_BYTES {
            return Err(EngineError::Protocol(format!(
                "OGS response exceeded {} byte limit",
                OGS_MAX_BODY_BYTES
            )));
        }
        String::from_utf8(buf)
            .map_err(|e| EngineError::Protocol(format!("OGS response is not valid UTF-8: {e}")))
    }

    fn get_with_retry(&self, path: &str, auth: bool) -> Result<String, EngineError> {
        let url = format!("{}{}", self.base_url, path);
        let token = if auth {
            Some(self.bearer_token()?)
        } else {
            None
        };
        for attempt in 0..MAX_RETRY_ATTEMPTS {
            let mut req = self
                .agent
                .get(&url)
                .header("User-Agent", concat!("KaTrain-RS/", env!("CARGO_PKG_VERSION")));
            if let Some(tok) = &token {
                req = req.header("Authorization", &format!("Bearer {tok}"));
            }
            let resp = req.call().map_err(|e| {
                EngineError::Transport(redact_secrets(&format!("OGS request failed: {e}")))
            })?;
            let status = resp.status().as_u16();
            if status == 429 && attempt + 1 < MAX_RETRY_ATTEMPTS {
                let retry_after_ms = resp
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .map(|secs| secs.saturating_mul(1000));
                let delay = retry_after_ms
                    .map(|ms| Duration::from_millis(ms.min(5_000)))
                    .unwrap_or_else(|| self.backoff_base.saturating_mul(1u32 << attempt));
                std::thread::sleep(delay);
                continue;
            }
            if !(200..300).contains(&status) {
                return Err(EngineError::Transport(format!(
                    "OGS HTTP {status} for {path}"
                )));
            }
            return self.read_capped_text(resp);
        }
        Err(EngineError::Transport(format!(
            "OGS rate limit persisted after {MAX_RETRY_ATTEMPTS} attempts for {path}"
        )))
    }

    /// Anonymous read-only spectator fetch for public game metadata.
    pub fn fetch_public_game(&self, game_id: u64) -> Result<OgsGameSummary, EngineError> {
        let body = self.get_with_retry(&format!("/api/v1/games/{game_id}"), false)?;
        let val: serde_json::Value = serde_json::from_str(&body)
            .map_err(|e| EngineError::Protocol(format!("OGS game JSON parse error: {e}")))?;
        parse_game_summary(&val, game_id)
    }

    /// Anonymous read-only spectator fetch for a public game's SGF text.
    pub fn fetch_game_sgf(&self, game_id: u64) -> Result<String, EngineError> {
        let sgf = self.get_with_retry(&format!("/api/v1/games/{game_id}/sgf"), false)?;
        if !sgf.trim_start().starts_with('(') {
            return Err(EngineError::Protocol(
                "OGS SGF payload did not start with '('".into(),
            ));
        }
        Ok(sgf)
    }

    /// Authenticated correspondence helper: list active unfinished games.
    pub fn list_active_games(&self) -> Result<Vec<OgsGameSummary>, EngineError> {
        let body = self.get_with_retry("/api/v1/me/games/?ended__isnull=true", true)?;
        let val: serde_json::Value = serde_json::from_str(&body)
            .map_err(|e| EngineError::Protocol(format!("OGS active games JSON error: {e}")))?;
        let results = val
            .get("results")
            .and_then(|v| v.as_array())
            .ok_or_else(|| EngineError::Protocol("OGS response missing 'results' array".into()))?;
        let mut out = Vec::with_capacity(results.len());
        for item in results {
            let id = item.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
            out.push(parse_game_summary(item, id)?);
        }
        Ok(out)
    }

    /// Authenticated correspondence helper: fetch live state of an active game.
    pub fn fetch_active_game_state(&self, game_id: u64) -> Result<OgsActiveGameState, EngineError> {
        let body = self.get_with_retry(&format!("/api/v1/games/{game_id}"), true)?;
        let val: serde_json::Value = serde_json::from_str(&body)
            .map_err(|e| EngineError::Protocol(format!("OGS state JSON error: {e}")))?;
        let gamedata = val.get("gamedata").unwrap_or(&val);
        Ok(OgsActiveGameState {
            id: val.get("id").and_then(|v| v.as_u64()).unwrap_or(game_id),
            current_player: gamedata
                .get("clock")
                .and_then(|c| c.get("current_player"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            phase: gamedata
                .get("phase")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string(),
            moves_count: gamedata
                .get("moves")
                .and_then(|v| v.as_array())
                .map_or(0, Vec::len),
        })
    }

}

fn parse_game_summary(val: &serde_json::Value, fallback_id: u64) -> Result<OgsGameSummary, EngineError> {
    let player_name = |key: &str| -> String {
        val.get("players")
            .and_then(|p| p.get(key))
            .and_then(|p| p.get("username"))
            .and_then(|v| v.as_str())
            .or_else(|| val.get(key).and_then(|v| v.as_str()))
            .unwrap_or("?")
            .to_string()
    };
    Ok(OgsGameSummary {
        id: val.get("id").and_then(|v| v.as_u64()).unwrap_or(fallback_id),
        name: val
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("OGS Game")
            .to_string(),
        width: val.get("width").and_then(|v| v.as_u64()).unwrap_or(19) as u8,
        height: val.get("height").and_then(|v| v.as_u64()).unwrap_or(19) as u8,
        rules: val
            .get("rules")
            .and_then(|v| v.as_str())
            .unwrap_or("chinese")
            .to_string(),
        komi: val
            .get("komi")
            .map(|v| match v {
                serde_json::Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .unwrap_or_else(|| "7.5".into()),
        black_player: player_name("black"),
        white_player: player_name("white"),
        ended: val
            .get("ended")
            .is_some_and(|v| !v.is_null() && v.as_bool() != Some(false)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::thread;

    fn spawn_mock(responses: Vec<(u16, &'static str, String)>) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_c = hits.clone();
        thread::spawn(move || {
            for (code, ctype, body) in responses {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                hits_c.fetch_add(1, Ordering::SeqCst);
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    if line.trim().is_empty() {
                        break;
                    }
                    line.clear();
                }
                let reason = match code {
                    200 => "OK",
                    429 => "Too Many Requests",
                    _ => "Error",
                };
                let reply = format!(
                    "HTTP/1.1 {code} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        (format!("http://{addr}"), hits)
    }

    #[test]
    fn public_game_and_sgf_fetch_with_429_retry() {
        let (base, hits) = spawn_mock(vec![
            (429, "text/plain", "rate limited".into()),
            (
                200,
                "application/json",
                r#"{"id":42,"name":"Test","width":19,"height":19,"rules":"chinese","komi":"7.5","players":{"black":{"username":"Alice"},"white":{"username":"Bob"}},"ended":null}"#.into(),
            ),
            (200, "application/x-go-sgf", "(;GM[1]FF[4]SZ[19];B[pd];W[dp])".into()),
        ]);
        let client = OgsClient::with_timing(
            &base,
            "KATA_OGS_TEST_TOKEN_UNUSED",
            Duration::from_secs(5),
            Duration::from_millis(5),
        )
        .unwrap();
        let dbg = format!("{client:?}");
        assert!(dbg.contains("***"));
        let summary = client.fetch_public_game(42).unwrap();
        assert_eq!(summary.id, 42);
        assert_eq!(summary.black_player, "Alice");
        assert!(!summary.ended);
        let sgf = client.fetch_game_sgf(42).unwrap();
        assert!(sgf.starts_with("(;GM[1]"));
        assert_eq!(hits.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn rejects_non_loopback_http_and_oversized_body() {
        assert!(OgsClient::new("http://online-go.com", "").is_err());

        let huge = format!("(;C[{}])", "a".repeat(OGS_MAX_BODY_BYTES + 128));
        let (base, _) = spawn_mock(vec![(200, "application/x-go-sgf", huge)]);
        let client = OgsClient::with_timing(
            &base,
            "",
            Duration::from_secs(5),
            Duration::from_millis(5),
        )
        .unwrap();
        let err = client.fetch_game_sgf(1).unwrap_err();
        assert!(err.to_string().contains("byte limit"), "{err}");
    }
}
