//! Deterministic programmable mock engine for unit/integration tests across `kata-ai` and
//! `kata-ui` (`MockEngine`).
//!
//! Everything happens synchronously on the calling thread — no real engine, no threads, no
//! timing dependencies. Requests are recorded for inspection; responses come either from a
//! FIFO script queue (`queue_response` / `queue_error` / `queue_silent`) or from a custom
//! handler closure (`set_handler`), and arbitrary events can be injected manually for
//! outstanding queries (`deliver_partial` / `deliver_final` / `deliver_error`).

use kata_core::{AnalysisResponse, GameTree, MoveInfo, NodeId, RootInfo};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use crate::error::EngineError;
use crate::events::{EngineEvent, EngineEventSink, EngineStatus, ProtocolCapabilities};
use crate::protocol::{QueryId, QueryOptions};
use crate::traits::AnalysisEngine;

/// One recorded `request_analysis` call.
#[derive(Debug, Clone)]
pub struct RecordedQuery {
    pub id: QueryId,
    pub node_id: NodeId,
    pub opts: QueryOptions,
    pub ai_request_id: Option<u64>,
    pub generation: u64,
    pub priority: i32,
}

/// Custom per-request handler closure installed via `set_handler`.
pub type MockHandler = Arc<dyn Fn(&RecordedQuery) -> MockOutcome + Send + Sync>;

/// What the mock should do for a request (returned by handler closures).
#[derive(Debug, Clone)]
pub enum MockOutcome {
    /// Deliver this analysis result; `response.id` is replaced by the real query id.
    Analysis(Box<AnalysisResponse>, bool),
    /// Deliver an engine error for the query.
    Error(String),
    /// Record the query but deliver nothing (engine still "thinking").
    Silent,
}

#[derive(Default)]
struct MockState {
    counter: u64,
    generation: u64,
    base_priority: i32,
    recorded: Vec<RecordedQuery>,
    scripted: VecDeque<MockOutcome>,
    handler: Option<MockHandler>,
    in_flight: Vec<QueryId>,
    /// Node + id of the running ponder query (for dedup, mirroring the real client).
    ponder: Option<(NodeId, QueryId)>,
    ponder_starts: usize,
    ponder_dedup_hits: usize,
    terminate_calls: Vec<String>,
    new_game_count: usize,
    restart_count: usize,
    shutdown_count: usize,
    stopped: bool,
}

/// Deterministic mock engine for unit/integration tests across `kata-ai` and `kata-ui`.
pub struct MockEngine {
    on_event: EngineEventSink,
    state: Mutex<MockState>,
}

impl MockEngine {
    /// Frozen constructor: build a mock that reports every `EngineEvent` through `on_event`.
    pub fn new(on_event: EngineEventSink) -> Self {
        Self {
            on_event,
            state: Mutex::new(MockState::default()),
        }
    }

    /// Convenience constructor for a plain collector: events go into the returned receiver.
    pub fn with_channel() -> (Self, std::sync::mpsc::Receiver<EngineEvent>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let engine = Self::new(Arc::new(move |ev| {
            let _ = tx.send(ev);
        }));
        (engine, rx)
    }

    // ---------------------------------------------------------------- scripting API

    /// Queue a final (complete) analysis response for the next request.
    pub fn queue_response(&self, response: AnalysisResponse) {
        self.queue(MockOutcome::Analysis(Box::new(response), false));
    }

    /// Queue a partial (`isDuringSearch`) response for the next request.
    pub fn queue_partial_response(&self, response: AnalysisResponse) {
        self.queue(MockOutcome::Analysis(Box::new(response), true));
    }

    /// Queue an engine error for the next request.
    pub fn queue_error(&self, message: impl Into<String>) {
        self.queue(MockOutcome::Error(message.into()));
    }

    /// Queue "engine stays silent" for the next request.
    pub fn queue_silent(&self) {
        self.queue(MockOutcome::Silent);
    }

    fn queue(&self, outcome: MockOutcome) {
        self.state
            .lock()
            .expect("mock state lock")
            .scripted
            .push_back(outcome);
    }

    /// Install a custom per-request handler (takes precedence over the script queue).
    pub fn set_handler(
        &self,
        handler: impl Fn(&RecordedQuery) -> MockOutcome + Send + Sync + 'static,
    ) {
        self.state.lock().expect("mock state lock").handler = Some(Arc::new(handler));
    }

