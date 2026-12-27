use kata_core::{AnalysisData, Game, Move, NodeId};
use kata_engine::QueryOptions;
use rand::RngCore;

use crate::error::AiError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrategyCategory {
    Engine,
    Policy,
    Pick,
    Human,
}

#[derive(Debug, Clone)]
pub enum ParamKind {
    Float { min: f64, max: f64, step: f64 },
    Int { min: i64, max: i64, step: i64 },
    Bool,
    Choice(Vec<(serde_json::Value, String)>),
}

#[derive(Debug, Clone)]
pub struct ParamSpec {
    pub key: &'static str,
    pub label_key: &'static str,
    pub kind: ParamKind,
    pub default: serde_json::Value,
    pub is_key_property: bool,
}

#[derive(Debug, Clone)]
pub struct StrategyMetadata {
    pub key: &'static str,
    pub category: StrategyCategory,
    pub needs_extra_query: bool,
    pub uses_human_model: bool,
    pub params: Vec<ParamSpec>,
}

#[derive(Debug, Clone)]
pub struct AiMoveDecision {
    pub mv: Move,
    pub thoughts: String,
}

#[derive(Debug, Clone)]
pub enum AiMovePlan {
    Ready(AiMoveDecision),
    NeedQuery {
        opts: QueryOptions,
        strategy_key: &'static str,
    },
}

impl AiMovePlan {
    /// Additive convenience accessor: the decision when the plan is ready.
    pub fn ready(&self) -> Option<&AiMoveDecision> {
        match self {
            AiMovePlan::Ready(decision) => Some(decision),
            AiMovePlan::NeedQuery { .. } => None,
        }
    }
}

pub struct StrategyContext<'a> {
    pub game: &'a Game,
    pub node_id: NodeId,
    pub settings: &'a serde_json::Value,
}

/// Pluggable AI strategy interface — new upstream KaTrain bots implement this trait and register in `AiRegistry`.
pub trait AiStrategy: Send + Sync {
    fn metadata(&self) -> StrategyMetadata;
    fn estimate_rank(&self, settings: &serde_json::Value) -> Option<f64>;
    fn plan(&self, ctx: &StrategyContext<'_>, rng: &mut dyn RngCore)
    -> Result<AiMovePlan, AiError>;
    fn select_from_analysis(
        &self,
        ctx: &StrategyContext<'_>,
        analysis: &AnalysisData,
        rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, AiError>;
}
