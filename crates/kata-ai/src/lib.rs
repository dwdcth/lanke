pub mod error;
pub mod rank;
pub mod registry;
pub mod report;
pub mod sampling;
pub mod strategies;
pub mod strategy;

pub use error::AiError;
pub use rank::{elo_to_rank, format_rank_label, interp1d, interp2d};
pub use registry::{AI_STRATEGIES_RECOMMENDED_ORDER, AiRegistry};
pub use report::{GameReport, PlayerReportStats, generate_game_report};
pub use strategy::{
    AiMoveDecision, AiMovePlan, AiStrategy, ParamKind, ParamSpec, StrategyCategory,
    StrategyContext, StrategyMetadata,
};
