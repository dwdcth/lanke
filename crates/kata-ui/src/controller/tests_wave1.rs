//! Wave 1 Track 1D regression tests: timer/minimal-use, prune, PV sequence,
//! AI wrapper robustness, re-analysis alignment, visits accounting, ponder
//! hints, tsumego attach, alternative refine, engine hot-update/restart,
//! teaching loss grid, rules editing, setup position, contribute mode and
//! multi-format game loading. All MockEngine-style (see `tests.rs` doubles),
//! temp-dir isolated, no network, no subprocesses.

use std::sync::Arc;
use std::sync::mpsc;

use kata_ai::AiMoveDecision;
use kata_core::{AppMode, Color, Coord, Move, NodeId, PlayerType, Ruleset};
use kata_engine::EngineEvent;
#[cfg(unix)]
use kata_engine::contribute::KataGoContributeEngine;
use kata_engine::contribute::{ContributeEvent, ContributeGameInfo};

use super::tests::*;
use crate::actions::{ExtraAnalysisKind, UserAction};
use crate::controller::AppController;
use crate::controller::analysis::AiStep;

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir()
        .join("kata-ui-tests-wave1")
        .join(format!("{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    dir
}

// ---------------------------------------------------------------------
// 1. M8-38/M9-48/M10-04 — timer pause & minimal_use
// ---------------------------------------------------------------------

#[test]
fn minimal_use_blocks_second_fast_move() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.mode = AppMode::Play;
    ctrl.config.timer.minimal_use = 5;
    // First move: no turn is running yet -> never blocked.
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
    assert_eq!(ctrl.game.current, NodeId(1), "first move always allowed");
    assert!(
        !ctrl
            .take_pending_sounds()
            .contains(&crate::controller::SoundEffect::Boing)
    );
    // Second move comes "instantly" (elapsed ~0 < 5): blocked with a boing.
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(4, 4)));
    assert_eq!(ctrl.game.current, NodeId(1), "too-fast move rejected");
    assert!(ctrl.status_message.contains("请思考 5 秒"));
    let sounds = ctrl.take_pending_sounds();
    assert_eq!(sounds, vec![crate::controller::SoundEffect::Boing]);
}

#[test]
fn minimal_use_allows_move_after_elapsed() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.mode = AppMode::Play;
    ctrl.config.timer.minimal_use = 5;
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
    // Simulate having thought for long enough (accumulated by tick_timers).
    ctrl.move_start_elapsed = 10.0;
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(4, 4)));
    assert_eq!(
        ctrl.game.current,
        NodeId(2),
        "move after enough time allowed"
    );
    assert!(
        !ctrl
            .take_pending_sounds()
            .contains(&crate::controller::SoundEffect::Boing)
    );
    // The new turn restarts from zero.
    assert_eq!(ctrl.move_start_elapsed, 0.0);
}

#[test]
fn minimal_use_zero_never_blocks_and_pass_is_gated_too() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.mode = AppMode::Play;
    ctrl.dispatch(UserAction::Pass);
    assert_eq!(ctrl.game.current, NodeId(1));
    // With minimal_use set, a fast pass is blocked like a stone.
    ctrl.config.timer.minimal_use = 5;
    ctrl.dispatch(UserAction::Pass);
    assert_eq!(ctrl.game.current, NodeId(1), "fast pass rejected");
    assert_eq!(
        ctrl.take_pending_sounds(),
        vec![crate::controller::SoundEffect::Boing]
    );
}

#[test]
fn timer_pause_freezes_clocks_and_gate() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.mode = AppMode::Play;
    ctrl.config.timer.main_time = 10;
    ctrl.reset_clocks(); // clocks snapshot the timer config at construction
    let before = ctrl.clocks[ctrl.game.next_player().index()].main_left;
    let _ = ctrl.tick_timers(1.0);
    assert!(
        ctrl.clocks[0].main_left < before,
        "clock runs while unpaused"
    );
    // Paused: no further countdown, and the minimal-use gate is disabled
    // (upstream badukpan.py:188 `not self.controls.timer.paused`).
    ctrl.dispatch(UserAction::ToggleTimerPause);
    assert!(ctrl.timer_paused);
    let frozen = ctrl.clocks[0].main_left;
    assert_eq!(ctrl.tick_timers(5.0), crate::controller::ClockSound::None);
    assert_eq!(
        ctrl.clocks[0].main_left, frozen,
        "clock frozen while paused"
    );
    ctrl.config.timer.minimal_use = 5;
    ctrl.turn_start = None; // not needed: paused disables the gate anyway
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(2, 2)));
    assert_eq!(
        ctrl.game.current,
        NodeId(1),
        "paused timer disables the gate"
    );
    ctrl.dispatch(UserAction::ToggleTimerPause);
    assert!(!ctrl.timer_paused);
}

// ---------------------------------------------------------------------
// 2. M2-13 — prune branch
// ---------------------------------------------------------------------

#[test]
fn prune_branch_keeps_only_path_to_node() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(5, 5)));
    ctrl.dispatch(UserAction::JumpToNode(NodeId(0)));
    // A second, competing first move creates a sibling branch.
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(7, 7)));
    assert_eq!(ctrl.game.tree.node(NodeId(0)).children.len(), 2);
    ctrl.dispatch(UserAction::PruneBranch(NodeId(2)));
    assert_eq!(
        ctrl.game.tree.node(NodeId(0)).children,
        vec![NodeId(1)],
        "pruning keeps only the path to the selected node"
    );
    assert_eq!(ctrl.game.tree.node(NodeId(1)).children, vec![NodeId(2)]);
    assert!(ctrl.status_message.contains("剪枝"));
    // The root has no parent: pruning it fails cleanly.
    ctrl.dispatch(UserAction::PruneBranch(NodeId(0)));
    assert!(ctrl.status_message.contains("失败"));
}

// ---------------------------------------------------------------------
// 3. M8-30 — play PV sequence
// ---------------------------------------------------------------------

#[test]
fn play_pv_sequence_plays_and_analyzes_each_move() {
    let (mut ctrl, engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    let before = engine.requests().len();
    let pv = vec![
        Move::play(Color::Black, 4, 4),
        Move::play(Color::White, 3, 3),
        Move::play(Color::Black, 2, 2),
    ];
    ctrl.dispatch(UserAction::PlayPvSequence(pv));
    assert_eq!(ctrl.game.current, NodeId(3), "PV played to its end");
    // Every PV node got a fast analysis (upstream badukpan.py:124-132).
    assert_eq!(engine.requests().len(), before + 3);
    // A PV that hits an illegal move stops there instead of erroring.
    let pv2 = vec![
        Move::play(Color::White, 8, 8),
        Move::play(Color::Black, 4, 4), // occupied -> stop
        Move::play(Color::White, 1, 1),
    ];
    let before2 = engine.requests().len();
    ctrl.dispatch(UserAction::PlayPvSequence(pv2));
    assert_eq!(
        engine.requests().len(),
        before2 + 1,
        "stops at illegal move"
    );
    assert_eq!(
        ctrl.game
            .tree
            .node(NodeId(4))
            .primary_move()
            .unwrap()
            .coords,
        Some(Coord::new(8, 8))
    );
    assert!(ctrl.game.tree.node(NodeId(4)).children.is_empty());
}

// ---------------------------------------------------------------------
// 4. M6-22 — AI wrapper robustness
// ---------------------------------------------------------------------

#[test]
fn unknown_ai_strategy_falls_back_to_default() {
    let (mut ctrl, engine, _pump) = controller_with_engine(StrategyBehavior::SelectFromAnalysis);
    {
        let info = ctrl.game.player_info_mut(Color::Black);
        info.player_type = PlayerType::Ai;
        info.subtype = "ai:doesnotexist".to_string();
    }
    let before = engine.requests().len();
    ctrl.dispatch(UserAction::RequestAiMove);
    // The fallback strategy still ran (query sent) and the status explains.
    assert!(engine.requests().len() > before, "fallback still queries");
    assert!(ctrl.status_message.contains("ai:doesnotexist"));
    assert!(ctrl.status_message.contains("ai:default"));
}

#[test]
fn stale_ai_decision_is_discarded_not_grafted() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
    let node = NodeId(1);
    // Navigate away: the decision for `node` is now stale.
    ctrl.dispatch(UserAction::JumpToNode(NodeId(0)));
    let decision = AiMoveDecision {
        mv: Move::play(Color::White, 4, 4),
        thoughts: "stale".into(),
    };
    let step = ctrl.play_ai_decision(node, decision);
    assert!(matches!(step, AiStep::Stopped));
    assert!(
        ctrl.game.tree.node(node).children.is_empty(),
        "stale decision must not graft a branch"
    );
    assert!(ctrl.status_message.contains("丢弃"));
}

// ---------------------------------------------------------------------
// 5. M7-09 — whole-game re-analysis alignment
// ---------------------------------------------------------------------

#[test]
fn reanalyze_range_uses_move_numbers_and_lowest_priority() {
    let (mut ctrl, engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(5, 5)));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(2, 2)));
    let before = engine.requests().len();
    ctrl.dispatch(UserAction::ReAnalyzeGame {
        visits: 17,
        mistakes_only: false,
        move_range: Some((1, 2)),
    });
    let all_reqs = engine.requests();
    let fresh: Vec<&RecordedRequest> = all_reqs[before..].iter().collect();
    // Moves 1..=2 live at depths 2 and 3 (popup numbers are depth-1).
    assert_eq!(fresh.len(), 2, "exactly the two in-range nodes");
    assert_eq!(fresh[0].node, NodeId(2));
    assert_eq!(fresh[1].node, NodeId(3));
    assert!(fresh.iter().all(|r| r.visits == Some(17)));
    assert!(
        fresh.iter().all(|r| r.priority == -1_000_000),
        "game re-analysis uses the literal -1_000_000 priority"
    );
    // A reversed range is normalized (upstream game.py:616-617).
    let before2 = engine.requests().len();
    ctrl.dispatch(UserAction::ReAnalyzeGame {
        visits: 17,
        mistakes_only: false,
        move_range: Some((2, 1)),
    });
    assert_eq!(
        engine.requests().len() - before2,
        2,
        "reversed range swapped"
    );
}

