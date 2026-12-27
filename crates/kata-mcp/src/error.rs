use thiserror::Error;

#[derive(Debug, Error)]
pub enum McpError {
    #[error("invalid params: {0}")]
    InvalidParams(String),
    #[error("game error: {0}")]
    Core(#[from] kata_core::CoreError),
    #[error("engine error: {0}")]
    Engine(#[from] kata_engine::EngineError),
    #[error("ai error: {0}")]
    Ai(#[from] kata_ai::AiError),
    #[error("engine not attached: {0}")]
    NoEngine(String),
    #[error("engine timeout waiting for analysis")]
    EngineTimeout,
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}