    /// Manually deliver a partial result for an outstanding query (id is overridden).
    pub fn deliver_partial(&self, query_id: &QueryId, mut response: AnalysisResponse) {
        response.id = query_id.0.clone();
        response.is_during_search = true;
        self.deliver(query_id, MockOutcome::Analysis(Box::new(response), true));
    }

    /// Manually deliver the final result for an outstanding query (id is overridden).
    pub fn deliver_final(&self, query_id: &QueryId, mut response: AnalysisResponse) {
        response.id = query_id.0.clone();
        response.is_during_search = false;
        self.deliver(query_id, MockOutcome::Analysis(Box::new(response), false));
    }

    /// Manually deliver an engine error for an outstanding query.
    pub fn deliver_error(&self, query_id: &QueryId, message: impl Into<String>) {
        self.deliver(query_id, MockOutcome::Error(message.into()));
    }

    fn deliver(&self, query_id: &QueryId, outcome: MockOutcome) {
        let recorded = {
            let state = self.state.lock().expect("mock state lock");
            state
                .recorded
                .iter()
                .rev()
                .find(|q| &q.id == query_id)
                .cloned()
        };
        let Some(query) = recorded else { return };
        if !self.take_in_flight(query_id) {
            return;
        }
        self.apply_outcome(&query, outcome);
    }

    // ---------------------------------------------------------------- inspection API

    /// All recorded requests, oldest first.
    pub fn recorded_queries(&self) -> Vec<RecordedQuery> {
        self.state.lock().expect("mock state lock").recorded.clone()
    }

    /// The most recent recorded request.
    pub fn last_query(&self) -> Option<RecordedQuery> {
        self.state
            .lock()
            .expect("mock state lock")
            .recorded
            .last()
            .cloned()
    }

    /// Query ids terminated via `terminate_query` / `terminate_node_queries`.
    pub fn terminate_calls(&self) -> Vec<String> {
        self.state
            .lock()
            .expect("mock state lock")
            .terminate_calls
            .clone()
    }

    /// How many ponder queries actually started (deduped repeats not counted).
    pub fn ponder_starts(&self) -> usize {
        self.state.lock().expect("mock state lock").ponder_starts
    }

    /// How many ponder requests were deduplicated against a running ponder query.
    pub fn ponder_dedup_hits(&self) -> usize {
        self.state
            .lock()
            .expect("mock state lock")
            .ponder_dedup_hits
    }

    pub fn new_game_count(&self) -> usize {
        self.state.lock().expect("mock state lock").new_game_count
    }

    pub fn restart_count(&self) -> usize {
        self.state.lock().expect("mock state lock").restart_count
    }

    pub fn shutdown_count(&self) -> usize {
        self.state.lock().expect("mock state lock").shutdown_count
    }

    /// Build a minimal-but-valid analysis response (handy for higher-layer tests).
    pub fn simple_analysis(
        visits: u64,
        winrate: f64,
        score_lead: f64,
        moves: &[(&str, i32, f64, f64)],
    ) -> AnalysisResponse {
        AnalysisResponse {
            root_info: Some(RootInfo {
                visits,
                winrate,
                score_lead,
                ..RootInfo::default()
            }),
            move_infos: moves
                .iter()
                .map(|&(mv, order, wr, sl)| MoveInfo {
                    move_gtp: mv.to_string(),
                    order,
                    winrate: wr,
                    score_lead: sl,
                    pv: vec![mv.to_string()],
                    ..MoveInfo::default()
                })
                .collect(),
            ..AnalysisResponse::default()
        }
    }

    // ---------------------------------------------------------------- internals

    fn take_in_flight(&self, query_id: &QueryId) -> bool {
        let mut state = self.state.lock().expect("mock state lock");
        let before = state.in_flight.len();
        state.in_flight.retain(|id| id != query_id);
        state.in_flight.len() != before
    }