// ---------------------------------------------------------------------
// 6. M5-27 — visits accounting
// ---------------------------------------------------------------------

#[test]
fn visits_none_resolves_like_the_engine() {
    let (mut ctrl, engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.config.engine.fast_visits = 7;
    ctrl.config.engine.max_visits = 500;
    let root = ctrl.game.current;
    ctrl.analyze_node(root, true, kata_core::PRIORITY_DEFAULT);
    assert_eq!(ctrl.game.tree.node(root).analysis_visits_requested, 7);
    let other = ctrl
        .game
        .tree
        .play_child(root, Move::play(Color::Black, 2, 2));
    ctrl.game.set_current_node(other).unwrap();
    ctrl.analyze_node(other, false, kata_core::PRIORITY_DEFAULT);
    assert_eq!(
        ctrl.game.tree.node(other).analysis_visits_requested,
        500,
        "non-fast queries track max_visits"
    );
    // fast_visits == 0 -> fall back to max_visits (engine.py:477-479).
    ctrl.config.engine.fast_visits = 0;
    let third = ctrl
        .game
        .tree
        .play_child(other, Move::play(Color::White, 6, 6));
    ctrl.game.set_current_node(third).unwrap();
    ctrl.analyze_node(third, true, kata_core::PRIORITY_DEFAULT);
    assert_eq!(ctrl.game.tree.node(third).analysis_visits_requested, 500);
    assert!(engine.requests().iter().all(|r| r.visits.is_none()));
}

// ---------------------------------------------------------------------
// 7. M7-12 — ponder enables hints
// ---------------------------------------------------------------------

#[test]
fn toggle_ponder_enables_hints_overlay_for_current_mode() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.config.ui_state.analyze_overlays.hints = false;
    ctrl.config.ui_state.play_overlays.hints = false;
    ctrl.dispatch(UserAction::TogglePonder);
    assert!(ctrl.pondering);
    assert!(ctrl.config.ui_state.analyze_overlays.hints);
    assert!(!ctrl.config.ui_state.play_overlays.hints, "per-mode");
    ctrl.dispatch(UserAction::TogglePonder);
    assert!(!ctrl.pondering);
    ctrl.mode = AppMode::Play;
    ctrl.dispatch(UserAction::TogglePonder);
    assert!(ctrl.config.ui_state.play_overlays.hints);
}

// ---------------------------------------------------------------------
// 8. M1-23/M7-11 — tsumego frame attaches into the current tree
// ---------------------------------------------------------------------

#[test]
fn tsumego_frame_attaches_child_and_preserves_original() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    // A small corner problem (cf. kata-core tsumego tests).
    for (x, y) in [(1, 1), (1, 2), (2, 1), (0, 1), (1, 0)] {
        ctrl.dispatch(UserAction::PlayIntersection(Coord::new(x, y)));
    }
    let parent = ctrl.game.current;
    let children_before = ctrl.game.tree.node(parent).children.clone();
    ctrl.dispatch(UserAction::ApplyTsumegoFrame {
        ko: false,
        margin: 2,
    });
    let current = ctrl.game.current;
    assert_ne!(current, parent, "moved onto the frame node");
    assert!(current.0 > parent.0);
    assert!(
        ctrl.game.tree.node(parent).children.contains(&current),
        "frame is a child of the previous current node"
    );
    assert!(!ctrl.game.tree.node(current).placements.is_empty());
    assert!(ctrl.game.region_of_interest.is_some());
    assert_eq!(ctrl.mode, AppMode::Analyze);
    // The original record survives: navigate back and the moves are there.
    ctrl.dispatch(UserAction::JumpToNode(parent));
    assert_eq!(ctrl.game.current, parent);
    assert_eq!(
        ctrl.game.tree.node(parent).children.len(),
        children_before.len() + 1
    );
    assert!(
        ctrl.game
            .board
            .stones()
            .iter()
            .any(|m| m.coords == Some(Coord::new(1, 1)))
    );
}

// ---------------------------------------------------------------------
// 9. M7-04 — alternative refine round
// ---------------------------------------------------------------------

#[test]
fn alternative_result_merges_then_refines_thin_candidates() {
    let (mut ctrl, engine, pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.config.engine.fast_visits = 100; // fake moves carry 40 visits (<100)
    ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Alternative));
    let alternative_reqs = engine.requests().len();
    assert_eq!(alternative_reqs, 1, "one find-alternatives query");
    // Deliver the alternatives result (two moves merged in).
    let response = fake_response("alt", 0.5, 0.5, &[("E5", 0.5, 0), ("C3", -0.2, 1)]);
    pump.push(EngineEvent::AnalysisResult {
        query_id: kata_engine::QueryId("alt".into()),
        node_id: ctrl.game.current,
        generation: 0,
        response: Box::new(response),
        partial: false,
        refine_move: None,
        find_alternatives: true,
        region_of_interest: None,
        ai_request_id: None,
    });
    pump.drain_into(&mut ctrl, 5);
    let reqs = engine.requests();
    let refines: Vec<&RecordedRequest> = reqs[alternative_reqs..].iter().collect();
    assert_eq!(refines.len(), 2, "both thin candidates refined");
    assert!(refines.iter().all(|r| r.visits == Some(100)));
    assert!(
        refines
            .iter()
            .all(|r| r.priority == kata_core::PRIORITY_EQUALIZE)
    );
    // No runaway: the pump drained to quiescence without new find-alternatives.
    assert!(
        reqs.iter()
            .all(|r| !r.find_alternatives || r.seq <= alternative_reqs as u64),
        "refine answers never re-trigger the alternative query"
    );
}

// ---------------------------------------------------------------------
// 10. M5-45/M5-46 — engine restart & hot config update
// ---------------------------------------------------------------------

#[test]
fn engine_hot_update_keeps_engine_object() {
    let (mut ctrl, engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    let ptr_before = ctrl.engine.clone().unwrap();
    let mut new_config = ctrl.config.engine.clone();
    new_config.max_visits = 1234;
    new_config.fast_visits = 55;
    ctrl.dispatch(UserAction::UpdateEngineConfig(new_config.clone()));
    assert!(
        Arc::ptr_eq(&ptr_before, &ctrl.engine.clone().unwrap()),
        "numeric-only changes hot-update in place"
    );
    assert_eq!(ctrl.config.engine.max_visits, 1234);
    // A process-level change rebuilds the engine instead.
    let mut rebuild = new_config.clone();
    rebuild.backend = "local".to_string();
    rebuild.katago = "/nonexistent/katago-for-tests".to_string();
    ctrl.dispatch(UserAction::UpdateEngineConfig(rebuild));
    assert!(
        !ctrl
            .engine
            .as_ref()
            .is_some_and(|e| Arc::ptr_eq(&ptr_before, e)),
        "process changes replace the engine"
    );
    assert_eq!(
        engine.requests().len(),
        0,
        "no queries on the torn-down engine"
    );
}

#[test]
fn restart_engine_rebuilds_and_requeues_missing_analysis() {
    let (mut ctrl, _engine, pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    // Wire a sink so `ensure_engine` can report creation failures (the
    // recovery path) — `install_engine` alone leaves it unset.
    let (pump0, sink0) = EventPump::new();
    ctrl.attach_engine_sink(sink0);
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
    // Let the played node's analysis land so only the root is missing (the
    // installed engine reports through its own `pump`, not `pump0`).
    pump.drain_into(&mut ctrl, 5);
    // Isolation: pin an explicitly nonexistent binary. The default (empty)
    // katago path makes `find_katago` search PATH — on a machine with a real
    // KataGo the rebuild would spawn it (and touch real data dirs) instead of
    // failing cleanly here.
    ctrl.config.engine.katago = "/nonexistent/katago-for-tests".into();
    ctrl.dispatch(UserAction::RestartEngine);
    assert!(ctrl.engine.is_none());
    assert!(ctrl.engine_recovery.is_some());
    let _ = pump0;
    // The success branch requeues every node without analysis — the exact
    // `analyze_all_nodes(true, false)` call RestartEngine makes once the
    // rebuilt engine is up (a real create cannot succeed in the sandbox, so
    // emulate the recovered engine being installed).
    let (pump2, sink2) = EventPump::new();
    let handler: RequestHandler = Arc::new(|req: &RecordedRequest| {
        Some(analysis_event(
            req.node,
            fake_response(&format!("R{}", req.seq), 0.5, 0.5, &[("E5", 0.5, 0)]),
            req.ai_request_id,
        ))
    });
    let engine2 = TestEngine::new(sink2, handler);
    ctrl.install_engine(engine2.clone());
    ctrl.analyze_all_nodes(true, false);
    let _ = pump2;
    // Node 1 has analysis already (from the first engine's synchronous mock);
    // node 0 (root) was never analyzed and must be requeued.
    let nodes: Vec<NodeId> = engine2.requests().iter().map(|r| r.node).collect();
    assert!(nodes.contains(&NodeId(0)));
    assert!(!nodes.contains(&NodeId(1)), "analyzed nodes are left alone");
}

// ---------------------------------------------------------------------
// 11. M6-19/M8-19 — teaching loss grid
// ---------------------------------------------------------------------

#[test]
fn teaching_undo_computes_loss_grid_then_move_clears_it() {
    let (pump, sink) = EventPump::new();
    let handler: RequestHandler = Arc::new(|req: &RecordedRequest| {
        // Root is even and fully black-owned; the blunder flips it to white.
        // Later moves are calm so they do not re-trigger the undo.
        let (score, ownership) = if req.node == NodeId(0) {
            (0.0, vec![0.5f32; 81])
        } else if req.node == NodeId(1) {
            (-20.0, vec![-0.5f32; 81])
        } else {
            (-0.1, vec![0.4f32; 81])
        };
        let mut response = fake_response(&format!("T{}", req.seq), score, 0.5, &[("E5", score, 0)]);
        response.ownership = Some(ownership);
        Some(analysis_event(req.node, response, req.ai_request_id))
    });
    let engine = TestEngine::new(sink, handler);
    let mut ctrl = AppController::new(test_config());
    ctrl.install_engine(engine.clone());
    ctrl.mode = AppMode::Play;
    {
        let info = ctrl.game.player_info_mut(Color::Black);
        info.subtype = "game:teach".to_string();
    }
    pump.push(analysis_event(
        NodeId(0),
        {
            let mut r = fake_response("root", 0.0, 0.5, &[("E5", 0.0, 0)]);
            r.ownership = Some(vec![0.5f32; 81]);
            r
        },
        None,
    ));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(0, 0)));
    pump.drain_into(&mut ctrl, 10);
    assert!(ctrl.teaching_loss_grid.is_some(), "loss grid computed");
    // Black moved and lost everything: diff = -1 per point, sign -1 -> +1.
    let grid = ctrl.teaching_loss_grid.clone().unwrap();
    assert_eq!(grid.len(), 81);
    assert!(grid.iter().all(|&v| (v - 1.0).abs() < 1e-6));
    // The next move clears it.
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(8, 8)));
    assert!(ctrl.teaching_loss_grid.is_none());
}

