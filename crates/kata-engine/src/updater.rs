//! Manual "check for updates" against GitHub Releases (RapaceGo
//! `main.js:2167-2258` parity).
//!
//! Primary path: `https://api.github.com/repos/{repo}/releases/latest`
//! (a `User-Agent` header is mandatory — GitHub 403s anonymous API calls
//! without one). Fallback: `https://github.com/{repo}/releases/latest`
//! follows a redirect to `/releases/tag/<tag>`, so the final URL carries
//! the tag. Only when BOTH fail is an `Err` returned — an offline check
//! must never masquerade as "you are up to date".
//!
//! All network access lives in [`check_latest_release`]; everything else is
//! pure parsing that unit tests exercise without touching the network.

use std::io::Read;

use crate::error::EngineError;

/// GitHub requires a UA for API calls; identifies us + version for rate
/// limiting accounting.
const UPDATE_USER_AGENT: &str = concat!("kata-rs/", env!("CARGO_PKG_VERSION"));

/// Total timeout for each update-check request.
const CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Upper bound on the API response body (release JSON metadata only).
const MAX_RELEASE_BODY_BYTES: u64 = 256 * 1024;

/// Maximum characters of the release notes kept in the result.
const NOTES_EXCERPT_CHARS: usize = 500;

/// Outcome of one manual update check.
#[derive(Debug, Clone)]
pub struct ReleaseCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_url: String,
    pub notes_excerpt: String,
}

/// Check GitHub Releases for `repo` (`"owner/name"`) against
/// `current_version`. No automatic downloads, no background polling —
/// callers trigger this explicitly from a settings dialog.
pub fn check_latest_release(
    current_version: &str,
    repo: &str,
) -> Result<ReleaseCheckResult, EngineError> {
    crate::remote::ensure_crypto_provider();
    let repo = repo.trim().trim_matches('/');
    if repo.is_empty() {
        return Err(EngineError::InvalidConfig(
            "release repo must look like \"owner/name\"".into(),
        ));
    }
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(CHECK_TIMEOUT))
        .build();
    let agent = ureq::Agent::new_with_config(agent);

    // 1. GitHub Releases API (drafts and prereleases are excluded by the
    //    endpoint itself).
    let api_url = format!("https://api.github.com/repos/{repo}/releases/latest");
    if let Some(result) = (|| {
        let resp = agent
            .get(&api_url)
            .header("User-Agent", UPDATE_USER_AGENT)
            .header("Accept", "application/vnd.github+json")
            .call()
            .ok()?;
        let body = read_body_capped(
            resp.into_body().into_reader(),
            "GitHub releases API response",
        )
        .ok()?;
        let (tag, html_url, notes) = parse_release_json(&body)?;
        Some(assemble_result(current_version, &tag, html_url, &notes))
    })() {
        return Ok(result);
    }

    // 2. Web fallback: the /releases/latest page 302s to /releases/tag/<tag>.
    let page_url = format!("https://github.com/{repo}/releases/latest");
    if let Some(result) = (|| {
        use ureq::ResponseExt;
        let resp = agent
            .get(&page_url)
            .header("User-Agent", UPDATE_USER_AGENT)
            .call()
            .ok()?;
        let final_uri = resp.get_uri().to_string();
        let tag = tag_from_release_page_uri(&final_uri)?;
        Some(assemble_result(current_version, &tag, page_url, ""))
    })() {
        return Ok(result);
    }

    Err(EngineError::Transport(
        "检查更新失败：GitHub API 与网页回退均不可达（网络被挡或限流），请稍后重试".into(),
    ))
}

/// Read at most `cap` bytes (one extra byte is read so oversize is
/// detectable instead of silently truncated).
fn read_body_capped<R: Read>(reader: R, what: &str) -> Result<String, EngineError> {
    let mut reader = reader.take(MAX_RELEASE_BODY_BYTES + 1);
    let mut body = String::new();
    reader
        .read_to_string(&mut body)
        .map_err(|e| EngineError::Transport(format!("reading {what} failed: {e}")))?;
    if body.len() as u64 > MAX_RELEASE_BODY_BYTES {
        return Err(EngineError::Transport(format!(
            "{what} exceeds the {MAX_RELEASE_BODY_BYTES}-byte safety limit"
        )));
    }
    Ok(body)
}

