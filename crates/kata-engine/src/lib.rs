pub mod client;
pub mod download;
pub mod error;
pub mod events;
pub mod local;
pub mod mock;
pub mod protocol;
pub mod remote;
pub mod traits;
pub mod transport;

pub use client::AnalysisClient;
pub use error::EngineError;
pub use events::{EngineEvent, EngineEventSink, EngineStatus, ProtocolCapabilities};
pub use local::LocalProcessTransport;
pub use mock::MockEngine;
pub use protocol::{AnalysisQuery, AvoidMoves, QueryId, QueryOptions, build_analysis_query};
pub use remote::WebSocketTransport;
pub use traits::AnalysisEngine;
pub use transport::{EngineTransport, TransportEvent};

use kata_core::{EngineBackend, EngineConfig};
use std::sync::Arc;

/// Factory creating the configured `AnalysisEngine` implementation from `EngineConfig`.
pub fn create_engine(
    config: &EngineConfig,
    on_event: EngineEventSink,
) -> Result<Arc<dyn AnalysisEngine>, EngineError> {
    match config.resolve_backend() {
        EngineBackend::Local | EngineBackend::Custom => {
            let transport = LocalProcessTransport::from_config(config)?;
            let client = AnalysisClient::start(config.clone(), Box::new(transport), on_event)?;
            Ok(Arc::new(client))
        }
        EngineBackend::Remote => {
            let transport = WebSocketTransport::from_config(config)?;
            let client = AnalysisClient::start(config.clone(), Box::new(transport), on_event)?;
            Ok(Arc::new(client))
        }
    }
}
