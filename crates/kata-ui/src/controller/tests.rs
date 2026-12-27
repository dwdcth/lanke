//! Headless unit tests for [`AppController`] driven by a self-contained
//! `TestEngine` (implements the frozen `AnalysisEngine` trait) and a
//! `TestStrategy` (implements the frozen `AiStrategy` trait). No `cpui`, no
//! real engine, no `~/.katrain` access — temp dirs only.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use kata_ai::{AiMoveDecision, AiMovePlan, AiStrategy, ParamKind, ParamSpec, StrategyMetadata};
use kata_core::{
    AnalysisResponse, AppMode, BoardSize, Color, Config, Move, MoveInfo, NodeId, PlayerType,
    RegionOfInterest, RootInfo,
};
use kata_engine::{
    AnalysisEngine, EngineEvent, EngineEventSink, EngineStatus, ProtocolCapabilities, QueryId,
    QueryOptions,
};
use rand::RngCore;

use crate::actions::{ExtraAnalysisKind, NewGameParams, OverlayKind, UserAction};
use crate::controller::AppController;

// ---------------------------------------------------------------------
// Test doubles
// ---------------------------------------------------------------------

#[derive(Debug, Clone)]
struct RecordedRequest {
    seq: u64,
    node: NodeId,
    visits: Option<u32>,
    priority: i32,
    find_alternatives: bool,
    region_of_interest: Option<RegionOfInterest>,
    ai_request_id: Option<u64>,
}

type RequestHandler = Arc<dyn Fn(&RecordedRequest) -> Option<EngineEvent> + Send + Sync>;

/// Deterministic engine double: records every request and synchronously emits
/// whatever the installed handler produces for it.
struct TestEngine {
    requests: Mutex<Vec<RecordedRequest>>,
    handler: Mutex<RequestHandler>,
    sink: EngineEventSink,
    generation: AtomicU64,
    terminated: AtomicU64,
    stopped_ponder: AtomicU64,
}