    fn apply_outcome(&self, query: &RecordedQuery, outcome: MockOutcome) {
        match outcome {
            MockOutcome::Analysis(boxed, partial) => {
                let mut response = *boxed;
                response.id = query.id.0.clone();
                response.is_during_search = partial;
                (self.on_event)(EngineEvent::AnalysisResult {
                    query_id: query.id.clone(),
                    node_id: query.node_id,
                    generation: query.generation,
                    response: Box::new(response),
                    partial,
                    refine_move: query.opts.next_move,
                    find_alternatives: query.opts.find_alternatives,
                    region_of_interest: query.opts.region_of_interest,
                    ai_request_id: query.ai_request_id,
                });
                if partial {
                    // Still in flight until the final result / error arrives.
                    self.state
                        .lock()
                        .expect("mock state lock")
                        .in_flight
                        .push(query.id.clone());
                } else {
                    self.emit_remaining(0);
                }
            }
            MockOutcome::Error(message) => {
                (self.on_event)(EngineEvent::QueryError {
                    query_id: query.id.clone(),
                    node_id: query.node_id,
                    generation: query.generation,
                    message,
                    ai_request_id: query.ai_request_id,
                });
                self.emit_remaining(0);
            }
            MockOutcome::Silent => {
                self.state
                    .lock()
                    .expect("mock state lock")
                    .in_flight
                    .push(query.id.clone());
                self.emit_remaining(0);
            }
        }
    }

    fn emit_remaining(&self, adjust: usize) {
        let remaining = self.state.lock().expect("mock state lock").in_flight.len() + adjust;
        (self.on_event)(EngineEvent::QueriesRemaining(remaining));
    }

    /// Ponder dedup key: node + the query-shape fields the real client compares
    /// (everything except the volatile `id` / `maxVisits` / `reportDuringSearchEvery`).
    fn ponder_equivalent(state: &MockState, node_id: NodeId, opts: &QueryOptions) -> bool {
        match &state.ponder {
            Some((prev_node, _)) => {
                *prev_node == node_id
                    && state
                        .recorded
                        .iter()
                        .rev()
                        .find(|q| q.opts.ponder)
                        .is_some_and(|prev| {
                            prev.opts.next_move == opts.next_move
                                && prev.opts.visits == opts.visits
                                && prev.opts.priority == opts.priority
                                && prev.opts.region_of_interest == opts.region_of_interest
                                && prev.opts.find_alternatives == opts.find_alternatives
                        })
            }
            None => false,
        }
    }
}

impl AnalysisEngine for MockEngine {
    fn request_analysis(
        &self,
        _tree: &GameTree,
        node_id: NodeId,
        opts: QueryOptions,
        ai_request_id: Option<u64>,
    ) -> Result<QueryId, EngineError> {
        let (query, outcome) = {
            let mut state = self.state.lock().expect("mock state lock");
            if state.stopped {
                return Err(EngineError::NotRunning);
            }
            state.counter += 1;
            let id = QueryId(format!("MOCK:{}", state.counter));
            if opts.ponder {
                if Self::ponder_equivalent(&state, node_id, &opts) {
                    state.ponder_dedup_hits += 1;
                    let existing = state
                        .ponder
                        .as_ref()
                        .map(|(_, id)| id.clone())
                        .unwrap_or(id);
                    return Ok(existing);
                }
                state.ponder_starts += 1;
                // replacing a running ponder retires it from the active set
                // (terminate-keep-results semantics, like the real client)
                if let Some((_, old)) = state.ponder.take() {
                    state.in_flight.retain(|q| *q != old);
                    state.terminate_calls.push(old.0.clone());
                }
                state.ponder = Some((node_id, id.clone()));
            }
            let priority = state.base_priority + opts.priority;
            let query = RecordedQuery {
                id: id.clone(),
                node_id,
                opts: opts.clone(),
                ai_request_id,
                generation: state.generation,
                priority,
            };
            state.recorded.push(query.clone());
            let outcome = match &state.handler {
                Some(handler) => handler(&query),
                None => state.scripted.pop_front().unwrap_or(MockOutcome::Silent),
            };
            (query, outcome)
        };
        // Deliver outside the lock: sinks may inspect the mock from the event callback.
        self.apply_outcome(&query, outcome);
        Ok(query.id)
    }

    fn terminate_all(&self) {
        let mut state = self.state.lock().expect("mock state lock");
        state.terminate_calls.push("ALL".to_string());
        state.in_flight.clear();
        state.ponder = None;
        drop(state);
        (self.on_event)(EngineEvent::QueriesRemaining(0));
    }

    fn terminate_query(&self, id: &QueryId) {
        let mut state = self.state.lock().expect("mock state lock");
        state.terminate_calls.push(id.0.clone());
        state.in_flight.retain(|q| q != id);
        if let Some((_, ponder_id)) = &state.ponder
            && ponder_id == id
        {
            state.ponder = None;
        }
    }