// ---------------------------------------------------------------------
// 12. M9-12 — edit game rules
// ---------------------------------------------------------------------

#[test]
fn edit_game_rules_updates_root_and_reanalyzes() {
    let (mut ctrl, engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
    let before = engine.requests().len();
    // Values differ from both the old (japanese/6.5) and the new
    // (chinese/7.5) default rules, so the edit is a real change under either.
    ctrl.dispatch(UserAction::EditGameRules {
        komi: 0.5,
        handicap: 0,
        ruleset: Ruleset::Japanese,
        black_name: "黑棋手".into(),
        white_name: "白棋手".into(),
        clear_cache: false,
    });
    let root = ctrl.game.tree.root;
    assert_eq!(ctrl.game.tree.node(root).get_property("KM"), Some("0.5"));
    assert_eq!(
        ctrl.game.tree.node(root).get_property("RU"),
        Some("japanese")
    );
    // The tree's effective komi moves with the root property.
    assert!((ctrl.game.tree.komi - 0.5).abs() < 1e-9);
    // Player names are mirrored into the root PB/PW properties.
    assert_eq!(ctrl.game.tree.node(root).get_property("PB"), Some("黑棋手"));
    assert_eq!(ctrl.game.tree.node(root).get_property("PW"), Some("白棋手"));
    assert_eq!(ctrl.game.player_info(Color::Black).name, "黑棋手");
    assert_eq!(ctrl.game.player_info(Color::White).name, "白棋手");
    assert!(engine.requests().len() > before, "re-analysis requeued");
    assert!(ctrl.status_message.contains("重新分析"));
    // No change -> no re-analysis.
    let before2 = engine.requests().len();
    ctrl.dispatch(UserAction::EditGameRules {
        komi: 0.5,
        handicap: 0,
        ruleset: Ruleset::Japanese,
        black_name: String::new(),
        white_name: String::new(),
        clear_cache: false,
    });
    assert_eq!(
        engine.requests().len(),
        before2,
        "no-op edit analyzes nothing"
    );
    // Empty names CLEAR the root PB/PW properties (upstream clear_property).
    assert_eq!(ctrl.game.tree.node(root).get_property("PB"), None);
    assert_eq!(ctrl.game.tree.node(root).get_property("PW"), None);
    assert_eq!(ctrl.game.player_info(Color::Black).name, "");
}

// ---------------------------------------------------------------------
// 13. M2-19/M7-14 — setup position
// ---------------------------------------------------------------------

#[test]
fn setup_position_selfplays_until_target_depth() {
    // The engine answers each position with a different single top move —
    // a real engine never suggests an occupied intersection.
    let (pump, sink) = EventPump::new();
    let handler: RequestHandler = Arc::new(|req: &RecordedRequest| {
        let gtps = ["E5", "D4", "C3", "F5", "G7"];
        let gtp = gtps[(req.seq as usize - 1) % gtps.len()];
        let response = fake_response(&format!("T{}", req.seq), 0.5, 0.5, &[(gtp, 0.5, 0)]);
        Some(analysis_event(req.node, response, req.ai_request_id))
    });
    let engine = TestEngine::new(sink, handler);
    let mut ctrl = AppController::new(test_config());
    ctrl.install_engine(engine.clone());
    ctrl.dispatch(UserAction::SetupPosition {
        until_move: 3,
        target_b_advantage: 5.0,
    });
    assert!(ctrl.setup_position.is_some());
    assert!(ctrl.status_message.contains("0/3"));
    pump.drain_into(&mut ctrl, 10);
    assert!(ctrl.setup_position.is_none(), "run finished");
    assert!(
        ctrl.status_message.contains("摆局完成"),
        "status={}",
        ctrl.status_message
    );
    assert_eq!(ctrl.game.current, NodeId(3), "three setup moves played");
    let reqs = engine.requests();
    assert!(reqs.iter().all(|r| r.visits == Some(25)), "visit floor 25");
    for depth in 1..=3 {
        let thoughts = &ctrl.game.tree.node(NodeId(depth)).ai_thoughts;
        assert!(
            thoughts.contains("AI self-play"),
            "thoughts at depth {depth}"
        );
    }
    // The moves are real board moves on the main line.
    assert_eq!(ctrl.game.tree.ordered_children(NodeId(0)), vec![NodeId(1)]);
}

// ---------------------------------------------------------------------
// 14. M5-52/M5-54/M5-55 — contribute mode
// ---------------------------------------------------------------------

fn contribute_info(game_id: &str, moves: &[(&str, &str)]) -> ContributeGameInfo {
    ContributeGameInfo {
        game_id: game_id.to_string(),
        board_x: 9,
        board_y: 9,
        initial_stones: vec![],
        moves: moves
            .iter()
            .map(|(p, m)| (p.to_string(), m.to_string()))
            .collect(),
        komi: 7.0,
        rules: serde_json::json!({"rules": "japanese", "komi": 7.0}),
        black_player: "Black".into(),
        white_player: "White".into(),
        turn_number: moves.len(),
        root_visits: 12,
    }
}

fn contribute_ctrl() -> (AppController, mpsc::Sender<ContributeEvent>) {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    let (tx, rx) = mpsc::channel();
    ctrl.contribute.event_rx = Some(rx);
    (ctrl, tx)
}

#[test]
fn contribute_start_requires_credentials() {
    let (mut ctrl, _e, _p) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.config.contribute.username = String::new();
    ctrl.config.contribute.password = String::new();
    ctrl.dispatch(UserAction::StartContribute);
    assert!(ctrl.contribute.engine.is_none());
    // Status is the translated (or fallback-id) message itself.
    assert_eq!(
        ctrl.status_message,
        crate::i18n::tr_ui(
            ctrl.config.general.parsed_lang(),
            "contrib:need-credentials"
        )
    );
}

#[test]
fn contribute_start_missing_katago_fails_cleanly() {
    let (mut ctrl, _e, _p) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.config.contribute.username = "user".into();
    ctrl.config.contribute.password = "pass".into();
    ctrl.config.contribute.katago = "/nonexistent/katago-contribute-test".into();
    ctrl.contribute_data_dir = Some(temp_dir("contrib-nokatago"));
    ctrl.dispatch(UserAction::StartContribute);
    assert!(ctrl.contribute.engine.is_none());
    // The exact error text varies with the io error; require the start-failed
    // message shape (never the plain "starting" one).
    let lang = ctrl.config.general.parsed_lang();
    assert_ne!(
        ctrl.status_message,
        crate::i18n::tr_ui(lang, "contrib:starting")
    );
    assert!(!ctrl.status_message.is_empty());
}

#[cfg(unix)]
#[test]
fn contribute_gui_lock_blocks_game_changes_allows_navigation() {
    let (mut ctrl, _e, _p) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
    // Build an engine around a fake (never spawned) executable: `new` only
    // assembles the argv — we never call `start`, so nothing spawns.
    let dir = temp_dir("contrib-lock");
    let exe = dir.join("fake-katago");
    std::fs::write(&exe, "#!/bin/sh\nexit 0\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (tx, rx) = mpsc::channel();
    let sink: kata_engine::contribute::ContributeEventSink =
        Arc::new(move |ev: ContributeEvent| {
            let _ = tx.send(ev);
        });
    let mut cc = ctrl.config.contribute.clone();
    cc.katago = exe.to_string_lossy().into_owned();
    let engine =
        KataGoContributeEngine::new(&cc, &dir, sink).expect("fake executable assembles argv");
    ctrl.contribute.engine = Some(engine);
    ctrl.contribute.event_rx = Some(rx);
    assert!(ctrl.contribute.gui_locked());
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(5, 5)));
    assert_eq!(ctrl.game.current, NodeId(1), "move dropped");
    assert_eq!(ctrl.status_message, "贡献模式已锁定");
    ctrl.dispatch(UserAction::Pass);
    assert_eq!(ctrl.game.current, NodeId(1), "pass dropped");
    ctrl.dispatch(UserAction::NewGame(crate::actions::NewGameParams {
        board_size: kata_core::BoardSize::square(9),
        komi: 7.5,
        handicap: 0,
        ruleset: Ruleset::Japanese,
        black_type: PlayerType::Human,
        black_subtype: "game:normal".into(),
        white_type: PlayerType::Human,
        white_subtype: "game:normal".into(),
        black_name: None,
        white_name: None,
    }));
    assert_eq!(ctrl.game.current, NodeId(1), "new game dropped");
    // Navigation stays available.
    ctrl.dispatch(UserAction::Undo(1));
    assert_eq!(ctrl.game.current, NodeId(0), "undo allowed under the lock");
}