impl TestEngine {
    fn new(sink: EngineEventSink, handler: RequestHandler) -> Arc<Self> {
        Arc::new(Self {
            requests: Mutex::new(Vec::new()),
            handler: Mutex::new(handler),
            sink,
            generation: AtomicU64::new(0),
            terminated: AtomicU64::new(0),
            stopped_ponder: AtomicU64::new(0),
        })
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl AnalysisEngine for TestEngine {
    fn request_analysis(
        &self,
        _tree: &kata_core::GameTree,
        node_id: NodeId,
        opts: QueryOptions,
        ai_request_id: Option<u64>,
    ) -> Result<QueryId, kata_engine::EngineError> {
        let seq = self.requests.lock().unwrap().len() as u64 + 1;
        let recorded = RecordedRequest {
            seq,
            node: node_id,
            visits: opts.visits,
            priority: opts.priority,
            find_alternatives: opts.find_alternatives,
            region_of_interest: opts.region_of_interest,
            ai_request_id,
        };
        let event = (self.handler.lock().unwrap())(&recorded);
        self.requests.lock().unwrap().push(recorded);
        let id = QueryId(format!("T{seq}"));
        if let Some(event) = event {
            (self.sink)(event);
        }
        Ok(id)
    }

    fn terminate_query(&self, _id: &QueryId) {
        self.terminated.fetch_add(1, Ordering::SeqCst);
    }

    fn terminate_node_queries(&self, _node_id: NodeId) {
        self.terminated.fetch_add(1, Ordering::SeqCst);
    }

    fn stop_pondering(&self) {
        self.stopped_ponder.fetch_add(1, Ordering::SeqCst);
    }

    fn on_new_game(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    fn restart(&self) -> Result<(), kata_engine::EngineError> {
        Ok(())
    }

    fn shutdown(&self) {}

    fn is_idle(&self) -> bool {
        true
    }

    fn queries_remaining(&self) -> usize {
        0
    }

    fn capabilities(&self) -> ProtocolCapabilities {
        ProtocolCapabilities {
            backend_kind: "test".into(),
            human_model_configured: Some(false),
            ownership_enabled: true,
        }
    }

    fn status(&self) -> EngineStatus {
        EngineStatus::Ready
    }

    fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }
}

/// Behavior of the test AI strategy, swappable between calls.
#[derive(Clone, Debug)]
enum StrategyBehavior {
    /// Fixed move returned without any engine query.
    Ready(u8, u8),
    /// Answer with a query; the move is selected from the analysis.
    SelectFromAnalysis,
}

struct TestStrategy {
    behavior: Mutex<StrategyBehavior>,
}

impl AiStrategy for TestStrategy {
    fn metadata(&self) -> StrategyMetadata {
        StrategyMetadata {
            key: "ai:default",
            category: kata_ai::StrategyCategory::Engine,
            needs_extra_query: false,
            uses_human_model: false,
            params: vec![ParamSpec {
                key: "strength",
                label_key: "ai/strength",
                kind: ParamKind::Float {
                    min: 0.0,
                    max: 1.0,
                    step: 0.05,
                },
                default: serde_json::json!(0.5),
                is_key_property: false,
            }],
        }
    }

    fn estimate_rank(&self, _settings: &serde_json::Value) -> Option<f64> {
        Some(-5.0)
    }

    fn plan(
        &self,
        _ctx: &kata_ai::StrategyContext<'_>,
        _rng: &mut dyn RngCore,
    ) -> Result<AiMovePlan, kata_ai::AiError> {
        match self.behavior.lock().unwrap().clone() {
            StrategyBehavior::Ready(x, y) => Ok(AiMovePlan::Ready(AiMoveDecision {
                mv: Move::play(Color::Black, x, y),
                thoughts: "test ready move".into(),
            })),
            StrategyBehavior::SelectFromAnalysis => Ok(AiMovePlan::NeedQuery {
                opts: QueryOptions {
                    visits: Some(10),
                    priority: 10_000,
                    ..QueryOptions::standard()
                },
                strategy_key: "ai:default",
            }),
        }
    }

    fn select_from_analysis(
        &self,
        ctx: &kata_ai::StrategyContext<'_>,
        analysis: &kata_core::AnalysisData,
        _rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, kata_ai::AiError> {
        let next = ctx.game.tree.next_player(ctx.node_id);
        let candidates = analysis.candidate_moves(next, ctx.game.tree.board_size);
        let mv = candidates
            .first()
            .map(|c| c.info.move_gtp.clone())
            .ok_or(kata_ai::AiError::AnalysisMissing)?;
        let mv = Move::from_gtp(&mv, next).map_err(kata_ai::AiError::Core)?;
        Ok(AiMoveDecision {
            mv,
            thoughts: "picked top move".into(),
        })
    }
}

/// Event collector: the engine sink records events; tests pump them into the
/// controller (possibly generating follow-up events, hence the loop).
#[derive(Clone)]
struct EventPump {
    queue: Arc<Mutex<VecDeque<EngineEvent>>>,
}

impl EventPump {
    fn new() -> (Self, EngineEventSink) {
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let sink_queue = queue.clone();
        let sink: EngineEventSink =
            Arc::new(move |ev: EngineEvent| sink_queue.lock().unwrap().push_back(ev));
        (Self { queue }, sink)
    }

    fn push(&self, ev: EngineEvent) {
        self.queue.lock().unwrap().push_back(ev);
    }

    fn drain_into(&self, ctrl: &mut AppController, max_rounds: usize) {
        for _ in 0..max_rounds {
            let batch: Vec<EngineEvent> = self.queue.lock().unwrap().drain(..).collect();
            if batch.is_empty() {
                break;
            }
            for ev in batch {
                ctrl.handle_engine_event(ev);
            }
        }
    }
}

/// Standard fake analysis response for a node.
fn fake_response(
    id: &str,
    root_score: f64,
    root_winrate: f64,
    moves: &[(&str, f64, i32)],
) -> AnalysisResponse {
    AnalysisResponse {
        id: id.to_string(),
        turn_number: 0,
        root_info: Some(RootInfo {
            score_lead: root_score,
            score_selfplay: root_score,
            winrate: root_winrate,
            visits: 100,
            ..RootInfo::default()
        }),
        move_infos: moves
            .iter()
            .map(|&(gtp, score, order)| MoveInfo {
                move_gtp: gtp.to_string(),
                visits: 40,
                winrate: root_winrate,
                score_lead: score,
                prior: 0.1,
                order,
                pv: vec![gtp.to_string(), "C3".to_string()],
                ..MoveInfo::default()
            })
            .collect(),
        ..AnalysisResponse::default()
    }
}

fn analysis_event(
    node: NodeId,
    response: AnalysisResponse,
    ai_request_id: Option<u64>,
) -> EngineEvent {
    EngineEvent::AnalysisResult {
        query_id: QueryId(response.id.clone()),
        node_id: node,
        generation: 0,
        response: Box::new(response),
        partial: false,
        refine_move: None,
        find_alternatives: false,
        region_of_interest: None,
        ai_request_id,
    }
}

fn test_config() -> Config {
    let mut config = Config::default();
    config.game.size = "9".to_string();
    config
}

/// Controller wired with the test engine whose handler produces a small fixed
/// analysis for every request (top move E5 for whoever is to play).
fn controller_with_engine(
    behavior: StrategyBehavior,
) -> (AppController, Arc<TestEngine>, EventPump) {
    let (pump, sink) = EventPump::new();
    let handler: RequestHandler = Arc::new(|req: &RecordedRequest| {
        let response = fake_response(
            &format!("T{}", req.seq),
            0.5,
            0.5,
            &[("E5", 0.5, 0), ("C3", -0.2, 1)],
        );
        Some(analysis_event(req.node, response, req.ai_request_id))
    });
    let engine = TestEngine::new(sink, handler);
    let mut ctrl = AppController::new(test_config());
    ctrl.install_engine(engine.clone());
    let strategy = TestStrategy {
        behavior: Mutex::new(behavior),
    };
    ctrl.ai_registry.register(Arc::new(strategy));
    (ctrl, engine, pump)
}

fn temp_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("kata-ui-tests");
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(format!("{name}-{}.sgf", std::process::id()))
}

// ---------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------

#[test]
fn play_move_requests_analysis_then_ai_answers() {
    let (mut ctrl, engine, pump) = controller_with_engine(StrategyBehavior::SelectFromAnalysis);
    ctrl.mode = AppMode::Play;
    // White plays as AI.
    {
        let info = ctrl.game.player_info_mut(Color::White);
        info.player_type = PlayerType::Ai;
        info.subtype = "ai:default".to_string();
    }
    let rev0 = ctrl.board_rev;
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(3, 3)));

