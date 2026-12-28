//! Navigation / overlay / analysis-request controller tests, split out of
//! the main test module to keep files under the size budget.

use super::tests::*;
use crate::actions::{ExtraAnalysisKind, OverlayKind, UserAction};
use kata_core::{AppMode, NodeId, RegionOfInterest};

#[test]
fn undo_redo_navigation() {
    let (mut ctrl, _engine, pump) = controller_with_engine(StrategyBehavior::SelectFromAnalysis);
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(2, 2)));
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(5, 5)));
    pump.drain_into(&mut ctrl, 10);
    let deep = ctrl.game.current;
    assert_eq!(deep, NodeId(2));
    ctrl.dispatch(UserAction::Undo(1));
    assert_eq!(ctrl.game.current, NodeId(1), "undo goes to parent");
    ctrl.dispatch(UserAction::Redo(1));
    assert_eq!(ctrl.game.current, NodeId(2), "redo returns to the child");
    ctrl.dispatch(UserAction::JumpToNode(NodeId(0)));
    assert_eq!(ctrl.game.current, NodeId(0), "jump to root");
}

#[test]
fn overlays_toggle_per_mode() {
    let (mut ctrl, _e, _p) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.mode = AppMode::Play;
    ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Eval));
    assert!(ctrl.config.ui_state.play_overlays.eval);
    assert!(
        ctrl.config.ui_state.analyze_overlays.eval,
        "analyze stays untouched"
    );
    ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Eval));
    assert!(!ctrl.config.ui_state.play_overlays.eval);
    ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::MoveNumbers));
    assert!(ctrl.show_move_numbers);
    ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Coordinates));
    assert!(!ctrl.show_coords);
}

#[test]
fn roi_selection_flows_into_queries() {
    let (mut ctrl, engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    let roi = RegionOfInterest {
        x_min: 2,
        x_max: 5,
        y_min: 2,
        y_max: 5,
    };
    ctrl.dispatch(UserAction::SelectRoi(Some(roi)));
    assert_eq!(ctrl.game.region_of_interest, Some(roi));
    assert!(!ctrl.selecting_roi);
    let before = engine.requests().len();
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(3, 3)));
    let requests = engine.requests();
    assert!(requests.len() > before);
    assert_eq!(requests.last().unwrap().region_of_interest, Some(roi));
    // Clearing works too.
    ctrl.dispatch(UserAction::SelectRoi(None));
    assert_eq!(ctrl.game.region_of_interest, None);
}

#[test]
fn extra_analysis_kinds_map_to_queries() {
    let (mut ctrl, engine, pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(4, 4)));
    pump.drain_into(&mut ctrl, 10);
    let base = engine.requests().len();

    ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Extra));
    let last = engine.requests().last().unwrap().clone();
    assert_eq!(last.priority, kata_core::PRIORITY_EXTRA_ANALYSIS);
    // At least max_visits on top of whatever was requested before.
    assert!(last.visits.unwrap_or(0) >= 500);

    ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Alternative));
    let last = engine.requests().last().unwrap().clone();
    assert!(last.find_alternatives);
    assert_eq!(last.priority, kata_core::PRIORITY_ALTERNATIVES);

    ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Stop));
    ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::ResetCurrent));
    assert!(engine.requests().len() >= base + 3);
}

#[test]
fn reanalyze_game_covers_all_nodes() {
    let (mut ctrl, engine, pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(2, 2)));
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(6, 6)));
    pump.drain_into(&mut ctrl, 10);
    let base = engine.requests().len();
    ctrl.dispatch(UserAction::ReAnalyzeGame {
        visits: 800,
        mistakes_only: false,
        move_range: None,
    });
    let requests = engine.requests();
    let reanalyzed: Vec<NodeId> = requests[base..].iter().map(|r| r.node).collect();
    assert!(reanalyzed.contains(&NodeId(0)));
    assert!(reanalyzed.contains(&NodeId(1)));
    assert!(reanalyzed.contains(&NodeId(2)));
    assert!(requests[base..].iter().all(|r| r.visits == Some(800)));
}

#[test]
fn reanalyze_range_filters_by_depth() {
    let (mut ctrl, engine, pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    for &(x, y) in &[(2u8, 2u8), (6, 6), (3, 3)] {
        ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(x, y)));
    }
    pump.drain_into(&mut ctrl, 10);
    let base = engine.requests().len();
    ctrl.dispatch(UserAction::ReAnalyzeGame {
        visits: 100,
        mistakes_only: false,
        move_range: Some((0, 1)),
    });
    let reanalyzed: Vec<NodeId> = engine.requests()[base..].iter().map(|r| r.node).collect();
    // M7-09 upstream semantics: popup move numbers are `depth - 1`
    // (game.py:631), so range 0-1 covers moves 0 and 1 = depths 1 and 2 —
    // the root (move -1) is excluded.
    assert!(
        reanalyzed.contains(&NodeId(1)) && reanalyzed.contains(&NodeId(2)),
        "moves 0 and 1 are in range"
    );
    assert!(
        !reanalyzed.contains(&NodeId(0)),
        "root is never in a 0-based range"
    );
    assert!(
        !reanalyzed.contains(&NodeId(3)),
        "move 2 is outside range 0-1"
    );
}
