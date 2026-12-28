use thiserror::Error;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("katago executable not found: {0}")]
    ExecutableNotFound(String),
    #[error("engine not configured: {0}")]
    InvalidConfig(String),
    #[error("engine not running")]
    NotRunning,
    #[error("transport error: {0}")]
    Transport(String),
    /// Cooperative cancellation (download or streaming completion aborted
    /// by the user). The Display text below is FROZEN: `kata-ui/src/app.rs`
    /// (line 506) compares this error's Display output verbatim to detect a
    /// cancelled download, so the message must stay byte-identical.
    #[error("下载已取消")]
    Cancelled,
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}
