//! Track 4 (kata-ui) review-fix regression tests, split out of the main
//! controller test module. Shares the doubles defined in `tests.rs`.

use super::tests::*;
use crate::actions::{ExtraAnalysisKind, UserAction};
use kata_core::{AppMode, Color, NodeId, PlayerType, RootInfo};
use std::sync::atomic::Ordering;
// ---------------------------------------------------------------------
// Track 4 review-fix regressions
// ---------------------------------------------------------------------

#[test]
fn extra_analysis_cumulatively_adds_visits() {
    let (mut ctrl, engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    let node = ctrl.game.current;
    let max_visits = ctrl.config.engine.max_visits;
    ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Extra));
    let visits1 = engine.requests().last().unwrap().visits.unwrap();
    assert_eq!(visits1, max_visits);
    assert_eq!(
        ctrl.game.tree.node(node).analysis_visits_requested,
        max_visits,
        "requested visits tracked after the first Extra"
    );
    ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Extra));
    let visits2 = engine.requests().last().unwrap().visits.unwrap();
    assert_eq!(visits2, max_visits * 2, "500 -> 1000");
    assert_eq!(
        ctrl.game.tree.node(node).analysis_visits_requested,
        max_visits * 2
    );
    ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Extra));
    let visits3 = engine.requests().last().unwrap().visits.unwrap();
    assert_eq!(visits3, max_visits * 3, "1000 -> 1500");
}

#[test]
fn stop_analysis_terminates_everything() {
    let (mut ctrl, engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.pondering = true;
    ctrl.selfplaying = true;
    ctrl.dispatch(UserAction::StopAnalysis);
    assert_eq!(engine.stopped_ponder.load(Ordering::SeqCst), 1);
    assert_eq!(engine.terminated_all.load(Ordering::SeqCst), 1);
    assert!(!ctrl.pondering);
    assert!(!ctrl.selfplaying);
}

#[test]
fn delete_branch_of_ancestor_of_current_navigates_cleanly() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(2, 2)));
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(5, 5)));
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(3, 3)));
    // current == NodeId(3); deleting NodeId(1) (an ancestor) must not leave
    // current dangling.
    ctrl.dispatch(UserAction::DeleteBranch(NodeId(1)));
    assert!(
        ctrl.game.current.0 < ctrl.game.tree.nodes.len(),
        "current must stay a live node"
    );
    assert_eq!(ctrl.game.current, NodeId(0));
    // Board still navigable afterwards.
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(1, 1)));
    assert_eq!(
        ctrl.game
            .tree
            .node(ctrl.game.current)
            .primary_move()
            .unwrap()
            .coords,
        Some(kata_core::Coord::new(1, 1)),
        "a fresh move lands on a live node"
    );
}

#[test]
fn switch_branch_moves_between_same_depth_siblings() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    // Main line: (2,2) then (5,5). Variation: (2,2) then (6,6).
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(2, 2)));
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(5, 5)));
    ctrl.dispatch(UserAction::Undo(1));
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(6, 6)));
    assert_eq!(ctrl.game.current, NodeId(3));
    ctrl.dispatch(UserAction::SwitchBranch(-1));
    assert_eq!(ctrl.game.current, NodeId(2), "up goes to the main sibling");
    ctrl.dispatch(UserAction::SwitchBranch(1));
    assert_eq!(ctrl.game.current, NodeId(3), "down returns");
    ctrl.dispatch(UserAction::SwitchBranch(1));
    assert_eq!(ctrl.game.current, NodeId(3), "clamped at the edge");
}

#[test]
fn toggle_collapse_branch_round_trips_shortcut() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(2, 2)));
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(5, 5)));
    let leaf = ctrl.game.current;
    ctrl.dispatch(UserAction::ToggleCollapseBranch(leaf));
    assert!(
        ctrl.game.tree.node(leaf).shortcut_from.is_some(),
        "collapse adds a shortcut to the leaf"
    );
    ctrl.dispatch(UserAction::ToggleCollapseBranch(leaf));
    assert!(ctrl.game.tree.node(leaf).shortcut_from.is_none());
}

#[test]
fn ai_query_result_never_overwrites_node_analysis() {
    // P0-6: the AI selection result must feed ONLY the strategy.
    let (mut ctrl, _engine, pump) = controller_with_engine(StrategyBehavior::SelectFromAnalysis);
    ctrl.mode = AppMode::Play;
    {
        let info = ctrl.game.player_info_mut(Color::White);
        info.player_type = PlayerType::Ai;
        info.subtype = "ai:default".to_string();
    }
    // Set a sentinel analysis on the root.
    {
        let root = ctrl.game.tree.root;
        let node = ctrl.game.tree.node_mut(root);
        node.analysis = kata_core::AnalysisData {
            root: Some(RootInfo {
                score_lead: 7.5,
                winrate: 0.9,
                visits: 42,
                ..RootInfo::default()
            }),
            completed: true,
            ..kata_core::AnalysisData::default()
        };
    }
    // Human plays, AI query fires.
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(3, 3)));
    pump.drain_into(&mut ctrl, 10);
    // The AI answered from the query's own analysis...
    assert_eq!(ctrl.game.current, NodeId(2));
    // ...but the ROOT's stored analysis kept its sentinel values.
    let root_score = ctrl.game.tree.node(NodeId(0)).analysis.score();
    assert!(
        (root_score.unwrap() - 7.5).abs() < 1e-9,
        "root analysis untouched"
    );
    assert_eq!(ctrl.game.tree.node(NodeId(0)).analysis.root_visits(), 42);
}

