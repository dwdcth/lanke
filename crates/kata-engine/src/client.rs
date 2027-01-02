//! KataGo analysis driver client.
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! Unified KataGo analysis-protocol driver over any [`EngineTransport`].
//!
//! Query bookkeeping and analysis-event dispatch for KataGo.
//! (`KataGoEngine`: writer thread, analysis read thread, ponder dedup, terminate/restart,
//! new-game generation bump) and `remote_engine.py` (`_resend_outstanding`).
//!
//! Lock model (deadlock-free by construction):
//! * a single `state: Mutex<ClientState>` guards the query registry / ponder id / status;
//! * `query_counter`, `query_generation`, `base_priority`, `running` are atomics;
//! * the writer thread NEVER touches `state` — it only reads atomics and calls the blocking
//!   `transport.send_line` with no lock held;
//! * the reader thread takes `state` only for short registry updates and never holds it across
//!   `transport` calls or `on_event` callbacks;
//! * events are always emitted with NO lock held (sinks may call back into the engine).

use kata_core::{AnalysisResponse, EngineConfig, GameTree, Move, NodeId, RegionOfInterest};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::error::EngineError;
use crate::events::{EngineEvent, EngineEventSink, EngineStatus, ProtocolCapabilities};
use crate::protocol::{
    PONDER_MAX_VISITS, PONDERING_REPORT_DT, QueryId, QueryOptions, build_analysis_query,
    ponder_signature, terminate_all_json, terminate_query_json,
};
use crate::traits::AnalysisEngine;
use crate::transport::{EngineTransport, TransportEvent};

/// Poll interval for the writer / reader threads (matches upstream's 0.1s queue timeout).
const THREAD_POLL: Duration = Duration::from_millis(100);

/// Everything the reader thread needs to know about an outstanding query.
#[derive(Debug, Clone)]
struct QueryContext {
    node_id: NodeId,
    generation: u64,
    refine_move: Option<Move>,
    find_alternatives: bool,
    region_of_interest: Option<RegionOfInterest>,
    ai_request_id: Option<u64>,
    /// Serialized query, kept for automatic resend after a transport reconnect.
    payload: String,
    /// Cached canonical ponder signature (`None` for non-ponder queries).
    ponder_sig: Option<String>,
    /// Set by terminate_keep_results: a stopped (ponder) query must never be
    /// resent after a reconnect.
    terminated: bool,
}

struct ClientState {
    queries: HashMap<String, QueryContext>,
    ponder_id: Option<String>,
    status: EngineStatus,
}

impl Default for ClientState {
    fn default() -> Self {
        Self {
            queries: HashMap::new(),
            ponder_id: None,
            status: EngineStatus::Stopped,
        }
    }
}

/// Command for the dedicated writer thread.
#[derive(Debug)]
struct WriteCommand {
    line: String,
    generation: u64,
}