#[test]
fn contribute_pump_creates_games_and_display_picks_longest() {
    let (mut ctrl, tx) = contribute_ctrl();
    tx.send(ContributeEvent::GameUpdate {
        info: contribute_info("g1", &[("B", "D4")]),
        analysis: fake_response("g1", 0.5, 0.5, &[("E5", 0.5, 0)]),
    })
    .unwrap();
    tx.send(ContributeEvent::GameUpdate {
        info: contribute_info("g2", &[("B", "D4"), ("W", "E5"), ("B", "C3")]),
        analysis: fake_response("g2", 0.5, 0.5, &[("E5", 0.5, 0)]),
    })
    .unwrap();
    ctrl.pump_contribute_events();
    assert_eq!(ctrl.contribute.active_games.len(), 2);
    // g2 keeps streaming: its display cursor lags behind with 2 moves left.
    // (Coordinates must be valid 9x9 points: kata-core's sync_branch now
    // validates the whole line on a scratch board and rejects the update
    // otherwise.)
    tx.send(ContributeEvent::GameUpdate {
        info: contribute_info(
            "g2",
            &[
                ("B", "D4"),
                ("W", "E5"),
                ("B", "C3"),
                ("W", "G7"),
                ("B", "C7"),
            ],
        ),
        analysis: fake_response("g2b", 0.5, 0.5, &[("E5", 0.5, 0)]),
    })
    .unwrap();
    ctrl.pump_contribute_events();
    ctrl.tick_contribute(0.0);
    assert_eq!(
        ctrl.contribute.showing_game.as_deref(),
        Some("g2"),
        "game with most moves left is shown"
    );
    assert_eq!(ctrl.game.tree.board_size, kata_core::BoardSize::square(9));
    // The showing-game status is the translated template with the gid and
    // remaining-move count filled in (raw id while the entry is missing).
    let lang = ctrl.config.general.parsed_lang();
    assert_eq!(
        ctrl.status_message,
        crate::i18n::tr_ui(lang, "contrib:showing-game")
            .replace("{gid}", "g2")
            .replace("{n}", "2")
    );
}

#[test]
fn contribute_tick_advances_at_movespeed() {
    let (mut ctrl, tx) = contribute_ctrl();
    ctrl.config.contribute.movespeed = 2.0;
    tx.send(ContributeEvent::GameUpdate {
        info: contribute_info("g1", &[("B", "D4")]),
        analysis: fake_response("g1a", 0.5, 0.5, &[("E5", 0.5, 0)]),
    })
    .unwrap();
    ctrl.pump_contribute_events();
    ctrl.tick_contribute(0.0); // pick the game
    let shown = ctrl.game.current;
    // More moves stream in: current node now has a child to redo into.
    tx.send(ContributeEvent::GameUpdate {
        info: contribute_info("g1", &[("B", "D4"), ("W", "E5")]),
        analysis: fake_response("g1b", 0.5, 0.5, &[("E5", 0.5, 0)]),
    })
    .unwrap();
    ctrl.pump_contribute_events();
    assert_eq!(ctrl.game.current, shown, "update alone does not advance");
    // Under the movespeed cadence: no advance.
    ctrl.tick_contribute(1.0);
    assert_eq!(ctrl.game.current, shown);
    // Past movespeed (default 2.0s): advance one move.
    ctrl.tick_contribute(1.5);
    assert_ne!(ctrl.game.current, shown, "advanced one move");
    assert_eq!(ctrl.contribute.last_advance, 0.0);
}

#[test]
fn contribute_finished_game_saves_sgf_and_rotates() {
    let dir = temp_dir("contrib-save");
    let (mut ctrl, tx) = contribute_ctrl();
    ctrl.config.contribute.savesgf = true;
    ctrl.config.contribute.savepath = dir.to_string_lossy().into_owned();
    tx.send(ContributeEvent::GameUpdate {
        info: contribute_info("g1", &[("B", "D4"), ("W", "pass")]),
        analysis: fake_response("g1", 0.5, 0.5, &[("pass", 0.5, 0)]),
    })
    .unwrap();
    ctrl.pump_contribute_events();
    ctrl.tick_contribute(0.0); // pick & show
    // The shown position is a pass whose analysis prefers pass: the second
    // pass is auto-played, the game ends, and after SHOW_RESULT_TIME (5s)
    // the game is saved and dropped.
    ctrl.tick_contribute(6.0);
    assert!(ctrl.contribute.finished_games.contains("g1"));
    assert!(!ctrl.contribute.active_games.contains_key("g1"));
    assert!(ctrl.contribute.showing_game.is_none());
    let saved = dir.join("g1.sgf");
    assert!(saved.is_file(), "sgf written to the configured savepath");
    let content = std::fs::read_to_string(&saved).unwrap();
    assert!(content.contains("PB[Black]"), "player names preserved");
}

#[test]
fn contribute_server_error_scrubs_password() {
    let (mut ctrl, tx) = contribute_ctrl();
    ctrl.config.contribute.password = "s3cret-pw".into();
    tx.send(ContributeEvent::ServerError(
        "Server returned error: auth failed for s3cret-pw!".into(),
    ))
    .unwrap();
    ctrl.pump_contribute_events();
    assert!(ctrl.status_message.contains("***"));
    assert!(!ctrl.status_message.contains("s3cret-pw"));
}

#[test]
fn contribute_died_clears_engine_but_keeps_games() {
    let (mut ctrl, tx) = contribute_ctrl();
    tx.send(ContributeEvent::GameUpdate {
        info: contribute_info("g1", &[("B", "D4")]),
        analysis: fake_response("g1", 0.5, 0.5, &[("E5", 0.5, 0)]),
    })
    .unwrap();
    ctrl.pump_contribute_events();
    tx.send(ContributeEvent::Died { exit_code: Some(1) })
        .unwrap();
    ctrl.pump_contribute_events();
    assert!(ctrl.contribute.engine.is_none());
    assert_eq!(ctrl.contribute.active_games.len(), 1, "display data kept");
    assert!(!ctrl.contribute.gui_locked());
}

#[test]
fn contribute_stop_restores_saved_game() {
    let (mut ctrl, _e, _p) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
    // Emulate an engaged contribute state without any subprocess: stop() on
    // a never-started engine is a no-op, and no engine works too.
    ctrl.contribute.saved_game = Some(ctrl.game.clone());
    // Replace the displayed game with a fresh contribute-style game.
    ctrl.game = kata_core::Game::new(kata_core::BoardSize::square(9), 7.0, Ruleset::Japanese, 0);
    ctrl.dispatch(UserAction::StopContribute);
    assert!(ctrl.contribute.engine.is_none());
    assert!(ctrl.contribute.saved_game.is_none());
    assert_eq!(
        ctrl.game.current,
        NodeId(1),
        "user's game restored after stopping"
    );
    assert_eq!(
        ctrl.game
            .tree
            .node(NodeId(1))
            .primary_move()
            .unwrap()
            .coords,
        Some(Coord::new(3, 3))
    );
}

// ---------------------------------------------------------------------
// 15. M3-09/M9-26/M10-26/M4-03 — multi-format loading with options
// ---------------------------------------------------------------------

fn write_temp_sgf(tag: &str, ext: &str, bytes: &[u8]) -> std::path::PathBuf {
    let dir = temp_dir("load");
    let path = dir.join(format!("{tag}-{}.{ext}", std::process::id()));
    std::fs::write(&path, bytes).expect("write sgf");
    path
}

#[test]
fn load_sgf_no_rewind_jumps_to_end_fast_uses_fast_visits() {
    let (mut ctrl, engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    let sgf = "(;GM[1]FF[4]SZ[9]KM[7.5];B[dd];W[ee];B[cc])";
    let path = write_temp_sgf("norewind", "sgf", sgf.as_bytes());
    ctrl.dispatch(UserAction::LoadSgfFileWithOptions {
        path,
        fast_analysis: true,
        rewind: false,
    });
    // rewind=false -> redo(999): current is the LAST mainline node.
    assert_eq!(ctrl.game.current, NodeId(3));
    let reqs = engine.requests();
    assert!(!reqs.is_empty(), "analysis queued for the loaded game");
    // The sgf_load folder default was updated (M4-03).
    assert!(!ctrl.config.general.sgf_load.is_empty());
}

#[test]
fn load_sgf_rewind_true_stays_at_root() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    let sgf = "(;GM[1]FF[4]SZ[9];B[dd];W[ee])";
    let path = write_temp_sgf("rewind", "sgf", sgf.as_bytes());
    ctrl.dispatch(UserAction::LoadSgfFileWithOptions {
        path,
        fast_analysis: false,
        rewind: true,
    });
    assert_eq!(ctrl.game.current, ctrl.game.tree.root);
}

#[test]
fn load_sgf_gbk_encoded_player_name_decodes() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    // GBK bytes for "黑方" between PB[...].
    let mut bytes = b"(;GM[1]FF[4]SZ[9]PB[".to_vec();
    bytes.extend_from_slice(&[0xBA, 0xDA, 0xB7, 0xBD]); // 黑方 in GBK
    bytes.extend_from_slice(b"];B[dd])");
    let path = write_temp_sgf("gbk", "sgf", &bytes);
    ctrl.dispatch(UserAction::LoadSgfFileWithOptions {
        path,
        fast_analysis: false,
        rewind: false,
    });
    assert_eq!(ctrl.game.current, NodeId(1), "GBK file loaded");
    assert!(
        !ctrl.game.player_info(Color::Black).name.is_empty(),
        "player name decoded from GBK"
    );
}

#[test]
fn load_sgf_unknown_extension_treated_as_sgf() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    let sgf = "(;GM[1]FF[4]SZ[9];B[dd])";
    let path = write_temp_sgf("txt", "txt", sgf.as_bytes());
    ctrl.dispatch(UserAction::LoadSgfFileWithOptions {
        path,
        fast_analysis: false,
        rewind: false,
    });
    assert_eq!(
        ctrl.game.current,
        NodeId(1),
        "unknown ext falls back to SGF"
    );
}

#[test]
fn load_ngf_file_via_extension() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    // Cyberoro NGF shape (per kata-core's frozen parser tests).
    let ngf = "AP[uGO]\nSZ[9]\nKM[6.5]\nPB[Black Player]\nPW[White Player]\n;B[cc]\n;W[dd]\n";
    let path = write_temp_sgf("ngf", "ngf", ngf.as_bytes());
    ctrl.dispatch(UserAction::LoadSgfFileWithOptions {
        path,
        fast_analysis: false,
        rewind: false,
    });
    assert_eq!(ctrl.game.current, NodeId(2), "NGF moves loaded");
    assert_eq!(ctrl.game.tree.board_size, kata_core::BoardSize::square(9));
    assert_eq!(ctrl.game.player_info(Color::Black).name, "Black Player");
}