#[test]
fn taught_human_defers_ai_opponent_until_verdict() {
    // The taught black plays; the white AI must NOT move until black's move
    // survives the teaching verdict (P0-6).
    let (mut ctrl, engine, pump) = controller_with_engine(StrategyBehavior::SelectFromAnalysis);
    ctrl.mode = AppMode::Play;
    {
        let info = ctrl.game.player_info_mut(Color::Black);
        info.subtype = "game:teach".to_string();
    }
    {
        let info = ctrl.game.player_info_mut(Color::White);
        info.player_type = PlayerType::Ai;
        info.subtype = "ai:default".to_string();
    }
    // Root analysis first (a fine position, no blunder incoming).
    pump.push(analysis_event(
        NodeId(0),
        fake_response("root", 0.0, 0.5, &[("E5", 0.0, 0)]),
        None,
    ));
    let before = engine.requests().len();
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(1, 1)));
    // No AI query until the move's own analysis arrives.
    assert!(
        !engine.requests()[before..]
            .iter()
            .any(|r| r.ai_request_id.is_some()),
        "AI opponent waits for the teaching verdict"
    );
    // The move's analysis arrives: a small loss -> no auto-undo -> AI moves.
    pump.push(analysis_event(
        NodeId(1),
        fake_response("m1", -0.2, 0.5, &[("E5", -0.2, 0)]),
        None,
    ));
    pump.drain_into(&mut ctrl, 10);
    assert_eq!(
        ctrl.game.current,
        NodeId(2),
        "AI took its turn after the verdict cleared the move"
    );
}

#[test]
fn smart_two_ply_undo_lands_on_human_turn() {
    let (mut ctrl, _engine, pump) = controller_with_engine(StrategyBehavior::SelectFromAnalysis);
    ctrl.mode = AppMode::Play;
    {
        let info = ctrl.game.player_info_mut(Color::White);
        info.player_type = PlayerType::Ai;
        info.subtype = "ai:default".to_string();
    }
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(3, 3)));
    pump.drain_into(&mut ctrl, 10);
    assert_eq!(ctrl.game.current, NodeId(2), "human + AI moves played");
    ctrl.dispatch(UserAction::Undo(1));
    assert_eq!(
        ctrl.game.current,
        NodeId(1),
        "undo in Play vs AI rewinds both the AI reply and the human move"
    );
}

#[test]
fn sgf_load_restores_players_and_rewinds() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    let sgf = "(;GM[1]FF[4]SZ[9]PB[Alice]BR[5k]PW[Bob]WR[3d];B[dd];W[cc];B[ee])";
    ctrl.load_sgf_content(sgf).expect("parse sgf");
    assert_eq!(
        ctrl.game.player_info(Color::Black).name,
        "Alice",
        "PB restored into player info"
    );
    assert_eq!(
        ctrl.game.player_info(Color::White).sgf_rank.as_deref(),
        Some("3d"),
        "WR restored into player info"
    );
    assert_eq!(
        ctrl.game.current,
        NodeId(3),
        "load_sgf_rewind defaults to landing at the final move"
    );

    ctrl.config.general.load_sgf_rewind = true;
    ctrl.load_sgf_content(sgf).expect("parse sgf with rewind");
    assert_eq!(
        ctrl.game.current,
        NodeId(0),
        "explicit load_sgf_rewind=true stays at root"
    );

    ctrl.config.general.load_sgf_rewind = false;
    let puzzle = "(;GM[1]FF[4]SZ[9]AB[dd][ed]AW[cc][dc];B[ee];W[ff])";
    ctrl.load_sgf_content(puzzle).expect("parse setup puzzle");
    assert_eq!(
        ctrl.game.current,
        NodeId(0),
        "setup problem SGF stays at root to avoid spoiling the answer"
    );

    let handicap = "(;GM[1]FF[4]SZ[9]HA[2]AB[cg][gc];W[ee];B[cc])";
    ctrl.load_sgf_content(handicap).expect("parse handicap game");
    assert_eq!(
        ctrl.game.current,
        NodeId(2),
        "handicap game SGF jumps to the final move"
    );
}