    // Two queries: analysis of the played node + the AI move query.
    pump.drain_into(&mut ctrl, 10);

    let requests = engine.requests();
    assert!(
        requests.len() >= 2,
        "expected >= 2 requests, got {}",
        requests.len()
    );
    assert!(
        requests[1].ai_request_id.is_some(),
        "second request is the AI query"
    );
    // Black played D4-ish (3,3); the AI (white) answered with the scripted top
    // move E5 = (4,4).
    assert_eq!(ctrl.game.current, NodeId(2));
    assert_eq!(
        ctrl.game
            .tree
            .node(NodeId(1))
            .primary_move()
            .unwrap()
            .coords,
        Some(kata_core::Coord::new(3, 3))
    );
    let white_move = ctrl.game.tree.node(NodeId(2)).primary_move().unwrap();
    assert_eq!(white_move.player, Color::White);
    assert_eq!(white_move.coords, Some(kata_core::Coord::new(4, 4)));
    assert!(!ctrl.game.tree.node(NodeId(2)).ai_thoughts.is_empty());
    assert!(ctrl.board_rev > rev0);
    assert!(ctrl.pending_ai_query.is_none());
}

#[test]
fn ready_strategy_plays_without_query() {
    let (mut ctrl, engine, _pump) = controller_with_engine(StrategyBehavior::Ready(2, 6));
    let before = engine.requests().len();
    ctrl.dispatch(UserAction::RequestAiMove);
    // no EXTRA ai query: only the standard post-move analysis of the new node
    assert_eq!(engine.requests().len(), before + 1, "ready plan needs no ai query");
    let mv = ctrl
        .game
        .tree
        .node(ctrl.game.current)
        .primary_move()
        .unwrap();
    assert_eq!(mv.coords, Some(kata_core::Coord::new(2, 6)));
}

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
fn teaching_auto_undo_on_big_blunder() {
    // The engine's own replies ARE the analysis: root even, node 1 a 20-point
    // blunder (manual event injection would race with the auto replies).
    let (pump, sink) = EventPump::new();
    let handler: RequestHandler = Arc::new(|req: &RecordedRequest| {
        let score = if req.node == NodeId(0) { 0.0 } else { -20.0 };
        let response = fake_response(&format!("T{}", req.seq), score, 0.5, &[("E5", score, 0)]);
        Some(analysis_event(req.node, response, req.ai_request_id))
    });
    let engine = TestEngine::new(sink, handler);
    let mut ctrl = AppController::new(test_config());
    ctrl.install_engine(engine.clone());
    ctrl.ai_registry
        .register(Arc::new(TestStrategy {
            behavior: Mutex::new(StrategyBehavior::SelectFromAnalysis),
        }));
    ctrl.mode = AppMode::Play;
    {
        let info = ctrl.game.player_info_mut(Color::Black);
        info.subtype = "game:teach".to_string();
    }
    // root analysis arrives first (black even), then the played node's reply
    pump.push(analysis_event(
        NodeId(0),
        fake_response("root", 0.0, 0.5, &[("E5", 0.0, 0)]),
        None,
    ));
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(0, 0)));
    pump.drain_into(&mut ctrl, 10);
    let node = &ctrl.game.tree.node(NodeId(1));
    assert_eq!(
        node.auto_undo,
        Some(true),
        "blunder must be flagged for auto undo"
    );
    assert_eq!(
        ctrl.game.current,
        NodeId(0),
        "teaching mode rewinds the blunder"
    );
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
    assert!(reanalyzed.contains(&NodeId(0)) && reanalyzed.contains(&NodeId(1)));
    assert!(
        !reanalyzed.contains(&NodeId(2)),
        "move 2 is outside range 0-1"
    );
    assert!(!reanalyzed.contains(&NodeId(3)));
}

