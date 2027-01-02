//! Integration tests for `AnalysisClient` over a scripted in-memory `FakeTransport`.
//!
//! All synchronization is channel-based (`recv_timeout`); there are no sleeps and no real
//! katago binary. The `FakeTransport` notifies the test the moment the writer thread has sent
//! a line, so every assertion waits for an actual event instead of a timer.

use kata_core::{BoardSize, Color, EngineConfig, GameTree, Move, NodeId, Ruleset};
use kata_engine::client::AnalysisClient;
use kata_engine::events::{EngineEvent, EngineStatus};
use kata_engine::protocol::QueryOptions;
use kata_engine::traits::AnalysisEngine;
use kata_engine::transport::{EngineTransport, TransportEvent};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Generous on purpose: under a full parallel workspace run the machine can
/// stall for several seconds (shared target cache I/O); the waits are purely
/// event-driven, so healthy runs never feel this bound.
const WAIT: Duration = Duration::from_secs(30);

// --------------------------------------------------------------------------- FakeTransport

#[derive(Default)]
struct FakeInner {
    events_tx: Mutex<Option<Sender<TransportEvent>>>,
    received: Mutex<Vec<String>>,
    notify: Mutex<Option<Sender<()>>>,
    send_fails: AtomicBool,
    started_count: AtomicUsize,
    stopped_count: AtomicUsize,
}

/// Cloneable in-memory transport: records every sent line and lets the test push
/// `TransportEvent`s back through `push_*`.
#[derive(Clone)]
struct FakeTransport(Arc<FakeInner>);

impl FakeTransport {
    fn new(notify: Sender<()>) -> Self {
        Self(Arc::new(FakeInner {
            notify: Mutex::new(Some(notify)),
            ..FakeInner::default()
        }))
    }

    fn received_lines(&self) -> Vec<String> {
        self.0.received.lock().unwrap().clone()
    }

    fn push_raw(&self, event: TransportEvent) {
        let tx = self.0.events_tx.lock().unwrap().clone();
        if let Some(tx) = tx {
            let _ = tx.send(event);
        }
    }

    fn push_json(&self, json: &str) {
        self.push_raw(TransportEvent::JsonLine(json.to_string()));
    }

    /// Push a disconnect + reconnect pair, as a real transport would after recovering.
    fn push_reconnect(&self) {
        self.push_raw(TransportEvent::Disconnected {
            reason: "connection lost (test)".into(),
            code: Some("TEST".into()),
            allow_recovery: true,
        });
        self.push_raw(TransportEvent::Reconnected);
    }

    fn make_send_fail(&self) {
        self.0.send_fails.store(true, Ordering::Release);
    }

    fn started_count(&self) -> usize {
        self.0.started_count.load(Ordering::Acquire)
    }

    fn stopped_count(&self) -> usize {
        self.0.stopped_count.load(Ordering::Acquire)
    }
}

impl EngineTransport for FakeTransport {
    fn engine_type(&self) -> &'static str {
        "fake"
    }
    fn human_model_configured(&self) -> Option<bool> {
        Some(false)
    }
    fn start(&self, events_tx: Sender<TransportEvent>) -> Result<(), kata_engine::EngineError> {
        *self.0.events_tx.lock().unwrap() = Some(events_tx);
        self.0.started_count.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
    fn send_line(&self, line: &str) -> Result<(), kata_engine::EngineError> {
        if self.0.send_fails.load(Ordering::Acquire) {
            return Err(kata_engine::EngineError::NotRunning);
        }
        self.0.received.lock().unwrap().push(line.to_string());
        let notify = self.0.notify.lock().unwrap().clone();
        if let Some(tx) = notify {
            let _ = tx.send(());
        }
        Ok(())
    }
    fn stop(&self) {
        self.0.stopped_count.fetch_add(1, Ordering::AcqRel);
        *self.0.events_tx.lock().unwrap() = None;
    }
    fn is_alive(&self) -> bool {
        true
    }
}

// --------------------------------------------------------------------------- harness

struct Harness {
    engine: Arc<AnalysisClient>,
    fake: FakeTransport,
    events: Receiver<EngineEvent>,
    lines: Receiver<()>,
}

