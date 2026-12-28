pub mod client;
pub mod contribute;
pub mod debug_log;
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
pub use contribute::{
    CONTRIBUTE_CREDENTIALS_FILENAME, CONTRIBUTE_DEFAULT_MAX_GAMES, CONTRIBUTE_GIVE_UP_AFTER,
    CONTRIBUTE_SHOW_RESULT_TIME, ContributeEvent, ContributeEventSink, ContributeGameInfo,
    EMBEDDED_CONTRIBUTE_CONFIG, KataGoContributeEngine, build_contribute_argv,
    classify_contribute_stderr, contribute_credentials_path, parse_contribute_game,
    sanitize_contribute_command, write_contribute_credentials,
};
pub use download::{RemoteModelInfo, fetch_katagotraining_models, parse_katagotraining_response};
pub use error::EngineError;
pub use events::{EngineEvent, EngineEventSink, EngineStatus, ProtocolCapabilities};
pub use local::{
    DiscoveredAsset, LocalProcessTransport, discover_local_binaries, discover_local_models,
};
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