/// Parse a GitHub Releases API JSON body into `(tag_name, html_url, body)`.
/// `body` may be absent (empty string); missing/empty `tag_name` or
/// `html_url`, non-object JSON, or invalid JSON all yield `None`.
pub fn parse_release_json(body: &str) -> Option<(String, String, String)> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let tag = value.get("tag_name")?.as_str()?.trim().to_string();
    if tag.is_empty() {
        return None;
    }
    let url = value.get("html_url")?.as_str()?.trim().to_string();
    if url.is_empty() {
        return None;
    }
    let notes = value
        .get("body")
        .and_then(|b| b.as_str())
        .unwrap_or("")
        .to_string();
    Some((tag, url, notes))
}

/// Extract the release tag from a post-redirect GitHub URL like
/// `https://github.com/owner/repo/releases/tag/v0.1.22`.
pub fn tag_from_release_page_uri(uri: &str) -> Option<String> {
    const MARKER: &str = "/releases/tag/";
    let pos = uri.find(MARKER)? + MARKER.len();
    let tag = uri[pos..]
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .trim();
    if tag.is_empty() {
        None
    } else {
        Some(tag.to_string())
    }
}

/// Drop a leading `v`/`V` from a tag or version string.
fn strip_v(version: &str) -> &str {
    let trimmed = version.trim();
    trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed)
}

/// One dot-separated version segment: numeric when parseable, otherwise
/// compared lexicographically (tolerates suffixes like "beta").
#[derive(Debug, Clone, PartialEq, Eq)]
enum VersionSegment {
    Num(u64),
    Txt(String),
}

fn parse_version_segments(version: &str) -> Vec<VersionSegment> {
    strip_v(version)
        .split('.')
        .map(|seg| match seg.parse::<u64>() {
            Ok(n) => VersionSegment::Num(n),
            Err(_) => VersionSegment::Txt(seg.to_string()),
        })
        .collect()
}

fn segment_text(seg: &VersionSegment) -> String {
    match seg {
        VersionSegment::Num(n) => n.to_string(),
        VersionSegment::Txt(s) => s.clone(),
    }
}

/// Whether `latest` is strictly newer than `current` (dot-separated numeric
/// compare; missing segments count as 0 so `1.2` == `1.2.0`; non-numeric
/// segments fall back to lexicographic order). `v` prefixes are ignored.
pub fn version_is_newer(latest: &str, current: &str) -> bool {
    let latest_segs = parse_version_segments(latest);
    let current_segs = parse_version_segments(current);
    let len = latest_segs.len().max(current_segs.len());
    for i in 0..len {
        let l = latest_segs
            .get(i)
            .cloned()
            .unwrap_or(VersionSegment::Num(0));
        let c = current_segs
            .get(i)
            .cloned()
            .unwrap_or(VersionSegment::Num(0));
        match (&l, &c) {
            (VersionSegment::Num(a), VersionSegment::Num(b)) => match a.cmp(b) {
                std::cmp::Ordering::Less => return false,
                std::cmp::Ordering::Greater => return true,
                std::cmp::Ordering::Equal => continue,
            },
            _ => match segment_text(&l).cmp(&segment_text(&c)) {
                std::cmp::Ordering::Less => return false,
                std::cmp::Ordering::Greater => return true,
                std::cmp::Ordering::Equal => continue,
            },
        }
    }
    false
}

