//! Phase B unit tests (all temp-dir isolated, zero `~/.katrain` touches,
//! explicit nonexistent engine path).

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use kata_ai::DojoVerdict;
use kata_core::{
    AnalysisResponse, Color, Config, Coord, Move, MoveInfo, ReviewRating, RootInfo,
};

use crate::actions::UserAction;
use crate::controller::AppController;

fn isolated_controller() -> AppController {
    let mut cfg = Config::default();
    cfg.engine.katago = "/nonexistent/katago".into();
    cfg.engine.model = "/nonexistent/model.bin.gz".into();
    AppController::new(cfg)
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "kata_rs_phase_b_{tag}_{}_{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn fake_analysis(id: &str, best_gtp: &str, score: f64, wr: f64) -> AnalysisResponse {
    AnalysisResponse {
        id: id.into(),
        root_info: Some(RootInfo {
            current_player: "B".into(),
            score_lead: score,
            winrate: wr,
            visits: 150,
            ..RootInfo::default()
        }),
        move_infos: vec![
            MoveInfo {
                move_gtp: best_gtp.into(),
                order: 0,
                visits: 90,
                winrate: wr,
                score_lead: score,
                pv: vec![best_gtp.into(), "D4".into()],
                ..MoveInfo::default()
            },
            MoveInfo {
                move_gtp: "R4".into(),
                order: 1,
                visits: 40,
                winrate: wr - 0.02,
                score_lead: score - 0.5,
                ..MoveInfo::default()
            },
            MoveInfo {
                move_gtp: "C16".into(),
                order: 2,
                visits: 20,
                winrate: wr - 0.04,
                score_lead: score - 1.0,
                ..MoveInfo::default()
            },
        ],
        ..AnalysisResponse::default()
    }
}

#[test]
fn joseki_lookup_and_branch_play_update_board() {
    let mut ctrl = isolated_controller();
    let _ = ctrl
        .game
        .play(Move::play(Color::Black, 3, 3), true)
        .expect("SW star");
    ctrl.dispatch(UserAction::RefreshJoseki);
    assert!(!ctrl.joseki.matches.is_empty(), "expected SW joseki match");

    let target = ctrl.joseki.matches[0].branches[0]
        .board_coord
        .expect("branch coord");
    let depth_before = ctrl.game.tree.node(ctrl.game.current).depth;
    ctrl.dispatch(UserAction::PlayJosekiBranch(target));
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, depth_before + 1);
    assert_eq!(ctrl.game.board.at(target), Some(Color::White));
}

#[test]
fn joseki_drill_tracks_wrong_and_completes() {
    let mut ctrl = isolated_controller();
    // Put a stone on the real game first to verify Draft isolation restores it.
    let mid_coord = Coord::new(15, 15);
    let _ = ctrl
        .game
        .play(Move::play(Color::Black, mid_coord.x, mid_coord.y), true)
        .expect("real game move");
    let orig_depth = ctrl.game.tree.node(ctrl.game.current).depth;

    ctrl.dispatch(UserAction::StartJosekiDrill(Some("星位".into())));
    assert!(ctrl.joseki.drill.is_some());
    assert!(ctrl.game.is_in_draft(), "drill must isolate into draft mode");
    assert_eq!(ctrl.game.board.at(mid_coord), None, "drill starts on clean empty board");

    // Wrong move routed via PlayIntersection (board click choke point).
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(10, 10)));
    assert_eq!(ctrl.joseki.drill.as_ref().unwrap().mistakes, 1);
    assert!(ctrl.joseki.drill_feedback.contains("偏离定式"));

    // Drive drill all the way to Completed via PlayIntersection.
    let total = ctrl.joseki.drill.as_ref().unwrap().sequence.len();
    for _ in 0..total {
        let next = ctrl.joseki.drill.as_ref().unwrap().expected_next()[0].0;
        ctrl.dispatch(UserAction::PlayIntersection(next));
    }
    assert!(ctrl.joseki.drill.as_ref().unwrap().completed);
    assert!(ctrl.joseki.drill_feedback.contains("闯关完成"));

    ctrl.dispatch(UserAction::StopJosekiDrill);
    assert!(ctrl.joseki.drill.is_none());
    assert!(!ctrl.game.is_in_draft());
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, orig_depth);
    assert_eq!(ctrl.game.board.at(mid_coord), Some(Color::Black));
}

