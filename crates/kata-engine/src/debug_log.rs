//! Upstream-Source: katrain/core/utils.py (json_truncate_arrays) + the engine-side
//! debug logging of sent queries / received results
//! (`engine.py:378,432` `katrain/core/remote_engine.py:364,502`).
//!
//! Process-level opt-in switch (default OFF — tests never touch `~/.katrain`):
//! `set_engine_log_enabled(true)` makes `append_engine_log` append single-line
//! entries to `~/.katrain/engine.log`. IO errors are silently ignored: the log
//! is a best-effort debugging aid, never a failure path.
//!
//! Array truncation goes through `kata_core::json_truncate_arrays`
//! (`utils.py:79-89`): lists of objects recurse, long scalar lists collapse to
//! one `"N x type"` marker, dicts recurse per value.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

/// Max elements kept when truncating arrays for the engine log
/// (upstream `json_truncate_arrays` default `lim=20`).
const TRUNCATE_LIMIT: usize = 20;

static ENGINE_LOG_ENABLED: AtomicBool = AtomicBool::new(false);

/// Enable / disable appending to `~/.katrain/engine.log` (default off).
pub fn set_engine_log_enabled(enabled: bool) {
    ENGINE_LOG_ENABLED.store(enabled, Ordering::Release);
}

/// Whether engine query/result logging is currently enabled.
pub fn engine_log_enabled() -> bool {
    ENGINE_LOG_ENABLED.load(Ordering::Acquire)
}

/// Append one line to `~/.katrain/engine.log` when enabled; a no-op otherwise.
/// IO errors are silently swallowed (best-effort debug aid).
pub fn append_engine_log(line: &str) {
    if !engine_log_enabled() {
        return;
    }
    let path = crate::local::katrain_data_dir().join("engine.log");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    else {
        return; // silently ignored by design
    };
    let _ = write_log_line(&mut file, line);
}

/// P2 REVIEW_FIXES: emit the line + `\n` as ONE `write_all` call. With the
/// old `writeln!` the formatted pieces each hit the file separately, so two
/// threads appending concurrently could interleave mid-line; a single
/// `write_all` on an O_APPEND descriptor is one atomic append.
fn write_log_line(file: &mut std::fs::File, line: &str) -> std::io::Result<()> {
    file.write_all(format!("{line}\n").as_bytes())
}

/// Truncated single-line JSON for the engine log (convenience wrapper over
/// `kata_core::json_truncate_arrays`).
pub(crate) fn log_line_for(value: &serde_json::Value) -> String {
    kata_core::json_truncate_arrays(value, TRUNCATE_LIMIT).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn truncate_collapses_long_scalar_arrays() {
        let policy: Vec<f64> = (0..361).map(|i| i as f64 / 1000.0).collect();
        let value = json!({ "policy": policy, "id": "QUERY:1" });
        let out = log_line_for(&value);
        let parsed: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        assert_eq!(parsed["id"], json!("QUERY:1"));
        assert_eq!(parsed["policy"].as_array().unwrap().len(), 1);
        assert_eq!(parsed["policy"][0], json!("361 x float"));
    }

    #[test]
    fn truncate_recurses_into_object_arrays() {
        let pv = serde_json::Value::Array(vec![serde_json::json!(1.0); 40]);
        let moves: Vec<serde_json::Value> = (0..30)
            .map(|i| json!({ "move": format!("M{i}"), "pv": pv.clone() }))
            .collect();
        let value = json!({ "moveInfos": moves, "short": [1, 2, 3] });
        let out = log_line_for(&value);
        let parsed: serde_json::Value = serde_json::from_str(&out).expect("valid json");
        // object arrays are NOT collapsed as a whole…
        assert_eq!(parsed["moveInfos"].as_array().unwrap().len(), 30);
        // …but their long scalar arrays are
        assert_eq!(
            parsed["moveInfos"][0]["pv"].as_array().unwrap().len(),
            1,
            "pv collapsed"
        );
        assert_eq!(parsed["moveInfos"][0]["move"], json!("M0"));
        // short arrays pass through untouched
        assert_eq!(parsed["short"], json!([1, 2, 3]));
    }

    #[test]
    fn disabled_by_default_and_noop_writes_nothing() {
        // never flip the switch here: tests must not touch ~/.katrain
        assert!(!engine_log_enabled());
        // append with the switch off is a silent no-op (no panic, no file)
        append_engine_log("must not be written");
        set_engine_log_enabled(false);
        assert!(!engine_log_enabled());
    }

    #[test]
    fn write_log_line_appends_exact_bytes() {
        // P2: one line = exactly `line + "\n"` bytes, appended in order — the
        // single-write_all shape that keeps concurrent appenders from
        // interleaving mid-line. Uses a temp file, never ~/.katrain.
        let dir = std::env::temp_dir().join(format!(
            "kata-engine-log-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("engine.log");
        {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .expect("open");
            write_log_line(&mut file, "first {\"id\":\"QUERY:1\"}").expect("write");
            write_log_line(&mut file, "second").expect("write");
        }
        assert_eq!(
            std::fs::read(&path).expect("read"),
            b"first {\"id\":\"QUERY:1\"}\nsecond\n"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