#[test]
fn engine_error_opens_recovery_and_clears_pondering() {
    let (mut ctrl, _e, _p) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.pondering = true;
    ctrl.handle_engine_event(EngineEvent::EngineError {
        message: "Uncaught exception: boom".into(),
        code: Some("SIGSEGV".into()),
        engine_type: "local".into(),
        allow_recovery: true,
    });
    assert!(ctrl.engine_recovery.is_some());
    assert!(!ctrl.pondering);
    let recovery = ctrl.take_engine_error().unwrap();
    assert_eq!(recovery.engine_type, "local");
    assert!(ctrl.take_engine_error().is_none());
}

#[test]
fn stale_generation_results_are_discarded() {
    let (mut ctrl, _e, pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    let mut stale = analysis_event(
        NodeId(0),
        fake_response("stale", -99.0, 0.1, &[("E5", -99.0, 0)]),
        None,
    );
    if let EngineEvent::AnalysisResult { generation, .. } = &mut stale {
        *generation = 42; // not the engine's current generation
    }
    pump.push(stale);
    pump.drain_into(&mut ctrl, 5);
    // no analysis applied anywhere (the response was dropped)
    assert!(!ctrl.game.tree.node(NodeId(0)).analysis.exists());
}

#[test]
fn pv_animation_state_machine() {
    let (mut ctrl, _e, _p) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    let pv = vec![
        Move::play(Color::Black, 4, 4),
        Move::play(Color::White, 3, 3),
        Move::play(Color::Black, 5, 5),
    ];
    ctrl.start_pv_animation(pv);
    assert!(ctrl.animating_pv.is_some());
    assert_eq!(ctrl.pv_index, 0);
    ctrl.pv_step(true);
    ctrl.pv_step(true);
    assert_eq!(ctrl.pv_index, 2);
    ctrl.pv_step(true);
    assert_eq!(ctrl.pv_index, 2, "clamped at the end");
    ctrl.pv_step(false);
    assert_eq!(ctrl.pv_index, 1);
    ctrl.stop_pv_animation();
    assert!(ctrl.animating_pv.is_none());
    ctrl.pv_step(true); // no-op
    assert_eq!(ctrl.pv_index, 0);
}

#[test]
fn timers_count_down_and_flag() {
    let (mut ctrl, _e, _p) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.config.timer.main_time = 0; // straight to byo-yomi
    ctrl.config.timer.byo_length = 30;
    ctrl.config.timer.byo_periods = 2;
    ctrl.clocks[0] = crate::controller::PlayerClock {
        main_left: 0.0,
        byo_periods_left: 2,
        byo_left: 1.0,
    };
    // Black to move on an empty board.
    let sound = ctrl.tick_timers(2.0);
    assert_eq!(sound, crate::controller::ClockSound::Flagged);
    assert_eq!(ctrl.clocks[0].byo_periods_left, 1);
    assert!((ctrl.clocks[0].byo_left - 30.0).abs() < 1e-9);
}

#[test]
fn new_game_resets_state_and_engine() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(2, 2)));
    ctrl.dispatch(UserAction::RotateBoard);
    ctrl.dispatch(UserAction::NewGame(NewGameParams {
        board_size: BoardSize::square(13),
        komi: 0.5,
        handicap: 0,
        ruleset: kata_core::Ruleset::Chinese,
        black_type: PlayerType::Human,
        black_subtype: "game:normal".into(),
        white_type: PlayerType::Ai,
        white_subtype: "ai:default".into(),
    }));
    assert_eq!(ctrl.game.tree.board_size, BoardSize::square(13));
    assert_eq!(ctrl.game.current, NodeId(0));
    assert_eq!(ctrl.rotation, 0);
    assert_eq!(ctrl.mode, AppMode::Play);
    assert!(ctrl.game.player_info(Color::White).is_ai());
    assert_eq!(
        ctrl.game.player_info(Color::White).strategy_key(),
        "ai:default"
    );
}