fn assemble_result(
    current_version: &str,
    tag: &str,
    release_url: String,
    notes: &str,
) -> ReleaseCheckResult {
    let latest_version = strip_v(tag).to_string();
    ReleaseCheckResult {
        current_version: current_version.to_string(),
        latest_version: latest_version.clone(),
        has_update: version_is_newer(&latest_version, current_version),
        release_url,
        notes_excerpt: notes.chars().take(NOTES_EXCERPT_CHARS).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_newer_compares_numeric_segments() {
        assert!(version_is_newer("1.2.4", "1.2.3"));
        assert!(!version_is_newer("1.2.3", "1.2.4"));
        assert!(!version_is_newer("1.2.3", "1.2.3"));
    }

    #[test]
    fn version_is_newer_ignores_v_prefix() {
        assert!(version_is_newer("v1.2.4", "1.2.3"));
        assert!(version_is_newer("1.2.4", "V1.2.3"));
        assert!(version_is_newer("v1.2.4", "v1.2.3"));
    }

    #[test]
    fn version_is_newer_pads_missing_segments_with_zero() {
        // 1.2 == 1.2.0 -> not newer (equality is "up to date")
        assert!(!version_is_newer("1.2.0", "1.2"));
        assert!(!version_is_newer("1.2", "1.2.0"));
        // but a real fourth segment still counts
        assert!(version_is_newer("1.2.0.1", "1.2"));
        assert!(version_is_newer("1.2.1", "1.2"));
    }

    #[test]
    fn version_is_newer_compares_numbers_not_strings() {
        assert!(version_is_newer("1.10.0", "1.9.0"));
        assert!(!version_is_newer("1.9.0", "1.10.0"));
        assert!(version_is_newer("2.0", "1.99.99"));
    }

    #[test]
    fn version_is_newer_tolerates_non_numeric_segments() {
        // non-numeric segments compare lexicographically as a fallback
        assert!(version_is_newer("1.2.4-beta2", "1.2.4-beta1"));
        assert!(!version_is_newer("1.2.4-alpha", "1.2.4-beta"));
    }

    #[test]
    fn parse_release_json_normal_and_degenerate() {
        let body = r#"{
            "tag_name": "v1.21.0",
            "html_url": "https://github.com/a/b/releases/tag/v1.21.0",
            "body": "修复若干问题"
        }"#;
        assert_eq!(
            parse_release_json(body),
            Some((
                "v1.21.0".to_string(),
                "https://github.com/a/b/releases/tag/v1.21.0".to_string(),
                "修复若干问题".to_string(),
            ))
        );

        // body absent -> empty notes
        let no_notes = r#"{"tag_name":"v2","html_url":"https://x/y"}"#;
        assert_eq!(
            parse_release_json(no_notes),
            Some(("v2".to_string(), "https://x/y".to_string(), String::new()))
        );

        // missing/empty mandatory fields
        assert_eq!(parse_release_json(r#"{"html_url":"https://x"}"#), None);
        assert_eq!(parse_release_json(r#"{"tag_name":"v2"}"#), None);
        assert_eq!(
            parse_release_json(r#"{"tag_name":"  ","html_url":"https://x"}"#),
            None
        );
        // not JSON / wrong shape
        assert_eq!(parse_release_json("not json"), None);
        assert_eq!(parse_release_json("[]"), None);
        assert_eq!(parse_release_json("42"), None);
    }

    #[test]
    fn tag_from_release_page_uri_extracts_tag() {
        assert_eq!(
            tag_from_release_page_uri("https://github.com/a/b/releases/tag/v0.1.22"),
            Some("v0.1.22".to_string())
        );
        // query strings and trailing paths do not leak into the tag
        assert_eq!(
            tag_from_release_page_uri("https://github.com/a/b/releases/tag/v1.0?from=latest"),
            Some("v1.0".to_string())
        );
        // un-redirected page URL has no tag
        assert_eq!(
            tag_from_release_page_uri("https://github.com/a/b/releases/latest"),
            None
        );
        assert_eq!(tag_from_release_page_uri("https://example.com/"), None);
    }

    #[test]
    fn assemble_result_strips_v_and_truncates_notes() {
        let long_notes = "x".repeat(NOTES_EXCERPT_CHARS + 100);
        let result = assemble_result(
            "1.0.0",
            "v1.1.0",
            "https://github.com/a/b/releases/tag/v1.1.0".to_string(),
            &long_notes,
        );
        assert_eq!(result.latest_version, "1.1.0");
        assert!(result.has_update);
        assert_eq!(result.notes_excerpt.chars().count(), NOTES_EXCERPT_CHARS);
        // equal versions are not an update
        let same = assemble_result("1.1.0", "v1.1.0", "u".to_string(), "");
        assert!(!same.has_update);
        // older remote is not an update either
        let older = assemble_result("1.2.0", "v1.1.0", "u".to_string(), "");
        assert!(!older.has_update);
    }

    #[test]
    fn check_latest_release_rejects_empty_repo_without_network() {
        // pure validation error: no request is attempted for an empty repo
        let err = check_latest_release("1.0.0", "   ").unwrap_err();
        assert!(matches!(err, EngineError::InvalidConfig(_)));
    }
}
