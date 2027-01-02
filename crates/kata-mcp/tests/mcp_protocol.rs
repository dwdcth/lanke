//! End-to-end JSON-RPC 2.0 MCP protocol integration tests for `kata-mcp`.
//! All filesystem checks use isolated temporary paths under `std::env::temp_dir()`.

use std::io::Cursor;

use kata_mcp::protocol::{
    ERR_INVALID_PARAMS, ERR_INVALID_REQUEST, ERR_METHOD_NOT_FOUND, ERR_PARSE,
};
use kata_mcp::{EngineMode, McpConfig, McpGameSession, McpServer};
use serde_json::{Value, json};

fn make_server(engine_mode: EngineMode, sync_path: Option<std::path::PathBuf>) -> McpServer {
    let cfg = McpConfig {
        engine_mode,
        sync_sgf_path: sync_path,
        rng_seed: Some(42),
        ..McpConfig::default()
    };
    let session = McpGameSession::new(cfg).expect("session");
    McpServer::new(session)
}

fn rpc(server: &mut McpServer, req: Value) -> Value {
    let line = serde_json::to_string(&req).unwrap();
    let resp = server.handle_line(&line).expect("response expected");
    serde_json::to_value(resp).unwrap()
}

fn call_tool(server: &mut McpServer, id: u64, name: &str, args: Value) -> Value {
    let resp = rpc(
        server,
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": { "name": name, "arguments": args }
        }),
    );
    assert!(
        resp.get("error").is_none(),
        "unexpected rpc error on {name}: {resp}"
    );
    resp["result"].clone()
}

#[test]
fn stdio_handshake_tools_and_resources_catalog() {
    let mut server = make_server(EngineMode::Mock, None);
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"0.1"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":4,"method":"resources/list"}"#,
        "\n"
    );
    let mut out = Vec::new();
    server
        .run_stdio(Cursor::new(input.as_bytes()), &mut out)
        .expect("run_stdio");
    let lines: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    // Notification produces NO response -> 4 responses total.
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[0]["id"], 1);
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "lanke-mcp");
    assert_eq!(lines[1]["id"], 2);
    let tools = lines[2]["result"]["tools"].as_array().unwrap();
    // 14 original + 9 Wave A coach/records + 6 Wave B/Batch 3 learning + 2 Wave C rating/OGS read-only tools.
    assert_eq!(tools.len(), if cfg!(feature = "ogs") { 31 } else { 30 });
    for t in tools {
        assert!(t["name"].is_string());
        assert!(t["inputSchema"].is_object());
    }
    let resources = lines[3]["result"]["resources"].as_array().unwrap();
    // 4 original + 3 Wave A + 2 Wave B resources.
    assert_eq!(resources.len(), 10);
}

#[test]
fn play_capture_ko_undo_redo_navigate_and_resign() {
    let mut server = make_server(EngineMode::None, None);

    // 9x9 game
    let r = call_tool(
        &mut server,
        1,
        "new_game",
        json!({ "board_size": 9, "komi": 6.5, "ruleset": "japanese" }),
    );
    assert_eq!(r["isError"], false);
    assert_eq!(r["structuredContent"]["board_size"]["x"], 9);

    // Build a classic corner capture on A1: B at A1, W surrounds B1 & A2.
    for mv in ["A1", "B1", "E5", "A2"] {
        let res = call_tool(&mut server, 2, "play_move", json!({ "move": mv }));
        assert_eq!(res["isError"], false, "move {mv} failed: {res}");
    }
    let board = call_tool(&mut server, 3, "get_board", json!({}));
    assert_eq!(board["structuredContent"]["prisoners"]["B"], 1);
    assert!(
        board["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Captures: B=1 W=0")
    );

    // Playing on occupied intersection returns tool error cleanly.
    let occ = call_tool(&mut server, 4, "play_move", json!({ "move": "B1" }));
    assert_eq!(occ["isError"], true);

    // Undo 2 moves, then redo 1 move.
    let u = call_tool(&mut server, 5, "undo", json!({ "steps": 2 }));
    assert_eq!(u["structuredContent"]["move_number"], 2);
    let rd = call_tool(&mut server, 6, "redo", json!({ "steps": 1 }));
    assert_eq!(rd["structuredContent"]["move_number"], 3);

    // Create a sibling variation and switch between branches with navigate.
    let v = call_tool(&mut server, 7, "play_move", json!({ "move": "D4" }));
    assert_eq!(v["isError"], false);
    let sw = call_tool(&mut server, 8, "navigate", json!({ "branch_delta": 1 }));
    assert_eq!(sw["structuredContent"]["last_move"]["move"], "A2");

    // Navigate root / end / move number.
    let root = call_tool(&mut server, 9, "navigate", json!({ "target": "root" }));
    assert_eq!(root["structuredContent"]["move_number"], 0);
    let end = call_tool(&mut server, 10, "navigate", json!({ "target": "end" }));
    assert_eq!(end["structuredContent"]["move_number"], 4);

    // Resign
    let res = call_tool(&mut server, 11, "resign", json!({ "player": "B" }));
    assert_eq!(res["structuredContent"]["end_result"], "W+R");
}