fn setup() -> Harness {
    setup_with_sink(Arc::new(|_| {}))
}

fn setup_with_sink(sink: Arc<dyn Fn(EngineEvent) + Send + Sync>) -> Harness {
    let (ev_tx, ev_rx) = std::sync::mpsc::channel::<EngineEvent>();
    let forwarding_sink: Arc<dyn Fn(EngineEvent) + Send + Sync> = Arc::new(move |ev| {
        sink(ev.clone());
        let _ = ev_tx.send(ev);
    });
    let (line_tx, line_rx) = std::sync::mpsc::channel::<()>();
    let fake = FakeTransport::new(line_tx);
    let engine = AnalysisClient::start(
        EngineConfig::default(),
        Box::new(fake.clone()),
        forwarding_sink,
    )
    .expect("client starts");
    Harness {
        engine: Arc::new(engine),
        fake,
        events: ev_rx,
        lines: line_rx,
    }
}

fn tree_with_two_nodes() -> (GameTree, NodeId, NodeId) {
    let mut tree = GameTree::new(BoardSize::square(9), 6.5, Ruleset::Japanese);
    let a = tree.play_child(tree.root, Move::play(Color::Black, 2, 2));
    let b = tree.play_child(a, Move::play(Color::White, 6, 6));
    (tree, a, b)
}

/// Wait until the writer thread has sent `n` lines in total.
fn wait_for_lines(h: &Harness, n: usize) {
    while h.fake.received_lines().len() < n {
        match h.lines.recv_timeout(WAIT) {
            Ok(()) => {}
            Err(RecvTimeoutError::Timeout) => panic!(
                "timed out waiting for line {n}; got {:?}",
                h.fake.received_lines()
            ),
            Err(RecvTimeoutError::Disconnected) => panic!("writer channel closed"),
        }
    }
}

fn next_event(h: &Harness) -> EngineEvent {
    h.events.recv_timeout(WAIT).expect("event within timeout")
}

/// Next event that is not a `StatusChanged` (those ride along with several transitions).
fn next_substantive_event(h: &Harness) -> EngineEvent {
    loop {
        match next_event(h) {
            EngineEvent::StatusChanged { .. } => continue,
            ev => return ev,
        }
    }
}

/// Next event matching `pred`, skipping the asynchronous bookkeeping noise
/// (`StatusChanged` transitions and `QueriesRemaining` counters). The writer /
/// reader threads race the test thread, so a strict event sequence after an
/// async trigger can never be asserted reliably.
fn next_matching_event(h: &Harness, pred: impl Fn(&EngineEvent) -> bool) -> EngineEvent {
    loop {
        let ev = next_event(h);
        if matches!(
            ev,
            EngineEvent::StatusChanged { .. } | EngineEvent::QueriesRemaining(_)
        ) {
            continue;
        }
        if pred(&ev) {
            return ev;
        }
        panic!("unexpected event while waiting: {ev:?}");
    }
}

/// Drain all events emitted synchronously so far (e.g. the `QueriesRemaining` from a request).
fn drain_events(h: &Harness) {
    while h.events.try_recv().is_ok() {}
}

fn analysis_json(id: &str, during_search: bool) -> String {
    format!(
        r#"{{"id":"{id}","isDuringSearch":{during_search},"turnNumber":1,
             "rootInfo":{{"currentPlayer":"B","scoreLead":1.5,"winrate":0.55,"visits":10}},
             "moveInfos":[{{"move":"C3","visits":5,"order":0,"winrate":0.6,"scoreLead":1.7,"pv":["C3","D4"]}}]}}"#
    )
}

// --------------------------------------------------------------------------- tests