#[test]
fn load_gib_file_via_extension() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    // Tygem GIB shape: STO lines, 19x19 assumed, y flipped to A1 origin.
    let gib = "[GAME INFORMATION]\nSTO 0 1 2 3 3 1\nSTO 1 2 2 15 15 2\n";
    let path = write_temp_sgf("gib", "gib", gib.as_bytes());
    ctrl.dispatch(UserAction::LoadSgfFileWithOptions {
        path,
        fast_analysis: false,
        rewind: false,
    });
    assert_eq!(ctrl.game.current, NodeId(2), "GIB moves loaded");
    assert_eq!(ctrl.game.tree.board_size, kata_core::BoardSize::square(19));
    let n1 = ctrl.game.tree.node(NodeId(1)).primary_move().unwrap();
    assert_eq!(n1, Move::play(Color::Black, 3, 15));
}

#[test]
fn missing_engine_sets_not_installed_and_suppresses_passive_repeat() {
    use crate::controller::EngineRecoveryKind;
    let (_pump, sink) = EventPump::new();
    let mut cfg = kata_core::Config::default();
    cfg.engine.katago = "/nonexistent/katago-missing-test".into();
    let mut ctrl = AppController::new(cfg);
    ctrl.attach_engine_sink(sink);
    // Passive move 1 triggers one-shot NotInstalled recovery.
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
    let first = ctrl
        .take_engine_error()
        .expect("first missing-engine error should prompt");
    assert_eq!(first.kind, EngineRecoveryKind::NotInstalled);
    assert_eq!(ctrl.engine_status, kata_engine::EngineStatus::Stopped);
    assert!(
        !ctrl.status_message.is_empty(),
        "friendly status hint must be populated"
    );
    // Passive move 2 stays suppressed (no repeated modal spam).
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(15, 15)));
    assert!(
        ctrl.take_engine_error().is_none(),
        "second passive move must not re-open missing-engine dialog"
    );
    // Explicit user action resets suppression and re-prompts cleanly.
    ctrl.dispatch(UserAction::RequestAiMove);
    let after_explicit = ctrl
        .take_engine_error()
        .expect("explicit AI action should prompt again");
    assert_eq!(after_explicit.kind, EngineRecoveryKind::NotInstalled);

    ctrl.dispatch(UserAction::RestartEngine);
    let after_restart = ctrl
        .take_engine_error()
        .expect("explicit restart should prompt again");
    assert_eq!(after_restart.kind, EngineRecoveryKind::NotInstalled);
}

#[test]
fn existing_katago_with_missing_model_sets_model_missing() {
    use crate::controller::EngineRecoveryKind;
    let dir = temp_dir("model-missing");
    let fake_exe = if cfg!(windows) {
        dir.join("katago.exe")
    } else {
        dir.join("katago")
    };
    std::fs::write(&fake_exe, b"fake-katago").expect("write fake exe");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&fake_exe).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&fake_exe, perms).expect("chmod");
    }

    let (_pump, sink) = EventPump::new();
    let mut cfg = kata_core::Config::default();
    cfg.engine.katago = fake_exe.to_string_lossy().into_owned();
    cfg.engine.model = "/nonexistent/missing-model.bin.gz".into();
    let mut ctrl = AppController::new(cfg);
    ctrl.attach_engine_sink(sink);

    assert!(!ctrl.ensure_engine());
    let rec = ctrl
        .take_engine_error()
        .expect("missing model should trigger ModelMissing recovery");
    assert_eq!(rec.kind, EngineRecoveryKind::ModelMissing);
    assert_eq!(rec.message, "/nonexistent/missing-model.bin.gz");
    assert_eq!(ctrl.engine_status, kata_engine::EngineStatus::Stopped);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stage1_pv_lock_candidate_filters_roi_zoom_and_crosscheck_epoch() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    // 1. PV lock freezes timer advancement and commits visible prefix cleanly.
    let pv = vec![
        Move::play(Color::Black, 3, 3),
        Move::play(Color::White, 5, 5),
        Move::play(Color::Black, 3, 5),
    ];
    ctrl.start_pv_animation(pv);
    ctrl.toggle_pv_lock();
    assert!(ctrl.pv_locked);
    ctrl.tick_timers(10.0);
    assert_eq!(ctrl.pv_index, 0, "locked PV must not auto-advance");
    ctrl.pv_step(true);
    assert_eq!(ctrl.pv_index, 1);
    ctrl.play_locked_pv();
    assert!(!ctrl.pv_locked);
    assert!(ctrl.animating_pv.is_none());
    assert_eq!(ctrl.game.current, NodeId(2), "commits strictly ..=pv_index");

    // 1b. toggle_pv_lock alternates Black/White colors from candidate_moves.
    {
        let cur = ctrl.game.current;
        let expected_first = ctrl.game.next_player();
        let node = ctrl.game.tree.node_mut(cur);
        node.analysis.root = Some(kata_core::RootInfo {
            winrate: 0.52,
            score_lead: 0.5,
            visits: 100,
            ..kata_core::RootInfo::default()
        });
        node.analysis.moves.insert(
            "E5".into(),
            kata_core::MoveInfo {
                move_gtp: "E5".into(),
                visits: 80,
                winrate: 0.52,
                score_lead: 0.5,
                order: 0,
                pv: vec!["E5".into(), "D5".into(), "F5".into()],
                ..kata_core::MoveInfo::default()
            },
        );
        ctrl.toggle_pv_lock();
        let locked_pv = ctrl.animating_pv.as_ref().expect("candidate PV locked");
        assert_eq!(locked_pv.len(), 3);
        assert_eq!(locked_pv[0].player, expected_first);
        assert_eq!(locked_pv[1].player, expected_first.opponent());
        assert_eq!(locked_pv[2].player, expected_first);
        // Navigating clears pv_locked so it cannot go stale.
        ctrl.dispatch(UserAction::Undo(1));
        assert!(!ctrl.pv_locked);
        assert!(ctrl.animating_pv.is_none());
        ctrl.dispatch(UserAction::Redo(1));
    }

    // 2. Candidate max count & loss filter cycling.
    assert_eq!(ctrl.config.ui_state.candidate_max_count, 0);
    ctrl.dispatch(UserAction::CycleCandidateMaxCount);
    assert_eq!(ctrl.config.ui_state.candidate_max_count, 1);
    ctrl.dispatch(UserAction::CycleCandidateMaxCount);
    assert_eq!(ctrl.config.ui_state.candidate_max_count, 3);
    ctrl.dispatch(UserAction::CycleCandidateMaxCount);
    assert_eq!(ctrl.config.ui_state.candidate_max_count, 5);
    ctrl.dispatch(UserAction::CycleCandidateMaxCount);
    assert_eq!(ctrl.config.ui_state.candidate_max_count, 0);

    ctrl.dispatch(UserAction::CycleCandidateLossFilter);
    assert!((ctrl.config.ui_state.candidate_max_point_loss - 2.0).abs() < 1e-6);
    ctrl.dispatch(UserAction::CycleCandidateLossFilter);
    assert!((ctrl.config.ui_state.candidate_max_point_loss - 5.0).abs() < 1e-6);
    ctrl.dispatch(UserAction::CycleCandidateLossFilter);
    assert!((ctrl.config.ui_state.candidate_max_winrate_loss - 0.05).abs() < 1e-6);

    // 3. ROI zoom toggle, Undo/Redo preservation & clearing ROI auto-unzooms.
    let roi = kata_core::RegionOfInterest::normalized(0, 6, 0, 6, ctrl.game.tree.board_size);
    ctrl.dispatch(UserAction::SelectRoi(roi));
    assert!(ctrl.active_board_crop().is_none());
    ctrl.dispatch(UserAction::ToggleRoiZoom);
    assert!(ctrl.zoom_to_roi);
    assert!(ctrl.active_board_crop().is_some());
    ctrl.dispatch(UserAction::Undo(1));
    assert!(ctrl.zoom_to_roi, "Undo must preserve ROI zoom");
    ctrl.dispatch(UserAction::Redo(1));
    assert!(ctrl.zoom_to_roi, "Redo must preserve ROI zoom");
    ctrl.dispatch(UserAction::SelectRoi(None));
    assert!(!ctrl.zoom_to_roi);
    assert!(ctrl.active_board_crop().is_none());

    // 4. Secondary engine cross-check queueing & clear bumps epoch.
    let prof = kata_core::EngineProfile {
        id: "alt-1".into(),
        name: "Alt CPU".into(),
        backend: "local".into(),
        katago: "/nonexistent/katago".into(),
        model: String::new(),
        humanlike_model: String::new(),
        config: String::new(),
        remote_url: String::new(),
        altcommand: String::new(),
        max_visits: 200,
        fast_visits: 50,
        max_time: 5.0,
    };
    ctrl.config.engine.profiles.push(prof);
    ctrl.dispatch(UserAction::RequestCrossCheck("alt-1".into()));
    assert!(ctrl.cross_check.running);
    let ep1 = ctrl.cross_check.epoch;
    assert!(ctrl.cross_check.pending_job.is_some());
    // Re-entrancy guard: a second request while running must NOT bump epoch or replace the job.
    ctrl.dispatch(UserAction::RequestCrossCheck("alt-1".into()));
    assert_eq!(ctrl.cross_check.epoch, ep1);
    assert!(ctrl.cross_check.running);
    ctrl.dispatch(UserAction::ClearCrossCheck);
    assert!(!ctrl.cross_check.running);
    assert!(ctrl.cross_check.pending_job.is_none());
    assert!(ctrl.cross_check.epoch > ep1);
}

