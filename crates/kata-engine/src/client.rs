use kata_core::{EngineConfig, GameTree, NodeId};

use crate::error::EngineError;
use crate::events::{EngineEventSink, EngineStatus, ProtocolCapabilities};
use crate::protocol::{QueryId, QueryOptions};
use crate::traits::AnalysisEngine;
use crate::transport::EngineTransport;

/// Unified KataGo analysis protocol driver over any `EngineTransport`.
pub struct AnalysisClient {
    config: EngineConfig,
    transport: Box<dyn EngineTransport>,
    _on_event: EngineEventSink,
}

impl AnalysisClient {
    pub fn start(
        config: EngineConfig,
        transport: Box<dyn EngineTransport>,
        on_event: EngineEventSink,
    ) -> Result<Self, EngineError> {
        Ok(Self {
            config,
            transport,
            _on_event: on_event,
        })
    }
}

impl AnalysisEngine for AnalysisClient {
    fn request_analysis(
        &self,
        _tree: &GameTree,
        _node_id: NodeId,
        _opts: QueryOptions,
        _ai_request_id: Option<u64>,
    ) -> Result<QueryId, EngineError> {
        Err(EngineError::NotRunning)
    }

    fn terminate_query(&self, _id: &QueryId) {}
    fn terminate_node_queries(&self, _node_id: NodeId) {}
    fn stop_pondering(&self) {}
    fn on_new_game(&self) {}
    fn restart(&self) -> Result<(), EngineError> { Ok(()) }
    fn shutdown(&self) { self.transport.stop(); }
    fn is_idle(&self) -> bool { true }
    fn queries_remaining(&self) -> usize { 0 }
    fn capabilities(&self) -> ProtocolCapabilities {
        ProtocolCapabilities {
            backend_kind: self.transport.engine_type().to_string(),
            human_model_configured: self.transport.human_model_configured(),
            ownership_enabled: self.config.enable_ownership,
        }
    }
    fn status(&self) -> EngineStatus { EngineStatus::Stopped }
    fn generation(&self) -> u64 { 0 }
}
