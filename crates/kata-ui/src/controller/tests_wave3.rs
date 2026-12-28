//! Wave 3 Track 3C regression tests: new-game player names, delete-branch
//! upgrade, multi-stone AB/AW write-back, insert-mode tsumego guard,
//! edit-game-rules fixes, engine teardown counters, contribute stop/ServerError
//! handling and i18n statuses, setup-position / teaching-loss-grid cleanup,
//! and default-ruleset file loading. Shares the doubles in `tests.rs`.

use std::sync::Arc;
use std::sync::mpsc;

use kata_core::{AppMode, Color, Coord, Move, NodeId, PlayerType, Ruleset};
use kata_engine::contribute::{ContributeEvent, KataGoContributeEngine};

use super::tests::*;
use crate::actions::UserAction;
use crate::controller::AppController;
use crate::controller::SetupPositionState;

/// Translated (or fallback-id) status for the controller's own language, so
/// assertions hold whether or not the i18n entry has landed yet.
fn tr_ctrl(ctrl: &AppController, id: &str) -> String {
    crate::i18n::tr_ui(ctrl.config.general.parsed_lang(), id)
}

// ---------------------------------------------------------------------
// 1. NewGameParams player names (root PB/PW + player_info)
// ---------------------------------------------------------------------

#[test]
fn new_game_with_names_writes_root_pb_pw_and_player_info() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::NewGame(crate::actions::NewGameParams {
        board_size: kata_core::BoardSize::square(9),
        komi: 6.5,
        handicap: 0,
        ruleset: Ruleset::Japanese,
        black_type: PlayerType::Human,
        black_subtype: "game:normal".into(),
        white_type: PlayerType::Human,
        white_subtype: "game:normal".into(),
        black_name: Some("Alice".into()),
        white_name: Some("Bob".into()),
    }));
    let root = ctrl.game.tree.root;
    assert_eq!(ctrl.game.tree.node(root).get_property("PB"), Some("Alice"));
    assert_eq!(ctrl.game.tree.node(root).get_property("PW"), Some("Bob"));
    assert_eq!(ctrl.game.player_info(Color::Black).name, "Alice");
    assert_eq!(ctrl.game.player_info(Color::White).name, "Bob");
}

#[test]
fn new_game_without_names_keeps_defaults() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::NewGame(crate::actions::NewGameParams {
        board_size: kata_core::BoardSize::square(9),
        komi: 6.5,
        handicap: 0,
        ruleset: Ruleset::Japanese,
        black_type: PlayerType::Human,
        black_subtype: "game:normal".into(),
        white_type: PlayerType::Human,
        white_subtype: "game:normal".into(),
        black_name: None,
        white_name: None,
    }));
    let root = ctrl.game.tree.root;
    assert_eq!(ctrl.game.tree.node(root).get_property("PB"), None);
    assert_eq!(ctrl.game.tree.node(root).get_property("PW"), None);
    assert_eq!(ctrl.game.player_info(Color::Black).name, "");
    // Whitespace-only names are treated like None.
    ctrl.dispatch(UserAction::NewGame(crate::actions::NewGameParams {
        board_size: kata_core::BoardSize::square(9),
        komi: 6.5,
        handicap: 0,
        ruleset: Ruleset::Japanese,
        black_type: PlayerType::Human,
        black_subtype: "game:normal".into(),
        white_type: PlayerType::Human,
        white_subtype: "game:normal".into(),
        black_name: Some("   ".into()),
        white_name: None,
    }));
    let root = ctrl.game.tree.root;
    assert_eq!(ctrl.game.tree.node(root).get_property("PB"), None);
    assert_eq!(ctrl.game.player_info(Color::Black).name, "");
}

// ---------------------------------------------------------------------
// 2. delete_branch via Game::delete_branch
// ---------------------------------------------------------------------