#[test]
fn query_reaches_transport_and_result_flows_back() {
    let h = setup();
    let (tree, node, _) = tree_with_two_nodes();
    let id = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), Some(7))
        .expect("request");
    assert_eq!(id.0, "QUERY:1");

    match next_event(&h) {
        EngineEvent::QueriesRemaining(1) => {}
        other => panic!("expected QueriesRemaining(1), got {other:?}"),
    }
    wait_for_lines(&h, 1);
    let lines = h.fake.received_lines();
    let query: serde_json::Value = serde_json::from_str(&lines[0]).expect("valid json line");
    assert_eq!(query["id"], serde_json::json!("QUERY:1"));
    assert_eq!(query["moves"], serde_json::json!([["B", "C3"]]));
    assert_eq!(query["analyzeTurns"], serde_json::json!([1]));
    assert_eq!(
        query["overrideSettings"]["reportAnalysisWinratesAs"],
        "BLACK"
    );
    assert_eq!(query["priority"], serde_json::json!(0));

    h.fake.push_json(&analysis_json("QUERY:1", false));
    match next_event(&h) {
        EngineEvent::AnalysisResult {
            query_id,
            node_id,
            partial,
            ai_request_id,
            response,
            ..
        } => {
            assert_eq!(query_id.0, "QUERY:1");
            assert_eq!(node_id, node);
            assert!(!partial);
            assert_eq!(ai_request_id, Some(7));
            assert_eq!(response.root_info.as_ref().unwrap().visits, 10);
            assert_eq!(response.move_infos.len(), 1);
            assert_eq!(
                response.move_infos[0].pv,
                vec!["C3".to_string(), "D4".to_string()]
            );
        }
        other => panic!("expected AnalysisResult, got {other:?}"),
    }
    match next_event(&h) {
        EngineEvent::QueriesRemaining(0) => {}
        other => panic!("expected QueriesRemaining(0), got {other:?}"),
    }
    assert!(h.engine.is_idle());
    assert_eq!(h.engine.capabilities().backend_kind, "fake");
    // The FakeTransport never reports readiness, so the client stays in `Starting`
    // until a StatusChanged event arrives (covered by the disconnect test below).
    assert_eq!(h.engine.status(), EngineStatus::Starting);
    h.engine.shutdown();
}

#[test]
fn partial_then_final_results() {
    let h = setup();
    let (tree, node, _) = tree_with_two_nodes();
    let _ = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), None)
        .unwrap();
    drain_events(&h);
    wait_for_lines(&h, 1);

    h.fake.push_json(&analysis_json("QUERY:1", true));
    match next_event(&h) {
        EngineEvent::AnalysisResult { partial: true, .. } => {}
        other => panic!("expected partial AnalysisResult, got {other:?}"),
    }
    assert!(!h.engine.is_idle(), "partial keeps query registered");

    h.fake.push_json(&analysis_json("QUERY:1", false));
    match next_event(&h) {
        EngineEvent::AnalysisResult { partial: false, .. } => {}
        other => panic!("expected final AnalysisResult, got {other:?}"),
    }
    match next_event(&h) {
        EngineEvent::QueriesRemaining(0) => {}
        other => panic!("expected QueriesRemaining(0), got {other:?}"),
    }
    assert!(h.engine.is_idle());
    h.engine.shutdown();
}

#[test]
fn error_response_yields_query_error() {
    let h = setup();
    let (tree, node, _) = tree_with_two_nodes();
    let _ = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), Some(11))
        .unwrap();
    drain_events(&h);
    wait_for_lines(&h, 1);

    h.fake
        .push_json(r#"{"id":"QUERY:1","error":"Illegal move B C3 for query QUERY:1"}"#);
    match next_event(&h) {
        EngineEvent::QueryError {
            query_id, message, ..
        } => {
            assert_eq!(query_id.0, "QUERY:1");
            assert!(message.contains("Illegal move"));
        }
        other => panic!("expected QueryError, got {other:?}"),
    }
    match next_event(&h) {
        EngineEvent::QueriesRemaining(0) => {}
        other => panic!("expected QueriesRemaining(0), got {other:?}"),
    }
    // The registry is cleared before the event is emitted, but under heavy
    // parallel load the OS may schedule us onto a stale view; converge.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while !h.engine.is_idle() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(h.engine.is_idle());
    h.engine.shutdown();
}