#[test]
fn stage2_auto_replay_jump_guess_and_bookmarks() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    // Build a 6-move line with a comment on move 2 and a side branch at move 3.
    let sgf = "(;GM[1]FF[4]SZ[9];B[cc];W[gg]C[Key shape];B[gc](;W[cg];B[ee];W[ce])(;W[dc]))";
    ctrl.load_sgf_content(sgf).expect("load sgf");
    ctrl.dispatch(UserAction::JumpToNode(NodeId(0)));

    // 1. Auto-replay steps and honors pause_on_comment & pause_on_branch.
    ctrl.dispatch(UserAction::SetAutoReplayInterval(0.5));
    ctrl.dispatch(UserAction::ToggleAutoReplayPauseOnComment);
    ctrl.dispatch(UserAction::ToggleAutoReplay);
    assert!(ctrl.replay.playing);
    let _ = ctrl.tick_timers(0.55);
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 1);
    assert!(ctrl.take_replay_stepped());
    assert!(ctrl.replay.playing);
    let _ = ctrl.tick_timers(0.55);
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 2);
    assert!(!ctrl.replay.playing, "must pause on commented node");

    ctrl.dispatch(UserAction::ToggleAutoReplayPauseOnBranch);
    ctrl.dispatch(UserAction::ToggleAutoReplay);
    let _ = ctrl.tick_timers(0.55);
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 3);
    assert!(!ctrl.replay.playing, "must pause on branching node");

    // Manual undo & redo stop auto-replay.
    ctrl.dispatch(UserAction::ToggleAutoReplay);
    assert!(ctrl.replay.playing);
    ctrl.dispatch(UserAction::Undo(1));
    assert!(!ctrl.replay.playing);
    ctrl.dispatch(UserAction::ToggleAutoReplay);
    assert!(ctrl.replay.playing);
    ctrl.dispatch(UserAction::Redo(1));
    assert!(!ctrl.replay.playing);

    // 2. Move number jump + double-click stone jump.
    ctrl.dispatch(UserAction::JumpToMoveNumber(5));
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 5);
    let move1_coord = Coord::new(2, 6); // SGF `cc` on 9x9
    ctrl.dispatch(UserAction::JumpToStoneMove(move1_coord));
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 1);
    // Double-clicking the stone placed at the current node undoes 1 move.
    ctrl.dispatch(UserAction::JumpToStoneMove(move1_coord));
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 0);

    // 3. JumpToMoveNumber clamps past end, and auto-replay stops at end of line.
    ctrl.dispatch(UserAction::JumpToMoveNumber(99));
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 6);
    // Auto-replay from end rewinds to root first.
    ctrl.dispatch(UserAction::ToggleAutoReplayPauseOnComment);
    ctrl.dispatch(UserAction::ToggleAutoReplayPauseOnBranch);
    ctrl.dispatch(UserAction::ToggleAutoReplay);
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 0);
    for _ in 0..8 {
        let _ = ctrl.tick_timers(0.55);
    }
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 6);
    assert!(!ctrl.replay.playing);

    // 4. Guess-next-move mode: auto-rewind, spoiler suppression, warm/cold, hit & Black-only skip.
    ctrl.dispatch(UserAction::StartGuessMode(crate::controller::GuessSide::Black));
    assert!(ctrl.guess.active);
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 0);
    let bvm = crate::view_model::BoardViewModel::build(&ctrl);
    assert!(bvm.candidates.is_empty());
    assert!(bvm.ghosts.is_empty());
    assert!(bvm.pv_preview.is_empty());
    let gvm = crate::view_model::GraphViewModel::build(&ctrl);
    assert_eq!(gvm.points.len(), 1, "graph must not leak future moves");
    let tvm = crate::view_model::MoveTreeViewModel::build(&ctrl);
    assert_eq!(tvm.nodes.len(), 1, "movetree must not leak future moves");

    // Spoiler-leak vectors must be blocked by central dispatch guard while Guess Mode is active.
    let before_guess_node = ctrl.game.current;
    ctrl.dispatch(UserAction::RequestAiMove);
    ctrl.dispatch(UserAction::Pass);
    ctrl.dispatch(UserAction::RequestProgressiveHint);
    ctrl.dispatch(UserAction::ExplainTopPicks);
    assert_eq!(ctrl.game.current, before_guess_node);
    assert!(ctrl.hint.candidates.is_empty());

    // Miss distance classification vs move 1 (`cc` = (2, 6)).
    ctrl.dispatch(UserAction::SubmitGuessMove(Coord::new(2, 5)));
    assert_eq!(
        ctrl.guess.last_guess.map(|(_, k)| k),
        Some(crate::controller::GuessFeedbackKind::VeryWarm)
    );
    ctrl.dispatch(UserAction::SubmitGuessMove(Coord::new(4, 6)));
    assert_eq!(
        ctrl.guess.last_guess.map(|(_, k)| k),
        Some(crate::controller::GuessFeedbackKind::Warm)
    );
    ctrl.dispatch(UserAction::SubmitGuessMove(Coord::new(6, 6)));
    assert_eq!(
        ctrl.guess.last_guess.map(|(_, k)| k),
        Some(crate::controller::GuessFeedbackKind::Cool)
    );
    ctrl.dispatch(UserAction::SubmitGuessMove(Coord::new(8, 0)));
    assert_eq!(
        ctrl.guess.last_guess.map(|(_, k)| k),
        Some(crate::controller::GuessFeedbackKind::Cold)
    );
    ctrl.dispatch(UserAction::GuessHintRegion);
    assert!(ctrl.guess.show_hint_region && ctrl.guess.hint_box.is_some());

    // Exact hit advances past White reply automatically when GuessSide::Black!
    ctrl.dispatch(UserAction::SubmitGuessMove(move1_coord));
    assert_eq!(ctrl.guess.hits, 1);
    assert_eq!(ctrl.guess.streak, 1);
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 2);
    assert!(!ctrl.guess.show_hint_region);

    ctrl.dispatch(UserAction::GuessRevealNext);
    assert_eq!(ctrl.guess.streak, 0);
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 4);
    ctrl.dispatch(UserAction::StopGuessMode);
    assert!(!ctrl.guess.active);

    // 5. Bookmarks round-trip through SGF `KTBM` and non-edit JumpNote works.
    ctrl.dispatch(UserAction::JumpToMoveNumber(2));
    ctrl.dispatch(UserAction::ToggleBookmark);
    assert!(ctrl.is_node_bookmarked(ctrl.game.current));
    ctrl.dispatch(UserAction::JumpToMoveNumber(5));
    ctrl.dispatch(UserAction::ToggleBookmark);
    assert_eq!(ctrl.bookmarked_nodes().len(), 2);

    let saved = ctrl.sgf_string();
    assert!(saved.contains("KTBM[1]"), "SGF must persist KTBM[1]");
    ctrl.load_sgf_content(&saved).expect("reload sgf");
    assert_eq!(ctrl.bookmarked_nodes().len(), 2);
    ctrl.dispatch(UserAction::JumpToMoveNumber(0));
    ctrl.dispatch(UserAction::JumpBookmark(1));
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 2);
    ctrl.dispatch(UserAction::JumpBookmark(1));
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 5);
    ctrl.dispatch(UserAction::JumpBookmark(-1));
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 2);
    ctrl.dispatch(UserAction::JumpToMoveNumber(0));
    ctrl.dispatch(UserAction::JumpNote(1));
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 2);
}

#[test]
fn stage3_moves_kifu_blindfold_collection_and_sgf_ar_ln_dd() {
    use crate::actions::{BoardDisplayMode, MoveNumberMode};
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));

    // 1. Multi-game SGF collection splitting & switching (preserving collection across switches).
    let multi = concat!(
        "(;GM[1]FF[4]SZ[9]PB[A]PW[B];B[cc];W[gg]AR[cc:gg]LN[gc:cg]DD[aa:ab](;B[gc];W[cg];B[ee])(;B[ce]))",
        "(;GM[1]FF[4]SZ[9]PB[C]PW[D];B[dd];W[ff])",
        "(;GM[1]FF[4]SZ[9]PB[E]PW[F];B[ee])"
    );
    ctrl.load_sgf_content(multi).expect("load multi sgf");
    assert!(ctrl.collection.is_multi());
    assert_eq!(ctrl.collection.len(), 3);
    assert_eq!(ctrl.collection.index, 0);
    assert_eq!(ctrl.game.player_info(Color::Black).name, "A");

    // 2. AR / LN / DD marks surface through BoardViewModel.
    ctrl.dispatch(UserAction::JumpToMoveNumber(2));
    let bvm_marks = crate::view_model::BoardViewModel::build(&ctrl);
    assert!(bvm_marks.marks.iter().any(|m| matches!(m, kata_core::SgfMark::Arrow(_, _))));
    assert!(bvm_marks.marks.iter().any(|m| matches!(m, kata_core::SgfMark::Line(_, _))));
    assert!(bvm_marks.marks.iter().any(|m| matches!(m, kata_core::SgfMark::Dim(_))));

    // 3. MoveNumberMode cycling & FromBranch numbering.
    ctrl.dispatch(UserAction::JumpToMoveNumber(4));
    ctrl.dispatch(UserAction::SetMoveNumberMode {
        show: true,
        mode: MoveNumberMode::FromBranch,
    });
    let bvm_branch = crate::view_model::BoardViewModel::build(&ctrl);
    let max_num = bvm_branch.stones.iter().filter_map(|s| s.number).max().unwrap_or(0);
    assert_eq!(max_num, 2, "branch started at depth 3 -> depth 4 is move #2");

    ctrl.dispatch(UserAction::SetMoveNumberMode {
        show: false,
        mode: MoveNumberMode::All,
    });
    ctrl.dispatch(UserAction::CycleMoveNumbers);
    assert_eq!(ctrl.move_number_mode, MoveNumberMode::Last(1));
    ctrl.dispatch(UserAction::CycleMoveNumbers);
    assert_eq!(ctrl.move_number_mode, MoveNumberMode::Last(5));
    ctrl.dispatch(UserAction::CycleMoveNumbers);
    assert_eq!(ctrl.move_number_mode, MoveNumberMode::Last(10));
    ctrl.dispatch(UserAction::CycleMoveNumbers);
    assert_eq!(ctrl.move_number_mode, MoveNumberMode::FromBranch);
    ctrl.dispatch(UserAction::CycleMoveNumbers);
    assert_eq!(ctrl.move_number_mode, MoveNumberMode::All);
    ctrl.dispatch(UserAction::CycleMoveNumbers);
    assert!(!ctrl.show_move_numbers);

    // 4. Visual training display modes (OneColorBlack, OneColorWhite, Blindfold).
    ctrl.dispatch(UserAction::SetBoardDisplayMode(BoardDisplayMode::OneColorBlack));
    let bvm_ocb = crate::view_model::BoardViewModel::build(&ctrl);
    assert!(!bvm_ocb.stones.is_empty());
    assert!(bvm_ocb.stones.iter().all(|s| s.color == Color::Black));
    ctrl.dispatch(UserAction::SetBoardDisplayMode(BoardDisplayMode::OneColorWhite));
    let bvm_ocw = crate::view_model::BoardViewModel::build(&ctrl);
    assert!(bvm_ocw.stones.iter().all(|s| s.color == Color::White));
    ctrl.dispatch(UserAction::SetBoardDisplayMode(BoardDisplayMode::Blindfold(2)));
    let bvm_bf2 = crate::view_model::BoardViewModel::build(&ctrl);
    assert_eq!(bvm_bf2.stones.len(), 2);
    ctrl.dispatch(UserAction::SetBoardDisplayMode(BoardDisplayMode::Blindfold(0)));
    let bvm_bf0 = crate::view_model::BoardViewModel::build(&ctrl);
    assert!(bvm_bf0.stones.is_empty() && bvm_bf0.last_move.is_none());
    ctrl.dispatch(UserAction::SetBoardDisplayMode(BoardDisplayMode::Normal));

    // 5. Switch collection game wraps and preserves collection; new_game clears it.
    ctrl.dispatch(UserAction::SwitchCollectionGame(1));
    assert_eq!(ctrl.collection.index, 1);
    assert_eq!(ctrl.game.player_info(Color::Black).name, "C");
    ctrl.dispatch(UserAction::SwitchCollectionGame(2));
    assert_eq!(ctrl.collection.index, 0);
    assert_eq!(ctrl.game.player_info(Color::Black).name, "A");
    ctrl.dispatch(UserAction::SwitchCollectionGame(-1));
    assert_eq!(ctrl.collection.index, 2);
    assert_eq!(ctrl.game.player_info(Color::Black).name, "E");

    // 6. Multi-figure kifu export to temp dir (with 20-move clamp -> 2 figures for 25 moves).
    let dir = temp_dir("stage3-kifu");
    let _ = std::fs::remove_dir_all(&dir);
    let mut seq = String::from("(;GM[1]FF[4]SZ[9]");
    for i in 0..25 {
        let x = (i % 9) as u8;
        let y = (i / 9) as u8;
        let col = if i % 2 == 0 { 'B' } else { 'W' };
        let sx = (b'a' + x) as char;
        let sy = (b'a' + y) as char;
        seq.push_str(&format!(";{col}[{sx}{sy}]"));
    }
    seq.push(')');
    ctrl.load_sgf_content(&seq).expect("load 25-move sgf");
    let summary = crate::views::board::export::export_kifu_figures_to_dir(&ctrl, &dir, 20)
        .expect("export kifu figures");
    assert_eq!(summary.figures_written, 2);
    assert!(dir.join("kifu_fig_01_m1-20.png").is_file());
    assert!(dir.join("kifu_fig_02_m21-25.png").is_file());
    let _ = std::fs::remove_dir_all(&dir);

    // new_game clears multi-game collection.
    ctrl.load_sgf_content(multi).expect("reload multi");
    assert!(ctrl.collection.is_multi());
    ctrl.dispatch(UserAction::NewGame(crate::actions::NewGameParams {
        board_size: kata_core::BoardSize::square(9),
        komi: 7.5,
        handicap: 0,
        ruleset: Ruleset::Chinese,
        black_type: PlayerType::Human,
        black_subtype: "game:normal".into(),
        white_type: PlayerType::Human,
        white_subtype: "game:normal".into(),
        black_name: None,
        white_name: None,
    }));
    assert!(ctrl.collection.is_empty());
}