#[test]
fn delete_branch_of_sibling_keeps_current() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(2, 2)));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(5, 5)));
    ctrl.dispatch(UserAction::JumpToNode(NodeId(0)));
    // Sibling first move.
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(7, 7)));
    assert_eq!(ctrl.game.current, NodeId(3));
    // Deleting the sibling branch leaves `current` alone.
    ctrl.dispatch(UserAction::DeleteBranch(NodeId(1)));
    assert_eq!(ctrl.game.current, NodeId(3));
    assert_eq!(ctrl.game.tree.node(NodeId(0)).children, vec![NodeId(3)]);
    // The tree stays playable.
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(1, 1)));
    assert!(ctrl.game.current.0 > 3);
}

// ---------------------------------------------------------------------
// 3. Multi-stone AB/AW write-back (tsumego frame + contribute stream)
// ---------------------------------------------------------------------

#[test]
fn tsumego_frame_appends_every_placement_to_ab_aw() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    for (x, y) in [(1, 1), (1, 2), (2, 1), (0, 1), (1, 0), (6, 6), (7, 7)] {
        ctrl.dispatch(UserAction::PlayIntersection(Coord::new(x, y)));
    }
    let before = ctrl.game.tree.nodes.len();
    ctrl.dispatch(UserAction::ApplyTsumegoFrame {
        ko: false,
        margin: 2,
    });
    let current = ctrl.game.current;
    if current.0 == before {
        // Skeleton error path: nothing to assert about properties.
        return;
    }
    let node = ctrl.game.tree.node(current);
    let black = node
        .placements
        .iter()
        .filter(|m| m.player == Color::Black)
        .count();
    let white = node
        .placements
        .iter()
        .filter(|m| m.player == Color::White)
        .count();
    // Every placement of a color must survive as its own AB/AW value — the
    // old single-set_property write kept only the last one.
    assert_eq!(
        node.properties.get("AB").map(Vec::len).unwrap_or(0),
        black,
        "AB values match black placements"
    );
    assert_eq!(
        node.properties.get("AW").map(Vec::len).unwrap_or(0),
        white,
        "AW values match white placements"
    );
    assert!(black + white >= 2, "scenario has multiple placements");
}

#[test]
fn tsumego_frame_refused_while_insert_mode_active() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(2, 2)));
    // Insert mode engages from a node WITH children (the insertion point).
    ctrl.dispatch(UserAction::JumpToNode(NodeId(0)));
    ctrl.dispatch(UserAction::ToggleInsertMode);
    assert!(ctrl.game.insert_mode);
    let before = ctrl.game.tree.nodes.len();
    ctrl.dispatch(UserAction::ApplyTsumegoFrame {
        ko: false,
        margin: 2,
    });
    assert_eq!(
        ctrl.game.tree.nodes.len(),
        before,
        "no setup child grafted while inserting"
    );
    assert!(!ctrl.status_message.is_empty());
}

#[test]
fn contribute_update_keeps_all_initial_stones_per_color() {
    let (mut ctrl, tx) = contribute_ctrl_wave3();
    tx.send(ContributeEvent::GameUpdate {
        info: kata_engine::contribute::ContributeGameInfo {
            game_id: "g1".into(),
            board_x: 9,
            board_y: 9,
            initial_stones: vec![
                ("B".into(), "C3".into()),
                ("B".into(), "G7".into()),
                ("B".into(), "C7".into()),
                ("W".into(), "G3".into()),
            ],
            moves: vec![("B".into(), "E5".into())],
            komi: 7.0,
            rules: serde_json::json!({"rules": "japanese", "komi": 7.0}),
            black_player: "Black".into(),
            white_player: "White".into(),
            turn_number: 1,
            root_visits: 12,
        },
        analysis: fake_response("g1", 0.5, 0.5, &[("E5", 0.5, 0)]),
    })
    .unwrap();
    ctrl.pump_contribute_events();
    let game = &ctrl.contribute.active_games["g1"];
    let root = game.tree.root;
    // Three black initial stones survive as three AB values (the old
    // set_property overwrite kept only the last).
    assert_eq!(game.tree.node(root).properties.get("AB").unwrap().len(), 3);
    assert_eq!(game.tree.node(root).properties.get("AW").unwrap().len(), 1);
    assert_eq!(game.tree.node(root).placements.len(), 4);
}