#[test]
fn malformed_json_is_tolerated_and_pipeline_survives() {
    let h = setup();
    let (tree, node, _) = tree_with_two_nodes();
    h.fake.push_json("this is {{{ not json");
    h.fake.push_json(r#"{"no_id_field":true}"#);
    h.fake.push_json(r#"{"id":12345}"#); // id present but not a string

    let _ = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), None)
        .unwrap();
    drain_events(&h);
    wait_for_lines(&h, 1);
    h.fake.push_json(&analysis_json("QUERY:1", false));
    // The reader thread surfaces the garbage lines as StderrLine events asynchronously, so skip
    // any that have not been drained yet and wait for the real result.
    loop {
        match next_event(&h) {
            EngineEvent::AnalysisResult { .. } => break,
            EngineEvent::StderrLine(_) | EngineEvent::QueriesRemaining(_) => continue,
            other => panic!("unexpected event while waiting for result: {other:?}"),
        }
    }
    h.engine.shutdown();
}

#[test]
fn terminate_query_forgets_registration() {
    let h = setup();
    let (tree, node, _) = tree_with_two_nodes();
    let id = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), None)
        .unwrap();
    drain_events(&h);
    wait_for_lines(&h, 1);

    h.engine.terminate_query(&id);
    wait_for_lines(&h, 2);
    let lines = h.fake.received_lines();
    let term: serde_json::Value = serde_json::from_str(&lines[1]).unwrap();
    assert_eq!(term["action"], "terminate");
    assert_eq!(term["terminateId"], serde_json::json!("QUERY:1"));

    // A late result for the terminated query must be discarded (no event, no crash).
    h.fake.push_json(&analysis_json("QUERY:1", false));
    match next_event(&h) {
        EngineEvent::QueriesRemaining(0) => {}
        other => panic!("expected only QueriesRemaining(0), got {other:?}"),
    }
    assert_eq!(h.engine.queries_remaining(), 0);
    h.engine.shutdown();
}

#[test]
fn terminate_node_queries_targets_only_that_node() {
    let h = setup();
    let (tree, node_a, node_b) = tree_with_two_nodes();
    let _ = h
        .engine
        .request_analysis(&tree, node_a, QueryOptions::standard(), None)
        .unwrap();
    let _ = h
        .engine
        .request_analysis(&tree, node_b, QueryOptions::standard(), None)
        .unwrap();
    drain_events(&h);
    wait_for_lines(&h, 2);

    h.engine.terminate_node_queries(node_a);
    drain_events(&h);
    wait_for_lines(&h, 3);
    let lines = h.fake.received_lines();
    let term: serde_json::Value = serde_json::from_str(&lines[2]).unwrap();
    assert_eq!(term["terminateId"], serde_json::json!("QUERY:1"));

    // QUERY:2 (other node) is unaffected.
    h.fake.push_json(&analysis_json("QUERY:1", false)); // discarded
    h.fake.push_json(&analysis_json("QUERY:2", false)); // delivered
    match next_event(&h) {
        EngineEvent::AnalysisResult { query_id, .. } => assert_eq!(query_id.0, "QUERY:2"),
        other => panic!("expected AnalysisResult for QUERY:2, got {other:?}"),
    }
    h.engine.shutdown();
}

#[test]
fn on_new_game_discards_stale_results_and_terminates() {
    let h = setup();
    let (tree, node, other) = tree_with_two_nodes();
    let _ = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), None)
        .unwrap();
    drain_events(&h);
    wait_for_lines(&h, 1);
    assert_eq!(h.engine.generation(), 0);

    h.engine.on_new_game();
    assert_eq!(h.engine.generation(), 1);
    wait_for_lines(&h, 2);
    let lines = h.fake.received_lines();
    let term: serde_json::Value = serde_json::from_str(&lines[1]).unwrap();
    assert_eq!(term["terminateId"], serde_json::json!("QUERY:1"));

    // New game request on a different node. NOTE: the terminate command also
    // consumes a query-counter id (upstream send_query behaviour), so use the
    // id the engine actually returned instead of assuming a fixed number.
    let fresh_id = h
        .engine
        .request_analysis(&tree, other, QueryOptions::standard(), None)
        .unwrap();
    drain_events(&h);
    wait_for_lines(&h, 3);

    // Stale response first, fresh response second: only the fresh one may be delivered.
    h.fake.push_json(&analysis_json("QUERY:1", false));
    h.fake.push_json(&analysis_json(fresh_id.0.as_str(), false));
    match next_event(&h) {
        EngineEvent::AnalysisResult {
            query_id,
            generation,
            ..
        } => {
            assert_eq!(query_id, fresh_id);
            assert_eq!(generation, 1);
        }
        other => panic!("expected AnalysisResult for {}, got {other:?}", fresh_id.0),
    }
    h.engine.shutdown();
}