#[test]
fn mode_toggle_switches_and_stops_ponder() {
    let (mut ctrl, engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.pondering = true;
    ctrl.dispatch(UserAction::ToggleMode); // Analyze -> Play
    assert_eq!(ctrl.mode, AppMode::Play);
    assert!(!ctrl.pondering);
    assert_eq!(engine.stopped_ponder.load(Ordering::SeqCst), 1);
    ctrl.dispatch(UserAction::ToggleMode); // Play -> Analyze
    assert_eq!(ctrl.mode, AppMode::Analyze);
}

#[test]
fn sgf_round_trip_through_controller() {
    let (mut ctrl, _engine, pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    let sgf = "(;GM[1]FF[4]SZ[9]KM[6.5];B[dd];W[cc];B[ee])";
    ctrl.load_sgf_content(sgf).expect("parse sgf");
    pump.drain_into(&mut ctrl, 10);
    assert_eq!(ctrl.mode, AppMode::Analyze);
    assert_eq!(ctrl.game.tree.nodes.len(), 4, "root + 3 moves");
    assert_eq!(ctrl.game.tree.board_size, BoardSize::square(9));
    let path = temp_path("roundtrip");
    ctrl.save_sgf(&path).expect("save sgf");
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("GM[1]"), "saved sgf keeps core properties");
    let (mut ctrl2, _e2, _p2) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl2.load_sgf_file(&path).expect("reload sgf");
    assert_eq!(ctrl2.game.tree.nodes.len(), 4, "reload preserves the tree");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn tsumego_frame_reports_skeleton_errors_gracefully() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::ApplyTsumegoFrame {
        ko: false,
        margin: 2,
    });
    // With the skeleton core this reports an error message; with the finished
    // core it produces a framed playing mode. Either way it must not panic.
    assert!(!ctrl.status_message.is_empty() || ctrl.mode == AppMode::Play);
}

