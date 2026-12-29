//! Phase D unit tests (temp-dir isolated, zero `~/.katrain` touches):
//! 1. Full-game batch coach + dual Ask modals + `.coach.json` 8-move checkpoints
//! 2. Records directory migration (including `.review.json` / `.coach.json` sidecars) + movetree view fields
//! 3. Auto double-pass 2000v terminal scoring, stray-pass guard, inline player rename, OGS edit/load guards
//! 4. Dojo main-board projection + async off-tree KataGo ROI refutation on `active_tree`
//! 5. Joseki live AI health-check deltas (`opts.next_move`) + clear on board move
//! 6. Draft mode side-by-side comparison (`DraftComparisonView`)
//! 7. OGS in-memory OAuth2 token (redacted `Debug`, never persisted) + active games list + lock

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use kata_core::{
    AnalysisResponse, AppMode, Color, Config, Coord, Move, MoveInfo, NodeId, RecordLibrary,
    RootInfo, mainline_sig,
};
use kata_engine::mock::MockOutcome;
use kata_engine::{EngineEvent, MockEngine};

use crate::actions::UserAction;
use crate::controller::{AppController, BatchAskModalKind, OGS_LOCK_MESSAGE};
use crate::view_model::{BoardViewModel, DraftComparisonView, MoveTreeViewModel};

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
        "kata_rs_phase_d_{tag}_{}_{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn attach_analysis(ctrl: &mut AppController, node_id: kata_core::NodeId, score: f64, wr: f64) {
    let resp = AnalysisResponse {
        id: "seed".into(),
        root_info: Some(RootInfo {
            current_player: "B".into(),
            score_lead: score,
            winrate: wr,
            visits: 200,
            ..RootInfo::default()
        }),
        move_infos: vec![MoveInfo {
            move_gtp: "Q16".into(),
            visits: 150,
            winrate: wr,
            score_lead: score + 0.4,
            order: 0,
            ..MoveInfo::default()
        }],
        ..AnalysisResponse::default()
    };
    ctrl.game
        .tree
        .set_analysis(node_id, &resp, None, false, None, false);
}