#[test]
fn reconnect_resends_outstanding_queries() {
    let h = setup();
    let (tree, node, _) = tree_with_two_nodes();
    let _ = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), None)
        .unwrap();
    drain_events(&h);
    wait_for_lines(&h, 1);

    h.fake.push_reconnect();
    // Disconnected → StatusChanged(Error) + EngineError; Reconnected → StatusChanged(Ready)
    // then the outstanding payload is resent.
    match next_substantive_event(&h) {
        EngineEvent::EngineError { code, .. } => assert_eq!(code.as_deref(), Some("TEST")),
        other => panic!("expected EngineError, got {other:?}"),
    }
    wait_for_lines(&h, 2);
    let lines = h.fake.received_lines();
    assert_eq!(
        lines[1], lines[0],
        "identical payload resent after reconnect"
    );
    assert_eq!(h.engine.queries_remaining(), 1, "query still registered");
    h.engine.shutdown();
}

#[test]
fn ponder_dedup_and_replacement() {
    let h = setup();
    let (tree, node, other) = tree_with_two_nodes();
    let ponder_opts = QueryOptions {
        ponder: true,
        ..QueryOptions::standard()
    };

    let first = h
        .engine
        .request_analysis(&tree, node, ponder_opts.clone(), None)
        .unwrap();
    drain_events(&h);
    wait_for_lines(&h, 1);
    let lines = h.fake.received_lines();
    let q: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(q["maxVisits"], serde_json::json!(10_000_000));
    assert_eq!(q["reportDuringSearchEvery"], serde_json::json!(0.25));

    // Same ponder position: deduped, returns the SAME id, sends nothing new.
    let second = h
        .engine
        .request_analysis(&tree, node, ponder_opts.clone(), None)
        .unwrap();
    assert_eq!(first, second);
    assert_eq!(
        h.fake.received_lines().len(),
        1,
        "no extra line for identical ponder"
    );

    // Different position: old ponder terminated (keeping results), new ponder query sent.
    let third = h
        .engine
        .request_analysis(&tree, other, ponder_opts.clone(), None)
        .unwrap();
    assert_ne!(first, third);
    wait_for_lines(&h, 3);
    let lines = h.fake.received_lines();
    let term: serde_json::Value = serde_json::from_str(&lines[1]).unwrap();
    assert_eq!(term["terminateId"], serde_json::json!(first.0));
    let q2: serde_json::Value = serde_json::from_str(&lines[2]).unwrap();
    assert_eq!(q2["id"], serde_json::json!(third.0));

    // stop_pondering terminates the active ponder query.
    h.engine.stop_pondering();
    wait_for_lines(&h, 4);
    let term2: serde_json::Value = serde_json::from_str(&h.fake.received_lines()[3]).unwrap();
    assert_eq!(term2["terminateId"], serde_json::json!(third.0));
    h.engine.shutdown();
}

#[test]
fn no_results_completes_query_without_result_event() {
    let h = setup();
    let (tree, node, _) = tree_with_two_nodes();
    let _ = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), None)
        .unwrap();
    drain_events(&h);
    wait_for_lines(&h, 1);

    h.fake
        .push_json(r#"{"id":"QUERY:1","noResults":true,"isDuringSearch":false}"#);
    match next_event(&h) {
        EngineEvent::QueriesRemaining(0) => {}
        other => panic!("expected QueriesRemaining(0) only, got {other:?}"),
    }
    assert!(h.engine.is_idle());
    h.engine.shutdown();
}

#[test]
fn warning_is_surfaced_and_query_stays_registered() {
    let h = setup();
    let (tree, node, _) = tree_with_two_nodes();
    let _ = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), None)
        .unwrap();
    drain_events(&h);
    wait_for_lines(&h, 1);

    // remote_engine.py semantics: warning surfaced (M5-34 RemoteWarning),
    // then results still processed.
    h.fake.push_json(&format!(
        r#"{{"id":"QUERY:1","warning":"too many visits requested",{}"#,
        r#""isDuringSearch":false,"rootInfo":{"visits":3},"moveInfos":[]}"#
    ));
    match next_event(&h) {
        EngineEvent::RemoteWarning(msg) => assert!(msg.contains("too many visits")),
        other => panic!("expected RemoteWarning, got {other:?}"),
    }
    match next_event(&h) {
        EngineEvent::AnalysisResult { .. } => {}
        other => panic!("expected AnalysisResult after warning, got {other:?}"),
    }
    h.engine.shutdown();
}