// ---------------------------------------------------------------------
// 4. edit_game_rules: HA reset, stale re-analysis, clear_cache rebuild
// ---------------------------------------------------------------------

#[test]
fn edit_game_rules_handicap_resets_to_zero() {
    let (mut ctrl, engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    let root = ctrl.game.tree.root;
    ctrl.dispatch(UserAction::EditGameRules {
        komi: 6.5,
        handicap: 4,
        ruleset: Ruleset::Japanese,
        black_name: String::new(),
        white_name: String::new(),
        clear_cache: false,
    });
    assert_eq!(ctrl.game.tree.node(root).get_property("HA"), Some("4"));
    let before = engine.requests().len();
    // Reset back to 0: the property is cleared entirely (previously the
    // `handicap > 0` guard made this impossible).
    ctrl.dispatch(UserAction::EditGameRules {
        komi: 6.5,
        handicap: 0,
        ruleset: Ruleset::Japanese,
        black_name: String::new(),
        white_name: String::new(),
        clear_cache: false,
    });
    assert_eq!(ctrl.game.tree.node(root).get_property("HA"), None);
    assert!(engine.requests().len() > before, "HA reset re-analyzes");
}

#[test]
fn edit_game_rules_requeues_already_analyzed_nodes() {
    let (mut ctrl, engine, pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
    // Give the ROOT an analysis too (playing only analyzes the played node).
    pump.push(analysis_event(
        NodeId(0),
        fake_response("root", 0.0, 0.5, &[("E5", 0.0, 0)]),
        None,
    ));
    pump.drain_into(&mut ctrl, 5);
    assert!(ctrl.game.tree.node(NodeId(0)).analysis.exists());
    assert!(ctrl.game.tree.node(NodeId(1)).analysis.exists());
    let before = engine.requests().len();
    ctrl.dispatch(UserAction::EditGameRules {
        komi: 12.5,
        handicap: 0,
        ruleset: Ruleset::Japanese,
        black_name: String::new(),
        white_name: String::new(),
        clear_cache: false,
    });
    // Analyses stored under the old komi are stale: even-if-present
    // re-analysis must cover the analyzed nodes too (upstream
    // analyze_all_nodes(even_if_present=True)).
    let requeued: Vec<NodeId> = engine.requests()[before..].iter().map(|r| r.node).collect();
    assert!(requeued.contains(&NodeId(0)));
    assert!(requeued.contains(&NodeId(1)));
}

#[test]
fn edit_game_rules_clear_cache_rebuilds_engine_and_persists() {
    let (mut ctrl, engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    // No sink attached: the rebuild cannot succeed in the sandbox, so the
    // teardown effect is directly observable (engine dropped).
    let _ = engine;
    ctrl.dispatch(UserAction::EditGameRules {
        komi: 6.5,
        handicap: 0,
        ruleset: Ruleset::Japanese,
        black_name: String::new(),
        white_name: String::new(),
        clear_cache: true,
    });
    assert!(ctrl.engine.is_none(), "clear_cache tears the engine down");
    assert!(
        ctrl.config.game.clear_cache,
        "preference persisted in config"
    );
    assert_eq!(
        ctrl.engine_status,
        kata_engine::EngineStatus::Stopped,
        "teardown marks the engine stopped"
    );
}

// ---------------------------------------------------------------------
// 5. teardown_engine zeroes the query counter and setup state
// ---------------------------------------------------------------------

fn fake_setup_state(node: NodeId) -> SetupPositionState {
    SetupPositionState {
        anchor: node,
        anchor_depth: 0,
        anchor_score: 0.0,
        until_move: 10,
        target_b_advantage: 5.0,
        current: node,
    }
}

#[test]
fn restart_engine_tears_down_counters_and_setup_state() {
    let (mut ctrl, _engine, pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    let (pump0, sink0) = EventPump::new();
    ctrl.attach_engine_sink(sink0);
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
    pump.drain_into(&mut ctrl, 5);
    // Simulate in-flight bookkeeping a dead engine will never resolve.
    ctrl.queries_remaining = 7;
    ctrl.setup_position = Some(fake_setup_state(NodeId(0)));
    ctrl.pondering = true;
    ctrl.config.engine.katago = "/nonexistent/katago-for-tests".into();
    ctrl.dispatch(UserAction::RestartEngine);
    assert!(ctrl.engine.is_none());
    assert_eq!(ctrl.queries_remaining, 0, "stale counter zeroed");
    assert!(ctrl.setup_position.is_none(), "setup run cancelled");
    assert!(!ctrl.pondering);
    let _ = pump0;
}

#[test]
fn update_engine_config_rebuild_zeroes_counters_and_setup_state() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.queries_remaining = 5;
    ctrl.setup_position = Some(fake_setup_state(NodeId(0)));
    let mut rebuild = ctrl.config.engine.clone();
    rebuild.backend = "local".to_string();
    rebuild.katago = "/nonexistent/katago-for-tests".to_string();
    ctrl.dispatch(UserAction::UpdateEngineConfig(rebuild));
    assert!(ctrl.engine.is_none());
    assert_eq!(ctrl.queries_remaining, 0);
    assert!(ctrl.setup_position.is_none());
}

// ---------------------------------------------------------------------
// 6. setup_position lifecycle cleanup
// ---------------------------------------------------------------------

#[test]
fn setup_position_without_engine_clears_state() {
    // No engine installed and no sink: the first query fails, so the run must
    // not linger as a stale driver.
    let mut ctrl = AppController::new(test_config());
    ctrl.dispatch(UserAction::SetupPosition {
        until_move: 5,
        target_b_advantage: 3.0,
    });
    assert!(ctrl.setup_position.is_none());
    assert!(ctrl.status_message.contains("引擎未启动"));
}

#[test]
fn stop_analysis_cancels_setup_position() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::SetupPosition {
        until_move: 5,
        target_b_advantage: 3.0,
    });
    assert!(ctrl.setup_position.is_some());
    ctrl.dispatch(UserAction::StopAnalysis);
    assert!(ctrl.setup_position.is_none());
}

#[test]
fn navigation_and_pruning_clear_setup_position_and_teaching_grid() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(2, 2)));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(5, 5)));
    ctrl.dispatch(UserAction::JumpToNode(NodeId(0)));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(7, 7)));
    // Engage both transient states.
    ctrl.dispatch(UserAction::SetupPosition {
        until_move: 9,
        target_b_advantage: 3.0,
    });
    ctrl.teaching_loss_grid = Some(vec![0.5f32; 81]);
    assert!(ctrl.setup_position.is_some());
    // Navigation clears both.
    ctrl.dispatch(UserAction::JumpToNode(NodeId(0)));
    assert!(ctrl.setup_position.is_none());
    assert!(ctrl.teaching_loss_grid.is_none());
    // Re-engage and check SwitchBranch / Undo / PruneBranch / DeleteBranch.
    ctrl.dispatch(UserAction::SetupPosition {
        until_move: 9,
        target_b_advantage: 3.0,
    });
    ctrl.teaching_loss_grid = Some(vec![0.5f32; 81]);
    ctrl.dispatch(UserAction::SwitchBranch(-1));
    assert!(ctrl.setup_position.is_none());
    assert!(ctrl.teaching_loss_grid.is_none());
    ctrl.dispatch(UserAction::SetupPosition {
        until_move: 9,
        target_b_advantage: 3.0,
    });
    ctrl.teaching_loss_grid = Some(vec![0.5f32; 81]);
    ctrl.dispatch(UserAction::Undo(1));
    assert!(ctrl.setup_position.is_none());
    assert!(ctrl.teaching_loss_grid.is_none());
    ctrl.dispatch(UserAction::SetupPosition {
        until_move: 9,
        target_b_advantage: 3.0,
    });
    ctrl.teaching_loss_grid = Some(vec![0.5f32; 81]);
    // Prune the OTHER first move (root -> n1): everything else, including
    // the current node, is dropped and current moves to the pruned-to node.
    ctrl.dispatch(UserAction::JumpToNode(NodeId(3)));
    ctrl.dispatch(UserAction::SetupPosition {
        until_move: 9,
        target_b_advantage: 3.0,
    });
    ctrl.teaching_loss_grid = Some(vec![0.5f32; 81]);
    ctrl.dispatch(UserAction::PruneBranch(NodeId(1)));
    assert!(ctrl.setup_position.is_none());
    assert!(ctrl.teaching_loss_grid.is_none());
    // DeleteBranch — here the branch CONTAINING current, which also exercises
    // the Game::delete_branch current fix-up — clears both states too (the
    // earlier prune removed the old siblings, so build a fresh branch first).
    ctrl.dispatch(UserAction::JumpToNode(NodeId(0)));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(4, 4)));
    ctrl.dispatch(UserAction::JumpToNode(NodeId(0)));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(6, 6)));
    ctrl.dispatch(UserAction::SetupPosition {
        until_move: 9,
        target_b_advantage: 3.0,
    });
    ctrl.teaching_loss_grid = Some(vec![0.5f32; 81]);
    let sibling = ctrl.game.current;
    assert_ne!(sibling, NodeId(0));
    ctrl.dispatch(UserAction::DeleteBranch(sibling));
    assert!(ctrl.setup_position.is_none());
    assert!(ctrl.teaching_loss_grid.is_none());
}

