//! OGS REST client with strict HTTPS enforcement, env-only bearer tokens,
//! streaming response size caps, and 429 exponential backoff retry.

use std::io::Read as _;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::EngineError;
use crate::coach_client::redact_secrets;

use super::pkce::{url_encode, validate_ogs_base_url};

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

/// OAuth2 token payload kept strictly in memory with redacted `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct OgsTokenResponse {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: Option<u64>,
    pub token_type: String,
}

impl std::fmt::Debug for OgsTokenResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OgsTokenResponse")
            .field("access_token", &"***")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "***"),
            )
            .field("expires_in", &self.expires_in)
            .field("token_type", &self.token_type)
            .finish()
    }
}

/// HTTP client targeting an OGS-compatible endpoint.
///
/// Security invariants:
/// - Non-loopback endpoints MUST use `https://`.
/// - Bearer tokens are NEVER persisted to config; they come either from an
///   in-memory OAuth session token or on demand from `token_env`.
/// - Custom `Debug` omits/masks token values.
pub struct OgsClient {
    base_url: String,
    token_env: String,
    session_token: Option<String>,
    timeout: Duration,
    backoff_base: Duration,
    agent: ureq::Agent,
}

impl std::fmt::Debug for OgsClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let token_state = if self.session_token.as_deref().is_some_and(|s| !s.trim().is_empty()) {
            "session-configured(***)"
        } else if self.token_env.trim().is_empty() {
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

    pub fn with_session_token(base_url: &str, token: impl Into<String>) -> Result<Self, EngineError> {
        Self::with_session_token_timing(
            base_url,
            token,
            Duration::from_secs(15),
            Duration::from_millis(250),
        )
    }

    pub fn with_session_token_timing(
        base_url: &str,
        token: impl Into<String>,
        timeout: Duration,
        backoff_base: Duration,
    ) -> Result<Self, EngineError> {
        let mut client = Self::with_timing(base_url, "", timeout, backoff_base)?;
        let tok = token.into().trim().to_string();
        client.session_token = (!tok.is_empty()).then_some(tok);
        Ok(client)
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
            session_token: None,
            timeout,
            backoff_base,
            agent: ureq::Agent::new_with_config(config),
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn bearer_token(&self) -> Result<String, EngineError> {
        if let Some(tok) = self.session_token.as_deref().map(str::trim)
            && !tok.is_empty()
        {
            return Ok(tok.to_string());
        }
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

    fn post_oauth_form(&self, form_body: &str) -> Result<OgsTokenResponse, EngineError> {
        let url = format!("{}/oauth2/token/", self.base_url);
        let resp = self
            .agent
            .post(&url)
            .header("User-Agent", concat!("KaTrain-RS/", env!("CARGO_PKG_VERSION")))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .send(form_body)
            .map_err(|e| {
                EngineError::Transport(redact_secrets(&format!("OGS OAuth token request failed: {e}")))
            })?;
        let status = resp.status().as_u16();
        let body = self.read_capped_text(resp)?;
        if !(200..300).contains(&status) {
            return Err(EngineError::Transport(redact_secrets(&format!(
                "OGS OAuth HTTP {status}"
            ))));
        }
        let val: serde_json::Value = serde_json::from_str(&body)
            .map_err(|e| EngineError::Protocol(format!("OGS OAuth JSON parse error: {e}")))?;
        let access_token = val
            .get("access_token")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| EngineError::Protocol("OGS OAuth 响应缺少 access_token".into()))?
            .to_string();
        let refresh_token = val
            .get("refresh_token")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let expires_in = val.get("expires_in").and_then(|v| v.as_u64());
        let token_type = val
            .get("token_type")
            .and_then(|v| v.as_str())
            .unwrap_or("Bearer")
            .to_string();
        Ok(OgsTokenResponse {
            access_token,
            refresh_token,
            expires_in,
            token_type,
        })
    }

    /// Exchange an OAuth2 + PKCE authorization code at `/oauth2/token/`.
    pub fn exchange_oauth_code(
        &self,
        client_id: &str,
        code: &str,
        redirect_uri: &str,
        code_verifier: &str,
    ) -> Result<OgsTokenResponse, EngineError> {
        let form = format!(
            "grant_type=authorization_code&client_id={}&code={}&redirect_uri={}&code_verifier={}",
            url_encode(client_id.trim()),
            url_encode(code.trim()),
            url_encode(redirect_uri.trim()),
            url_encode(code_verifier.trim()),
        );
        self.post_oauth_form(&form)
    }

    /// Refresh an OAuth2 session token at `/oauth2/token/`.
    pub fn refresh_oauth_token(
        &self,
        client_id: &str,
        refresh_token: &str,
    ) -> Result<OgsTokenResponse, EngineError> {
        let form = format!(
            "grant_type=refresh_token&client_id={}&refresh_token={}",
            url_encode(client_id.trim()),
            url_encode(refresh_token.trim()),
        );
        self.post_oauth_form(&form)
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

    #[test]
    fn oauth_exchange_and_session_token_list_active_games_redact_secrets() {
        let (base, hits) = spawn_mock(vec![
            (
                200,
                "application/json",
                r#"{"access_token":"secret-access-123","refresh_token":"secret-refresh-456","expires_in":3600,"token_type":"Bearer"}"#.into(),
            ),
            (
                200,
                "application/json",
                r#"{"results":[{"id":99,"name":"Live","width":19,"height":19,"rules":"chinese","komi":"7.5","players":{"black":{"username":"Me"},"white":{"username":"Opp"}},"ended":null}]}"#.into(),
            ),
        ]);
        let anon = OgsClient::with_timing(&base, "", Duration::from_secs(5), Duration::from_millis(5)).unwrap();
        let tok = anon
            .exchange_oauth_code("cid", "code1", "http://127.0.0.1:9000/callback", "verifier")
            .unwrap();
        let tok_dbg = format!("{tok:?}");
        assert!(!tok_dbg.contains("secret-access-123"));
        assert!(!tok_dbg.contains("secret-refresh-456"));
        assert!(tok_dbg.contains("***"));

        let authed = OgsClient::with_session_token_timing(
            &base,
            &tok.access_token,
            Duration::from_secs(5),
            Duration::from_millis(5),
        )
        .unwrap();
        let cli_dbg = format!("{authed:?}");
        assert!(!cli_dbg.contains("secret-access-123"));
        assert!(cli_dbg.contains("session-configured(***)"));

        let games = authed.list_active_games().unwrap();
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].id, 99);
        assert_eq!(games[0].white_player, "Opp");
        assert_eq!(hits.load(Ordering::SeqCst), 2);
    }
}