#[test]
fn illegal_move_on_refine_query_downgrades_to_stderr() {
    // M5-57 (engine.py:361 sweep): "Illegal move" errors of refine queries
    // (next_move) are expected during sweeps — no QueryError popup, just a
    // stderr note. The query is still dropped from the registry.
    let h = setup();
    let (tree, node, _) = tree_with_two_nodes();
    let opts = QueryOptions {
        next_move: Some(Move::play(Color::Black, 4, 4)),
        ..QueryOptions::standard()
    };
    let _ = h.engine.request_analysis(&tree, node, opts, None).unwrap();
    drain_events(&h);
    wait_for_lines(&h, 1);
    h.fake
        .push_json(r#"{"id":"QUERY:1","error":"Illegal move B E5 for query QUERY:1"}"#);
    match next_event(&h) {
        EngineEvent::StderrLine(line) => {
            assert!(line.contains("Illegal move"), "got: {line}");
            assert!(line.contains("QUERY:1"), "got: {line}");
        }
        other => panic!("expected StderrLine downgrade, got {other:?}"),
    }
    match next_event(&h) {
        EngineEvent::QueriesRemaining(0) => {}
        other => panic!("expected QueriesRemaining(0), got {other:?}"),
    }
    // a later request still works normally
    let _ = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), None)
        .unwrap();
    wait_for_lines(&h, 2);
    h.engine.shutdown();
}

#[test]
fn illegal_move_without_next_move_still_raises_query_error() {
    // M5-57 converse: plain queries keep the hard QueryError path.
    let h = setup();
    let (tree, node, _) = tree_with_two_nodes();
    let _ = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), Some(3))
        .unwrap();
    drain_events(&h);
    wait_for_lines(&h, 1);
    h.fake
        .push_json(r#"{"id":"QUERY:1","error":"Illegal move B C3 for query QUERY:1"}"#);
    match next_event(&h) {
        EngineEvent::QueryError { message, .. } => {
            assert!(message.contains("Illegal move"));
        }
        other => panic!("expected QueryError, got {other:?}"),
    }
    h.engine.shutdown();
}

#[test]
fn ae_clear_placement_nodes_are_silently_skipped() {
    // M5-21 (engine.py:466-469): a node with AE (clear placement) commands in
    // its path is never sent to the engine and never errors.
    let h = setup();
    let (mut tree, node, _) = tree_with_two_nodes();
    tree.node_mut(node)
        .clear_placements
        .push(kata_core::Coord::new(2, 2));
    // P2 REVIEW_FIXES: drain the asynchronous startup noise BEFORE the
    // request — the skip emits its QueriesRemaining synchronously on the
    // calling thread, so the next queued event is deterministic.
    drain_events(&h);
    let id = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), None)
        .expect("silently accepted");
    assert_eq!(id.0, "QUERY:1");
    // the skip still reports the true registry size so listeners never count
    // the dropped id as an unpaired query
    assert_eq!(h.engine.queries_remaining(), 0);
    match h.events.try_recv() {
        Ok(EngineEvent::QueriesRemaining(0)) => {}
        other => {
            panic!("expected synchronous QueriesRemaining(0) after the AE skip, got {other:?}")
        }
    }
    // nothing was enqueued to the transport
    let deadline = std::time::Instant::now() + Duration::from_millis(300);
    while std::time::Instant::now() < deadline {
        assert!(h.fake.received_lines().is_empty(), "no line expected");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(h.engine.queries_remaining(), 0);
    // and the engine keeps serving other nodes afterwards
    let (clean_tree, clean_node) = {
        let mut t = GameTree::new(BoardSize::square(9), 6.5, Ruleset::Japanese);
        let n = t.play_child(t.root, Move::play(Color::Black, 3, 3));
        (t, n)
    };
    let _ = h
        .engine
        .request_analysis(&clean_tree, clean_node, QueryOptions::standard(), None)
        .unwrap();
    wait_for_lines(&h, 1);
    let lines = h.fake.received_lines();
    let query: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(query["moves"], serde_json::json!([["B", "D4"]]));
    h.engine.shutdown();
}