#[test]
fn dojo_off_tree_move_never_reads_main_game_analysis() {
    let dir = temp_dir("dojo_isolation");
    let mut ctrl = isolated_controller();
    ctrl.dojo.dir_override = Some(dir.clone());
    // Populate 19x19 main game with analyzed parent + child nodes.
    let n1 = ctrl
        .game
        .play(Move::play(Color::Black, 3, 3), true)
        .expect("n1");
    ctrl.game.tree.set_analysis(
        n1,
        &fake_analysis("main1", "Q16", 0.0, 0.50),
        None,
        false,
        None,
        false,
    );
    let n2 = ctrl
        .game
        .play(Move::play(Color::White, 15, 15), true)
        .expect("n2");
    ctrl.game.tree.set_analysis(
        n2,
        &fake_analysis("main2", "Q4", 0.0, 0.50),
        None,
        false,
        None,
        false,
    );

    ctrl.dispatch(UserAction::RefreshDojo);
    ctrl.dispatch(UserAction::OpenDojoProblem("builtin_ld_01_eye_point".into()));
    let off_tree = Coord::new(4, 4);
    ctrl.dispatch(UserAction::PlayDojoMove(off_tree));
    match &ctrl.dojo.last_verdict {
        Some(DojoVerdict::Failed { note_zh, .. }) => {
            assert!(
                note_zh.contains("超出预设正解分支"),
                "expected clean off-tree message, got {note_zh}"
            );
        }
        other => panic!("expected clean off-tree Failed verdict, got {other:?}"),
    }
    // Student's stone must appear on active_board for visual feedback.
    assert!(
        ctrl.dojo.active_board.as_ref().unwrap().at(off_tree).is_some(),
        "off-tree move should be placed on dojo active_board"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn jump_to_node_clears_hint_and_refreshes_joseki() {
    let mut ctrl = isolated_controller();
    let root = ctrl.game.tree.root;
    ctrl.game.tree.set_analysis(
        root,
        &fake_analysis("j1", "Q16", 0.5, 0.52),
        None,
        false,
        None,
        false,
    );
    ctrl.dispatch(UserAction::RequestProgressiveHint);
    assert_eq!(ctrl.hint.tier, 1);

    let n1 = ctrl
        .game
        .play(Move::play(Color::Black, 3, 3), true)
        .expect("sw star");
    ctrl.dispatch(UserAction::RefreshJoseki);
    assert!(!ctrl.joseki.matches.is_empty());

    ctrl.dispatch(UserAction::JumpToNode(root));
    assert_eq!(ctrl.hint.tier, 0);
    assert!(ctrl.joseki.matches.is_empty(), "empty root must clear joseki matches");

    ctrl.dispatch(UserAction::JumpToNode(n1));
    assert!(!ctrl.joseki.matches.is_empty(), "jumping to SW star must refresh joseki");
}

#[test]
fn progressive_hint_cycles_0_1_2_3_0_without_tier1_leak_and_clears_on_move() {
    let mut ctrl = isolated_controller();
    let root = ctrl.game.tree.root;
    ctrl.game.tree.set_analysis(
        root,
        &fake_analysis("h1", "Q16", 0.5, 0.52),
        None,
        false,
        None,
        false,
    );

    ctrl.dispatch(UserAction::RequestProgressiveHint);
    assert_eq!(ctrl.hint.tier, 1);
    assert!(ctrl.hint.focus_box.is_some());
    assert!(
        !ctrl
            .hint
            .message_zh
            .chars()
            .any(|c| c.is_ascii_alphanumeric()),
        "tier 1 leaked coord: {}",
        ctrl.hint.message_zh
    );

    ctrl.dispatch(UserAction::RequestProgressiveHint);
    assert_eq!(ctrl.hint.tier, 2);
    assert_eq!(ctrl.hint.candidates.len(), 3);

    ctrl.dispatch(UserAction::RequestProgressiveHint);
    assert_eq!(ctrl.hint.tier, 3);
    assert!(ctrl.hint.message_zh.contains("Q16"));

    ctrl.dispatch(UserAction::RequestProgressiveHint);
    assert_eq!(ctrl.hint.tier, 0);
    assert!(ctrl.hint.focus_box.is_none());

    // Auto-clear on move play.
    ctrl.dispatch(UserAction::RequestProgressiveHint);
    assert_eq!(ctrl.hint.tier, 1);
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
    assert_eq!(ctrl.hint.tier, 0);
}

#[test]
fn dojo_extract_solve_and_sm2_rating_persist_in_temp_dir() {
    let dir = temp_dir("dojo");
    let mut ctrl = isolated_controller();
    ctrl.dojo.dir_override = Some(dir.clone());

    ctrl.dispatch(UserAction::RefreshDojo);
    assert_eq!(ctrl.dojo.problems.len(), 40);

    // Solve builtin_ld_01_eye_point: answer is bi = (1, 0) on 9x9.
    ctrl.dispatch(UserAction::OpenDojoProblem("builtin_ld_01_eye_point".into()));
    ctrl.dispatch(UserAction::PlayDojoMove(Coord::new(1, 0)));
    assert!(matches!(
        ctrl.dojo.last_verdict,
        Some(DojoVerdict::Solved { .. })
    ));

    // Wrong move -> Failed.
    ctrl.dispatch(UserAction::ResetDojoProblem);
    ctrl.dispatch(UserAction::PlayDojoMove(Coord::new(0, 0)));
    assert!(matches!(
        ctrl.dojo.last_verdict,
        Some(DojoVerdict::Failed { .. })
    ));

    // Rate Easy -> persists SM-2 card and drops due_count.
    let due_before = ctrl.dojo.due_count;
    ctrl.dispatch(UserAction::RateDojoProblem(ReviewRating::Easy));
    assert_eq!(ctrl.dojo.due_count, due_before - 1);

    // Extract mistake from live game into Dojo.
    let m1 = ctrl
        .game
        .play(Move::play(Color::Black, 2, 2), true)
        .expect("m1");
    ctrl.game.tree.set_analysis(
        m1,
        &fake_analysis("ex", "G7", 0.0, 0.50),
        None,
        false,
        None,
        false,
    );
    let _m2 = ctrl
        .game
        .play(Move::play(Color::White, 1, 1), true)
        .expect("m2");
    ctrl.dispatch(UserAction::ExtractCurrentMistakeToDojo);
    assert_eq!(ctrl.dojo.problems.len(), 41);
    assert!(ctrl.dojo.active_problem.is_some());

    let _ = std::fs::remove_dir_all(&dir);
}
