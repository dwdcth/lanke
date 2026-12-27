use std::collections::HashMap;
use std::sync::Arc;

use kata_core::{AnalysisData, Game, NodeId};
use rand::RngCore;

use crate::error::AiError;
use crate::strategy::{AiMoveDecision, AiMovePlan, AiStrategy, StrategyContext, StrategyMetadata};

pub const AI_STRATEGIES_RECOMMENDED_ORDER: &[&str] = &[
    "ai:default",
    "ai:human",
    "ai:pro",
    "ai:p:rank",
    "ai:handicap",
    "ai:simple",
    "ai:scoreloss",
    "ai:policy",
    "ai:p:weighted",
    "ai:jigo",
    "ai:antimirror",
    "ai:p:pick",
    "ai:p:local",
    "ai:p:tenuki",
    "ai:p:territory",
    "ai:p:influence",
    "ai:settle",
];

pub struct AiRegistry {
    strategies: HashMap<&'static str, Arc<dyn AiStrategy>>,
    order: Vec<&'static str>,
}

impl Default for AiRegistry {
    fn default() -> Self {
        Self::with_builtin_strategies()
    }
}

impl AiRegistry {
    pub fn empty() -> Self {
        Self {
            strategies: HashMap::new(),
            order: Vec::new(),
        }
    }

    pub fn with_builtin_strategies() -> Self {
        Self::empty()
    }

    pub fn register(&mut self, strategy: Arc<dyn AiStrategy>) {
        let key = strategy.metadata().key;
        if !self.strategies.contains_key(key) {
            self.order.push(key);
        }
        self.strategies.insert(key, strategy);
    }

    pub fn get(&self, key: &str) -> Option<&Arc<dyn AiStrategy>> {
        self.strategies.get(key)
    }

    pub fn list_metadata(&self) -> Vec<StrategyMetadata> {
        self.order
            .iter()
            .filter_map(|k| self.strategies.get(k).map(|s| s.metadata()))
            .collect()
    }

    pub fn estimate_rank(&self, key: &str, settings: &serde_json::Value) -> Option<f64> {
        self.get(key).and_then(|s| s.estimate_rank(settings))
    }

    pub fn plan_move(
        &self,
        key: &str,
        game: &Game,
        node_id: NodeId,
        settings: &serde_json::Value,
        rng: &mut dyn RngCore,
    ) -> Result<AiMovePlan, AiError> {
        let strat = self
            .get(key)
            .ok_or_else(|| AiError::UnknownStrategy(key.to_string()))?;
        let ctx = StrategyContext {
            game,
            node_id,
            settings,
        };
        strat.plan(&ctx, rng)
    }

    pub fn select_from_analysis(
        &self,
        key: &str,
        game: &Game,
        node_id: NodeId,
        analysis: &AnalysisData,
        settings: &serde_json::Value,
        rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, AiError> {
        let strat = self
            .get(key)
            .ok_or_else(|| AiError::UnknownStrategy(key.to_string()))?;
        let ctx = StrategyContext {
            game,
            node_id,
            settings,
        };
        strat.select_from_analysis(&ctx, analysis, rng)
    }
}