#[test]
fn multi_game_sgf_file_detaches_sgf_filename_and_preserves_index_on_error() {
    let dir = temp_dir("stage3-audit3-p0");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");

    let multi_path = dir.join("multi.sgf");
    std::fs::write(
        &multi_path,
        "(;GM[1]FF[4]SZ[9]PB[One];B[ee])(;GM[1]FF[4]SZ[9]PB[Two];B[cc])",
    )
    .expect("write multi");
    let single_path = dir.join("single.sgf");
    std::fs::write(&single_path, "(;GM[1]FF[4]SZ[9]PB[Solo];B[ee])").expect("write single");

    let mut ctrl = AppController::new(kata_core::Config::default());
    ctrl.load_sgf_file_with_options(&multi_path, false, false)
        .expect("load multi file");
    assert!(ctrl.collection.is_multi());
    assert!(
        ctrl.game.sgf_filename.is_none(),
        "multi-game load must detach sgf_filename to prevent Ctrl+S data loss"
    );

    // Corrupt entry in collection restores previous index instead of leaving phantom index.
    ctrl.collection.sgf_games.push("not-valid-sgf".into());
    assert_eq!(ctrl.collection.index, 0);
    ctrl.dispatch(UserAction::SelectCollectionGame(2));
    assert_eq!(ctrl.collection.index, 0);

    ctrl.load_sgf_file_with_options(&single_path, false, false)
        .expect("load single file");
    assert!(ctrl.collection.is_empty());
    assert_eq!(
        ctrl.game.sgf_filename.as_deref(),
        Some(single_path.as_path())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cycle_top_move_display_preset_preserves_custom_combinations() {
    use kata_core::TopMoveDisplay as T;
    let mut ctrl = AppController::new(kata_core::Config::default());
    ctrl.config.general.lang = "zh-CN".into();

    // 4-preset cycle loops cleanly.
    ctrl.config
        .trainer
        .set_top_move_displays(&[T::Winrate, T::Visits]);
    let expected = [
        vec![T::Winrate, T::Score, T::Visits],
        vec![T::Winrate, T::DeltaScore, T::Visits],
        vec![T::DeltaScore, T::Visits],
        vec![T::Winrate, T::Visits],
    ];
    for exp in &expected {
        ctrl.dispatch(UserAction::CycleTopMoveDisplayPreset);
        assert_eq!(ctrl.config.trainer.active_top_move_displays(), *exp);
    }

    // Custom combinations must NOT be overwritten; status message guides user to F6.
    for custom in [
        vec![T::Score, T::Winrate, T::Visits],
        vec![T::Visits],
        vec![],
    ] {
        ctrl.status_message.clear();
        ctrl.config.trainer.set_top_move_displays(&custom);
        ctrl.dispatch(UserAction::CycleTopMoveDisplayPreset);
        assert_eq!(ctrl.config.trainer.active_top_move_displays(), custom);
        assert!(
            ctrl.status_message.contains("F6"),
            "expected status hint guiding to F6, got {:?}",
            ctrl.status_message
        );
    }
}

#[test]
fn isolated_modes_preserve_and_restore_user_game_state() {
    use crate::controller::GuessSide;
    use kata_core::{Color, Coord, Move};

    let make_5_move_ctrl = || {
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.config.general.lang = "zh-CN".into();
        for (color, x, y) in [
            (Color::Black, 3, 3),
            (Color::White, 15, 3),
            (Color::Black, 15, 15),
            (Color::White, 3, 15),
            (Color::Black, 9, 9),
        ] {
            ctrl.game.play(Move::play(color, x, y), false).unwrap();
        }
        assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 5);
        ctrl
    };

    // 1. Empty board refuses Guess Mode.
    {
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.dispatch(UserAction::StartGuessMode(GuessSide::Both));
        assert!(!ctrl.guess.active);
    }

    // 2. Guess Mode from end rewinds to 0 with notice and restores depth 5 on exit.
    {
        let mut ctrl = make_5_move_ctrl();
        ctrl.dispatch(UserAction::StartGuessMode(GuessSide::Both));
        assert!(ctrl.guess.active);
        assert!(ctrl.guess.rewound_from_end);
        assert_eq!(ctrl.guess.entry_depth, 5);
        assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 0);
        ctrl.dispatch(UserAction::StopGuessMode);
        assert!(!ctrl.guess.active);
        assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 5);
        assert_eq!(ctrl.game.board.stones().len(), 5);
    }

    // 3. Wrong guess does NOT prevent restoring depth 5 on exit.
    {
        let mut ctrl = make_5_move_ctrl();
        ctrl.dispatch(UserAction::StartGuessMode(GuessSide::Both));
        ctrl.dispatch(UserAction::SubmitGuessMove(Coord::new(10, 10)));
        assert_eq!(ctrl.guess.attempts, 1);
        assert_eq!(ctrl.guess.hits, 0);
        assert!(!ctrl.guess.advanced);
        ctrl.dispatch(UserAction::StopGuessMode);
        assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 5);
        assert_eq!(ctrl.game.board.stones().len(), 5);
    }

    // 4. Manual Draft -> Joseki Explore -> StopJosekiExplore restores real 5-move game.
    {
        let mut ctrl = make_5_move_ctrl();
        ctrl.dispatch(UserAction::ToggleDraftMode);
        assert!(ctrl.game.is_in_draft());
        ctrl.game.play(Move::play(Color::White, 10, 3), false).unwrap();
        ctrl.game.play(Move::play(Color::Black, 10, 15), false).unwrap();
        assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 7);

        ctrl.dispatch(UserAction::ExploreJosekiOpening {
            family: "星位".into(),
            label: "小飞挂".into(),
            moves: vec![
                (Coord::new(15, 15), Color::Black),
                (Coord::new(13, 16), Color::White),
            ],
        });
        assert!(ctrl.joseki.explore_mode);
        ctrl.dispatch(UserAction::StopJosekiExplore);
        assert!(!ctrl.joseki.explore_mode);
        assert!(!ctrl.game.is_in_draft());
        assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 5);
        assert_eq!(ctrl.game.board.stones().len(), 5);
    }

    // 5. Manual Draft -> Adaptive Assessment -> Exit restores real 5-move game (not draft).
    {
        let mut ctrl = make_5_move_ctrl();
        ctrl.dispatch(UserAction::ToggleDraftMode);
        assert!(ctrl.game.is_in_draft());
        ctrl.game.play(Move::play(Color::White, 10, 3), false).unwrap();
        ctrl.dispatch(UserAction::StartAdaptiveAssessment {
            start_kyu: 5.0,
            question_count: 6,
        });
        assert!(ctrl.assessment.board_exam_active);
        assert!(!ctrl.game.is_in_draft());
        ctrl.dispatch(UserAction::ExitAssessmentExam);
        assert!(!ctrl.assessment.board_exam_active);
        assert!(!ctrl.game.is_in_draft());
        assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 5);
        assert_eq!(ctrl.game.board.stones().len(), 5);
    }

    // 6. Guess Mode -> EnterOgsActiveGame cleanly exits Guess Mode and restores depth 5.
    {
        let mut ctrl = make_5_move_ctrl();
        ctrl.dispatch(UserAction::StartGuessMode(GuessSide::Both));
        assert!(ctrl.guess.active);
        ctrl.dispatch(UserAction::EnterOgsActiveGame {
            game_id: 99999,
            player_color: Color::Black,
            opponent_name: "Opp".into(),
        });
        assert!(!ctrl.guess.active);
        assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 5);
        assert_eq!(ctrl.game.board.stones().len(), 5);
    }

    // 7. Adaptive Assessment -> StartGuessMode exits exam restoring 5-move game first.
    {
        let mut ctrl = make_5_move_ctrl();
        ctrl.dispatch(UserAction::StartAdaptiveAssessment {
            start_kyu: 5.0,
            question_count: 6,
        });
        assert!(ctrl.assessment.board_exam_active);
        ctrl.dispatch(UserAction::StartGuessMode(GuessSide::Both));
        assert!(!ctrl.assessment.board_exam_active);
        assert!(ctrl.assessment.saved_game_snapshot.is_none());
        assert!(ctrl.guess.active);
        assert_eq!(ctrl.guess.entry_depth, 5);
        ctrl.dispatch(UserAction::StopGuessMode);
        assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 5);
        assert_eq!(ctrl.game.board.stones().len(), 5);
    }
}