#[test]
fn batch_coach_dual_ask_checkpoints_resume_and_ogs_block() {
    let dir = temp_dir("batch_coach");
    let mut ctrl = isolated_controller();
    ctrl.records.dir_override = Some(dir.clone());
    for i in 0..10u8 {
        let _ = ctrl.game.play(
            Move::play(
                if i % 2 == 0 {
                    Color::Black
                } else {
                    Color::White
                },
                3 + i,
                3 + (i % 5),
            ),
            true,
        );
    }
    ctrl.dispatch(UserAction::SaveCurrentToRecords(Some("batch_test.sgf".into())));

    // Missing analysis triggers AskReview modal.
    ctrl.dispatch(UserAction::RequestBatchCoach);
    assert_eq!(ctrl.coach.open_ask_modal, Some(BatchAskModalKind::Review));

    // Choosing offline-now runs all 10 moves synchronously and flushes `.coach.json`.
    ctrl.dispatch(UserAction::ConfirmBatchReviewChoice {
        run_review_first: false,
    });
    let batch = ctrl.coach.batch.as_ref().expect("batch state");
    assert_eq!(batch.completed, 10);
    assert_eq!(batch.total, 10);
    let sidecar = ctrl
        .records_library()
        .read_coach("batch_test.sgf")
        .unwrap()
        .expect("coach sidecar written");
    let entries = sidecar["entries"].as_object().unwrap();
    assert_eq!(entries.len(), 10);

    // Populate analyses on all nodes; stale prompt version triggers AskCoach restart modal.
    let all_nodes = ctrl.game.tree.nodes_in_tree();
    for nid in all_nodes {
        attach_analysis(&mut ctrl, nid, 0.5, 0.52);
    }
    let stale_json = serde_json::json!({
        "cv": 1,
        "sg": mainline_sig(&ctrl.game.tree),
        "entries": {}
    });
    ctrl.records_library()
        .save_coach("batch_test.sgf", &stale_json)
        .unwrap();
    ctrl.dispatch(UserAction::RequestBatchCoach);
    assert_eq!(ctrl.coach.open_ask_modal, Some(BatchAskModalKind::Coach));

    // Active OGS lock blocks batch coach completely.
    ctrl.dispatch(UserAction::EnterOgsActiveGame {
        game_id: 1,
        player_color: Color::Black,
        opponent_name: "Opp".into(),
    });
    ctrl.dispatch(UserAction::RequestBatchCoach);
    assert_eq!(ctrl.status_message, OGS_LOCK_MESSAGE);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn records_migration_moves_sidecars_and_movetree_reports_branch_counts() {
    let old_dir = temp_dir("rec_old");
    let new_dir = temp_dir("rec_new");
    let mut ctrl = isolated_controller();
    ctrl.records.dir_override = Some(old_dir.clone());
    let _ = ctrl.game.play(Move::play(Color::Black, 3, 3), true);
    let root_child = ctrl.game.current;
    let _ = ctrl.game.play(Move::play(Color::White, 15, 15), true);
    let _ = ctrl.game.set_current_node(root_child);
    let _ = ctrl.game.play(Move::play(Color::White, 3, 15), true);

    let tree_vm = MoveTreeViewModel::build(&ctrl);
    let branch_node = tree_vm.nodes.iter().find(|n| n.node == root_child).unwrap();
    assert_eq!(branch_node.child_count, 2);
    assert!(branch_node.is_on_current_path);

    ctrl.dispatch(UserAction::SaveCurrentToRecords(Some("mig.sgf".into())));
    let lib = RecordLibrary::new(old_dir.clone());
    lib.save_review("mig.sgf", &serde_json::json!({"ok": true}))
        .unwrap();
    lib.save_coach(
        "mig.sgf",
        &serde_json::json!({"cv": 10, "sg": "s", "entries": {}}),
    )
    .unwrap();

    ctrl.dispatch(UserAction::MigrateRecordsDir(new_dir.clone()));
    assert!(new_dir.join("mig.sgf").is_file());
    assert!(new_dir.join("mig.review.json").is_file());
    assert!(new_dir.join("mig.coach.json").is_file());
    assert!(!old_dir.join("mig.sgf").exists());
    assert_eq!(ctrl.config.records.dir, new_dir.to_string_lossy());

    let _ = std::fs::remove_dir_all(&old_dir);
    let _ = std::fs::remove_dir_all(&new_dir);
}

#[test]
fn double_pass_triggers_2000v_scoring_stray_pass_blocked_and_rename_player() {
    let mut ctrl = isolated_controller();
    let mock = Arc::new(MockEngine::new(Arc::new(|_| {})));
    ctrl.install_engine(mock.clone());
    ctrl.mode = AppMode::Play;

    // First pass plays and creates move 1.
    let _ = ctrl.game.play(Move::play(Color::Black, 3, 3), true);
    let move1 = ctrl.game.current;
    let _ = ctrl.game.play(Move::play(Color::White, 15, 15), true);
    // Viewing history in Play mode rejects stray Pass.
    let _ = ctrl.game.set_current_node(move1);
    ctrl.dispatch(UserAction::Pass);
    assert!(ctrl.status_message.contains("历史手数"));
    assert_eq!(ctrl.game.current, move1);

    // Move back to leaf and double-pass -> queues 2000v terminal score query.
    ctrl.game.redo(10);
    ctrl.dispatch(UserAction::Pass);
    ctrl.dispatch(UserAction::Pass);
    let recorded = mock.recorded_queries();
    assert!(
        recorded.iter().any(|q| q.opts.visits == Some(2000)),
        "expected 2000-visit double-pass scoring query"
    );

    // Inline player rename updates both player_info and root PB/PW.
    ctrl.dispatch(UserAction::RenamePlayer {
        color: Color::Black,
        name: "林海峰".into(),
    });
    assert_eq!(ctrl.game.player_info(Color::Black).name, "林海峰");
    assert_eq!(
        ctrl.game.tree.node(ctrl.game.tree.root).get_property("PB"),
        Some("林海峰")
    );

    // OGS lock blocks destructive game edits/replacements.
    ctrl.dispatch(UserAction::EnterOgsActiveGame {
        game_id: 55,
        player_color: Color::Black,
        opponent_name: "Human".into(),
    });
    let saved_root_pb = ctrl
        .game
        .tree
        .node(ctrl.game.tree.root)
        .get_property("PB")
        .map(str::to_owned);
    ctrl.dispatch(UserAction::EditGameRules {
        komi: 6.5,
        handicap: 0,
        ruleset: kata_core::Ruleset::Japanese,
        black_name: "Hacker".into(),
        white_name: "Bot".into(),
        clear_cache: false,
    });
    ctrl.dispatch(UserAction::ToggleInsertMode);
    ctrl.dispatch(UserAction::ApplyTsumegoFrame {
        ko: false,
        margin: 4,
    });
    assert_eq!(ctrl.status_message, OGS_LOCK_MESSAGE);
    assert_eq!(
        ctrl.game
            .tree
            .node(ctrl.game.tree.root)
            .get_property("PB")
            .map(str::to_owned),
        saved_root_pb
    );
}

#[test]
fn dojo_board_mode_projects_problem_and_runs_async_roi_refutation() {
    let dir = temp_dir("dojo_roi");
    let mut ctrl = isolated_controller();
    ctrl.dojo.dir_override = Some(dir.clone());
    // Seed a distinct stone on main game to prove main game is untouched.
    let _ = ctrl.game.play(Move::play(Color::Black, 9, 9), true);
    let main_moves = ctrl.game.tree.nodes.len();

    let (tx, rx) = std::sync::mpsc::channel();
    let mock = Arc::new(MockEngine::new(Arc::new(move |ev| {
        let _ = tx.send(ev);
    })));
    let counter = Arc::new(std::sync::Mutex::new(0usize));
    let counter_c = counter.clone();
    mock.set_handler(move |_q| {
        let mut g = counter_c.lock().unwrap();
        let idx = *g;
        *g += 1;
        let (score, wr, reply) = if idx == 0 {
            (2.0, 0.65, "D4")
        } else {
            (-10.0, 0.15, "C2")
        };
        MockOutcome::Analysis(
            Box::new(AnalysisResponse {
                id: format!("dojo-{idx}"),
                root_info: Some(RootInfo {
                    current_player: if idx == 0 { "B" } else { "W" }.into(),
                    score_lead: score,
                    winrate: wr,
                    visits: 150,
                    ..RootInfo::default()
                }),
                move_infos: vec![MoveInfo {
                    move_gtp: reply.into(),
                    visits: 120,
                    winrate: wr,
                    score_lead: score,
                    order: 0,
                    ..MoveInfo::default()
                }],
                ..AnalysisResponse::default()
            }),
            false,
        )
    });
    ctrl.install_engine(mock.clone());
    ctrl.dispatch(UserAction::SetDojoBoardMode(true));
    assert!(ctrl.dojo.board_mode);
    let prob = ctrl.dojo.active_problem.clone().expect("starter problem");

    // Main board projection shows Dojo board size & zero main-game ghosts/candidates.
    let vm = BoardViewModel::build(&ctrl);
    assert_eq!(vm.board_size, prob.board_size);
    assert!(vm.ghosts.is_empty());
    assert!(vm.candidates.is_empty());

    // Pick an empty off-tree coord far from the problem solution.
    let off_coord = (0..prob.board_size.x)
        .flat_map(|x| (0..prob.board_size.y).map(move |y| Coord::new(x, y)))
        .find(|&c| {
            ctrl.dojo
                .active_board
                .as_ref()
                .is_some_and(|b| b.at(c).is_none())
                && !ctrl
                    .dojo
                    .active_tree
                    .as_ref()
                    .unwrap()
                    .node(ctrl.dojo.active_node)
                    .children
                    .iter()
                    .any(|&cid| {
                        ctrl.dojo
                            .active_tree
                            .as_ref()
                            .unwrap()
                            .node(cid)
                            .primary_move()
                            .and_then(|m| m.coords)
                            == Some(c)
                    })
        })
        .expect("empty off-tree coord");

    ctrl.dispatch(UserAction::PlayIntersection(off_coord));
    assert!(ctrl.dojo.judging);
    assert_eq!(ctrl.game.tree.nodes.len(), main_moves, "main game must be untouched");

    // Deliver the two mock EngineEvents (`Before` + `After`).
    while let Ok(ev) = rx.try_recv() {
        ctrl.handle_engine_event(ev);
    }
    assert!(!ctrl.dojo.judging);
    assert!(
        matches!(
            ctrl.dojo.last_verdict,
            Some(kata_ai::DojoVerdict::Failed { .. })
        ),
        "got {:?}",
        ctrl.dojo.last_verdict
    );
    assert_eq!(ctrl.game.tree.nodes.len(), main_moves);
    assert!(
        !ctrl.game.tree.node(ctrl.game.current).analysis.exists(),
        "dojo responses must NEVER leak into main game node"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn joseki_live_ai_delta_dispatches_next_move_and_clears_on_move() {
    let mut ctrl = isolated_controller();
    let _ = ctrl.game.play(Move::play(Color::Black, 15, 15), true); // Q16
    let root_node = ctrl.game.current;
    attach_analysis(&mut ctrl, root_node, 0.5, 0.52);

    let (tx, rx) = std::sync::mpsc::channel();
    let mock = Arc::new(MockEngine::new(Arc::new(move |ev| {
        let _ = tx.send(ev);
    })));
    mock.set_handler(|_q| {
        MockOutcome::Analysis(
            Box::new(AnalysisResponse {
                id: "jos".into(),
                root_info: Some(RootInfo {
                    current_player: "W".into(),
                    score_lead: 1.7,
                    winrate: 0.45,
                    visits: 60,
                    ..RootInfo::default()
                }),
                ..AnalysisResponse::default()
            }),
            false,
        )
    });
    ctrl.install_engine(mock.clone());
    ctrl.dispatch(UserAction::RefreshJoseki);
    ctrl.dispatch(UserAction::AnalyzeJosekiBranches);
    if !ctrl.joseki.matches.is_empty() {
        assert!(!mock.recorded_queries().is_empty());
        assert!(
            mock.recorded_queries()
                .iter()
                .all(|q| q.opts.next_move.is_some())
        );
        while let Ok(ev) = rx.try_recv() {
            ctrl.handle_engine_event(ev);
        }
        assert!(!ctrl.joseki.live_deltas.is_empty());
        assert!(!ctrl.joseki.health_checking);

        // Moving the board clears stale live deltas.
        ctrl.dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
        assert!(ctrl.joseki.live_deltas.is_empty());
    } else {
        // Guard even if corner window didn't match starter.
        assert!(!ctrl.joseki.health_checking);
    }
    let _ = EngineEvent::QueriesRemaining(0);
}

#[test]
fn draft_comparison_view_computes_deltas_and_hides_outside_draft() {
    let mut ctrl = isolated_controller();
    let _ = ctrl.game.play(Move::play(Color::Black, 3, 3), true);
    let origin = ctrl.game.current;
    attach_analysis(&mut ctrl, origin, 1.0, 0.54);
    let _ = ctrl.game.play(Move::play(Color::White, 15, 15), true);
    let actual_child = ctrl.game.current;
    attach_analysis(&mut ctrl, actual_child, -2.5, 0.40);
    let _ = ctrl.game.set_current_node(origin);

    assert!(DraftComparisonView::build(&ctrl).is_none());

    ctrl.dispatch(UserAction::ToggleDraftMode);
    let _ = ctrl.game.play(Move::play(Color::White, 15, 3), true);
    let draft_child = ctrl.game.current;
    attach_analysis(&mut ctrl, draft_child, 0.5, 0.52);

    let cmp = DraftComparisonView::build(&ctrl).expect("draft comparison");
    assert_eq!(cmp.origin_depth, 1);
    assert_eq!(cmp.current_depth, 2);
    assert_eq!(cmp.actual_score_lead, Some(-2.5));
    assert_eq!(cmp.draft_score_lead, Some(0.5));
    assert_eq!(cmp.delta_vs_actual, Some(3.0));
    assert_eq!(cmp.ai_best_gtp.as_deref(), Some("Q16"));

    // Exiting draft clears comparison.
    ctrl.dispatch(UserAction::ToggleDraftMode);
    assert!(DraftComparisonView::build(&ctrl).is_none());
}

#[test]
fn ogs_oauth_token_stays_in_memory_and_active_games_list_populates() {
    let mut ctrl = isolated_controller();
    ctrl.on_ogs_auth_finished(Ok("super-secret-oauth-token".into()));
    assert!(ctrl.has_ogs_auth());
    assert_eq!(ctrl.ogs.session_token(), Some("super-secret-oauth-token"));

    let dbg = format!("{:?}", ctrl.ogs);
    assert!(!dbg.contains("super-secret-oauth-token"));
    assert!(dbg.contains("***"));
    let cfg_json = serde_json::to_string(&ctrl.config).unwrap();
    assert!(!cfg_json.contains("super-secret-oauth-token"));

    ctrl.on_ogs_active_games_finished(Ok(vec![kata_engine::OgsGameSummary {
        id: 12345,
        name: "Ranked Match".into(),
        width: 19,
        height: 19,
        rules: "chinese".into(),
        komi: "7.5".into(),
        black_player: "Me".into(),
        white_player: "Opponent".into(),
        ended: false,
    }]));
    assert_eq!(ctrl.ogs.active_games.len(), 1);
    assert_eq!(ctrl.ogs.active_games[0].id, 12345);
}

#[test]
fn coach_openai_prefill_policy_matches_endpoint_mode() {
    let mut ctrl = isolated_controller();
    let _ = ctrl.game.play(Move::play(Color::Black, 3, 3), true);
    let cur = ctrl.game.current;
    attach_analysis(&mut ctrl, cur, 0.5, 0.52);

    // Default /v1/chat/completions without assistant_prefill -> prefill is None.
    ctrl.config.coach.backend = kata_core::CoachBackend::OpenAiCompat;
    ctrl.config.coach.api_endpoint_mode = kata_core::CoachApiMode::ChatCompletions;
    ctrl.config.coach.api_assistant_prefill = false;
    ctrl.dispatch(UserAction::ExplainCurrentMove);
    let job = ctrl.coach.pending_job.take().expect("chat job");
    assert!(job.prefill.is_none());
    assert!(job.request.prefill.is_empty());

    // /v1/chat/completions with assistant_prefill -> prefill is Some.
    ctrl.config.coach.api_assistant_prefill = true;
    ctrl.dispatch(UserAction::ExplainCurrentMove);
    let job = ctrl.coach.pending_job.take().expect("chat prefill job");
    assert!(job.prefill.is_some());
    assert!(!job.request.prefill.is_empty());

    // /v1/completions -> exact deterministic prefill is always enabled.
    ctrl.config.coach.api_endpoint_mode = kata_core::CoachApiMode::Completions;
    ctrl.config.coach.api_assistant_prefill = false;
    ctrl.dispatch(UserAction::ExplainCurrentMove);
    let job = ctrl.coach.pending_job.take().expect("completions job");
    assert!(job.prefill.is_some());
    assert!(!job.request.prefill.is_empty());
}

#[test]
fn review_p0_dojo_stale_epoch_teardown_and_p1_3_rollback() {
    let dir = temp_dir("review_dojo_epoch");
    let mut ctrl = isolated_controller();
    ctrl.dojo.dir_override = Some(dir.clone());
    let _ = ctrl.game.play(Move::play(Color::Black, 9, 9), true);

    let (tx, rx) = std::sync::mpsc::channel();
    let mock = Arc::new(MockEngine::new(Arc::new(move |ev| {
        let _ = tx.send(ev);
    })));
    let counter = Arc::new(std::sync::Mutex::new(0usize));
    let counter_c = counter.clone();
    mock.set_handler(move |_q| {
        let mut g = counter_c.lock().unwrap();
        let idx = *g;
        *g += 1;
        let (score, wr, reply) = if idx % 2 == 0 {
            (2.0, 0.65, "D4")
        } else {
            (-10.0, 0.15, "C2")
        };
        MockOutcome::Analysis(
            Box::new(AnalysisResponse {
                id: format!("dojo-r-{idx}"),
                root_info: Some(RootInfo {
                    current_player: if idx % 2 == 0 { "B" } else { "W" }.into(),
                    score_lead: score,
                    winrate: wr,
                    visits: 150,
                    ..RootInfo::default()
                }),
                move_infos: vec![MoveInfo {
                    move_gtp: reply.into(),
                    visits: 120,
                    winrate: wr,
                    score_lead: score,
                    order: 0,
                    ..MoveInfo::default()
                }],
                ..AnalysisResponse::default()
            }),
            false,
        )
    });
    ctrl.install_engine(mock);
    ctrl.dispatch(UserAction::SetDojoBoardMode(true));
    let prob = ctrl.dojo.active_problem.clone().expect("starter problem");
    let off_coord = (0..prob.board_size.x)
        .flat_map(|x| (0..prob.board_size.y).map(move |y| Coord::new(x, y)))
        .find(|&c| {
            ctrl.dojo
                .active_board
                .as_ref()
                .is_some_and(|b| b.at(c).is_none())
                && !ctrl
                    .dojo
                    .active_tree
                    .as_ref()
                    .unwrap()
                    .node(ctrl.dojo.active_node)
                    .children
                    .iter()
                    .any(|&cid| {
                        ctrl.dojo
                            .active_tree
                            .as_ref()
                            .unwrap()
                            .node(cid)
                            .primary_move()
                            .and_then(|m| m.coords)
                            == Some(c)
                    })
        })
        .expect("empty off-tree coord");

    // 1. P1-3: Failed verdict rolls back active_board to parent_node and appends refutation text.
    let parent_node = ctrl.dojo.active_node;
    ctrl.dispatch(UserAction::PlayIntersection(off_coord));
    assert!(ctrl.dojo.active_board.as_ref().unwrap().at(off_coord).is_some());
    while let Ok(ev) = rx.try_recv() {
        ctrl.handle_engine_event(ev);
    }
    assert_eq!(ctrl.dojo.active_node, parent_node);
    assert!(
        ctrl.dojo.active_board.as_ref().unwrap().at(off_coord).is_none(),
        "active_board must roll back on Failed verdict"
    );
    match &ctrl.dojo.last_verdict {
        Some(kata_ai::DojoVerdict::Failed { note_zh, .. }) => {
            assert!(
                note_zh.contains("参考反击："),
                "expected refutation hint in note_zh, got {note_zh}"
            );
        }
        other => panic!("expected Failed verdict, got {other:?}"),
    }

    // 2. P0-1: switching problem before delivering late response intercepts & drops it cleanly.
    ctrl.dispatch(UserAction::PlayIntersection(off_coord));
    let old_prob_id = prob.id.clone();
    ctrl.dispatch(UserAction::OpenDojoProblem(old_prob_id));
    assert!(!ctrl.dojo.judging);
    while let Ok(ev) = rx.try_recv() {
        ctrl.handle_engine_event(ev);
    }
    assert!(
        !ctrl.game.tree.node(ctrl.game.current).analysis.exists(),
        "late dojo response must never leak into self.game"
    );
    assert!(ctrl.dojo.last_verdict.is_none());

    // 3. P0-2: teardown_engine bumps epoch and clears pending dojo/joseki queries.
    ctrl.dispatch(UserAction::PlayIntersection(off_coord));
    assert!(ctrl.dojo.judging);
    let epoch_before = ctrl.engine_instance_epoch;
    ctrl.teardown_engine();
    assert_eq!(ctrl.engine_instance_epoch, epoch_before.wrapping_add(1));
    assert!(ctrl.dojo.pending_queries.is_empty());
    assert!(!ctrl.dojo.judging);
    assert!(ctrl.joseki.pending_health_queries.is_empty());
    assert!(!ctrl.joseki.health_checking);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn review_p0_3_open_record_never_overwrites_new_sidecar() {
    let dir = temp_dir("review_open_record");
    let mut ctrl = isolated_controller();
    ctrl.records.dir_override = Some(dir.clone());
    let lib = RecordLibrary::new(dir.clone());

    let _ = ctrl.game.play(Move::play(Color::Black, 3, 3), true);
    ctrl.dispatch(UserAction::SaveCurrentToRecords(Some("a.sgf".into())));
    let a_sig = mainline_sig(&ctrl.game.tree);

    let b_sgf = "(;GM[1]FF[4]SZ[19]KM[7.5]RU[chinese];B[pp])";
    lib.save("b.sgf", b_sgf, encoding_rs::UTF_8).unwrap();
    let b_sentinel = serde_json::json!({
        "cv": 10,
        "sg": "b-sentinel-sig",
        "entries": { "keep": true }
    });
    lib.save_coach("b.sgf", &b_sentinel).unwrap();

    // Seed an active batch state belonging to `a.sgf`.
    ctrl.coach.batch = Some(crate::controller::BatchCoachState {
        active: true,
        game_gen: ctrl.game.game_gen,
        mainline_nodes: Vec::new(),
        next_idx: 0,
        completed: 1,
        total: 1,
        record_file: kata_ai::CoachRecordFile::new(&a_sig),
        since_last_flush: 1,
        current_grade: kata_ai::VerdictGrade::Ok,
    });

    ctrl.dispatch(UserAction::OpenRecord("b.sgf".into()));
    let b_after = lib.read_coach("b.sgf").unwrap().expect("b sidecar exists");
    assert_eq!(b_after["sg"], "b-sentinel-sig");
    assert_eq!(b_after["entries"]["keep"], true);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn review_p1_6_draft_dojo_mutual_exclusion_and_p2_7_no_fake_delta() {
    let dir = temp_dir("review_mutex_delta");
    let mut ctrl = isolated_controller();
    ctrl.dojo.dir_override = Some(dir.clone());

    // Enter draft, then enter dojo board mode -> draft exits.
    ctrl.dispatch(UserAction::ToggleDraftMode);
    assert!(ctrl.game.is_in_draft());
    ctrl.dispatch(UserAction::SetDojoBoardMode(true));
    assert!(ctrl.dojo.board_mode);
    assert!(!ctrl.game.is_in_draft());
    assert!(DraftComparisonView::build(&ctrl).is_none());

    // Entering draft while dojo board mode is active exits dojo board mode.
    ctrl.dispatch(UserAction::ToggleDraftMode);
    assert!(ctrl.game.is_in_draft());
    assert!(!ctrl.dojo.board_mode);
    ctrl.dispatch(UserAction::ToggleDraftMode);

    // P2-7: joseki health check without root score never records absolute scoreLead as delta.
    let _ = ctrl.game.play(Move::play(Color::Black, 15, 15), true);
    let (tx, rx) = std::sync::mpsc::channel();
    let mock = Arc::new(MockEngine::new(Arc::new(move |ev| {
        let _ = tx.send(ev);
    })));
    mock.set_handler(|_q| {
        MockOutcome::Analysis(
            Box::new(AnalysisResponse {
                id: "jos-no-root".into(),
                root_info: Some(RootInfo {
                    current_player: "W".into(),
                    score_lead: 3.5,
                    winrate: 0.60,
                    visits: 60,
                    ..RootInfo::default()
                }),
                ..AnalysisResponse::default()
            }),
            false,
        )
    });
    ctrl.install_engine(mock);
    ctrl.dispatch(UserAction::RefreshJoseki);
    ctrl.dispatch(UserAction::AnalyzeJosekiBranches);
    while let Ok(ev) = rx.try_recv() {
        ctrl.handle_engine_event(ev);
    }
    assert!(
        ctrl.joseki.live_deltas.is_empty(),
        "must not emit fake delta when root analysis score is absent"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn review_p2_10_oauth_epoch_drops_stale_token() {
    let mut ctrl = isolated_controller();
    ctrl.config.ogs.client_id = "test-client-id".into();
    ctrl.dispatch(UserAction::StartOgsOAuthLogin);
    let old_epoch = ctrl.ogs.oauth_epoch;
    ctrl.dispatch(UserAction::CancelOgsOAuthLogin);
    ctrl.on_ogs_auth_finished_with_epoch(old_epoch, Ok("stale-secret".into()));
    assert!(!ctrl.has_ogs_auth());
    assert_eq!(ctrl.ogs.session_token(), None);

    ctrl.dispatch(UserAction::StartOgsOAuthLogin);
    let new_epoch = ctrl.ogs.oauth_epoch;
    assert_ne!(new_epoch, old_epoch);
    ctrl.on_ogs_auth_finished_with_epoch(new_epoch, Ok("fresh-secret".into()));
    assert!(ctrl.has_ogs_auth());
    assert_eq!(ctrl.ogs.session_token(), Some("fresh-secret"));
}

#[test]
fn review_p2_4_collect_mainline_matches_children_zero_not_ordered() {
    let mut ctrl = isolated_controller();
    let _ = ctrl.game.play(Move::play(Color::Black, 3, 3), true);
    let m1 = ctrl.game.current;
    let _ = ctrl.game.play(Move::play(Color::White, 15, 15), true);
    let main_m2 = ctrl.game.current;
    // Create a teaching-undo branch (`auto_undo` stays on branch 0, alt child is index 1).
    let _ = ctrl.game.set_current_node(m1);
    let _ = ctrl.game.play(Move::play(Color::White, 3, 15), true);
    let alt_m2 = ctrl.game.current;
    ctrl.game.tree.node_mut(main_m2).auto_undo = Some(true);
    ctrl.game.tree.node_mut(alt_m2).auto_undo = Some(false);
    // `ordered_children` may reorder alt before main_m2, while `mainline_sig` always follows `children[0]`.
    let collected = ctrl.collect_mainline_move_nodes();
    assert_eq!(collected, vec![m1, main_m2]);
}

#[test]
fn joseki_explore_isolates_in_draft_produces_board_marks_and_restores_game() {
    let mut ctrl = isolated_controller();
    let main_coord = Coord::new(10, 10);
    let _ = ctrl
        .game
        .play(Move::play(Color::Black, main_coord.x, main_coord.y), true)
        .expect("seed main game stone");

    let catalog = ctrl
        .joseki
        .index
        .opening_catalog(ctrl.game.tree.board_size);
    let entry = catalog.into_iter().next().expect("non-empty builtin catalog");

    ctrl.dispatch(UserAction::ExploreJosekiOpening {
        family: entry.family,
        label: entry.label,
        moves: entry.setup_moves,
    });
    assert!(ctrl.joseki.explore_mode);
    assert!(ctrl.game.is_in_draft());
    assert_eq!(ctrl.game.board.at(main_coord), None);
    assert!(crate::view_model::DraftComparisonView::build(&ctrl).is_none());

    let vm = BoardViewModel::build(&ctrl);
    assert!(!vm.joseki_marks.is_empty(), "expected on-board A/B markers");
    assert_eq!(vm.joseki_marks[0].1, "A");

    ctrl.dispatch(UserAction::StopJosekiExplore);
    assert!(!ctrl.joseki.explore_mode);
    assert!(!ctrl.game.is_in_draft());
    assert_eq!(ctrl.game.board.at(main_coord), Some(Color::Black));
}

#[test]
fn joseki_drill_hint_sets_board_mark_and_clears_on_correct_move() {
    let mut ctrl = isolated_controller();
    ctrl.dispatch(UserAction::StartJosekiDrill(Some("星位".into())));
    let expected0 = ctrl
        .joseki
        .drill
        .as_ref()
        .expect("active drill")
        .expected_next()[0]
        .0;
    let vm0 = BoardViewModel::build(&ctrl);
    assert!(
        vm0.joseki_marks
            .iter()
            .any(|(c, tag, _)| *c == expected0 && tag == "1"),
        "expected step-0 marker '1' at {expected0:?}, got {:?}",
        vm0.joseki_marks
    );

    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(10, 10)));
    assert_eq!(ctrl.joseki.drill_hint_coord, Some(expected0));
    let vm_wrong = BoardViewModel::build(&ctrl);
    assert!(
        vm_wrong
            .joseki_marks
            .iter()
            .any(|(c, tag, _)| *c == expected0 && tag == "?")
    );

    ctrl.dispatch(UserAction::PlayIntersection(expected0));
    assert_eq!(ctrl.joseki.drill_hint_coord, None);

    let expected1 = ctrl
        .joseki
        .drill
        .as_ref()
        .expect("drill continues")
        .expected_next()[0]
        .0;
    ctrl.dispatch(UserAction::ShowJosekiDrillHint);
    assert_eq!(ctrl.joseki.drill_hint_coord, Some(expected1));
    let vm_hint = BoardViewModel::build(&ctrl);
    assert!(
        vm_hint
            .joseki_marks
            .iter()
            .any(|(c, tag, _)| *c == expected1 && tag == "?")
    );

    ctrl.dispatch(UserAction::PlayIntersection(expected1));
    assert_eq!(ctrl.joseki.drill_hint_coord, None);
}

#[test]
fn ai_turn_suppressed_during_dojo_and_joseki_modes() {
    let dir = temp_dir("ai_suppress");
    let mut ctrl = isolated_controller();
    ctrl.dojo.dir_override = Some(dir.clone());
    ctrl.mode = AppMode::Play;
    ctrl.game.player_info_mut(Color::White).player_type = kata_core::PlayerType::Ai;
    // Play a black move so it is White (AI)'s turn.
    let _ = ctrl.game.play(Move::play(Color::Black, 3, 3), true);
    assert_eq!(ctrl.game.next_player(), Color::White);

    let (tx, _rx) = std::sync::mpsc::channel();
    let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let hits_c = hits.clone();
    let mock = Arc::new(MockEngine::new(Arc::new(move |ev| {
        let _ = tx.send(ev);
    })));
    mock.set_handler(move |_q| {
        hits_c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        MockOutcome::Analysis(Box::default(), false)
    });
    ctrl.install_engine(mock);

    ctrl.dispatch(UserAction::SetDojoBoardMode(true));
    assert!(ctrl.dojo.board_mode);
    ctrl.maybe_trigger_ai_turn();
    assert!(ctrl.pending_ai_query.is_none());
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0);

    ctrl.dispatch(UserAction::StartJosekiDrill(Some("星位".into())));
    assert!(ctrl.joseki.drill.is_some());
    ctrl.maybe_trigger_ai_turn();
    assert!(ctrl.pending_ai_query.is_none());
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0);

    ctrl.dispatch(UserAction::ExploreJosekiOpening {
        family: "星位占角".into(),
        label: "星位".into(),
        moves: vec![(Coord::new(15, 15), Color::Black)],
    });
    assert!(ctrl.joseki.explore_mode);
    assert_eq!(ctrl.game.next_player(), Color::White);
    ctrl.maybe_trigger_ai_turn();
    assert!(ctrl.pending_ai_query.is_none());
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dojo_import_multi_tree_sgf_and_classroom_lessons_seed_and_solve() {
    let dir = temp_dir("dojo_p1");
    let pack = dir.join("pack.sgf");
    std::fs::write(
        &pack,
        "(;GM[1]FF[4]SZ[9]GN[PackOne]AB[ee];B[ed])(;GM[1]FF[4]SZ[9]GN[PackTwo]AB[dd];B[dc])",
    )
    .unwrap();
    let lib_dir = dir.join("lib");
    let mut ctrl = isolated_controller();
    ctrl.dojo.dir_override = Some(lib_dir.clone());
    ctrl.dispatch(UserAction::RefreshDojo);
    assert_eq!(ctrl.dojo.problems.len(), 40, "6 starters + 18 extended + 16 classroom lessons");

    let lessons: Vec<kata_core::DojoProblem> = ctrl
        .dojo
        .problems
        .iter()
        .filter(|p| p.topic == kata_core::DojoTopic::Classroom)
        .cloned()
        .collect();
    assert_eq!(lessons.len(), 16);
    for lesson in lessons {
        let tree = kata_core::parse_sgf(&lesson.solution_tree_sgf).expect("lesson sgf");
        let correct_coord = tree
            .node(tree.root)
            .children
            .iter()
            .find(|&&cid| tree.node(cid).note.contains("【正解】"))
            .and_then(|&cid| tree.node(cid).primary_move())
            .and_then(|mv| mv.coords)
            .expect("correct coord");
        let (_, verdict) =
            kata_ai::judge_from_solution_tree(&tree, tree.root, correct_coord).expect("verdict");
        assert!(
            matches!(
                verdict,
                kata_ai::DojoVerdict::Solved { .. } | kata_ai::DojoVerdict::Ko { .. }
            ),
            "lesson {} did not solve/ko with correct coord {correct_coord:?}: {verdict:?}",
            lesson.id
        );
    }

    // Verify all 18 extended Dojo problems judge cleanly as Solved or Ko.
    let extended: Vec<kata_core::DojoProblem> = ctrl
        .dojo
        .problems
        .iter()
        .filter(|p| p.id.starts_with("builtin_") && !p.id.starts_with("builtin_ld_01") && !p.id.starts_with("builtin_ld_02") && !p.id.starts_with("builtin_ts_01") && !p.id.starts_with("builtin_ts_02") && !p.id.starts_with("builtin_eg_01") && !p.id.starts_with("builtin_ko_01"))
        .cloned()
        .collect();
    assert_eq!(extended.len(), 18);
    for prob in extended {
        let tree = kata_core::parse_sgf(&prob.solution_tree_sgf).expect("ext sgf");
        let correct_coord = tree
            .node(tree.root)
            .children
            .iter()
            .find(|&&cid| {
                let n = &tree.node(cid).note;
                n.contains("【正解】") || n.contains("【劫】")
            })
            .and_then(|&cid| tree.node(cid).primary_move())
            .and_then(|mv| mv.coords)
            .expect("ext correct coord");
        let (_, verdict) =
            kata_ai::judge_from_solution_tree(&tree, tree.root, correct_coord).expect("verdict");
        assert!(
            matches!(
                verdict,
                kata_ai::DojoVerdict::Solved { .. } | kata_ai::DojoVerdict::Ko { .. }
            ),
            "problem {} did not solve/ko with {correct_coord:?}: {verdict:?}",
            prob.id
        );
    }

    ctrl.dispatch(UserAction::ImportDojoSgf {
        paths: vec![pack],
        topic: kata_core::DojoTopic::LifeDeath,
    });
    assert_eq!(ctrl.dojo.problems.len(), 42);
    assert_eq!(
        ctrl.dojo.active_problem.as_ref().map(|p| p.id.as_str()),
        Some("pack-001")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn teaching_workflows_classic_pack_master_next_batch_mistakes_and_guided_9x9() {
    let dir = temp_dir("teaching_wf");
    let mut ctrl = isolated_controller();
    ctrl.dojo.dir_override = Some(dir.clone());
    ctrl.dispatch(UserAction::RefreshDojo);

    // 1. Offline public-domain classic pack loads 347 problems.
    ctrl.dispatch(UserAction::LoadBuiltinClassicPack("xxqj".into()));
    assert_eq!(ctrl.dojo.problems.len(), 40 + 347);
    assert_eq!(
        ctrl.dojo.active_problem.as_ref().map(|p| p.id.as_str()),
        Some("xxqj-001")
    );

    // 2. Master & Next rates Classroom lesson 01 as Good and advances to lesson 02.
    ctrl.dispatch(UserAction::OpenDojoProblem("lesson_01_capture".into()));
    ctrl.dispatch(UserAction::SetDojoBoardMode(true));
    ctrl.dispatch(UserAction::MasterAndNextDojoProblem);
    assert_eq!(
        ctrl.dojo.active_problem.as_ref().map(|p| p.id.as_str()),
        Some("lesson_02_atari_escape")
    );
    let lib = ctrl.dojo_library();
    assert_eq!(lib.load("lesson_01_capture").unwrap().srs.reps, 1);

    // 3. Batch mistake extraction pulls analyzed blunders >= 2.0 pts into Dojo.
    ctrl.dispatch(UserAction::SetDojoBoardMode(false));
    let m1 = ctrl
        .game
        .play(Move::play(Color::Black, 3, 3), true)
        .expect("m1");
    ctrl.game.tree.set_analysis(
        m1,
        &AnalysisResponse {
            id: "bm1".into(),
            root_info: Some(RootInfo {
                current_player: "W".into(),
                score_lead: 0.0,
                winrate: 0.5,
                visits: 100,
                ..RootInfo::default()
            }),
            move_infos: vec![MoveInfo {
                move_gtp: "Q16".into(),
                visits: 80,
                winrate: 0.5,
                score_lead: 0.0,
                order: 0,
                ..MoveInfo::default()
            }],
            ..AnalysisResponse::default()
        },
        None,
        false,
        None,
        false,
    );
    let m2 = ctrl
        .game
        .play(Move::play(Color::White, 1, 1), true)
        .expect("m2");
    ctrl.game.tree.set_analysis(
        m2,
        &AnalysisResponse {
            id: "bm2".into(),
            root_info: Some(RootInfo {
                current_player: "B".into(),
                score_lead: 5.5,
                winrate: 0.72,
                visits: 100,
                ..RootInfo::default()
            }),
            ..AnalysisResponse::default()
        },
        None,
        false,
        None,
        false,
    );
    let before_count = ctrl.dojo.problems.len();
    ctrl.dispatch(UserAction::ExtractAllMistakesToDojo);
    assert_eq!(ctrl.dojo.problems.len(), before_count + 1);

    // 4. Guided 9x9 teaching game keeps persisted `config.ai` untouched.
    let orig_ai = serde_json::to_value(&ctrl.config.ai).expect("serialize ai config");
    ctrl.dispatch(UserAction::StartGuidedTeachingGame {
        board_size: 9,
        kyu_rank: 15.0,
    });
    assert_eq!(ctrl.game.tree.board_size, kata_core::BoardSize::square(9));
    assert_eq!(ctrl.mode, AppMode::Play);
    assert!(ctrl.game.player_info(Color::Black).is_being_taught());
    assert!(ctrl.game.player_info(Color::White).is_ai());
    assert_eq!(ctrl.rating.campaign_ai_kyu_override, Some(15.0));
    assert_eq!(
        serde_json::to_value(&ctrl.config.ai).expect("serialize ai config"),
        orig_ai
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn records_trash_list_restore_purge_and_empty_roundtrip() {
    let dir = temp_dir("records_trash_p1");
    let mut ctrl = isolated_controller();
    ctrl.records.dir_override = Some(dir.clone());
    ctrl.dispatch(UserAction::SaveCurrentToRecords(Some("g1.sgf".into())));
    ctrl.dispatch(UserAction::SaveCurrentToRecords(Some("g2.sgf".into())));
    assert_eq!(ctrl.records.entries.len(), 2);
    assert!(ctrl.records.trash_entries.is_empty());

    ctrl.dispatch(UserAction::DeleteRecord("g1.sgf".into()));
    ctrl.dispatch(UserAction::DeleteRecord("g2.sgf".into()));
    assert!(ctrl.records.entries.is_empty());
    assert_eq!(ctrl.records.trash_entries.len(), 2);

    ctrl.dispatch(UserAction::RestoreTrashedRecord("g1.sgf".into()));
    assert_eq!(ctrl.records.entries.len(), 1);
    assert_eq!(ctrl.records.entries[0].name, "g1.sgf");
    assert_eq!(ctrl.records.trash_entries.len(), 1);

    ctrl.dispatch(UserAction::PurgeTrashedRecord("g2.sgf".into()));
    assert!(ctrl.records.trash_entries.is_empty());

    ctrl.dispatch(UserAction::DeleteRecord("g1.sgf".into()));
    assert_eq!(ctrl.records.trash_entries.len(), 1);
    ctrl.dispatch(UserAction::EmptyRecordsTrash);
    assert!(ctrl.records.trash_entries.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn update_coach_config_clears_stale_error_and_probe_status() {
    let mut ctrl = isolated_controller();
    ctrl.coach.last_error = Some("old error".into());
    ctrl.coach.probe_status = Some("old probe error".into());
    ctrl.coach.probe_is_error = true;
    let next = kata_core::CoachConfig {
        backend: kata_core::CoachBackend::OpenAiCompat,
        api_base_url: "https://api.example.com/v1".into(),
        api_model: "agnes-3.0-flash".into(),
        api_key: "wk-fake-secret-99999999".into(),
        ..kata_core::CoachConfig::default()
    };
    ctrl.dispatch(UserAction::UpdateCoachConfig(next));
    assert_eq!(ctrl.coach.last_error, None);
    assert_eq!(ctrl.coach.probe_status, None);
    assert!(!ctrl.coach.probe_is_error);
}

#[test]
fn contextual_coach_actions_and_update_shortcuts() {
    let dir = temp_dir("coach_contexts_shortcuts");
    let mut ctrl = isolated_controller();
    ctrl.dojo.dir_override = Some(dir.clone());
    ctrl.config.coach.backend = kata_core::CoachBackend::OpenAiCompat;
    ctrl.config.coach.api_base_url = "https://api.example.com/v1".into();
    ctrl.config.coach.api_model = "agnes-3.0-flash".into();
    ctrl.config.coach.api_key = "wk-fake-secret-99999999".into();

    // 1. Seed a main-game move explanation in saved_entries to ensure non-move contexts never overwrite it.
    let _ = ctrl.game.play(Move::play(Color::Black, 3, 3), true);
    let m1 = ctrl.game.current;
    ctrl.coach.saved_game_gen = ctrl.game.game_gen;
    ctrl.coach.saved_entries.insert(m1, "MAIN MOVE COMMENT".into());

    // 2. Dojo context + smart routing.
    ctrl.dispatch(UserAction::RefreshDojo);
    let first_id = ctrl.dojo.problems[0].id.clone();
    ctrl.dispatch(UserAction::OpenDojoProblem(first_id));
    ctrl.dispatch(UserAction::SetDojoBoardMode(true));
    ctrl.dispatch(UserAction::ExplainContextSmart);
    assert_eq!(ctrl.coach.context_kind, crate::controller::CoachContextKind::Dojo);
    assert!(!ctrl.coach.save_to_node);
    assert!(ctrl.coach.pending_job.is_some());
    ctrl.coach.pending_job = None;
    ctrl.dispatch(UserAction::SetDojoBoardMode(false));

    // 3. Joseki context.
    let catalog = ctrl.joseki.index.opening_catalog(ctrl.game.tree.board_size);
    let entry = catalog.into_iter().next().expect("joseki catalog");
    ctrl.dispatch(UserAction::ExploreJosekiOpening {
        family: entry.family,
        label: entry.label,
        moves: entry.setup_moves,
    });
    ctrl.dispatch(UserAction::ExplainContextSmart);
    assert_eq!(ctrl.coach.context_kind, crate::controller::CoachContextKind::Joseki);
    assert!(!ctrl.coach.save_to_node);
    assert!(ctrl.coach.pending_job.is_some());
    ctrl.coach.pending_job = None;
    ctrl.dispatch(UserAction::StopJosekiExplore);

    // 4. Draft comparison context.
    ctrl.dispatch(UserAction::ToggleDraftMode);
    let _ = ctrl.game.play(Move::play(Color::White, 15, 15), true);
    ctrl.dispatch(UserAction::ExplainContextSmart);
    assert_eq!(ctrl.coach.context_kind, crate::controller::CoachContextKind::Draft);
    assert!(!ctrl.coach.save_to_node);
    assert!(ctrl.coach.pending_job.is_some());
    ctrl.coach.pending_job = None;
    ctrl.dispatch(UserAction::ToggleDraftMode);

    // 5. Game summary context.
    ctrl.dispatch(UserAction::ExplainGameSummary);
    assert_eq!(ctrl.coach.context_kind, crate::controller::CoachContextKind::GameSummary);
    assert!(!ctrl.coach.save_to_node);
    assert!(ctrl.coach.pending_job.is_some());
    assert_eq!(
        ctrl.coach.saved_entries.get(&m1).map(String::as_str),
        Some("MAIN MOVE COMMENT")
    );

    // 6. UpdateShortcuts persists map into config.
    let mut map = std::collections::BTreeMap::new();
    map.insert("open_dojo".into(), "f11".into());
    ctrl.dispatch(UserAction::UpdateShortcuts(map));
    assert_eq!(ctrl.config.shortcuts.get("open_dojo").map(String::as_str), Some("f11"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dojo_hint_view_covers_solving_solved_failed_ko_no_preset_and_filters_off_tree() {
    use crate::controller::{DojoHintBranchKind, DojoHintMode};

    let dir = temp_dir("dojo_hint_view");
    let mut ctrl = isolated_controller();
    ctrl.dojo.dir_override = Some(dir.clone());
    ctrl.dispatch(UserAction::RefreshDojo);

    let e6 = Move::from_gtp("E6", Color::Black).unwrap().coords.unwrap();
    let d4 = Move::from_gtp("D4", Color::Black).unwrap().coords.unwrap();
    let a1 = Move::from_gtp("A1", Color::Black).unwrap().coords.unwrap();

    // 1. Solving lesson_01_capture shows E6 & D4 as playable preset moves.
    ctrl.dispatch(UserAction::OpenDojoProblem("lesson_01_capture".into()));
    let h1 = ctrl.dojo_hint_view().expect("hint view at root");
    assert_eq!(h1.mode, DojoHintMode::TryMoves);
    let gtps: Vec<&str> = h1.playable_moves.iter().map(|(_, g)| g.as_str()).collect();
    assert_eq!(gtps, vec!["E6", "D4"]);

    // 2. Playing an off-tree guess appends to active_tree but must NOT leak into hints.
    ctrl.dispatch(UserAction::PlayDojoMove(a1));
    let h2 = ctrl.dojo_hint_view().expect("hint view after off-tree move");
    assert_eq!(h2.mode, DojoHintMode::TryMoves);
    let gtps2: Vec<&str> = h2.playable_moves.iter().map(|(_, g)| g.as_str()).collect();
    assert_eq!(gtps2, vec!["E6", "D4"]);

    // 3. Reset & play correct move E6 -> Solved mode with reference branches and stripped tags.
    ctrl.dispatch(UserAction::ResetDojoProblem);
    ctrl.dispatch(UserAction::PlayDojoMove(e6));
    assert!(matches!(
        ctrl.dojo.last_verdict,
        Some(kata_ai::DojoVerdict::Solved { .. })
    ));
    let h3 = ctrl.dojo_hint_view().expect("hint view after solve");
    assert_eq!(h3.mode, DojoHintMode::Solved);
    assert!(h3.playable_moves.is_empty());
    assert_eq!(h3.reference_branches.len(), 2);
    assert_eq!(h3.reference_branches[0].gtp, "E6");
    assert_eq!(h3.reference_branches[0].kind, DojoHintBranchKind::Solved);
    assert!(h3.reference_branches[0].is_played);
    assert!(!h3.reference_branches[0].note.starts_with("【正解】"));
    assert_eq!(h3.reference_branches[1].gtp, "D4");
    assert_eq!(h3.reference_branches[1].kind, DojoHintBranchKind::Failed);
    assert!(!h3.reference_branches[1].is_played);
    assert!(!h3.reference_branches[1].note.starts_with("【失败】"));

    // 4. Reset & play wrong in-tree move D4 -> FailedLeaf mode with reference branches.
    ctrl.dispatch(UserAction::ResetDojoProblem);
    ctrl.dispatch(UserAction::PlayDojoMove(d4));
    assert!(matches!(
        ctrl.dojo.last_verdict,
        Some(kata_ai::DojoVerdict::Failed { .. })
    ));
    let h4 = ctrl.dojo_hint_view().expect("hint view on failed leaf");
    assert_eq!(h4.mode, DojoHintMode::FailedLeaf);
    assert!(h4.playable_moves.is_empty());
    assert_eq!(h4.reference_branches.len(), 2);
    assert_eq!(h4.reference_branches[0].kind, DojoHintBranchKind::Solved);
    assert!(!h4.reference_branches[0].is_played);
    assert_eq!(h4.reference_branches[1].kind, DojoHintBranchKind::Failed);
    assert!(h4.reference_branches[1].is_played);

    // 5. Ko terminal node on builtin_ko_01_corner.
    ctrl.dispatch(UserAction::OpenDojoProblem("builtin_ko_01_corner".into()));
    ctrl.dispatch(UserAction::PlayDojoMove(a1));
    assert!(matches!(
        ctrl.dojo.last_verdict,
        Some(kata_ai::DojoVerdict::Ko { .. })
    ));
    let h5 = ctrl.dojo_hint_view().expect("hint view on ko terminal");
    assert_eq!(h5.mode, DojoHintMode::KoTerminal);
    assert!(h5.playable_moves.is_empty());
    assert_eq!(h5.reference_branches.len(), 2);
    assert_eq!(h5.reference_branches[0].kind, DojoHintBranchKind::Ko);
    assert!(h5.reference_branches[0].is_played);
    assert!(!h5.reference_branches[0].note.starts_with("【劫】"));

    // 6. Preset-free classical pack problem -> NoPresetTree.
    ctrl.dispatch(UserAction::LoadBuiltinClassicPack("xxqj".into()));
    ctrl.dispatch(UserAction::OpenDojoProblem("xxqj-001".into()));
    let h6 = ctrl.dojo_hint_view().expect("hint view without preset tree");
    assert_eq!(h6.mode, DojoHintMode::NoPresetTree);
    assert!(h6.playable_moves.is_empty());
    assert!(h6.reference_branches.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn background_leaks_frozen_across_dojo_joseki_draft_modals_and_new_game() {
    use crate::actions::NewGameParams;
    use crate::controller::ClockSound;
    use kata_core::{BoardSize, PlayerType, Ruleset};

    let dir = temp_dir("background_leaks");
    let mut ctrl = isolated_controller();
    ctrl.dojo.dir_override = Some(dir.clone());
    ctrl.mode = AppMode::Play;
    ctrl.config.timer.main_time = 0;
    ctrl.config.timer.byo_length = 10;
    ctrl.config.timer.byo_periods = 3;
    ctrl.config.timer.minimal_use = 5;
    ctrl.reset_clocks();

    // Baseline: play clock counts down and emits Countdown beep on integer boundary.
    assert!(ctrl.is_play_clock_running());
    let _ = ctrl.tick_timers(0.5);
    assert_eq!(ctrl.tick_timers(0.5), ClockSound::Countdown);
    assert!((ctrl.clocks[Color::Black.index()].byo_left - 9.0).abs() < 1e-6);

    // 1. Dojo board mode freezes clock & beeps.
    ctrl.dispatch(UserAction::SetDojoBoardMode(true));
    assert!(ctrl.dojo.board_mode);
    assert!(!ctrl.is_play_clock_running());
    assert_eq!(ctrl.tick_timers(5.0), ClockSound::None);
    assert!((ctrl.clocks[Color::Black.index()].byo_left - 9.0).abs() < 1e-6);
    assert_eq!(ctrl.clocks[Color::Black.index()].byo_periods_left, 3);
    ctrl.dispatch(UserAction::SetDojoBoardMode(false));
    assert!(ctrl.is_play_clock_running());

    // 2. Open modal/sheet freezes clock & beeps.
    ctrl.ui_modal_open = true;
    assert!(!ctrl.is_play_clock_running());
    assert_eq!(ctrl.tick_timers(5.0), ClockSound::None);
    assert!((ctrl.clocks[Color::Black.index()].byo_left - 9.0).abs() < 1e-6);
    ctrl.ui_modal_open = false;

    // 3. Joseki drill freezes clock & beeps.
    ctrl.dispatch(UserAction::StartJosekiDrill(Some("星位".into())));
    assert!(ctrl.joseki.drill.is_some());
    assert!(!ctrl.is_play_clock_running());
    assert_eq!(ctrl.tick_timers(5.0), ClockSound::None);
    assert!((ctrl.clocks[Color::Black.index()].byo_left - 9.0).abs() < 1e-6);
    ctrl.dispatch(UserAction::StopJosekiDrill);

    // 4. Joseki explore freezes clock & beeps.
    ctrl.dispatch(UserAction::ExploreJosekiOpening {
        family: "星位占角".into(),
        label: "星位".into(),
        moves: vec![(Coord::new(15, 15), Color::Black)],
    });
    assert!(ctrl.joseki.explore_mode);
    assert!(!ctrl.is_play_clock_running());
    assert_eq!(ctrl.tick_timers(5.0), ClockSound::None);
    assert!((ctrl.clocks[Color::Black.index()].byo_left - 9.0).abs() < 1e-6);
    ctrl.dispatch(UserAction::StopJosekiExplore);

    // 5. Draft mode freezes clock, bypasses minimal_use, and never resets real byo-yomi clock.
    ctrl.dispatch(UserAction::ToggleDraftMode);
    assert!(ctrl.game.is_in_draft());
    assert!(!ctrl.is_play_clock_running());
    assert_eq!(ctrl.tick_timers(5.0), ClockSound::None);
    assert!((ctrl.clocks[Color::Black.index()].byo_left - 9.0).abs() < 1e-6);
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
    assert_eq!(ctrl.game.tree.nodes.len(), 2, "minimal_use must not block draft moves");
    assert!(
        (ctrl.clocks[Color::Black.index()].byo_left - 9.0).abs() < 1e-6,
        "draft move must not reset real byo-yomi clock"
    );
    ctrl.dispatch(UserAction::ToggleDraftMode);
    assert!(ctrl.is_play_clock_running());

    // 6. Entering Dojo board mode suspends selfplay/pondering/pending AI/PV animation,
    //    and late analysis events produce zero main-game moves or sounds.
    let (tx, rx) = std::sync::mpsc::channel();
    let mock = Arc::new(MockEngine::new(Arc::new(move |ev| {
        let _ = tx.send(ev);
    })));
    ctrl.install_engine(mock);
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
    let _ = ctrl.take_pending_sounds();
    let saved_node = ctrl.game.current;
    let saved_nodes = ctrl.game.tree.nodes.len();
    ctrl.selfplaying = true;
    ctrl.pondering = true;
    ctrl.pending_ai_node = Some(saved_node);
    ctrl.animating_pv = Some(vec![Move::play(Color::White, 15, 15)]);
    ctrl.dispatch(UserAction::SetDojoBoardMode(true));
    assert!(!ctrl.selfplaying);
    assert!(!ctrl.pondering);
    assert!(ctrl.pending_ai_node.is_none());
    assert!(ctrl.animating_pv.is_none());
    while let Ok(ev) = rx.try_recv() {
        ctrl.handle_engine_event(ev);
    }
    assert_eq!(ctrl.game.tree.nodes.len(), saved_nodes);
    assert!(ctrl.take_pending_sounds().is_empty());

    // 7. Hidden main game is protected from playback/shortcut actions in Dojo board mode,
    //    while RotateBoard still works.
    let saved_rot = ctrl.rotation;
    ctrl.dispatch(UserAction::Resign);
    ctrl.dispatch(UserAction::Pass);
    ctrl.dispatch(UserAction::Undo(1));
    ctrl.dispatch(UserAction::RequestAiMove);
    ctrl.dispatch(UserAction::SelfplayToEnd);
    ctrl.dispatch(UserAction::TogglePonder);
    ctrl.dispatch(UserAction::RequestProgressiveHint);
    assert!(ctrl.game.end_result().is_none());
    assert_eq!(ctrl.game.current, saved_node);
    assert!(!ctrl.selfplaying);
    assert!(!ctrl.pondering);
    ctrl.dispatch(UserAction::RotateBoard);
    assert_eq!(ctrl.rotation, (saved_rot + 1) % 4);
    ctrl.dispatch(UserAction::SetDojoBoardMode(false));

    // 8. NewGame resets burned clocks, timer_paused, and selfplaying.
    assert_eq!(ctrl.tick_timers(4.5), ClockSound::Countdown);
    assert!((ctrl.clocks[Color::White.index()].byo_left - 5.5).abs() < 1e-6);
    ctrl.timer_paused = true;
    ctrl.selfplaying = true;
    ctrl.dispatch(UserAction::NewGame(NewGameParams {
        board_size: BoardSize::square(19),
        komi: 7.5,
        handicap: 0,
        ruleset: Ruleset::Chinese,
        black_type: PlayerType::Human,
        white_type: PlayerType::Human,
        black_subtype: String::new(),
        white_subtype: String::new(),
        black_name: None,
        white_name: None,
    }));
    assert!((ctrl.clocks[Color::Black.index()].byo_left - 10.0).abs() < 1e-6);
    assert_eq!(ctrl.clocks[Color::Black.index()].byo_periods_left, 3);
    assert!((ctrl.clocks[Color::White.index()].byo_left - 10.0).abs() < 1e-6);
    assert_eq!(ctrl.clocks[Color::White.index()].byo_periods_left, 3);
    assert!(!ctrl.timer_paused);
    assert!(!ctrl.selfplaying);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn holistic_audit_p0_p1_p2_regressions() {
    use crate::actions::NewGameParams;
    use kata_core::{BoardSize, PlayerType, Ruleset};

    let dir = temp_dir("audit_fixes");
    let rec_dir = dir.join("records");
    let dojo_dir = dir.join("dojo");
    let mut ctrl = isolated_controller();
    ctrl.records.dir_override = Some(rec_dir.clone());
    ctrl.dojo.dir_override = Some(dojo_dir.clone());

    // 1. P1-1: cross-instance engine event veto + post-teardown drop.
    let (tx, _rx) = std::sync::mpsc::channel();
    let mock = Arc::new(MockEngine::new(Arc::new(move |ev| {
        let _ = tx.send(ev);
    })));
    ctrl.install_engine(mock);
    let cur_epoch = ctrl.engine_instance_epoch;
    let stale_ev = EngineEvent::AnalysisResult {
        query_id: kata_engine::QueryId("stale".into()),
        node_id: NodeId(0),
        generation: 0,
        response: Box::new(AnalysisResponse {
            id: "stale".into(),
            root_info: Some(RootInfo {
                current_player: "B".into(),
                score_lead: 99.0,
                winrate: 0.99,
                visits: 500,
                ..RootInfo::default()
            }),
            ..AnalysisResponse::default()
        }),
        partial: false,
        refine_move: None,
        find_alternatives: false,
        region_of_interest: None,
        ai_request_id: None,
    };
    ctrl.handle_engine_event_for_epoch(cur_epoch.wrapping_sub(1), stale_ev.clone());
    assert!(ctrl.game.tree.node(NodeId(0)).analysis.score().is_none());
    ctrl.coach.waiting_for_review_before_batch = true;
    ctrl.teardown_engine();
    assert!(
        !ctrl.coach.waiting_for_review_before_batch,
        "P2-3: teardown_engine must reset waiting_for_review_before_batch"
    );
    ctrl.handle_engine_event(stale_ev);
    assert!(ctrl.game.tree.node(NodeId(0)).analysis.score().is_none());

    // 2. P1-2 & P1-5: save `.ngf` converts to `.sgf`; guided/campaign clears active_name so save_comment never overwrites record A.
    let _ = ctrl.game.play(Move::play(Color::Black, 3, 3), true);
    ctrl.dispatch(UserAction::SaveCurrentToRecords(Some("legacy.ngf".into())));
    assert_eq!(ctrl.records.active_name.as_deref(), Some("legacy.sgf"));
    assert!(rec_dir.join("legacy.sgf").is_file());
    assert!(!rec_dir.join("legacy.ngf").exists());
    let original_bytes = std::fs::read_to_string(rec_dir.join("legacy.sgf")).unwrap();
    ctrl.dispatch(UserAction::StartGuidedTeachingGame {
        board_size: 9,
        kyu_rank: 12.0,
    });
    assert!(
        ctrl.records.active_name.is_none(),
        "guided game must clear records.active_name"
    );
    assert_eq!(
        ctrl.game.player_info(Color::White).subtype,
        "ai:p:rank",
        "P1-3: guided game must use valid ai:p:rank strategy key"
    );
    ctrl.dispatch(UserAction::SaveCommentAtCurrent("campaign note".into()));
    assert_eq!(
        std::fs::read_to_string(rec_dir.join("legacy.sgf")).unwrap(),
        original_bytes
    );

    // 3. P1-4: ancient ruleset sets initial_player = White.
    ctrl.dispatch(UserAction::NewGame(NewGameParams {
        board_size: BoardSize::square(19),
        komi: 0.0,
        handicap: 0,
        ruleset: Ruleset::AncientArea,
        black_type: PlayerType::Human,
        white_type: PlayerType::Human,
        black_subtype: String::new(),
        white_subtype: String::new(),
        black_name: None,
        white_name: None,
    }));
    assert_eq!(ctrl.game.tree.initial_player, Color::White);
    assert_eq!(ctrl.game.next_player(), Color::White);

    // 4. P1-6: joseki drill blocks Undo/JumpToNode.
    ctrl.dispatch(UserAction::StartJosekiDrill(Some("星位".into())));
    assert!(ctrl.joseki.drill.is_some());
    let drill_start_node = ctrl.game.current;
    let first_exp = ctrl
        .joseki
        .drill
        .as_ref()
        .unwrap()
        .expected_next()
        .into_iter()
        .next()
        .unwrap()
        .0;
    ctrl.dispatch(UserAction::PlayIntersection(first_exp));
    let after_first = ctrl.game.current;
    ctrl.dispatch(UserAction::Undo(1));
    assert_eq!(ctrl.game.current, after_first, "Undo must be blocked during drill");
    ctrl.dispatch(UserAction::JumpToNode(drill_start_node));
    assert_eq!(ctrl.game.current, after_first, "JumpToNode must be blocked during drill");
    ctrl.dispatch(UserAction::StopJosekiDrill);

    // 5. P1-7 & P1-8a: Dojo coach picks 【正解】 child even when 【失败】 comes first,
    //    and computes last_move_facts on the BEFORE-move board.
    ctrl.dispatch(UserAction::RefreshDojo);
    let custom_prob = kata_core::DojoProblem {
        id: "custom_order_test".into(),
        title: "顺序测试题".into(),
        topic: kata_core::DojoTopic::LifeDeath,
        rank_label: "10K".into(),
        board_size: BoardSize::square(9),
        first_player: Color::Black,
        komi: 0.0,
        roi: None,
        setup_stones: vec![
            Move::play(Color::White, 4, 4),
            Move::play(Color::Black, 3, 4),
            Move::play(Color::Black, 5, 4),
            Move::play(Color::Black, 4, 3),
        ],
        // 【失败】 intentionally comes FIRST to verify explain_dojo_problem does not pick children[0].
        solution_tree_sgf: "(;GM[1]FF[4]SZ[9]PL[B]AB[de][fe][ef]AW[ee](;B[df]C[【失败】 错着])(;B[ed]C[【正解】 正解提子]))".into(),
        source_note: "test".into(),
        source_game_gen: None,
        lesson_brief: None,
        srs: kata_core::SrsCard::default(),
    };
    ctrl.dojo_library().save(&custom_prob).unwrap();
    ctrl.config.coach.backend = kata_core::CoachBackend::OpenAiCompat;
    ctrl.config.coach.api_base_url = "https://api.example.com/v1".into();
    ctrl.config.coach.api_model = "agnes-3.0-flash".into();
    ctrl.config.coach.api_key = "wk-fake-secret-00000000".into();
    ctrl.config.coach.prompt_lang = "zh-CN".into();
    ctrl.dispatch(UserAction::OpenDojoProblem("custom_order_test".into()));
    let e6 = Move::from_gtp("E6", Color::Black).unwrap().coords.unwrap();
    ctrl.dispatch(UserAction::PlayDojoMove(e6));
    ctrl.dispatch(UserAction::ExplainDojoProblem);
    let pending = ctrl.coach.pending_job.take().expect("dojo coach job");
    assert!(
        pending.request.user_prompt.contains("E6"),
        "expected 【正解】 E6 in prompt: {}",
        pending.request.user_prompt
    );
    assert!(
        !pending.request.user_prompt.contains("参考正解首手：D4"),
        "must never cite 【失败】 child D4 as correct move"
    );
    // On the BEFORE-move board, E6 has 1 enemy stone (E5) orthogonally adjacent;
    // after-move E5 is captured so after-move would report 0 enemy stones!
    let facts = ctrl.coach.facts.as_ref().expect("before-move facts");
    assert_eq!(facts.touch_facts.enemy_adjacent, 1, "facts must be computed BEFORE capture");

    // 6. P2-7 & P2-5: OGS lock exits draft & freezes play clock; Play history review freezes clock.
    ctrl.mode = AppMode::Play;
    ctrl.config.timer.main_time = 0;
    ctrl.config.timer.byo_length = 10;
    ctrl.config.timer.byo_periods = 3;
    ctrl.reset_clocks();
    ctrl.game
        .play(Move::play(Color::White, 5, 5), true)
        .expect("empty intersection in AncientArea game");
    ctrl.dispatch(UserAction::Undo(1));
    assert!(!ctrl.is_play_clock_running(), "history review in Play must freeze clock");
    ctrl.dispatch(UserAction::Redo(1));
    assert!(ctrl.is_play_clock_running());
    ctrl.dispatch(UserAction::ToggleDraftMode);
    assert!(ctrl.game.is_in_draft());
    ctrl.dispatch(UserAction::EnterOgsActiveGame {
        game_id: 42,
        player_color: Color::Black,
        opponent_name: "Opp".into(),
    });
    assert!(!ctrl.game.is_in_draft(), "OGS lock must exit draft mode");
    assert!(!ctrl.is_play_clock_running(), "OGS lock must freeze local clock");
    ctrl.dispatch(UserAction::LeaveOgsActiveGame);

    // 7. P1-13: non-Chinese locale status strings contain no Chinese characters.
    ctrl.config.general.lang = "en".into();
    ctrl.dispatch(UserAction::ToggleTimerPause);
    assert!(
        ctrl.status_message.is_ascii(),
        "EN status leaked non-ASCII: {}",
        ctrl.status_message
    );

    let _ = std::fs::remove_dir_all(&dir);
}
