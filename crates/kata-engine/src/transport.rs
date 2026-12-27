use std::sync::mpsc::Sender;

use crate::error::EngineError;
use crate::events::EngineStatus;

/// Low-level line-oriented transport event emitted by Local / Remote / Mock transports.
#[derive(Debug, Clone)]
pub enum TransportEvent {
    JsonLine(String),
    StderrLine(String),
    StatusChanged {
        status: EngineStatus,
        message: String,
    },
    Disconnected {
        reason: String,
        code: Option<String>,
        allow_recovery: bool,
    },
    Reconnected,
}

/// Pluggable transport layer decoupled from KataGo query/ponder bookkeeping.
pub trait EngineTransport: Send + Sync {
    fn engine_type(&self) -> &'static str;
    fn human_model_configured(&self) -> Option<bool>;
    fn start(&self, events_tx: Sender<TransportEvent>) -> Result<(), EngineError>;
    fn send_line(&self, line: &str) -> Result<(), EngineError>;
    fn stop(&self);
    fn is_alive(&self) -> bool;
}