#[test]
fn insert_mode_toggle_and_mode_switch() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(4, 4)));
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(3, 3)));
    ctrl.mode = AppMode::Play;
    ctrl.dispatch(UserAction::ToggleInsertMode);
    // Insert mode forces analysis mode.
    assert_eq!(ctrl.mode, AppMode::Analyze);
    // Toggling again exits cleanly.
    ctrl.dispatch(UserAction::ToggleInsertMode);
    assert!(!ctrl.game.insert_mode);
}

#[test]
fn note_editing_targets_current_node() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::PlayIntersection(kata_core::Coord::new(2, 5)));
    ctrl.dispatch(UserAction::SetNote("好棋！".into()));
    assert_eq!(ctrl.current_note(), "好棋！");
}

#[test]
fn board_revision_bumps_on_visual_changes() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    let rev0 = ctrl.board_rev;
    ctrl.dispatch(UserAction::RotateBoard);
    let rev1 = ctrl.board_rev;
    assert!(rev1 > rev0);
    ctrl.set_hover_coord(Some(kata_core::Coord::new(1, 1)));
    assert!(ctrl.board_rev > rev1);
    ctrl.set_hover_coord(Some(kata_core::Coord::new(1, 1)));
    let rev2 = ctrl.board_rev;
    ctrl.set_hover_coord(None);
    assert!(ctrl.board_rev > rev2);
}

#[test]
fn engine_restart_and_config_update_rebuild() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::Ready(1, 1));
    ctrl.dispatch(UserAction::RestartEngine);
    let new_cfg = kata_core::EngineConfig {
        max_visits: 1234,
        ..kata_core::EngineConfig::default()
    };
    ctrl.dispatch(UserAction::UpdateEngineConfig(new_cfg));
    // The installed TestEngine stays functional (config update path tested in
    // the app layer); here we verify the config took effect.
    assert_eq!(ctrl.config.engine.max_visits, 1234);
}

#[test]
fn query_error_clears_pending_ai_query() {
    let (mut ctrl, _engine, _pump) = controller_with_engine(StrategyBehavior::SelectFromAnalysis);
    ctrl.mode = AppMode::Play;
    {
        let info = ctrl.game.player_info_mut(Color::White);
        info.player_type = PlayerType::Ai;
        info.subtype = "ai:default".to_string();
    }
    ctrl.pending_ai_query = Some(crate::controller::PendingAiQuery {
        request_id: 7,
        node: NodeId(0),
        player_color: Color::White,
        strategy_key: "ai:default".into(),
    });
    ctrl.handle_engine_event(EngineEvent::QueryError {
        query_id: QueryId("T7".into()),
        node_id: NodeId(0),
        generation: 0,
        message: "engine exploded".into(),
        ai_request_id: Some(7),
    });
    assert!(ctrl.pending_ai_query.is_none());
    assert!(ctrl.status_message.contains("分析错误"));
}
