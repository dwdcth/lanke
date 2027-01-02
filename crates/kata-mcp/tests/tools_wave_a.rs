//! Wave A integration tests: the 9 new tools (coach + records) and 3 new
//! resources, plus strict backward-compatibility assertions for the original
//! 14 tools / 4 resources. All filesystem work uses isolated temp dirs.

use std::path::PathBuf;

use kata_mcp::resources::{list_resources, read_resource};
use kata_mcp::tools::{call_tool, list_tools};
use kata_mcp::{EngineMode, McpConfig, McpGameSession};
use serde_json::{Value, json};

const LEGACY_TOOLS: &[&str] = &[
    "new_game",
    "get_board",
    "play_move",
    "ai_move",
    "analyze_position",
    "undo",
    "redo",
    "resign",
    "navigate",
    "load_sgf",
    "export_sgf",
    "game_report",
    "list_ai_strategies",
    "tsumego_frame",
];

const NEW_TOOLS: &[&str] = &[
    "explain_move",
    "explain_candidates",
    "game_annotations",
    "edit_comment",
    "diagnose_engine",
    "branch_action",
    "records_list",
    "records_open",
    "records_save",
];

const LEGACY_RESOURCES: &[&str] = &[
    "kata://game/board",
    "kata://game/status",
    "kata://game/sgf",
    "kata://ai/strategies",
];

const NEW_RESOURCES: &[&str] = &[
    "kata://game/coach_facts",
    "kata://game/comments",
    "kata://records/index",
];

fn make_session(engine_mode: EngineMode, records_root: Option<PathBuf>) -> McpGameSession {
    let cfg = McpConfig {
        engine_mode,
        records_root,
        rng_seed: Some(42),
        ..McpConfig::default()
    };
    McpGameSession::new(cfg).expect("session")
}

