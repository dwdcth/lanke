use kata_core::NodeId;
use kata_core::{AnalysisResponse, Move, RegionOfInterest};
use std::sync::Arc;

use crate::protocol::QueryId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineStatus {
    Stopped,
    Starting,
    Ready,
    Connecting,
    Reconnecting { attempt: u32 },
    Error(String),
}

#[derive(Debug, Clone, Default)]
pub struct ProtocolCapabilities {
    pub backend_kind: String,
    pub human_model_configured: Option<bool>,
    pub ownership_enabled: bool,
}

#[derive(Debug, Clone)]
pub enum EngineEvent {
    AnalysisResult {
        query_id: QueryId,
        node_id: NodeId,
        generation: u64,
        response: Box<AnalysisResponse>,
        partial: bool,
        refine_move: Option<Move>,
        find_alternatives: bool,
        region_of_interest: Option<RegionOfInterest>,
        ai_request_id: Option<u64>,
    },
    QueryError {
        query_id: QueryId,
        node_id: NodeId,
        generation: u64,
        message: String,
        ai_request_id: Option<u64>,
    },
    StatusChanged {
        status: EngineStatus,
        message: String,
    },
    EngineError {
        message: String,
        code: Option<String>,
        engine_type: String,
        allow_recovery: bool,
    },
    StderrLine(String),
    /// Warning carried by an engine response payload (`warning` field) —
    /// surfaced, but processing continues (`remote_engine.py:460-469`, M5-34).
    RemoteWarning(String),
    QueriesRemaining(usize),
}

pub type EngineEventSink = Arc<dyn Fn(EngineEvent) + Send + Sync>;