#[test]
fn mock_engine_analysis_ai_strategies_auto_reply_and_report() {
    let mut server = make_server(EngineMode::Mock, None);

    // Start 9x9 game with White as LanKe calibrated rank bot (5k).
    let ng = call_tool(
        &mut server,
        1,
        "new_game",
        json!({ "board_size": 9, "komi": 6.5, "white_ai": "ai:p:rank" }),
    );
    assert_eq!(ng["isError"], false);

    // List all 17 strategies.
    let strats = call_tool(&mut server, 2, "list_ai_strategies", json!({}));
    assert_eq!(strats["isError"], false);
    assert_eq!(
        strats["structuredContent"]["strategies"]
            .as_array()
            .unwrap()
            .len(),
        17
    );

    // Play Black move with auto_reply_ai = true -> White AI replies automatically!
    let p = call_tool(
        &mut server,
        3,
        "play_move",
        json!({ "move": "E5", "auto_reply_ai": true }),
    );
    assert_eq!(p["isError"], false, "{p}");
    assert_eq!(p["structuredContent"]["move_number"], 2);
    assert_eq!(p["structuredContent"]["ai_reply"]["player"], "W");
    assert_eq!(p["structuredContent"]["ai_reply"]["strategy"], "ai:p:rank");

    // Analyze current position.
    let an = call_tool(
        &mut server,
        4,
        "analyze_position",
        json!({ "visits": 40, "include_ownership": true, "include_policy": true }),
    );
    assert_eq!(an["isError"], false, "{an}");
    assert!(
        !an["structuredContent"]["candidates"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        an["structuredContent"]["ownership"]
            .as_array()
            .unwrap()
            .len(),
        81
    );

    // Ask several distinct LanKe strategies to play moves (Default, ScoreLoss, Human).
    for (idx, strat) in ["ai:default", "ai:scoreloss", "ai:human"]
        .iter()
        .enumerate()
    {
        let ai = call_tool(
            &mut server,
            10 + idx as u64,
            "ai_move",
            json!({ "strategy": strat, "visits": 20, "play": true }),
        );
        assert_eq!(ai["isError"], false, "strategy {strat} failed: {ai}");
        assert_eq!(ai["structuredContent"]["ai_decision"]["strategy"], *strat);
    }
    assert_eq!(
        call_tool(&mut server, 20, "get_board", json!({}))["structuredContent"]["move_number"],
        5
    );

    // Analyze each node on mainline so game_report has non-zero move counts.
    for mv_i in 0..=5 {
        let _ = call_tool(&mut server, 30 + mv_i, "navigate", json!({ "move": mv_i }));
        let _ = call_tool(
            &mut server,
            40 + mv_i,
            "analyze_position",
            json!({ "visits": 20 }),
        );
    }
    let rep = call_tool(&mut server, 50, "game_report", json!({ "phase": "all" }));
    assert_eq!(rep["isError"], false, "{rep}");
    assert_eq!(rep["structuredContent"]["black"]["num_moves"], 3);
    assert_eq!(rep["structuredContent"]["white"]["num_moves"], 2);
}

#[test]
fn sgf_roundtrip_tsumego_resources_and_sync_file() {
    let tmp_dir = std::env::temp_dir().join(format!("kata_mcp_test_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp_dir);
    let sync_path = tmp_dir.join("live_sync.sgf");
    let export_path = tmp_dir.join("exported.sgf");

    let mut server = make_server(EngineMode::Mock, Some(sync_path.clone()));
    let _ = call_tool(&mut server, 1, "new_game", json!({ "board_size": 19 }));
    let _ = call_tool(&mut server, 2, "play_move", json!({ "move": "Q16" }));
    let _ = call_tool(&mut server, 3, "play_move", json!({ "move": "D4" }));
    let _ = call_tool(&mut server, 4, "play_move", json!({ "move": "Q4" }));
    let _ = call_tool(&mut server, 5, "analyze_position", json!({ "visits": 25 }));

    // Verify atomic --sync-sgf file was written and parses cleanly.
    let synced_sgf = std::fs::read_to_string(&sync_path).expect("sync file written");
    assert!(synced_sgf.contains("B[pd]"));

    // Export with KT analysis and reload into a second game slot.
    let exp = call_tool(
        &mut server,
        6,
        "export_sgf",
        json!({
            "save_analysis": true,
            "save_marks": true,
            "output_path": export_path.to_string_lossy()
        }),
    );
    assert_eq!(exp["isError"], false, "{exp}");
    assert!(export_path.is_file());

    let loaded = call_tool(
        &mut server,
        7,
        "load_sgf",
        json!({ "game_id": "review", "path": export_path.to_string_lossy(), "rewind": false }),
    );
    assert_eq!(loaded["isError"], false, "{loaded}");
    assert_eq!(loaded["structuredContent"]["game_id"], "review");
    assert_eq!(loaded["structuredContent"]["move_number"], 3);
    assert_eq!(loaded["structuredContent"]["analysis"]["completed"], true);

    // Tsumego frame generation on corner stones.
    let _ = call_tool(&mut server, 8, "new_game", json!({ "board_size": 19 }));
    for mv in ["Q16", "R16", "Q17", "R17", "P16"] {
        let _ = call_tool(&mut server, 9, "play_move", json!({ "move": mv }));
    }
    let tf = call_tool(
        &mut server,
        10,
        "tsumego_frame",
        json!({ "ko": false, "margin": 2, "apply": true }),
    );
    assert_eq!(tf["isError"], false, "{tf}");
    assert!(tf["structuredContent"]["placement_count"].as_u64().unwrap() > 10);

    // Read all 4 MCP resources.
    for uri in [
        "kata://game/board",
        "kata://game/status",
        "kata://game/sgf",
        "kata://ai/strategies",
    ] {
        let res = rpc(
            &mut server,
            json!({
                "jsonrpc": "2.0",
                "id": 100,
                "method": "resources/read",
                "params": { "uri": uri }
            }),
        );
        assert!(res.get("error").is_none(), "resource {uri} failed: {res}");
        assert!(
            !res["result"]["contents"][0]["text"]
                .as_str()
                .unwrap()
                .is_empty()
        );
    }

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn json_rpc_error_codes_and_offline_engine_guard() {
    let mut server = make_server(EngineMode::None, None);

    // Parse error (-32700)
    let bad = server.handle_line("{not valid json").unwrap();
    assert_eq!(bad.error.unwrap().code, ERR_PARSE);

    // Invalid jsonrpc version (-32600)
    let bad_ver = rpc(
        &mut server,
        json!({ "jsonrpc": "1.0", "id": 1, "method": "ping" }),
    );
    assert_eq!(bad_ver["error"]["code"], ERR_INVALID_REQUEST);

    // Method not found (-32601)
    let bad_method = rpc(
        &mut server,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "does/not/exist" }),
    );
    assert_eq!(bad_method["error"]["code"], ERR_METHOD_NOT_FOUND);

    // Unknown tool (-32602)
    let bad_tool = rpc(
        &mut server,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "nonexistent_tool", "arguments": {} }
        }),
    );
    assert_eq!(bad_tool["error"]["code"], ERR_INVALID_PARAMS);

    // Calling analyze_position with no engine attached returns clear tool error (isError: true).
    let no_eng = call_tool(&mut server, 4, "analyze_position", json!({}));
    assert_eq!(no_eng["isError"], true);
    assert!(
        no_eng["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("no KataGo engine configured")
    );
}