fn temp_root(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("kata-mcp-wave-a-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("temp records root");
    root
}

fn call(session: &mut McpGameSession, name: &str, args: Value) -> Value {
    call_tool(session, name, &args).expect("tool dispatch never hard-fails")
}

fn payload(result: &Value) -> &Value {
    &result["structuredContent"]
}

#[test]
fn catalog_is_23_tools_and_7_resources_with_full_backcompat() {
    let tools = list_tools();
    let names: Vec<&str> = tools.iter().map(|t| t.name).collect();
    assert_eq!(
        names.len(),
        if cfg!(feature = "ogs") { 31 } else { 30 },
        "expected 14 legacy + 9 Wave A + 6 Wave B/Batch 3 + Wave C tools"
    );
    for legacy in LEGACY_TOOLS {
        assert!(names.contains(legacy), "legacy tool {legacy} missing");
    }
    for new in NEW_TOOLS {
        assert!(names.contains(new), "new tool {new} missing");
    }
    for t in &tools {
        assert!(t.input_schema.is_object(), "schema missing for {}", t.name);
    }

    let resources = list_resources();
    let uris: Vec<&str> = resources.iter().map(|r| r.uri).collect();
    assert_eq!(uris.len(), 10, "expected 4 legacy + 3 Wave A + 2 Wave B + 1 Wave C resources");
    for legacy in LEGACY_RESOURCES {
        assert!(uris.contains(legacy), "legacy resource {legacy} missing");
    }
    for new in NEW_RESOURCES {
        assert!(uris.contains(new), "new resource {new} missing");
    }
}

#[test]
fn explain_move_offline_fact_pack_on_empty_board_star_point() {
    let mut session = make_session(EngineMode::None, None);
    let ng = call(&mut session, "new_game", json!({ "board_size": 19 }));
    assert_eq!(ng["isError"], false, "{ng}");
    let play = call(&mut session, "play_move", json!({ "move": "D4" }));
    assert_eq!(play["isError"], false, "{play}");

    let r = call(&mut session, "explain_move", json!({ "node_id": 1 }));
    assert_eq!(r["isError"], false, "{r}");
    let p = payload(&r);
    assert_eq!(p["move"], "D4");
    assert_eq!(p["facts"]["position_kind"], "Star");
    assert_eq!(p["facts"]["touch_facts"]["own_adjacent"], 0);
    assert_eq!(p["facts"]["touch_facts"]["enemy_adjacent"], 0);
    assert_eq!(p["facts"]["is_empty_corner"], true);
    assert_eq!(p["has_analysis"], false);
    assert_eq!(p["grade"]["code"], "ok");
    assert_eq!(p["grade"]["label_zh"], "可行");
    assert_eq!(p["best_move"], Value::Null);

    // 中文事实不得出现接触类着法字样：掩掉「未碰未挨」的否定表述与
    // 「判断」这个普通词（断为常用字），与 kata-ai coach 测试同一手法。
    let prompt = p["offline_prompt"]["user"].as_str().expect("user prompt");
    assert!(prompt.contains("星位"), "prompt={prompt}");
    assert!(prompt.contains("空角"), "prompt={prompt}");
    let masked = prompt.replace("未碰未挨", "").replace("判断", "");
    for banned in ["碰", "靠", "挡", "断", "扳"] {
        assert!(
            !masked.contains(banned),
            "banned {banned} in prompt: {prompt}"
        );
    }
    assert!(!prompt.contains("PV"));

    // 根节点与默认当前节点之外的错误分支
    let root = call(&mut session, "explain_move", json!({ "node_id": 0 }));
    assert_eq!(root["isError"], true, "{root}");
    // 默认对当前节点（这里是落子后的 D4 节点）讲解
    let cur = call(&mut session, "explain_move", json!({}));
    assert_eq!(cur["isError"], false, "{cur}");
    assert_eq!(payload(&cur)["node_id"], 1);
}

#[test]
fn explain_move_pass_move_is_rejected_with_reason() {
    let mut session = make_session(EngineMode::None, None);
    let _ = call(&mut session, "new_game", json!({ "board_size": 9 }));
    let pass = call(&mut session, "play_move", json!({ "move": "pass" }));
    assert_eq!(pass["isError"], false, "{pass}");
    let r = call(&mut session, "explain_move", json!({ "node_id": 1 }));
    assert_eq!(r["isError"], true, "{r}");
    let text = r["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("停一手"), "text={text}");
}

#[test]
fn game_annotations_radar_and_turning_points_with_mock_engine() {
    let mut session = make_session(EngineMode::Mock, None);
    let _ = call(
        &mut session,
        "new_game",
        json!({ "board_size": 9, "komi": 6.5 }),
    );
    for mv in ["E5", "C3", "G7", "D4"] {
        let play = call(&mut session, "play_move", json!({ "move": mv }));
        assert_eq!(play["isError"], false, "{play}");
    }
    // Analyze every mainline node so annotations and radar have real data.
    for depth in 0..=4u64 {
        let _ = call(&mut session, "navigate", json!({ "move": depth }));
        let an = call(&mut session, "analyze_position", json!({ "visits": 20 }));
        assert_eq!(an["isError"], false, "{an}");
    }
    let r = call(&mut session, "game_annotations", json!({}));
    assert_eq!(r["isError"], false, "{r}");
    let p = payload(&r);
    let annotations = p["annotations"].as_array().expect("annotations");
    assert!(!annotations.is_empty(), "analyzed moves must be annotated");
    for a in annotations {
        assert!(a["node_id"].is_u64());
        assert!(a["symbol"].is_string());
        assert!(a["label_zh"].is_string());
    }
    assert!(p["turning_points"].is_array());
    assert!(p["thresholds"]["blunder_points_lost"].is_number());
    for side in ["black", "white"] {
        let radar = &p["radar"][side];
        assert!(radar["estimated_rank_label"].is_string());
        for dim in ["opening", "fighting", "whole_board", "endgame", "stability"] {
            let v = radar[dim].as_f64().expect(dim);
            assert!((0.0..=100.0).contains(&v), "{side}.{dim} out of range: {v}");
        }
    }
}

#[test]
fn explain_candidates_needs_analysis_then_lists_facts() {
    let mut session = make_session(EngineMode::Mock, None);
    let _ = call(&mut session, "new_game", json!({ "board_size": 9 }));
    let _ = call(&mut session, "play_move", json!({ "move": "E5" }));
    // No analysis yet -> graceful empty list, not an error.
    let empty = call(&mut session, "explain_candidates", json!({}));
    assert_eq!(empty["isError"], false, "{empty}");
    assert_eq!(payload(&empty)["candidates"].as_array().unwrap().len(), 0);

    let _ = call(&mut session, "analyze_position", json!({ "visits": 20 }));
    let r = call(&mut session, "explain_candidates", json!({ "top_n": 3 }));
    assert_eq!(r["isError"], false, "{r}");
    let p = payload(&r);
    let cands = p["candidates"].as_array().expect("candidates");
    assert!(!cands.is_empty());
    assert!(cands.len() <= 3, "top_n clamps the list");
    for c in cands {
        assert!(c["move"].is_string());
        assert!(c["pv"].is_array());
        assert!(c["facts"]["position_kind"].is_string());
    }
    let summary = r["content"][0]["text"].as_str().unwrap();
    assert!(summary.contains("变化图"), "summary={summary}");
    assert!(!summary.contains("PV"));
}

#[test]
fn diagnose_engine_reports_gpus_and_config_without_probe() {
    // Config::default() leaves engine.katago empty -> the probe branch is
    // skipped; only parameter validation and read-only GPU enumeration run.
    let mut session = make_session(EngineMode::None, None);
    let r = call(&mut session, "diagnose_engine", json!({}));
    assert_eq!(r["isError"], false, "{r}");
    let p = payload(&r);
    assert!(p["gpus"].is_array());
    assert_eq!(p["katago_backend_probe"]["probed"], false);
    assert_eq!(p["katago_backend_probe"]["katago"], "");
    assert!(p["engine"]["max_visits"].is_u64());
    assert_eq!(p["engine"]["engine_attached"], false);

    let off = call(
        &mut session,
        "diagnose_engine",
        json!({ "run_probes": false }),
    );
    assert_eq!(off["isError"], false, "{off}");
    assert_eq!(payload(&off)["katago_backend_probe"]["run_probes"], false);
}

#[test]
fn records_reject_path_traversal_on_open_and_save() {
    let root = temp_root("traversal");
    let mut session = make_session(EngineMode::None, Some(root.clone()));
    let _ = call(&mut session, "new_game", json!({ "board_size": 9 }));
    let _ = call(&mut session, "play_move", json!({ "move": "E5" }));

    for bad in ["../evil.sgf", "a/b.sgf", ".."] {
        let open = call(&mut session, "records_open", json!({ "name": bad }));
        assert_eq!(open["isError"], true, "{bad} must be rejected: {open}");
    }
    let save = call(&mut session, "records_save", json!({ "name": "../x.sgf" }));
    assert_eq!(save["isError"], true, "{save}");
    // nothing escaped the library root
    assert!(!root.join("..").join("evil.sgf").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn records_save_list_open_roundtrip() {
    let root = temp_root("roundtrip");
    let mut session = make_session(EngineMode::None, Some(root.clone()));
    let _ = call(&mut session, "new_game", json!({ "board_size": 9 }));
    for mv in ["E5", "C3", "G7"] {
        let play = call(&mut session, "play_move", json!({ "move": mv }));
        assert_eq!(play["isError"], false, "{play}");
    }
    let nodes_before = session.game(None).unwrap().tree.nodes.len();

    let save = call(
        &mut session,
        "records_save",
        json!({ "name": "wave-a.sgf" }),
    );
    assert_eq!(save["isError"], false, "{save}");
    assert_eq!(payload(&save)["bak_created"], false);
    assert!(root.join("wave-a.sgf").is_file());

    let list = call(&mut session, "records_list", json!({}));
    assert_eq!(list["isError"], false, "{list}");
    let records = payload(&list)["records"].as_array().unwrap().clone();
    assert_eq!(records.len(), 1, "temp library holds exactly one record");
    assert_eq!(records[0]["name"], "wave-a.sgf");

    // Overwrite the same name -> one-time .bak backup appears.
    let _ = call(&mut session, "play_move", json!({ "move": "B1" }));
    let save2 = call(
        &mut session,
        "records_save",
        json!({ "name": "wave-a.sgf" }),
    );
    assert_eq!(save2["isError"], false, "{save2}");
    assert_eq!(payload(&save2)["bak_created"], true);
    assert!(root.join("wave-a.sgf.bak").is_file());

    let open = call(
        &mut session,
        "records_open",
        json!({ "name": "wave-a.sgf" }),
    );
    assert_eq!(open["isError"], false, "{open}");
    let p = payload(&open);
    assert_eq!(p["game_id"], "record:wave-a.sgf");
    assert_eq!(p["entry"]["name"], "wave-a.sgf");
    assert_eq!(session.active_game_id, "record:wave-a.sgf");
    let opened_nodes = session
        .game(Some("record:wave-a.sgf"))
        .unwrap()
        .tree
        .nodes
        .len();
    assert_eq!(opened_nodes, nodes_before + 1, "4 moves played in total");
    // Opening advanced the new slot to the end of the mainline.
    assert_eq!(p["node_count"], (nodes_before + 1) as u64);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn branch_action_delete_undo_and_stale_trash_rejection() {
    let mut session = make_session(EngineMode::None, None);
    let _ = call(&mut session, "new_game", json!({ "board_size": 9 }));
    let e5 = call(&mut session, "play_move", json!({ "move": "E5" }));
    assert_eq!(e5["isError"], false, "{e5}");
    let _ = call(&mut session, "navigate", json!({ "target": "root" }));
    let d4 = call(&mut session, "play_move", json!({ "move": "D4" }));
    assert_eq!(d4["isError"], false, "{d4}");
    let nodes_before = session.game(None).unwrap().tree.nodes_in_tree().len();
    assert_eq!(nodes_before, 3, "root + two sibling branches");

    // delete_branch requires an explicit node_id
    let missing = call(
        &mut session,
        "branch_action",
        json!({ "action": "delete_branch" }),
    );
    assert_eq!(missing["isError"], true, "{missing}");

    // Delete the D4 branch (current node 2) and keep it undoable.
    let del = call(
        &mut session,
        "branch_action",
        json!({ "action": "delete_branch", "node_id": 2 }),
    );
    assert_eq!(del["isError"], false, "{del}");
    assert_eq!(payload(&del)["removed_nodes"], 1);
    assert!(session.last_trash.is_some());
    // delete_branch detaches the subtree; count nodes still attached to the root.
    assert_eq!(session.game(None).unwrap().tree.nodes_in_tree().len(), 2);

    // Immediately undo: tree returns to the pre-deletion state.
    let undo = call(
        &mut session,
        "branch_action",
        json!({ "action": "undo_delete_branch" }),
    );
    assert_eq!(undo["isError"], false, "{undo}");
    assert_eq!(payload(&undo)["restored_node_id"], 2);
    assert!(session.last_trash.is_none());
    assert_eq!(session.game(None).unwrap().tree.nodes_in_tree().len(), 3);

    // Stale trash: delete again, mutate the tree, then undo -> rejected.
    let del2 = call(
        &mut session,
        "branch_action",
        json!({ "action": "delete_branch", "node_id": 2 }),
    );
    assert_eq!(del2["isError"], false, "{del2}");
    let play = call(&mut session, "play_move", json!({ "move": "E5" }));
    assert_eq!(play["isError"], false, "{play}");
    let stale = call(
        &mut session,
        "branch_action",
        json!({ "action": "undo_delete_branch" }),
    );
    assert_eq!(
        stale["isError"], true,
        "tree_gen mismatch must reject: {stale}"
    );

    // The failed restore consumed the stale slot; undo again reports that
    // there is no recent deletion to restore.
    assert!(session.last_trash.is_none());
    let none = call(
        &mut session,
        "branch_action",
        json!({ "action": "undo_delete_branch" }),
    );
    assert_eq!(none["isError"], true, "{none}");
    let text = none["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("没有最近一次"), "text={text}");
}

#[test]
fn branch_action_draft_toggle_rolls_back_without_pollution() {
    let mut session = make_session(EngineMode::None, None);
    let _ = call(&mut session, "new_game", json!({ "board_size": 9 }));
    let _ = call(&mut session, "play_move", json!({ "move": "E5" }));
    let nodes_before = session.game(None).unwrap().tree.nodes_in_tree().len();
    let current_before = session.game(None).unwrap().current;

    let enter = call(
        &mut session,
        "branch_action",
        json!({ "action": "draft_toggle" }),
    );
    assert_eq!(enter["isError"], false, "{enter}");
    assert_eq!(payload(&enter)["in_draft"], true);
    assert!(session.game(None).unwrap().is_in_draft());

    for mv in ["C3", "G7", "D4"] {
        let play = call(&mut session, "play_move", json!({ "move": mv }));
        assert_eq!(play["isError"], false, "draft play {mv}: {play}");
    }
    assert_eq!(
        session.game(None).unwrap().tree.nodes_in_tree().len(),
        nodes_before + 3
    );

    let exit = call(
        &mut session,
        "branch_action",
        json!({ "action": "draft_toggle" }),
    );
    assert_eq!(exit["isError"], false, "{exit}");
    assert_eq!(payload(&exit)["in_draft"], false);
    assert!(!session.game(None).unwrap().is_in_draft());

    let game = session.game(None).unwrap();
    assert_eq!(
        game.tree.nodes_in_tree().len(),
        nodes_before,
        "draft moves must not pollute the real tree"
    );
    assert_eq!(game.current, current_before);
}

#[test]
fn edit_comment_roundtrip_through_comments_resource() {
    let mut session = make_session(EngineMode::None, None);
    let _ = call(&mut session, "new_game", json!({ "board_size": 9 }));
    let _ = call(&mut session, "play_move", json!({ "move": "E5" }));

    let set = call(
        &mut session,
        "edit_comment",
        json!({ "comment": "好手，先占中腹要点" }),
    );
    assert_eq!(set["isError"], false, "{set}");
    assert_eq!(payload(&set)["node_id"], 1);
    assert_eq!(payload(&set)["comment_length"], 9);

    // The C property is visible through the comments resource.
    let res = read_resource(&session, "kata://game/comments").expect("resource");
    let body: Value = serde_json::from_str(res["contents"][0]["text"].as_str().unwrap()).unwrap();
    let comments = body["comments"].as_array().unwrap().clone();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0]["node_id"], 1);
    assert_eq!(comments[0]["move"], "E5");
    assert_eq!(comments[0]["player"], "B");
    assert_eq!(comments[0]["move_number"], 1);
    assert_eq!(comments[0]["comment"], "好手，先占中腹要点");

    // board status note stays in sync with the comment
    let board = call(&mut session, "get_board", json!({}));
    assert_eq!(payload(&board)["note"], "好手，先占中腹要点");

    // Empty string clears the comment again.
    let clear = call(&mut session, "edit_comment", json!({ "comment": "" }));
    assert_eq!(clear["isError"], false, "{clear}");
    assert_eq!(payload(&clear)["cleared"], true);
    let res2 = read_resource(&session, "kata://game/comments").expect("resource");
    let body2: Value = serde_json::from_str(res2["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        body2["comments"].as_array().unwrap().len(),
        0,
        "cleared comment must disappear"
    );
}

#[test]
fn coach_facts_resource_matches_explain_move_payload() {
    // Isolated records root: the records-index resource must never touch the
    // user's real ~/.lanke library.
    let root = temp_root("coachres");
    let mut session = make_session(EngineMode::Mock, Some(root.clone()));
    let _ = call(&mut session, "new_game", json!({ "board_size": 9 }));
    let _ = call(&mut session, "play_move", json!({ "move": "C3" }));
    let _ = call(&mut session, "analyze_position", json!({ "visits": 20 }));

    let tool = call(&mut session, "explain_move", json!({ "node_id": 1 }));
    assert_eq!(tool["isError"], false, "{tool}");
    let res = read_resource(&session, "kata://game/coach_facts").expect("resource");
    assert_eq!(res["contents"][0]["mimeType"], "application/json");
    let body: Value = serde_json::from_str(res["contents"][0]["text"].as_str().unwrap()).unwrap();
    let p = payload(&tool);
    for key in ["node_id", "move", "facts", "grade", "has_analysis"] {
        assert_eq!(body[key], p[key], "resource/tool mismatch on {key}");
    }

    // records index resource reflects the (empty) temp library
    let idx = read_resource(&session, "kata://records/index").expect("records index");
    let body: Value = serde_json::from_str(idx["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["records"].as_array().unwrap().len(), 0);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn explain_move_winrate_drop_uses_black_perspective() {
    use kata_core::{AnalysisResponse, MoveInfo, RootInfo};
    let mut session = make_session(EngineMode::None, None);
    let _ = call(&mut session, "new_game", json!({ "board_size": 9 }));
    let _ = call(&mut session, "play_move", json!({ "move": "D4" })); // node 1 (Black)
    let _ = call(&mut session, "play_move", json!({ "move": "F4" })); // node 2 (White)

    let set_wr = |sess: &mut McpGameSession, nid: usize, score: f64, wr: f64| {
        let resp = AnalysisResponse {
            id: format!("wr-{nid}"),
            root_info: Some(RootInfo {
                current_player: "B".into(),
                score_lead: score,
                winrate: wr,
                visits: 100,
                ..RootInfo::default()
            }),
            move_infos: vec![MoveInfo {
                move_gtp: "C3".into(),
                order: 0,
                visits: 100,
                winrate: wr,
                score_lead: score,
                ..MoveInfo::default()
            }],
            ..AnalysisResponse::default()
        };
        sess.game_mut(None)
            .unwrap()
            .tree
            .set_analysis(kata_core::NodeId(nid), &resp, None, false, None, false);
    };

    // Black: 0.30 -> 0.15 => drop = +0.15 (blunder).
    set_wr(&mut session, 0, 0.0, 0.30);
    set_wr(&mut session, 1, 0.0, 0.15);
    // White: Black-perspective stays 0.15 -> 0.15 (steady) => drop = 0.0 (NOT blunder).
    set_wr(&mut session, 2, 0.0, 0.15);

    let r_b = call(&mut session, "explain_move", json!({ "node_id": 1 }));
    assert_eq!(r_b["isError"], false, "{r_b}");
    let p_b = payload(&r_b);
    let drop_b = p_b["winrate_drop"].as_f64().unwrap();
    assert!((drop_b - 0.15).abs() < 1e-9, "black drop={drop_b}");
    assert_eq!(p_b["grade"]["code"], "blunder");

    let r_w = call(&mut session, "explain_move", json!({ "node_id": 2 }));
    assert_eq!(r_w["isError"], false, "{r_w}");
    let p_w = payload(&r_w);
    let drop_w = p_w["winrate_drop"].as_f64().unwrap();
    assert!(drop_w.abs() < 1e-9, "white steady drop={drop_w}");
    assert_ne!(p_w["grade"]["code"], "blunder");
}
