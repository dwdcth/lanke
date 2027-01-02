use kata_core::{BoardSize, Color, DojoProblem, DojoTopic, Move, SrsCard};
use kata_mcp::tools::{call_tool, list_tools};
use kata_mcp::{EngineMode, McpConfig, McpGameSession};
use serde_json::json;

use std::ops::Deref;
use std::path::{Path, PathBuf};

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let d = std::env::temp_dir().join(format!("lanke_mcp_b3_{tag}_{}_{nanos}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }
}

impl AsRef<Path> for TempDirGuard {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Deref for TempDirGuard {
    type Target = Path;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_dir(tag: &str) -> TempDirGuard {
    TempDirGuard::new(tag)
}

fn new_session(dir: &std::path::Path) -> McpGameSession {
    McpGameSession::new(McpConfig {
        engine_mode: EngineMode::None,
        records_root: Some(dir.join("records")),
        dojo_root: Some(dir.join("dojo")),
        ..McpConfig::default()
    })
    .unwrap()
}

#[test]
fn dojo_load_and_submit_move_and_no_dup_content() {
    let dir = temp_dir("dojo");
    let mut session = new_session(&dir);
    let names: Vec<&str> = list_tools().iter().map(|t| t.name).collect();
    assert!(names.contains(&"dojo_load_problem"));
    assert!(names.contains(&"dojo_submit_move"));

    let prob = DojoProblem {
        id: "b3-test-1".into(),
        title: "Corner Test".into(),
        topic: DojoTopic::LifeDeath,
        rank_label: "5K".into(),
        board_size: BoardSize::square(9),
        first_player: Color::Black,
        komi: 6.5,
        roi: Some((0, 4, 0, 4)),
        setup_stones: vec![Move::from_gtp("C3", Color::White).unwrap()],
        solution_tree_sgf: "(;GM[1]FF[4]SZ[9];B[bd]C[正解];W[bc]C[失败])".into(),
        source_note: "test".into(),
        source_game_gen: None,
        lesson_brief: None,
        srs: SrsCard::default(),
    };
    session.dojo.save(&prob).unwrap();

    let load_res = call_tool(&mut session, "dojo_load_problem", &json!({ "problem_id": "b3-test-1" })).unwrap();
    assert_eq!(load_res["isError"], false);
    assert_eq!(load_res["content"].as_array().unwrap().len(), 1, "no duplicate JSON in content[1]");
    assert_eq!(load_res["structuredContent"]["problem_id"], "b3-test-1");

    // Wrong move outside tree fails cleanly when no engine is attached.
    let sub_bad = call_tool(&mut session, "dojo_submit_move", &json!({ "coord": "E5" })).unwrap();
    assert_eq!(sub_bad["isError"], false);
    assert_eq!(sub_bad["structuredContent"]["status"], "failed");

    // Reload and play solution move B4 (= SGF bd on 9x9: col b=1, row d=3 from top => y=5 -> B6).
    let _ = call_tool(&mut session, "dojo_load_problem", &json!({ "problem_id": "b3-test-1" })).unwrap();
    let sol_gtp = Move::play(Color::Black, 1, 5).to_gtp();
    let sub_ok = call_tool(&mut session, "dojo_submit_move", &json!({ "coord": sol_gtp })).unwrap();
    assert_eq!(sub_ok["isError"], false);
    assert_eq!(sub_ok["structuredContent"]["status"], "solved");

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn records_open_rejects_symlink_escape() {
    let dir = temp_dir("sym");
    let rec_dir = dir.join("records");
    std::fs::create_dir_all(&rec_dir).unwrap();
    let outside = dir.join("secret.sgf");
    std::fs::write(&outside, "(;GM[1]FF[4]SZ[9];B[cc])").unwrap();
    std::os::unix::fs::symlink(&outside, rec_dir.join("escape.sgf")).unwrap();

    let mut session = new_session(&dir);
    let res = call_tool(&mut session, "records_open", &json!({ "name": "escape.sgf" })).unwrap();
    assert_eq!(res["isError"], true);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn undo_delete_branch_preserves_trash_on_wrong_game_id() {
    let dir = temp_dir("undo_trash");
    let mut session = new_session(&dir);
    let _ = call_tool(&mut session, "new_game", &json!({ "game_id": "g1", "board_size": 9 })).unwrap();
    let _ = call_tool(&mut session, "play_move", &json!({ "game_id": "g1", "move": "E5" })).unwrap();
    let _ = call_tool(&mut session, "new_game", &json!({ "game_id": "g2", "board_size": 9 })).unwrap();
    let _ = call_tool(&mut session, "play_move", &json!({ "game_id": "g2", "move": "D4" })).unwrap();

    let del = call_tool(
        &mut session,
        "branch_action",
        &json!({ "game_id": "g1", "action": "delete_branch", "node_id": 1 }),
    )
    .unwrap();
    assert_eq!(del["isError"], false);
    assert!(session.last_trash.is_some());

    // Calling undo against the wrong game must fail AND keep `last_trash`.
    let bad_undo = call_tool(
        &mut session,
        "branch_action",
        &json!({ "game_id": "g2", "action": "undo_delete_branch" }),
    )
    .unwrap();
    assert_eq!(bad_undo["isError"], true);
    assert!(session.last_trash.is_some(), "wrong-game undo must not drop last_trash");

    // Calling undo against the right game now succeeds.
    let ok_undo = call_tool(
        &mut session,
        "branch_action",
        &json!({ "game_id": "g1", "action": "undo_delete_branch" }),
    )
    .unwrap();
    assert_eq!(ok_undo["isError"], false);
    assert!(session.last_trash.is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn game_report_includes_top3_and_hawk_eye_fields() {
    let dir = temp_dir("report");
    let mut session = new_session(&dir);
    let res = call_tool(&mut session, "game_report", &json!({})).unwrap();
    assert_eq!(res["isError"], false);
    let b = &res["structuredContent"]["black"];
    assert!(b.get("ai_top3_matches").is_some());
    assert!(b.get("hawk_eye_score").is_some());
}

#[test]
fn dojo_unreplied_failure_ends_session_and_multimove_tree_solves() {
    let dir = temp_dir("dojo_state");
    let mut session = new_session(&dir);

    // 1. Failure leaf with no reply ends the active dojo session so solver cannot play twice.
    let fail_prob = DojoProblem {
        id: "b3-fail-noreply".into(),
        title: "No Reply Fail".into(),
        topic: DojoTopic::LifeDeath,
        rank_label: "5K".into(),
        board_size: BoardSize::square(9),
        first_player: Color::Black,
        komi: 6.5,
        roi: Some((0, 3, 2, 6)),
        setup_stones: vec![Move::from_gtp("C3", Color::White).unwrap()],
        solution_tree_sgf: "(;GM[1]FF[4]SZ[9];B[bd]C[失败])".into(),
        source_note: "test".into(),
        source_game_gen: None,
        lesson_brief: None,
        srs: SrsCard::default(),
    };
    session.dojo.save(&fail_prob).unwrap();
    let _ = call_tool(&mut session, "dojo_load_problem", &json!({ "problem_id": "b3-fail-noreply" })).unwrap();
    let bad_gtp = Move::play(Color::Black, 1, 5).to_gtp();
    let r1 = call_tool(&mut session, "dojo_submit_move", &json!({ "coord": bad_gtp })).unwrap();
    assert_eq!(r1["isError"], false);
    assert_eq!(r1["structuredContent"]["status"], "failed");
    assert_eq!(r1["structuredContent"]["session_ended"], true);
    let r2 = call_tool(&mut session, "dojo_submit_move", &json!({ "coord": "E5" })).unwrap();
    assert_eq!(r2["isError"], true, "must refuse double-move after unreplied failure");

    // 2. Multi-move tree: Continue + auto-reply -> Solved, with asymmetric ROI.
    let multi_prob = DojoProblem {
        id: "b3-multimove".into(),
        title: "Multi Move".into(),
        topic: DojoTopic::Tesuji,
        rank_label: "3K".into(),
        board_size: BoardSize::square(9),
        first_player: Color::Black,
        komi: 0.0,
        roi: Some((0, 3, 2, 6)),
        setup_stones: vec![Move::from_gtp("C3", Color::White).unwrap()],
        solution_tree_sgf: "(;GM[1]FF[4]SZ[9];B[bd];W[bc];B[cd]C[正解])".into(),
        source_note: "test".into(),
        source_game_gen: None,
        lesson_brief: None,
        srs: SrsCard::default(),
    };
    session.dojo.save(&multi_prob).unwrap();
    let load_m = call_tool(&mut session, "dojo_load_problem", &json!({ "problem_id": "b3-multimove" })).unwrap();
    assert_eq!(load_m["structuredContent"]["roi"], json!([0, 3, 2, 6]));

    let m1 = Move::play(Color::Black, 1, 5).to_gtp(); // SGF bd on 9x9
    let s1 = call_tool(&mut session, "dojo_submit_move", &json!({ "coord": m1 })).unwrap();
    assert_eq!(s1["isError"], false);
    assert_eq!(s1["structuredContent"]["status"], "continue");
    assert_eq!(s1["structuredContent"]["session_ended"], false);
    assert!(s1["structuredContent"]["reply"].is_string());

    let m2 = Move::play(Color::Black, 2, 5).to_gtp(); // SGF cd on 9x9
    let s2 = call_tool(&mut session, "dojo_submit_move", &json!({ "coord": m2 })).unwrap();
    assert_eq!(s2["isError"], false);
    assert_eq!(s2["structuredContent"]["status"], "solved");
    assert_eq!(s2["structuredContent"]["session_ended"], true);
}