struct Inner {
    /// Live engine settings; hot-swapped by [`AnalysisEngine::update_settings`]
    /// (M5-46) so later queries pick up new defaults without a restart.
    config: Mutex<EngineConfig>,
    transport: Box<dyn EngineTransport>,
    on_event: EngineEventSink,
    state: Mutex<ClientState>,
    query_counter: AtomicU64,
    query_generation: AtomicU64,
    base_priority: AtomicI32,
    running: AtomicBool,
    /// Outstanding commands not yet picked up by the writer thread.
    /// Incremented before `tx.send` and decremented on dequeue (or send error)
    /// so `writer_loop` can never observe a command before it is counted.
    pending_writes: AtomicU64,
    write_tx: Mutex<Option<Sender<WriteCommand>>>,
    /// Sender kept so `restart()` can hand a fresh copy to the transport; the reader thread
    /// owns the matching receiver for the whole client lifetime.
    transport_tx: Sender<TransportEvent>,
    writer_handle: Mutex<Option<std::thread::JoinHandle<()>>>,
    reader_handle: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Inner {
    fn emit(&self, event: EngineEvent) {
        (self.on_event)(event);
    }

    fn generation(&self) -> u64 {
        self.query_generation.load(Ordering::Acquire)
    }

    /// Enqueue a line for the writer thread (never blocks: unbounded channel).
    fn enqueue_line(&self, line: String, generation: u64) {
        if !self.running.load(Ordering::Acquire) {
            return;
        }
        let guard = self.write_tx.lock().expect("engine write channel poisoned");
        if let Some(tx) = guard.as_ref() {
            self.pending_writes.fetch_add(1, Ordering::AcqRel);
            if tx.send(WriteCommand { line, generation }).is_err() {
                self.pending_writes.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }
}

/// Unified KataGo analysis protocol driver over any `EngineTransport`.
pub struct AnalysisClient {
    inner: Arc<Inner>,
}

impl AnalysisClient {
    /// Build the client, start the transport and spawn the writer / reader threads.
    pub fn start(
        config: EngineConfig,
        transport: Box<dyn EngineTransport>,
        on_event: EngineEventSink,
    ) -> Result<Self, EngineError> {
        let (transport_tx, transport_rx) = std::sync::mpsc::channel::<TransportEvent>();
        let (write_tx, write_rx) = std::sync::mpsc::channel::<WriteCommand>();

        let inner = Arc::new(Inner {
            config: Mutex::new(config.clone()),
            transport,
            on_event,
            state: Mutex::new(ClientState {
                status: EngineStatus::Starting,
                ..ClientState::default()
            }),
            query_counter: AtomicU64::new(0),
            query_generation: AtomicU64::new(0),
            base_priority: AtomicI32::new(0),
            running: AtomicBool::new(true),
            pending_writes: AtomicU64::new(0),
            write_tx: Mutex::new(Some(write_tx)),
            transport_tx,
            writer_handle: Mutex::new(None),
            reader_handle: Mutex::new(None),
        });

        let writer = std::thread::Builder::new()
            .name("kata-engine-writer".into())
            .spawn({
                let inner = Arc::clone(&inner);
                move || writer_loop(inner, write_rx)
            })
            .map_err(|e| EngineError::Transport(format!("failed to spawn writer thread: {e}")))?;
        let reader = std::thread::Builder::new()
            .name("kata-engine-reader".into())
            .spawn({
                let inner = Arc::clone(&inner);
                move || reader_loop(inner, transport_rx)
            })
            .map_err(|e| EngineError::Transport(format!("failed to spawn reader thread: {e}")))?;
        *inner.writer_handle.lock().expect("writer handle lock") = Some(writer);
        *inner.reader_handle.lock().expect("reader handle lock") = Some(reader);

        // Hand a sender to the transport last so late events still reach the reader thread.
        inner
            .transport
            .start(inner.transport_tx.clone())
            .inspect_err(|_| {
                inner.running.store(false, Ordering::Release);
            })?;

        Ok(Self { inner })
    }

    /// Fresh request id for protocol bookkeeping messages (upstream
    /// `send_query` allocates one whenever a command lacks an id).
    fn next_req_id(&self) -> String {
        let n = self.inner.query_counter.fetch_add(1, Ordering::AcqRel) + 1;
        format!("QUERY:{n}")
    }

    /// Terminate a query but KEEP it registered so already-computed partial results still
    /// arrive (upstream `stop_pondering` uses `ignore_further_results=False`).
    fn terminate_keep_results(&self, id: &str) {
        if let Some(ctx) = self
            .inner
            .state
            .lock()
            .expect("engine state poisoned")
            .queries
            .get_mut(id)
        {
            ctx.terminated = true;
        }
        let req_id = self.next_req_id();
        self.inner
            .enqueue_line(terminate_query_json(&req_id, id), self.inner.generation());
    }

    /// Terminate a query and forget it (upstream `terminate_query` default).
    fn terminate_and_forget(&self, id: &str) -> Vec<EngineEvent> {
        let mut events = Vec::new();
        {
            let mut state = self.inner.state.lock().expect("engine state poisoned");
            if state.queries.remove(id).is_some() {
                events.push(EngineEvent::QueriesRemaining(state.queries.len()));
            }
            if state.ponder_id.as_deref() == Some(id) {
                state.ponder_id = None;
            }
        }
        let req_id = self.next_req_id();
        self.inner
            .enqueue_line(terminate_query_json(&req_id, id), self.inner.generation());
        events
    }
}

impl AnalysisEngine for AnalysisClient {
    fn request_analysis(
        &self,
        tree: &GameTree,
        node_id: NodeId,
        opts: QueryOptions,
        ai_request_id: Option<u64>,
    ) -> Result<QueryId, EngineError> {
        if !self.inner.running.load(Ordering::Acquire) {
            return Err(EngineError::NotRunning);
        }
        let generation = self.inner.generation();
        let base_priority = self.inner.base_priority.load(Ordering::Acquire);
        let counter = self.inner.query_counter.fetch_add(1, Ordering::AcqRel) + 1;
        let id = format!("QUERY:{counter}");

        let config = {
            let guard = self.inner.config.lock().expect("engine config poisoned");
            guard.clone()
        };
        let mut query =
            match build_analysis_query(id.clone(), tree, node_id, &config, base_priority, &opts)? {
                Some(query) => query,
                // M5-21: AE (clear placement) commands in the path — upstream logs a
                // debug line and silently drops the request (`engine.py:466-469`):
                // nothing is registered or sent, the id simply never resolves.
                // P2 REVIEW_FIXES: still emit the true registry size so listeners
                // tracking the outstanding-query count resync instead of counting
                // the dropped id as an unpaired query forever.
                None => {
                    let remaining = self
                        .inner
                        .state
                        .lock()
                        .expect("engine state poisoned")
                        .queries
                        .len();
                    self.inner.emit(EngineEvent::QueriesRemaining(remaining));
                    return Ok(QueryId(id));
                }
            };

        // Ponder dedup (`engine.py:409-424`): replace the active pondering query only when its
        // position or settings actually changed.
        let mut new_ponder_sig: Option<String> = None;
        if opts.ponder {
            let signature = ponder_signature(&query);
            let existing = {
                let state = self.inner.state.lock().expect("engine state poisoned");
                match state.ponder_id.as_ref() {
                    Some(pid) => state
                        .queries
                        .get(pid)
                        .map(|ctx| (pid.clone(), ctx.ponder_sig.clone())),
                    None => None,
                }
            };
            if let Some((pid, Some(prev_sig))) = existing
                && prev_sig == signature
            {
                return Ok(QueryId(pid));
            }
            new_ponder_sig = Some(signature);
            query.max_visits = PONDER_MAX_VISITS;
            query.report_during_search_every = Some(PONDERING_REPORT_DT);
        }

        let payload = serde_json::to_string(&query)?;

        let mut old_ponder: Option<String> = None;
        let events_to_emit = {
            let mut state = self.inner.state.lock().expect("engine state poisoned");
            // A new game or restart may have started while this query was being built: its
            // results could never be matched, so drop it silently (upstream discards such
            // queries in the writer thread for the same reason).
            if self.inner.query_generation.load(Ordering::Acquire) != generation {
                return Ok(QueryId(id));
            }
            // NOTE: never call terminate_keep_results() while holding this
            // lock — it takes the same non-reentrant Mutex (self-deadlock).
            if opts.ponder {
                if let Some(old) = state.ponder_id.take()
                    && old != id
                {
                    // stop the old ponder but keep receiving its results
                    if let Some(ctx) = state.queries.get_mut(&old) {
                        ctx.terminated = true;
                    }
                    old_ponder = Some(old);
                }
                state.ponder_id = Some(id.clone());
            }
            state.queries.insert(
                id.clone(),
                QueryContext {
                    node_id,
                    generation,
                    refine_move: opts.next_move,
                    find_alternatives: opts.find_alternatives,
                    region_of_interest: opts.region_of_interest,
                    ai_request_id,
                    payload: payload.clone(),
                    ponder_sig: new_ponder_sig,
                    terminated: false,
                },
            );
            vec![EngineEvent::QueriesRemaining(state.queries.len())]
        };
        if let Some(old) = old_ponder {
            let req_id = self.next_req_id();
            self.inner
                .enqueue_line(terminate_query_json(&req_id, &old), generation);
        }
        self.inner.enqueue_line(payload, generation);
        for ev in events_to_emit {
            self.inner.emit(ev);
        }
        Ok(QueryId(id))
    }

    fn terminate_query(&self, id: &QueryId) {
        for ev in self.terminate_and_forget(&id.0) {
            self.inner.emit(ev);
        }
    }

    fn terminate_node_queries(&self, node_id: NodeId) {
        let ids: Vec<String> = {
            let state = self.inner.state.lock().expect("engine state poisoned");
            state
                .queries
                .iter()
                .filter(|(_, ctx)| ctx.node_id == node_id)
                .map(|(id, _)| id.clone())
                .collect()
        };
        for id in ids {
            for ev in self.terminate_and_forget(&id) {
                self.inner.emit(ev);
            }
        }
    }

    fn terminate_all(&self) {
        // bulk cancel: clear the registry, drop the ponder and tell KataGo
        let mut remaining_event = None;
        {
            let mut state = self.inner.state.lock().expect("engine state poisoned");
            if !state.queries.is_empty() || state.ponder_id.is_some() {
                state.queries.clear();
                state.ponder_id = None;
                remaining_event = Some(EngineEvent::QueriesRemaining(0));
            }
        }
        let req_id = self.next_req_id();
        self.inner
            .enqueue_line(terminate_all_json(&req_id), self.inner.generation());
        if let Some(ev) = remaining_event {
            self.inner.emit(ev);
        }
    }

    fn stop_pondering(&self) {
        let ponder = {
            let mut state = self.inner.state.lock().expect("engine state poisoned");
            state.ponder_id.take()
        };
        if let Some(id) = ponder {
            self.terminate_keep_results(&id);
        }
    }

    fn on_new_game(&self) {
        let ids: Vec<String> = {
            let mut state = self.inner.state.lock().expect("engine state poisoned");
            self.inner.base_priority.fetch_add(1, Ordering::AcqRel);
            // The generation bump also drains every command still waiting in the write queue:
            // the writer thread discards commands from an older generation (upstream
            // `_drain_write_queue`).
            self.inner.query_generation.fetch_add(1, Ordering::AcqRel);
            state.ponder_id = None;
            let ids = state.queries.keys().cloned().collect::<Vec<_>>();
            state.queries.clear();
            ids
        };
        // Terminate the still-running queries on the (already bumped) new generation so the
        // writer thread does not discard the terminate commands as stale.
        if ids.len() > 1 {
            let req_id = self.next_req_id();
            self.inner
                .enqueue_line(terminate_all_json(&req_id), self.inner.generation());
        } else if let Some(id) = ids.first() {
            self.terminate_keep_results(id);
        }
        self.inner.emit(EngineEvent::QueriesRemaining(0));
    }

    fn restart(&self) -> Result<(), EngineError> {
        if !self.inner.running.load(Ordering::Acquire) {
            return Err(EngineError::NotRunning);
        }
        {
            let mut state = self.inner.state.lock().expect("engine state poisoned");
            // Generation bump = queue drain (see `on_new_game`).
            self.inner.query_generation.fetch_add(1, Ordering::AcqRel);
            state.ponder_id = None;
            state.queries.clear();
            state.status = EngineStatus::Starting;
        }
        self.inner.transport.stop();
        if let Err(e) = self.inner.transport.start(self.inner.transport_tx.clone()) {
            let mut state = self.inner.state.lock().expect("engine state poisoned");
            state.status = EngineStatus::Error(e.to_string());
            return Err(e);
        }
        Ok(())
    }

    fn shutdown(&self) {
        shutdown_inner(&self.inner);
    }

    fn is_idle(&self) -> bool {
        let state = self.inner.state.lock().expect("engine state poisoned");
        let pending = self.inner.pending_writes.load(Ordering::Acquire);
        state.queries.is_empty() && state.ponder_id.is_none() && pending == 0
    }

    fn queries_remaining(&self) -> usize {
        let state = self.inner.state.lock().expect("engine state poisoned");
        let pending = self.inner.pending_writes.load(Ordering::Acquire);
        state.queries.len() + pending as usize
    }

    fn capabilities(&self) -> ProtocolCapabilities {
        ProtocolCapabilities {
            backend_kind: self.inner.transport.engine_type().to_string(),
            human_model_configured: self.inner.transport.human_model_configured(),
            ownership_enabled: self
                .inner
                .config
                .lock()
                .expect("engine config poisoned")
                .enable_ownership,
        }
    }

    fn status(&self) -> EngineStatus {
        self.inner
            .state
            .lock()
            .expect("engine state poisoned")
            .status
            .clone()
    }

    fn generation(&self) -> u64 {
        self.inner.generation()
    }

    /// M5-46 hot update: swap the stored `EngineConfig` under the config lock.
    /// Queries built after this call see the new visits defaults,
    /// `wide_root_noise`, `max_time` and ownership gating — no process restart.
    fn update_settings(&self, config: &EngineConfig) {
        *self.inner.config.lock().expect("engine config poisoned") = config.clone();
    }
}

impl Drop for AnalysisClient {
    fn drop(&mut self) {
        shutdown_inner(&self.inner);
    }
}

fn shutdown_inner(inner: &Inner) {
    if !inner
        .running
        .swap(false, std::sync::atomic::Ordering::AcqRel)
    {
        return; // already shut down
    }
    // Close the write channel so the writer exits promptly.
    *inner
        .write_tx
        .lock()
        .expect("engine write channel poisoned") = None;
    inner.transport.stop();
    let writer = inner
        .writer_handle
        .lock()
        .expect("writer handle lock")
        .take();
    let reader = inner
        .reader_handle
        .lock()
        .expect("reader handle lock")
        .take();
    let current = std::thread::current().id();
    if let Some(h) = writer
        && h.thread().id() != current
    {
        let _ = h.join();
    }
    inner.pending_writes.store(0, Ordering::Release);
    if let Some(h) = reader
        && h.thread().id() != current
    {
        let _ = h.join();
    }
}

/// Dedicated writer thread (`engine.py:_write_stdin_thread`): performs the blocking
/// `transport.send_line` with no state lock held, discarding stale-generation commands.
fn writer_loop(inner: Arc<Inner>, rx: Receiver<WriteCommand>) {
    while inner.running.load(Ordering::Acquire) {
        match rx.recv_timeout(THREAD_POLL) {
            Ok(cmd) => {
                inner.pending_writes.fetch_sub(1, Ordering::AcqRel);
                if !inner.running.load(Ordering::Acquire) {
                    break;
                }
                if cmd.generation != inner.generation() {
                    continue; // stale: new game or restart happened after enqueueing
                }
                // M5-56 engine.log: every sent line (query or terminate command)
                // as truncated single-line JSON when the switch is on.
                if crate::debug_log::engine_log_enabled()
                    && let Ok(value) = serde_json::from_str::<serde_json::Value>(&cmd.line)
                {
                    crate::debug_log::append_engine_log(&crate::debug_log::log_line_for(&value));
                }
                if let Err(e) = inner.transport.send_line(&cmd.line) {
                    // The transport's own threads report death via TransportEvent::Disconnected;
                    // here we only surface the send failure.
                    inner.emit(EngineEvent::StderrLine(format!(
                        "failed to send query to engine: {e}"
                    )));
                }
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

/// Dedicated event reader loop (`engine.py:_analysis_read_thread` / remote
/// `_dispatch_response_line`): parses response JSON, maintains the query registry and emits
/// `EngineEvent`s.
fn reader_loop(inner: Arc<Inner>, rx: Receiver<TransportEvent>) {
    while inner.running.load(Ordering::Acquire) {
        match rx.recv_timeout(THREAD_POLL) {
            Ok(event) => handle_transport_event(&inner, event),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn handle_transport_event(inner: &Arc<Inner>, event: TransportEvent) {
    match event {
        TransportEvent::JsonLine(line) => process_json_line(inner, &line),
        TransportEvent::StderrLine(line) => inner.emit(EngineEvent::StderrLine(line)),
        TransportEvent::StatusChanged { status, message } => {
            {
                let mut state = inner.state.lock().expect("engine state poisoned");
                state.status = status.clone();
            }
            inner.emit(EngineEvent::StatusChanged { status, message });
        }
        TransportEvent::Disconnected {
            reason,
            code,
            allow_recovery,
        } => {
            // permanent = the transport will not recover by itself (local
            // process death / remote that exhausted its reconnect attempts)
            let permanent = !inner.transport.is_alive();
            let pending: Vec<QueryContext> = {
                let mut state = inner.state.lock().expect("engine state poisoned");
                state.status = EngineStatus::Error(reason.clone());
                if permanent {
                    state.ponder_id = None;
                    std::mem::take(&mut state.queries).into_values().collect()
                } else {
                    Vec::new()
                }
            };
            inner.emit(EngineEvent::StatusChanged {
                status: EngineStatus::Error(reason.clone()),
                message: reason.clone(),
            });
            inner.emit(EngineEvent::EngineError {
                message: reason,
                code,
                engine_type: inner.transport.engine_type().to_string(),
                allow_recovery: allow_recovery
                    && inner
                        .config
                        .lock()
                        .expect("engine config poisoned")
                        .allow_recovery,
            });
            // fail pending AI turns so nothing waits forever on a dead engine
            if permanent {
                for ctx in pending {
                    if let Some(ai_request_id) = ctx.ai_request_id {
                        inner.emit(EngineEvent::QueryError {
                            query_id: QueryId(format!("QUERY:lost-{}", ctx.node_id.0)),
                            node_id: ctx.node_id,
                            generation: ctx.generation,
                            message: "engine connection lost".to_string(),
                            ai_request_id: Some(ai_request_id),
                        });
                    }
                }
                inner.emit(EngineEvent::QueriesRemaining(0));
            }
        }
        TransportEvent::Reconnected => {
            {
                let mut state = inner.state.lock().expect("engine state poisoned");
                state.status = EngineStatus::Ready;
            }
            inner.emit(EngineEvent::StatusChanged {
                status: EngineStatus::Ready,
                message: "engine reconnected".to_string(),
            });
            // `_resend_outstanding` (remote_engine.py:221-241): resume
            // registered queries, but never a terminated (stopped) ponder.
            let outstanding: Vec<QueryContext> = {
                let state = inner.state.lock().expect("engine state poisoned");
                state
                    .queries
                    .values()
                    .filter(|ctx| !ctx.terminated)
                    .cloned()
                    .collect()
            };
            for ctx in outstanding {
                inner.enqueue_line(ctx.payload, ctx.generation);
            }
        }
    }
}

fn process_json_line(inner: &Arc<Inner>, line: &str) {
    #[derive(serde::Deserialize)]
    struct EnvelopeId {
        #[serde(default)]
        id: Option<String>,
    }
    let trimmed = line.trim();
    let env: EnvelopeId = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(e) => {
            let head: String = trimmed.chars().take(200).collect();
            inner.emit(EngineEvent::StderrLine(format!(
                "bad JSON from engine: {e} (line: {head:?})"
            )));
            return;
        }
    };
    let Some(id) = env.id else {
        inner.emit(EngineEvent::StderrLine(
            "response without id received from engine, discarded".to_string(),
        ));
        return;
    };

    let ctx: Option<QueryContext> = {
        let state = inner.state.lock().expect("engine state poisoned");
        state.queries.get(&id).cloned()
    };
    let Some(ctx) = ctx else {
        // Discarded BEFORE full AnalysisResponse parsing: recent new game,
        // node reset, or a terminate ack (`action == terminate`).
        return;
    };
    if ctx.generation != inner.generation() {
        return;
    }

    let response: AnalysisResponse = match serde_json::from_str(trimmed) {
        Ok(r) => r,
        Err(e) => {
            inner.emit(EngineEvent::StderrLine(format!(
                "unparsable response for query {id}: {e}"
            )));
            return;
        }
    };

    // `remote_engine.py:460-511`: warnings are surfaced but do not stop further
    // processing. M5-34: dedicated event (controller shows it as a status hint).
    if let Some(warning) = response.warning.clone() {
        inner.emit(EngineEvent::RemoteWarning(warning));
    }

    if let Some(error) = response.error {
        let remaining_event = {
            let mut state = inner.state.lock().expect("engine state poisoned");
            let removed = state.queries.remove(&id).is_some();
            if state.ponder_id.as_deref() == Some(&id) {
                state.ponder_id = None;
            }
            removed.then(|| EngineEvent::QueriesRemaining(state.queries.len()))
        };
        // M5-57 (`engine.py:361` sweep): an "Illegal move" error on a refine
        // query (`next_move`) is expected during sweeps — downgrade to a
        // stderr note instead of a QueryError popup.
        if ctx.refine_move.is_some() && error.contains("Illegal move") {
            inner.emit(EngineEvent::StderrLine(format!(
                "query {id} rejected by engine (refine): {error}"
            )));
        } else {
            inner.emit(EngineEvent::QueryError {
                query_id: QueryId(id),
                node_id: ctx.node_id,
                generation: ctx.generation,
                message: error,
                ai_request_id: ctx.ai_request_id,
            });
        }
        if let Some(ev) = remaining_event {
            inner.emit(ev);
        }
    } else if response.terminate_id.is_some() {
        // Terminate acknowledgement — nothing to deliver.
    } else {
        let partial = response.is_during_search;
        let remaining_event = if partial {
            None
        } else {
            let mut state = inner.state.lock().expect("engine state poisoned");
            let removed = state.queries.remove(&id).is_some();
            if state.ponder_id.as_deref() == Some(&id) {
                state.ponder_id = None;
            }
            removed.then(|| EngineEvent::QueriesRemaining(state.queries.len()))
        };
        // M5-56 engine.log: complete results as truncated single-line JSON
        // (upstream `json_truncate_arrays(analysis)` at EXTRA_DEBUG).
        if !partial
            && crate::debug_log::engine_log_enabled()
            && let Ok(value) = serde_json::to_value(&response)
        {
            crate::debug_log::append_engine_log(&crate::debug_log::log_line_for(&value));
        }
        if !response.no_results {
            // Result first, remaining-count second — mirrors upstream callback → update_state.
            inner.emit(EngineEvent::AnalysisResult {
                query_id: QueryId(id),
                node_id: ctx.node_id,
                generation: ctx.generation,
                response: Box::new(response),
                partial,
                refine_move: ctx.refine_move,
                find_alternatives: ctx.find_alternatives,
                region_of_interest: ctx.region_of_interest,
                ai_request_id: ctx.ai_request_id,
            });
        }
        if let Some(ev) = remaining_event {
            inner.emit(ev);
        }
    }
}