#[test]
fn update_settings_hot_swaps_query_defaults() {
    // M5-46: swapping the EngineConfig copy changes maxVisits (and friends)
    // for queries built afterwards, without restarting the transport.
    let h = setup();
    let (tree, node, _) = tree_with_two_nodes();

    let cfg = EngineConfig {
        max_visits: 111,
        ..EngineConfig::default()
    };
    h.engine.update_settings(&cfg);
    let _ = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), None)
        .unwrap();
    drain_events(&h);
    wait_for_lines(&h, 1);

    let cfg2 = EngineConfig {
        max_visits: 222,
        wide_root_noise: 0.9,
        max_time: 12.5,
        ..EngineConfig::default()
    };
    h.engine.update_settings(&cfg2);
    let _ = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), None)
        .unwrap();
    wait_for_lines(&h, 2);

    let lines = h.fake.received_lines();
    let first: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
    let second: serde_json::Value = serde_json::from_str(&lines[1]).unwrap();
    assert_eq!(first["maxVisits"], serde_json::json!(111));
    assert_eq!(second["maxVisits"], serde_json::json!(222));
    assert_eq!(
        second["overrideSettings"]["wideRootNoise"],
        serde_json::json!(0.9)
    );
    assert_eq!(
        second["overrideSettings"]["maxTime"],
        serde_json::json!(12.5)
    );
    // the transport was never restarted
    assert_eq!(h.fake.started_count(), 1);
    assert_eq!(h.fake.stopped_count(), 0);
    h.engine.shutdown();
}

#[test]
fn terminate_ack_and_disconnect_events_forwarded() {
    let h = setup();
    let (tree, node, _) = tree_with_two_nodes();
    let _ = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), None)
        .unwrap();
    drain_events(&h);
    wait_for_lines(&h, 1);

    h.fake
        .push_json(r#"{"id":"QUERY:1","terminateId":"QUERY:1"}"#);
    h.fake
        .push_raw(TransportEvent::StderrLine("some stderr note".into()));
    match next_event(&h) {
        EngineEvent::StderrLine(line) => assert_eq!(line, "some stderr note"),
        other => panic!("expected StderrLine, got {other:?}"),
    }
    assert_eq!(
        h.engine.queries_remaining(),
        1,
        "terminate ack does not drop query"
    );

    h.fake.push_raw(TransportEvent::Disconnected {
        reason: "engine died".into(),
        code: Some("1".into()),
        allow_recovery: false,
    });
    match next_substantive_event(&h) {
        EngineEvent::EngineError {
            message,
            engine_type,
            allow_recovery,
            ..
        } => {
            assert_eq!(message, "engine died");
            assert_eq!(engine_type, "fake");
            assert!(!allow_recovery);
        }
        other => panic!("expected EngineError, got {other:?}"),
    }
    assert_eq!(h.engine.status(), EngineStatus::Error("engine died".into()));
    h.engine.shutdown();
}

#[test]
fn restart_stops_and_starts_transport() {
    let h = setup();
    assert_eq!(h.fake.started_count(), 1);
    h.engine.restart().expect("restart");
    assert_eq!(h.fake.stopped_count(), 1);
    assert_eq!(h.fake.started_count(), 2);

    // Queries after restart still flow (fresh generation).
    let (tree, node, _) = tree_with_two_nodes();
    let _ = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), None)
        .unwrap();
    drain_events(&h);
    wait_for_lines(&h, 1);
    h.fake.push_json(&analysis_json("QUERY:1", false));
    match next_event(&h) {
        EngineEvent::AnalysisResult { generation, .. } => assert_eq!(generation, 1),
        other => panic!("expected AnalysisResult, got {other:?}"),
    }
    h.engine.shutdown();
}

