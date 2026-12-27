use kata_core::EngineConfig;
use std::sync::mpsc::Sender;

use crate::error::EngineError;
use crate::transport::{EngineTransport, TransportEvent};

pub struct WebSocketTransport {
    _config: EngineConfig,
}

impl WebSocketTransport {
    pub fn from_config(config: &EngineConfig) -> Result<Self, EngineError> {
        Ok(Self {
            _config: config.clone(),
        })
    }
}

impl EngineTransport for WebSocketTransport {
    fn engine_type(&self) -> &'static str { "remote" }
    fn human_model_configured(&self) -> Option<bool> { None }
    fn start(&self, _events_tx: Sender<TransportEvent>) -> Result<(), EngineError> { Ok(()) }
    fn send_line(&self, _line: &str) -> Result<(), EngineError> { Err(EngineError::NotRunning) }
    fn stop(&self) {}
    fn is_alive(&self) -> bool { false }
}