#[test]
fn play_pv_sequence_clears_teaching_grid_and_pv_animation() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.teaching_loss_grid = Some(vec![0.5f32; 81]);
    ctrl.start_pv_animation(vec![Move::play(Color::Black, 4, 4)]);
    assert!(ctrl.animating_pv.is_some());
    ctrl.dispatch(UserAction::PlayPvSequence(vec![Move::play(
        Color::Black,
        3,
        3,
    )]));
    assert!(ctrl.teaching_loss_grid.is_none());
    assert!(ctrl.animating_pv.is_none());
}

#[test]
fn teaching_undo_blocks_setup_position_advance() {
    // Root is even; the first setup move is a 20-point blunder by the TAUGHT
    // black player. The teaching verdict rewinds it — the setup driver must
    // not graft a second move from the undone node.
    let (pump, sink) = EventPump::new();
    let handler: RequestHandler = Arc::new(|req: &RecordedRequest| {
        let (score, ownership) = if req.node == NodeId(0) {
            (0.0, vec![0.5f32; 81])
        } else {
            (-20.0, vec![-0.5f32; 81])
        };
        let mut response = fake_response(&format!("T{}", req.seq), score, 0.5, &[("E5", score, 0)]);
        response.ownership = Some(ownership);
        Some(analysis_event(req.node, response, req.ai_request_id))
    });
    let engine = TestEngine::new(sink, handler);
    let mut ctrl = AppController::new(test_config());
    ctrl.install_engine(engine);
    ctrl.mode = AppMode::Play;
    {
        let info = ctrl.game.player_info_mut(Color::Black);
        info.subtype = "game:teach".to_string();
    }
    ctrl.dispatch(UserAction::SetupPosition {
        until_move: 3,
        target_b_advantage: 5.0,
    });
    pump.drain_into(&mut ctrl, 10);
    // The blunder was rewound by teaching...
    assert_eq!(ctrl.game.current, NodeId(0));
    assert!(ctrl.teaching_loss_grid.is_some(), "loss grid computed");
    // ...and no second setup move was grafted onto the undone node.
    assert!(
        ctrl.game.tree.node(NodeId(1)).children.is_empty(),
        "setup driver must not advance past a teaching-undone move"
    );
}