    fn terminate_node_queries(&self, node_id: NodeId) {
        let mut state = self.state.lock().expect("mock state lock");
        let ids: Vec<QueryId> = state
            .in_flight
            .iter()
            .filter(|id| {
                state
                    .recorded
                    .iter()
                    .rev()
                    .find(|q| &q.id == *id)
                    .is_some_and(|q| q.node_id == node_id)
            })
            .cloned()
            .collect();
        for id in ids {
            state.terminate_calls.push(id.0.clone());
            state.in_flight.retain(|q| q != &id);
        }
        if state
            .ponder
            .as_ref()
            .and_then(|(_, pid)| state.in_flight.iter().position(|q| q == pid))
            .is_none()
        {
            state.ponder = None;
        }
    }

    fn stop_pondering(&self) {
        let mut state = self.state.lock().expect("mock state lock");
        if let Some((_, id)) = state.ponder.take() {
            state.terminate_calls.push(id.0.clone());
            state.in_flight.retain(|q| q != &id);
        }
    }

    fn on_new_game(&self) {
        let mut state = self.state.lock().expect("mock state lock");
        state.new_game_count += 1;
        state.base_priority += 1;
        state.generation += 1;
        state.in_flight.clear();
        state.ponder = None;
        state.scripted.clear();
    }

    fn restart(&self) -> Result<(), EngineError> {
        let mut state = self.state.lock().expect("mock state lock");
        state.restart_count += 1;
        state.generation += 1;
        state.in_flight.clear();
        state.ponder = None;
        state.stopped = false;
        Ok(())
    }

    fn shutdown(&self) {
        let mut state = self.state.lock().expect("mock state lock");
        state.shutdown_count += 1;
        state.stopped = true;
        state.in_flight.clear();
        state.ponder = None;
    }

    fn is_idle(&self) -> bool {
        self.state
            .lock()
            .expect("mock state lock")
            .in_flight
            .is_empty()
    }

    fn queries_remaining(&self) -> usize {
        self.state.lock().expect("mock state lock").in_flight.len()
    }

    fn capabilities(&self) -> ProtocolCapabilities {
        ProtocolCapabilities {
            backend_kind: "mock".into(),
            human_model_configured: Some(true),
            ownership_enabled: true,
        }
    }

    fn status(&self) -> EngineStatus {
        if self.state.lock().expect("mock state lock").stopped {
            EngineStatus::Stopped
        } else {
            EngineStatus::Ready
        }
    }

