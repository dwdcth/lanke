//! Wave B integration tests: joseki_lookup, progressive_hint (zero Tier-1 coord
//! leak), dojo_extract_mistake, dojo_next_problem (SM-2 rating), and both new
//! resources (`kata://joseki/current`, `kata://dojo/queue`). Temp-dir isolated.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use kata_mcp::resources::{list_resources, read_resource};
use kata_mcp::tools::{call_tool, list_tools};
use kata_mcp::{EngineMode, McpConfig, McpGameSession};
use serde_json::{Value, json};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "kata_rs_mcp_wave_b_{tag}_{}_{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn make_session(mode: EngineMode, dojo_root: PathBuf) -> McpGameSession {
    let cfg = McpConfig {
        engine_mode: mode,
        records_root: Some(dojo_root.join("records")),
        dojo_root: Some(dojo_root),
        ..McpConfig::default()
    };
    McpGameSession::new(cfg).expect("session")
}

fn payload(resp: &Value) -> Value {
    let text = resp["content"][0]["text"].as_str().unwrap();
    // Tool JSON payload lives in structured content block or second text block.
    if let Some(sc) = resp.get("structuredContent") {
        return sc.clone();
    }
    if let Some(t2) = resp["content"].get(1).and_then(|v| v["text"].as_str())
        && let Ok(v) = serde_json::from_str(t2)
    {
        return v;
    }
    serde_json::from_str(text).unwrap_or_else(|_| json!({ "raw": text }))
}

#[test]
fn wave_b_registers_27_tools_and_9_resources() {
    let tools = list_tools();
    assert_eq!(
        tools.len(),
        if cfg!(feature = "ogs") { 31 } else { 30 },
        "expected Wave A + Wave B + Wave C tools"
    );
    let names: Vec<&str> = tools.iter().map(|t| t.name).collect();
    for expected in [
        "joseki_lookup",
        "progressive_hint",
        "dojo_extract_mistake",
        "dojo_next_problem",
    ] {
        assert!(names.contains(&expected), "missing tool {expected}");
    }

    let resources = list_resources();
    assert_eq!(resources.len(), 10, "expected 7 Wave A + 2 Wave B + 1 Wave C resources");
    let uris: Vec<&str> = resources.iter().map(|r| r.uri).collect();
    assert!(uris.contains(&"kata://joseki/current"));
    assert!(uris.contains(&"kata://dojo/queue"));
}

#[test]
fn joseki_lookup_matches_corner_and_resource_agrees() {
    let root = temp_dir("joseki");
    let mut session = make_session(EngineMode::None, root.clone());
    let _ = call_tool(&mut session, "new_game", &json!({ "board_size": 19 })).unwrap();
    let _ = call_tool(&mut session, "play_move", &json!({ "move": "D4" })).unwrap();

    let resp = call_tool(&mut session, "joseki_lookup", &json!({})).unwrap();
    assert_eq!(resp["isError"], false, "{resp}");
    let p = payload(&resp);
    let matches = p["matches"].as_array().expect("matches array");
    assert!(!matches.is_empty(), "expected SW star joseki match: {p}");
    assert_eq!(matches[0]["quadrant"], "左下角");

    let res = read_resource(&session, "kata://joseki/current").unwrap();
    let body: Value = serde_json::from_str(res["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["matches"], p["matches"]);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn progressive_hint_tiers_respect_zero_coord_leak() {
    let root = temp_dir("hint");
    let mut session = make_session(EngineMode::Mock, root.clone());
    let _ = call_tool(&mut session, "new_game", &json!({ "board_size": 9 })).unwrap();
    let _ = call_tool(&mut session, "analyze_position", &json!({ "visits": 20 })).unwrap();

    let t1 = call_tool(&mut session, "progressive_hint", &json!({ "tier": 1 })).unwrap();
    assert_eq!(t1["isError"], false, "{t1}");
    let p1 = payload(&t1);
    assert!(
        p1.get("focus_box").is_none(),
        "tier 1 MCP payload must not leak numeric focus_box: {p1}"
    );
    let dir_text = p1["direction_zh"].as_str().unwrap();
    assert!(
        !dir_text.chars().any(|c| c.is_ascii_alphanumeric()),
        "tier 1 leaked coordinate: {dir_text}"
    );

    let t2 = call_tool(&mut session, "progressive_hint", &json!({ "tier": 2 })).unwrap();
    assert_eq!(t2["isError"], false, "{t2}");
    let p2 = payload(&t2);
    assert!(!p2["options"].as_array().unwrap().is_empty());

    let t3 = call_tool(&mut session, "progressive_hint", &json!({ "tier": 3 })).unwrap();
    assert_eq!(t3["isError"], false, "{t3}");
    let p3 = payload(&t3);
    assert!(p3["summary_zh"].as_str().unwrap().contains("变化图"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn dojo_extract_and_sm2_queue_round_trip() {
    let root = temp_dir("dojo");
    let mut session = make_session(EngineMode::Mock, root.clone());
    let _ = call_tool(&mut session, "new_game", &json!({ "board_size": 9 })).unwrap();
    let _ = call_tool(&mut session, "play_move", &json!({ "move": "C3" })).unwrap();
    let _ = call_tool(&mut session, "analyze_position", &json!({ "visits": 20 })).unwrap();
    let _ = call_tool(&mut session, "play_move", &json!({ "move": "B2" })).unwrap();

    let ex = call_tool(
        &mut session,
        "dojo_extract_mistake",
        &json!({ "margin": 3, "title": "测试错题" }),
    )
    .unwrap();
    assert_eq!(ex["isError"], false, "{ex}");
    let pid = payload(&ex)["id"].as_str().unwrap().to_string();

    let q1 = call_tool(&mut session, "dojo_next_problem", &json!({})).unwrap();
    assert_eq!(q1["isError"], false, "{q1}");
    assert_eq!(payload(&q1)["due_count"], 1);

    let q2 = call_tool(
        &mut session,
        "dojo_next_problem",
        &json!({ "rate_problem_id": pid, "rating": "easy" }),
    )
    .unwrap();
    assert_eq!(q2["isError"], false, "{q2}");
    assert_eq!(payload(&q2)["due_count"], 0);

    let res = read_resource(&session, "kata://dojo/queue").unwrap();
    let body: Value = serde_json::from_str(res["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["due_count"], 0);
    let _ = std::fs::remove_dir_all(&root);
}