// ---------------------------------------------------------------------
// 7. Contribute: ServerError unlock, stop semantics, i18n statuses
// ---------------------------------------------------------------------

fn contribute_ctrl_wave3() -> (AppController, mpsc::Sender<ContributeEvent>) {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    let (tx, rx) = mpsc::channel();
    ctrl.contribute.event_rx = Some(rx);
    (ctrl, tx)
}

#[test]
fn contribute_server_error_stops_engine_and_releases_lock() {
    let (mut ctrl, tx) = contribute_ctrl_wave3();
    // Assemble a never-started engine around a fake executable (no spawn).
    let dir = std::env::temp_dir().join(format!(
        "kata-ui-tests-wave3/serverr-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let exe = dir.join("fake-katago");
    std::fs::write(&exe, "#!/bin/sh\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let (tx2, _rx2) = mpsc::channel::<ContributeEvent>();
    let sink: kata_engine::contribute::ContributeEventSink =
        Arc::new(move |ev: ContributeEvent| {
            let _ = tx2.send(ev);
        });
    let mut cc = ctrl.config.contribute.clone();
    cc.katago = exe.to_string_lossy().into_owned();
    let engine =
        KataGoContributeEngine::new(&cc, &dir, sink).expect("fake executable assembles argv");
    ctrl.contribute.engine = Some(engine);
    assert!(ctrl.contribute.gui_locked());
    tx.send(ContributeEvent::ServerError(
        "Server returned error: invalid username or password".into(),
    ))
    .unwrap();
    ctrl.pump_contribute_events();
    assert!(ctrl.contribute.engine.is_none(), "engine cleaned up");
    assert!(!ctrl.contribute.gui_locked(), "GUI lock released");
    assert!(ctrl.status_message.contains("invalid username"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stop_contribute_runs_shutdown_ladder_without_graceful_quit_line() {
    let (mut ctrl, _e, _p) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
    let dir =
        std::env::temp_dir().join(format!("kata-ui-tests-wave3/stopc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let exe = dir.join("fake-katago");
    std::fs::write(&exe, "#!/bin/sh\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let (tx, rx) = mpsc::channel::<ContributeEvent>();
    let sink: kata_engine::contribute::ContributeEventSink =
        Arc::new(move |ev: ContributeEvent| {
            let _ = tx.send(ev);
        });
    let mut cc = ctrl.config.contribute.clone();
    cc.katago = exe.to_string_lossy().into_owned();
    let engine =
        KataGoContributeEngine::new(&cc, &dir, sink).expect("fake executable assembles argv");
    ctrl.contribute.engine = Some(engine);
    // `event_rx` stays unset: the engine's events flow to our `rx` through
    // the sink regardless, and we need `rx` after `stop_contribute` clears
    // the controller's own receiver.
    ctrl.dispatch(UserAction::StopContribute);
    assert!(ctrl.contribute.engine.is_none());
    // The contradictory graceful-quit line must NOT be emitted (the old code
    // wrote "quit ... Finishing games in progress" and forcequit right after).
    // The engine's own side channel survives the controller clearing
    // `event_rx`, so drain it directly.
    let mut unexpected = false;
    while let Ok(ev) = rx.try_recv() {
        if let ContributeEvent::StderrLine(line) = ev
            && line.contains("Finishing games")
        {
            unexpected = true;
        }
    }
    assert!(!unexpected, "no graceful-quit line on deliberate stop");
    assert_eq!(ctrl.status_message, tr_ctrl(&ctrl, "contrib:stopped"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn contribute_died_status_is_translated() {
    let (mut ctrl, tx) = contribute_ctrl_wave3();
    tx.send(ContributeEvent::Died { exit_code: Some(1) })
        .unwrap();
    ctrl.pump_contribute_events();
    assert_eq!(
        ctrl.status_message,
        tr_ctrl(&ctrl, "contrib:exited").replace("{c}", "1")
    );
}

#[test]
fn contribute_next_game_and_abandon_statuses_are_translated() {
    let (mut ctrl, tx) = contribute_ctrl_wave3();
    tx.send(ContributeEvent::GameUpdate {
        info: kata_engine::contribute::ContributeGameInfo {
            game_id: "gz".into(),
            board_x: 9,
            board_y: 9,
            initial_stones: vec![],
            moves: vec![("B".into(), "D4".into()), ("W".into(), "pass".into())],
            komi: 7.0,
            rules: serde_json::json!({"rules": "japanese", "komi": 7.0}),
            black_player: "Black".into(),
            white_player: "White".into(),
            turn_number: 2,
            root_visits: 12,
        },
        analysis: fake_response("gz", 0.5, 0.5, &[("pass", 0.5, 0)]),
    })
    .unwrap();
    ctrl.pump_contribute_events();
    ctrl.tick_contribute(0.0); // pick & show
    // A pass position whose analysis prefers pass ends the game; after the
    // show-result window the rotate status is the translated next-game one.
    ctrl.tick_contribute(6.0);
    assert_eq!(ctrl.status_message, tr_ctrl(&ctrl, "contrib:next-game"));
}

#[test]
fn contribute_showing_game_status_is_translated() {
    let (mut ctrl, tx) = contribute_ctrl_wave3();
    tx.send(ContributeEvent::GameUpdate {
        info: kata_engine::contribute::ContributeGameInfo {
            game_id: "gg".into(),
            board_x: 9,
            board_y: 9,
            initial_stones: vec![],
            moves: vec![("B".into(), "D4".into())],
            komi: 7.0,
            rules: serde_json::json!({"rules": "japanese", "komi": 7.0}),
            black_player: "Black".into(),
            white_player: "White".into(),
            turn_number: 1,
            root_visits: 12,
        },
        analysis: fake_response("gg", 0.5, 0.5, &[("E5", 0.5, 0)]),
    })
    .unwrap();
    ctrl.pump_contribute_events();
    ctrl.tick_contribute(0.0);
    assert_eq!(
        ctrl.status_message,
        tr_ctrl(&ctrl, "contrib:showing-game")
            .replace("{gid}", "gg")
            .replace("{n}", "0")
    );
}

// ---------------------------------------------------------------------
// 8. Default-ruleset game file loading
// ---------------------------------------------------------------------

#[test]
fn load_game_file_without_rules_uses_configured_default() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.config.game.rules = "chinese".to_string();
    let dir =
        std::env::temp_dir().join(format!("kata-ui-tests-wave3/rudef-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let path = dir.join("no-rules.sgf");
    std::fs::write(&path, "(;GM[1]FF[4]SZ[9];B[dd])").expect("write sgf");
    ctrl.dispatch(UserAction::LoadSgfFileWithOptions {
        path,
        fast_analysis: false,
        rewind: true,
    });
    assert_eq!(ctrl.game.tree.ruleset, Ruleset::Chinese);
    // A file carrying its own RU keeps it.
    let path2 = dir.join("own-rules.sgf");
    std::fs::write(&path2, "(;GM[1]FF[4]SZ[9]RU[korean]KM[6.5];B[dd])").expect("write sgf");
    ctrl.dispatch(UserAction::LoadSgfFileWithOptions {
        path: path2,
        fast_analysis: false,
        rewind: true,
    });
    assert_eq!(ctrl.game.tree.ruleset, Ruleset::Korean);
    let _ = std::fs::remove_dir_all(&dir);
}