    fn generation(&self) -> u64 {
        self.state.lock().expect("mock state lock").generation
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kata_core::{BoardSize, GameTree as Tree, Move, Ruleset};

    fn tree() -> (Tree, NodeId) {
        let mut t = Tree::new(BoardSize::square(9), 6.5, Ruleset::Japanese);
        let n = t.play_child(t.root, Move::play(kata_core::Color::Black, 2, 2));
        (t, n)
    }

    #[test]
    fn queued_response_delivered_with_query_id() {
        let (engine, rx) = MockEngine::with_channel();
        let (t, node) = tree();
        engine.queue_response(MockEngine::simple_analysis(
            10,
            0.5,
            0.0,
            &[("C3", 0, 0.6, 1.0)],
        ));
        let id = engine
            .request_analysis(&t, node, QueryOptions::standard(), None)
            .expect("request");
        let ev = rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .expect("event");
        match ev {
            EngineEvent::AnalysisResult {
                query_id,
                partial,
                response,
                ..
            } => {
                assert_eq!(query_id, id);
                assert_eq!(query_id.0, "MOCK:1");
                assert_eq!(response.id, "MOCK:1");
                assert!(!partial);
                assert_eq!(response.root_info.as_ref().unwrap().visits, 10);
                assert_eq!(response.move_infos.len(), 1);
            }
            other => panic!("unexpected event {other:?}"),
        }
        // QueriesRemaining emitted after the final result.
        match rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .expect("event")
        {
            EngineEvent::QueriesRemaining(n) => assert_eq!(n, 0),
            other => panic!("unexpected event {other:?}"),
        }
        assert!(engine.is_idle());
    }

    #[test]
    fn handler_closure_simulates_errors() {
        let (engine, rx) = MockEngine::with_channel();
        let (t, node) = tree();
        engine.set_handler(|q| {
            assert_eq!(q.opts.priority, 0);
            MockOutcome::Error(format!("bad position {}", q.node_id.0))
        });
        let _ = engine
            .request_analysis(&t, node, QueryOptions::standard(), Some(42))
            .unwrap();
        match rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .expect("event")
        {
            EngineEvent::QueryError {
                query_id,
                ai_request_id,
                message,
                ..
            } => {
                assert_eq!(query_id.0, "MOCK:1");
                assert_eq!(ai_request_id, Some(42));
                assert!(message.contains("bad position"));
            }
            other => panic!("unexpected event {other:?}"),
        }
    }

    #[test]
    fn partial_then_final_via_manual_delivery() {
        let (engine, rx) = MockEngine::with_channel();
        let (t, node) = tree();
        engine.queue_silent();
        let id = engine
            .request_analysis(&t, node, QueryOptions::standard(), None)
            .unwrap();
        assert!(!engine.is_idle());
        assert_eq!(engine.queries_remaining(), 1);

        engine.deliver_partial(&id, MockEngine::simple_analysis(5, 0.4, -1.0, &[]));
        match rx.recv_timeout(std::time::Duration::from_secs(1)).unwrap() {
            EngineEvent::QueriesRemaining(1) => {}
            other => panic!("unexpected {other:?}"),
        }
        match rx.recv_timeout(std::time::Duration::from_secs(1)).unwrap() {
            EngineEvent::AnalysisResult {
                partial, response, ..
            } => {
                assert!(partial);
                assert_eq!(response.root_info.unwrap().visits, 5);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(!engine.is_idle(), "partial keeps the query in flight");

        engine.deliver_final(&id, MockEngine::simple_analysis(10, 0.55, 2.0, &[]));
        let mut saw_result = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                EngineEvent::AnalysisResult { partial, .. } => {
                    assert!(!partial);
                    saw_result = true;
                }
                EngineEvent::QueriesRemaining(0) => {}
                other => panic!("unexpected {other:?}"),
            }
        }
        assert!(saw_result);
        assert!(engine.is_idle());
    }

    #[test]
    fn ponder_dedup_and_terminate() {
        let (engine, _rx) = MockEngine::with_channel();
        let (t, node) = tree();
        let ponder_opts = QueryOptions {
            ponder: true,
            ..QueryOptions::standard()
        };
        engine.queue_silent();
        let first = engine
            .request_analysis(&t, node, ponder_opts.clone(), None)
            .unwrap();
        engine.queue_silent();
        let second = engine
            .request_analysis(&t, node, ponder_opts.clone(), None)
            .unwrap();
        assert_eq!(first, second, "identical ponder deduped");
        assert_eq!(engine.ponder_starts(), 1);
        assert_eq!(engine.ponder_dedup_hits(), 1);

        // Different priority → new ponder query.
        let changed = QueryOptions {
            priority: 100,
            ..ponder_opts.clone()
        };
        engine.queue_silent();
        let third = engine.request_analysis(&t, node, changed, None).unwrap();
        assert_ne!(first, third);
        assert_eq!(engine.ponder_starts(), 2);

        engine.stop_pondering();
        // MOCK:1 was terminated on ponder replacement (keep-results semantics),
        // MOCK:3 by the explicit stop
        assert_eq!(
            engine.terminate_calls(),
            vec![first.0.clone(), third.0.clone()]
        );
        assert!(engine.is_idle());
    }

    #[test]
    fn new_game_bumps_generation_and_clears() {
        let (engine, _rx) = MockEngine::with_channel();
        let (t, node) = tree();
        engine.queue_silent();
        let _ = engine
            .request_analysis(&t, node, QueryOptions::standard(), None)
            .unwrap();
        assert_eq!(engine.generation(), 0);
        engine.on_new_game();
        assert_eq!(engine.generation(), 1);
        assert_eq!(engine.new_game_count(), 1);
        assert!(engine.is_idle());
        let recorded = engine.recorded_queries();
        assert_eq!(recorded.len(), 1, "history kept for assertions");
        assert_eq!(recorded[0].generation, 0);

        engine.queue_response(MockEngine::simple_analysis(1, 0.5, 0.0, &[]));
        let _ = engine
            .request_analysis(&t, node, QueryOptions::standard(), None)
            .unwrap();
        assert_eq!(engine.last_query().unwrap().generation, 1);
    }

    #[test]
    fn shutdown_then_requests_fail() {
        let (engine, _rx) = MockEngine::with_channel();
        let (t, node) = tree();
        engine.shutdown();
        assert!(matches!(
            engine.request_analysis(&t, node, QueryOptions::standard(), None),
            Err(EngineError::NotRunning)
        ));
        assert_eq!(engine.shutdown_count(), 1);
        assert_eq!(engine.status(), EngineStatus::Stopped);
        engine.restart().unwrap();
        assert_eq!(engine.status(), EngineStatus::Ready);
    }
}