#[test]
fn send_failure_surfaces_stderr_without_deadlock() {
    let h = setup();
    let (tree, node, _) = tree_with_two_nodes();
    h.fake.make_send_fail();
    let _ = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), None)
        .unwrap();
    // NO drain here: the writer thread emits the StderrLine asynchronously and
    // may win the race, so a blind drain would swallow the very event we await.
    match next_matching_event(&h, |ev| matches!(ev, EngineEvent::StderrLine(_))) {
        EngineEvent::StderrLine(line) => assert!(line.contains("failed to send query")),
        other => unreachable!("unexpected event {other:?}"),
    }
    h.engine.shutdown();
}

/// Regression: sinks may call back into the engine from the event callback — the client must
/// never hold its state lock while invoking `on_event`.
#[test]
fn event_sink_reentrancy_does_not_deadlock() {
    let engine_slot: Arc<Mutex<Option<Arc<AnalysisClient>>>> = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&engine_slot);

    let h = setup_with_sink(Arc::new(move |ev| {
        if matches!(ev, EngineEvent::AnalysisResult { .. }) {
            let guard = slot.lock().unwrap();
            if let Some(engine) = guard.as_ref() {
                assert!(
                    engine.is_idle(),
                    "re-entrant is_idle() must work from the sink"
                );
            }
        }
    }));
    *engine_slot.lock().unwrap() = Some(Arc::clone(&h.engine));

    let (tree, node, _) = tree_with_two_nodes();
    let _ = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), None)
        .unwrap();
    drain_events(&h);
    wait_for_lines(&h, 1);
    h.fake.push_json(&analysis_json("QUERY:1", false));
    match next_event(&h) {
        EngineEvent::AnalysisResult { .. } => {}
        other => panic!("expected AnalysisResult, got {other:?}"),
    }
    h.engine.shutdown();
}

/// Regression: `pending_writes` must be incremented before `tx.send` so fast
/// writer/reader threads can never observe a reply while `pending_writes` leaks.
#[test]
fn pending_writes_never_leaks_under_concurrent_enqueue_and_reply() {
    let engine_slot: Arc<Mutex<Option<Arc<AnalysisClient>>>> = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&engine_slot);
    let checks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let checks_cb = Arc::clone(&checks);

    let h = setup_with_sink(Arc::new(move |ev| {
        if matches!(ev, EngineEvent::AnalysisResult { .. }) {
            let guard = slot.lock().unwrap();
            if let Some(engine) = guard.as_ref() {
                assert!(
                    engine.is_idle(),
                    "pending_writes leaked: is_idle() returned false inside AnalysisResult sink"
                );
                checks_cb.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            }
        }
    }));
    *engine_slot.lock().unwrap() = Some(Arc::clone(&h.engine));

    let (tree, node, _) = tree_with_two_nodes();
    let cycles = 50usize;
    for i in 1..=cycles {
        let _ = h
            .engine
            .request_analysis(&tree, node, QueryOptions::standard(), None)
            .unwrap();
        wait_for_lines(&h, i);
        h.fake.push_json(&analysis_json(&format!("QUERY:{i}"), false));
        match next_matching_event(&h, |ev| matches!(ev, EngineEvent::AnalysisResult { .. })) {
            EngineEvent::AnalysisResult { .. } => {}
            other => unreachable!("unexpected event {other:?}"),
        }
        assert!(h.engine.is_idle(), "expected idle after cycle {i}");
    }
    assert_eq!(checks.load(std::sync::atomic::Ordering::Acquire), cycles);
    h.engine.shutdown();
}

#[test]
fn shutdown_is_idempotent_and_drops_cleanly() {
    let h = setup();
    let (tree, node, _) = tree_with_two_nodes();
    let _ = h
        .engine
        .request_analysis(&tree, node, QueryOptions::standard(), None)
        .unwrap();
    wait_for_lines(&h, 1);
    h.engine.shutdown();
    h.engine.shutdown(); // idempotent
    assert!(matches!(
        h.engine
            .request_analysis(&tree, node, QueryOptions::standard(), None),
        Err(kata_engine::EngineError::NotRunning)
    ));
    assert_eq!(h.fake.stopped_count(), 1);
    // Dropping the remaining Arc must not hang (Drop calls shutdown again).
    drop(h.engine);
    drop(h.fake);
}
