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
    AnalysisResponse, AppMode, Color, Config, Coord, Move, MoveInfo, RecordLibrary, RootInfo,
    mainline_sig,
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
