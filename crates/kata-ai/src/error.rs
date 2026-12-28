use thiserror::Error;

#[derive(Debug, Error)]
pub enum AiError {
    #[error("unknown AI strategy: {0}")]
    UnknownStrategy(String),
    #[error("analysis not available for node")]
    AnalysisMissing,
    #[error("policy not available for node")]
    PolicyMissing,
    #[error("human-like model policy unavailable")]
    HumanPolicyUnavailable,
    #[error("invalid AI settings: {0}")]
    InvalidSettings(String),
    #[error("coach pipeline busy")]
    CoachBusy,
    #[error("core error: {0}")]
    Core(#[from] kata_core::CoreError),
}
