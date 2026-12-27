use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("illegal move: {0}")]
    IllegalMove(String),
    #[error("invalid coordinate: {0}")]
    InvalidCoord(String),
    #[error("sgf parse error: {0}")]
    SgfParse(String),
    #[error("analysis decode error: {0}")]
    AnalysisDecode(String),
    #[error("config error: {0}")]
    Config(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("tsumego frame error: {0}")]
    Tsumego(String),
}
