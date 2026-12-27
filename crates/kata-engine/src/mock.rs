use kata_core::{GameTree, NodeId};

use crate::error::EngineError;
use crate::events::{EngineEventSink, EngineStatus, ProtocolCapabilities};
use crate::protocol::{QueryId, QueryOptions};
use crate::traits::AnalysisEngine;

/// Deterministic mock engine for unit/integration tests across `kata-ai` and `kata-ui`.
pub struct MockEngine {
    _on_event: EngineEventSink,
}

impl MockEngine {
    pub fn new(on_event: EngineEventSink) -> Self {
        Self { _on_event: on_event }
    }
}

impl AnalysisEngine for MockEngine {
    fn request_analysis(
        &self,
        _tree: &GameTree,
        _node_id: NodeId,
        _opts: QueryOptions,
        _ai_request_id: Option<u64>,
    ) -> Result<QueryId, EngineError> {
        Ok(QueryId("MOCK:1".into()))
    }
    fn terminate_query(&self, _id: &QueryId) {}
    fn terminate_node_queries(&self, _node_id: NodeId) {}
    fn stop_pondering(&self) {}
    fn on_new_game(&self) {}
    fn restart(&self) -> Result<(), EngineError> { Ok(()) }
    fn shutdown(&self) {}
    fn is_idle(&self) -> bool { true }
    fn queries_remaining(&self) -> usize { 0 }
    fn capabilities(&self) -> ProtocolCapabilities {
        ProtocolCapabilities {
            backend_kind: "mock".into(),
            human_model_configured: Some(true),
            ownership_enabled: true,
        }
    }
    fn status(&self) -> EngineStatus { EngineStatus::Ready }
    fn generation(&self) -> u64 { 0 }
}
