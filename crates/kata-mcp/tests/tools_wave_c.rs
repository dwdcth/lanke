//! Wave C integration tests: `player_skill_radar`, `kata://profile/rating`,
//! read-only `ogs_fetch_game` via loopback mock server, and schema invariant
//! asserting zero OGS move-playing tools exist.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use kata_core::PlayerProfile;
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
        "kata_rs_mcp_wave_c_{tag}_{}_{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn payload(resp: &Value) -> Value {
    if let Some(sc) = resp.get("structuredContent") {
        return sc.clone();
    }
    serde_json::from_str(resp["content"][1]["text"].as_str().unwrap()).unwrap()
}

#[test]
fn wave_c_exposes_rating_radar_and_forbids_ogs_move_tools() {
    let tools = list_tools();
    let names: Vec<&str> = tools.iter().map(|t| t.name).collect();
    assert!(names.contains(&"player_skill_radar"));
    if cfg!(feature = "ogs") {
        assert!(names.contains(&"ogs_fetch_game"));
    }
    // Security invariant: never expose OGS live move-playing / submit tools.
    for forbidden in names.iter().filter(|n| n.starts_with("ogs_")) {
        assert_eq!(*forbidden, "ogs_fetch_game", "forbidden OGS tool: {forbidden}");
    }
    let res = list_resources();
    assert!(res.iter().any(|r| r.uri == "kata://profile/rating"));
}

#[test]
fn player_skill_radar_and_rating_resource_read_isolated_profile() {
    let root = temp_dir("radar");
    let profile_path = root.join("profile.json");
    let mut profile = PlayerProfile {
        player_name: "测试棋手".into(),
        ..PlayerProfile::default()
    };
    profile.record_rated_game(1, "AI".into(), 1600.0, 100.0, 1.0, 0, "chinese".into(), Some("handicap_ladder".into()), None);
    profile.save_atomic(&profile_path).unwrap();

    let cfg = McpConfig {
        engine_mode: EngineMode::Mock,
        records_root: Some(root.join("records")),
        dojo_root: Some(root.join("dojo")),
        profile_path: Some(profile_path),
        ..McpConfig::default()
    };
    let mut session = McpGameSession::new(cfg).unwrap();
    let _ = call_tool(&mut session, "new_game", &json!({ "board_size": 9 })).unwrap();
    let _ = call_tool(&mut session, "play_move", &json!({ "move": "E5" })).unwrap();
    let _ = call_tool(&mut session, "analyze_position", &json!({ "visits": 20 })).unwrap();

    let resp = call_tool(&mut session, "player_skill_radar", &json!({})).unwrap();
    assert_eq!(resp["isError"], false, "{resp}");
    let p = payload(&resp);
    assert_eq!(p["player_name"], "测试棋手");
    assert_eq!(p["games_played"], 1);
    assert!(p["glicko"]["rating"].as_f64().unwrap() > 1500.0);
    assert!(p["current_game_radar"]["black"]["opening"].is_number());

    let r = read_resource(&session, "kata://profile/rating").unwrap();
    let body: Value = serde_json::from_str(r["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["record"]["wins"], 1);
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(feature = "ogs")]
#[test]
fn ogs_fetch_game_reads_loopback_spectator_sgf_read_only() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::thread;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        let replies = [
            (
                "application/json",
                r#"{"id":99,"name":"Mock Spectator","width":9,"height":9,"rules":"chinese","komi":"7.5","players":{"black":{"username":"B"},"white":{"username":"W"}},"ended":true}"#,
            ),
            (
                "application/x-go-sgf",
                "(;GM[1]FF[4]SZ[9]RU[chinese]KM[7.5];B[ee];W[ce])",
            ),
        ];
        for (ctype, body) in replies {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 {
                if line.trim().is_empty() {
                    break;
                }
                line.clear();
            }
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });

    let root = temp_dir("ogs");
    let mut cfg = McpConfig {
        engine_mode: EngineMode::None,
        records_root: Some(root.join("records")),
        dojo_root: Some(root.join("dojo")),
        profile_path: Some(root.join("profile.json")),
        ..McpConfig::default()
    };
    cfg.config.ogs.base_url = format!("http://{addr}");
    let mut session = McpGameSession::new(cfg).unwrap();

    let resp = call_tool(
        &mut session,
        "ogs_fetch_game",
        &json!({ "game_id": 99, "load_into_session": true }),
    )
    .unwrap();
    assert_eq!(resp["isError"], false, "{resp}");
    let p = payload(&resp);
    assert_eq!(p["mode"], "read_only_spectator");
    assert_eq!(p["loaded"], true);
    assert_eq!(session.game(None).unwrap().tree.node(session.game(None).unwrap().current).depth, 0);
    let _ = std::fs::remove_dir_all(&root);
}