#[test]
fn isolated_modes_emit_reassuring_toasts_and_move_number_modes_work() {
    use crate::actions::MoveNumberMode;
    use crate::controller::{GuessSide, ToastTone};
    use kata_core::{Color, Coord, Move};

    let make_3_move_ctrl = || {
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.config.general.lang = "zh-CN".into();
        for (color, x, y) in [
            (Color::Black, 3, 3),
            (Color::White, 15, 3),
            (Color::Black, 15, 15),
        ] {
            ctrl.game.play(Move::play(color, x, y), false).unwrap();
        }
        ctrl
    };

    // 1. Empty board Guess Mode emits warning toast with key "mode-notice".
    {
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.config.general.lang = "zh-CN".into();
        ctrl.dispatch(UserAction::StartGuessMode(GuessSide::Both));
        let toasts = ctrl.take_pending_toasts();
        assert_eq!(toasts.len(), 1);
        assert_eq!(toasts[0].key, Some("mode-notice"));
        assert_eq!(toasts[0].tone, ToastTone::Warning);
    }

    // 2. End-of-game Guess Mode emits Info rewind toast mentioning 3 moves;
    //    blocked action emits Warning "mode-guard"; exit emits Success restore toast.
    {
        let mut ctrl = make_3_move_ctrl();
        ctrl.dispatch(UserAction::StartGuessMode(GuessSide::Both));
        let toasts = ctrl.take_pending_toasts();
        assert_eq!(toasts.len(), 1);
        assert_eq!(toasts[0].key, Some("mode-notice"));
        assert_eq!(toasts[0].tone, ToastTone::Info);
        assert!(
            toasts[0].title.contains('3'),
            "expected move count in title: {}",
            toasts[0].title
        );

        ctrl.dispatch(UserAction::ToggleDraftMode);
        let guard = ctrl.take_pending_toasts();
        assert_eq!(guard.len(), 1);
        assert_eq!(guard[0].key, Some("mode-guard"));
        assert_eq!(guard[0].tone, ToastTone::Warning);

        ctrl.dispatch(UserAction::StopGuessMode);
        let exit_toasts = ctrl.take_pending_toasts();
        assert_eq!(exit_toasts.len(), 1);
        assert_eq!(exit_toasts[0].key, Some("mode-notice"));
        assert_eq!(exit_toasts[0].tone, ToastTone::Success);
    }

    // 3. Chained transition (Draft -> Guess) deduplicates "mode-notice" to 1 toast.
    {
        let mut ctrl = make_3_move_ctrl();
        ctrl.dispatch(UserAction::ToggleDraftMode);
        ctrl.dispatch(UserAction::StartGuessMode(GuessSide::Both));
        let toasts = ctrl.take_pending_toasts();
        assert_eq!(
            toasts
                .iter()
                .filter(|t| t.key == Some("mode-notice"))
                .count(),
            1
        );
        assert_eq!(toasts[0].tone, ToastTone::Info);
        assert!(toasts[0].title.contains("猜棋"));
    }

    // 4. Draft, Joseki Explore/Drill, Edit, Dojo, Assessment emit Info/Success toasts.
    {
        let mut ctrl = make_3_move_ctrl();
        ctrl.dispatch(UserAction::ToggleDraftMode);
        assert_eq!(ctrl.take_pending_toasts()[0].tone, ToastTone::Info);
        ctrl.dispatch(UserAction::ToggleDraftMode);
        assert_eq!(ctrl.take_pending_toasts()[0].tone, ToastTone::Success);

        ctrl.dispatch(UserAction::ExploreJosekiOpening {
            family: "星位".into(),
            label: "小飞挂".into(),
            moves: vec![
                (Coord::new(15, 15), Color::Black),
                (Coord::new(13, 16), Color::White),
            ],
        });
        assert_eq!(ctrl.take_pending_toasts()[0].tone, ToastTone::Info);
        ctrl.dispatch(UserAction::StopJosekiExplore);
        assert_eq!(ctrl.take_pending_toasts()[0].tone, ToastTone::Success);

        ctrl.dispatch(UserAction::SetEditMode(true));
        assert_eq!(ctrl.take_pending_toasts()[0].tone, ToastTone::Info);
        ctrl.dispatch(UserAction::SetEditMode(false));
        assert_eq!(ctrl.take_pending_toasts()[0].tone, ToastTone::Info);

        ctrl.dispatch(UserAction::StartAdaptiveAssessment {
            start_kyu: 5.0,
            question_count: 6,
        });
        assert_eq!(ctrl.take_pending_toasts()[0].tone, ToastTone::Info);
        ctrl.dispatch(UserAction::ExitAssessmentExam);
        assert_eq!(ctrl.take_pending_toasts()[0].tone, ToastTone::Success);

        ctrl.dispatch(UserAction::SetDojoBoardMode(true));
        if ctrl.dojo.board_mode {
            assert_eq!(ctrl.take_pending_toasts()[0].tone, ToastTone::Info);
            ctrl.dispatch(UserAction::SetDojoBoardMode(false));
            assert_eq!(ctrl.take_pending_toasts()[0].tone, ToastTone::Success);
        }
    }

    // 5. All 6 MoveNumberMode entries update controller state properly.
    {
        let mut ctrl = AppController::new(kata_core::Config::default());
        for (show, mode) in [
            (false, MoveNumberMode::All),
            (true, MoveNumberMode::Last(1)),
            (true, MoveNumberMode::Last(5)),
            (true, MoveNumberMode::Last(10)),
            (true, MoveNumberMode::FromBranch),
            (true, MoveNumberMode::All),
        ] {
            ctrl.dispatch(UserAction::SetMoveNumberMode { show, mode });
            assert_eq!(ctrl.show_move_numbers, show);
            if show {
                assert_eq!(ctrl.move_number_mode, mode);
            }
        }
    }

    // 6. Audit regressions: Guess blocks navigation spoilers, empty Dojo preserves
    //    active Draft, and Placement -> Exam preserves pre-placement snapshot.
    {
        let mut ctrl = make_3_move_ctrl();
        ctrl.dispatch(UserAction::StartGuessMode(GuessSide::Both));
        let pinned = ctrl.game.current;
        let _ = ctrl.take_pending_toasts();
        for blocked in [
            UserAction::Redo(1),
            UserAction::Undo(1),
            UserAction::JumpToNode(pinned),
            UserAction::JumpToMoveNumber(2),
            UserAction::SwitchBranch(1),
            UserAction::NextMistake,
            UserAction::JumpNote(1),
            UserAction::JumpBookmark(1),
            UserAction::ToggleAutoReplay,
        ] {
            ctrl.dispatch(blocked);
            assert_eq!(ctrl.game.current, pinned, "guess mode must block navigation");
            let t = ctrl.take_pending_toasts();
            assert_eq!(t.len(), 1);
            assert_eq!(t[0].key, Some("mode-guard"));
            assert_eq!(t[0].tone, ToastTone::Warning);
        }
        ctrl.dispatch(UserAction::StopGuessMode);

        // Empty Dojo dir must NOT exit Draft Mode.
        let tmp = std::env::temp_dir().join(format!(
            "lanke_empty_dojo_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::create_dir_all(&tmp);
        ctrl.dojo.dir_override = Some(tmp.clone());
        ctrl.dojo.problems.clear();
        ctrl.dojo.active_problem = None;
        ctrl.dojo.board_mode = false;
        ctrl.dispatch(UserAction::ToggleDraftMode);
        assert!(ctrl.game.is_in_draft());
        let _ = ctrl.take_pending_toasts();
        // Force empty directory without starter auto-seed only if problems stay empty.
        let _ = ctrl.dojo.active_problem;
        ctrl.dispatch(UserAction::SetDojoBoardMode(true));
        if !ctrl.dojo.board_mode {
            assert!(
                ctrl.game.is_in_draft(),
                "failed Dojo entry must preserve active Draft Mode"
            );
            let t = ctrl.take_pending_toasts();
            assert_eq!(t[0].tone, ToastTone::Warning);
        } else {
            ctrl.dispatch(UserAction::SetDojoBoardMode(false));
        }
        let _ = std::fs::remove_dir_all(&tmp);

        // Placement snapshot preserved when switching directly into Adaptive Assessment.
        let mut ctrl = make_3_move_ctrl();
        let saved_before = (ctrl.game.clone(), ctrl.mode);
        ctrl.assessment.saved_game_snapshot = Some(saved_before);
        ctrl.assessment.placement_active = true;
        ctrl.game.play(Move::play(Color::White, 3, 15), false).unwrap();
        assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 4);
        ctrl.dispatch(UserAction::StartAdaptiveAssessment {
            start_kyu: 5.0,
            question_count: 6,
        });
        assert!(ctrl.assessment.board_exam_active);
        assert!(!ctrl.assessment.placement_active);
        ctrl.dispatch(UserAction::ExitAssessmentExam);
        assert_eq!(
            ctrl.game.tree.node(ctrl.game.current).depth,
            3,
            "exam exit must restore pre-placement 3-move game"
        );
    }
}
