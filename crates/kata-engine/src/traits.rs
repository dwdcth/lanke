use kata_core::{GameTree, NodeId};

use crate::error::EngineError;
use crate::events::{EngineStatus, ProtocolCapabilities};
use crate::protocol::{QueryId, QueryOptions};

/// High-level port consumed by `kata-ai` and `kata-ui` (`AppController`).
pub trait AnalysisEngine: Send + Sync {
    fn request_analysis(
        &self,
        tree: &GameTree,
        node_id: NodeId,
        opts: QueryOptions,
        ai_request_id: Option<u64>,
    ) -> Result<QueryId, EngineError>;

    fn terminate_query(&self, id: &QueryId);

    fn terminate_node_queries(&self, node_id: NodeId);

    /// Cancel every outstanding query in one bulk command.
    fn terminate_all(&self) {}

    fn stop_pondering(&self);

    fn on_new_game(&self);

    fn restart(&self) -> Result<(), EngineError>;

    fn shutdown(&self);

    fn is_idle(&self) -> bool;

    fn queries_remaining(&self) -> usize;

    fn capabilities(&self) -> ProtocolCapabilities;

    fn status(&self) -> EngineStatus;

    fn generation(&self) -> u64;
}
