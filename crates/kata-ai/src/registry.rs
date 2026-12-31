use std::collections::HashMap;
use std::sync::Arc;

use kata_core::{AnalysisData, Game, NodeId};
use rand::RngCore;

use crate::error::AiError;
use crate::strategies::engine::{
    AntimirrorStrategy, DefaultStrategy, HandicapStrategy, JigoStrategy, ScoreLossStrategy,
};
use crate::strategies::human::HumanStyleStrategy;
use crate::strategies::locality::{
    InfluenceStrategy, LocalStrategy, TenukiStrategy, TerritoryStrategy,
};
use crate::strategies::ownership::{SettleStonesStrategy, SimpleOwnershipStrategy};
use crate::strategies::pick::{PickStrategy, RankStrategy};
use crate::strategies::policy::{PolicyStrategy, WeightedStrategy};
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

    /// Register all 17 built-in strategies in the frozen
    /// `AI_STRATEGIES_RECOMMENDED_ORDER` (recommended display order).
    /// `STRATEGY_REGISTRY` plus `ai:settle`).
    pub fn with_builtin_strategies() -> Self {
        let mut registry = Self::empty();
        let strategies: Vec<Arc<dyn AiStrategy>> = vec![
            Arc::new(DefaultStrategy),
            Arc::new(HumanStyleStrategy::human()),
            Arc::new(HumanStyleStrategy::pro()),
            Arc::new(RankStrategy),
            Arc::new(HandicapStrategy),
            Arc::new(SimpleOwnershipStrategy),
            Arc::new(ScoreLossStrategy),
            Arc::new(PolicyStrategy),
            Arc::new(WeightedStrategy),
            Arc::new(JigoStrategy),
            Arc::new(AntimirrorStrategy),
            Arc::new(PickStrategy),
            Arc::new(LocalStrategy),
            Arc::new(TenukiStrategy),
            Arc::new(TerritoryStrategy),
            Arc::new(InfluenceStrategy),
            Arc::new(SettleStonesStrategy),
        ];
        for strategy in strategies {
            debug_assert!(
                AI_STRATEGIES_RECOMMENDED_ORDER.contains(&strategy.metadata().key),
                "builtin strategy key must appear in AI_STRATEGIES_RECOMMENDED_ORDER"
            );
            registry.register(strategy);
        }
        registry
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strategies::testkit;
    use rand::SeedableRng;
    use rand::rngs::StdRng;
    use serde_json::json;

    /// Upstream `AI_KEY_PROPERTIES` (constants.py:130-139).
    const AI_KEY_PROPERTIES: &[&str] = &[
        "kyu_rank",
        "strength",
        "weaken_fac",
        "pick_frac",
        "pick_n",
        "automatic",
        "max_points_lost",
        "min_visits",
    ];

    #[test]
    fn registers_all_strategies_in_recommended_order() {
        let registry = AiRegistry::with_builtin_strategies();
        let listed: Vec<&str> = registry
            .list_metadata()
            .into_iter()
            .map(|m| m.key)
            .collect();
        assert_eq!(listed, AI_STRATEGIES_RECOMMENDED_ORDER);
        assert_eq!(listed.len(), 17);
    }

    #[test]
    fn param_keys_are_unique_per_strategy() {
        for meta in AiRegistry::with_builtin_strategies().list_metadata() {
            let mut seen = std::collections::HashSet::new();
            for p in &meta.params {
                assert!(
                    seen.insert(p.key),
                    "duplicate param {} in {}",
                    p.key,
                    meta.key
                );
            }
        }
    }

    #[test]
    fn key_property_flags_match_upstream() {
        for meta in AiRegistry::with_builtin_strategies().list_metadata() {
            for p in &meta.params {
                assert_eq!(
                    p.is_key_property,
                    AI_KEY_PROPERTIES.contains(&p.key),
                    "{}:{} key-property mismatch",
                    meta.key,
                    p.key
                );
            }
        }
    }

    #[test]
    fn defaults_match_upstream_config_json() {
        let registry = AiRegistry::with_builtin_strategies();
        let default_of = |key: &str, param: &str| -> serde_json::Value {
            registry
                .list_metadata()
                .into_iter()
                .find(|m| m.key == key)
                .unwrap()
                .params
                .into_iter()
                .find(|p| p.key == param)
                .unwrap()
                .default
        };
        assert_eq!(default_of("ai:handicap", "automatic"), json!(true));
        assert_eq!(default_of("ai:handicap", "pda"), json!(0.0));
        assert_eq!(default_of("ai:jigo", "target_score"), json!(0.5));
        assert_eq!(default_of("ai:scoreloss", "strength"), json!(0.2));
        assert_eq!(default_of("ai:policy", "opening_moves"), json!(22));
        assert_eq!(default_of("ai:simple", "max_points_lost"), json!(1.75));
        assert_eq!(default_of("ai:simple", "min_visits"), json!(3));
        assert_eq!(default_of("ai:simple", "settled_weight"), json!(1.0));
        assert_eq!(default_of("ai:simple", "opponent_fac"), json!(0.5));
        assert_eq!(default_of("ai:simple", "attach_penalty"), json!(1.0));
        assert_eq!(default_of("ai:simple", "tenuki_penalty"), json!(0.5));
        assert_eq!(default_of("ai:p:weighted", "weaken_fac"), json!(1.25));
        assert_eq!(default_of("ai:p:weighted", "pick_override"), json!(1.0));
        assert_eq!(default_of("ai:p:weighted", "lower_bound"), json!(0.001));
        assert_eq!(default_of("ai:p:pick", "pick_override"), json!(0.95));
        assert_eq!(default_of("ai:p:pick", "pick_n"), json!(5));
        assert_eq!(default_of("ai:p:pick", "pick_frac"), json!(0.35));
        assert_eq!(default_of("ai:p:local", "stddev"), json!(1.5));
        assert_eq!(default_of("ai:p:local", "pick_n"), json!(15));
        assert_eq!(default_of("ai:p:local", "pick_frac"), json!(0.0));
        assert_eq!(default_of("ai:p:local", "endgame"), json!(0.5));
        assert_eq!(default_of("ai:p:tenuki", "pick_override"), json!(0.85));
        assert_eq!(default_of("ai:p:tenuki", "stddev"), json!(7.5));
        assert_eq!(default_of("ai:p:tenuki", "pick_frac"), json!(0.4));
        assert_eq!(default_of("ai:p:tenuki", "endgame"), json!(0.45));
        assert_eq!(default_of("ai:p:influence", "pick_frac"), json!(0.3));
        assert_eq!(default_of("ai:p:influence", "threshold"), json!(3.5));
        assert_eq!(default_of("ai:p:influence", "line_weight"), json!(10));
        assert_eq!(default_of("ai:p:influence", "endgame"), json!(0.4));
        assert_eq!(default_of("ai:p:territory", "line_weight"), json!(2));
        assert_eq!(default_of("ai:p:rank", "kyu_rank"), json!(4));
        assert_eq!(default_of("ai:human", "human_kyu_rank"), json!(8));
        assert_eq!(default_of("ai:human", "modern_style"), json!(false));
        assert_eq!(default_of("ai:pro", "pro_year"), json!(1914));
    }

    #[test]
    fn choice_values_match_ai_option_values() {
        let registry = AiRegistry::with_builtin_strategies();
        let spec_of = |key: &str, param: &str| -> crate::strategy::ParamSpec {
            registry
                .list_metadata()
                .into_iter()
                .find(|m| m.key == key)
                .unwrap()
                .params
                .into_iter()
                .find(|p| p.key == param)
                .unwrap()
        };
        // strength list
        let strength = spec_of("ai:scoreloss", "strength");
        match strength.kind {
            crate::strategy::ParamKind::Choice(values) => {
                let nums: Vec<f64> = values.iter().filter_map(|(v, _)| v.as_f64()).collect();
                assert_eq!(
                    nums,
                    vec![0.0, 0.05, 0.1, 0.15, 0.2, 0.25, 0.3, 0.4, 0.5, 1.0]
                );
            }
            _ => panic!("strength must be a choice"),
        }
        // kyu_rank: 15k..1k then 1d..3d
        let kyu = spec_of("ai:p:rank", "kyu_rank");
        match kyu.kind {
            crate::strategy::ParamKind::Choice(values) => {
                assert_eq!(values.len(), 18);
                assert_eq!(values[0].1, "15k");
                assert_eq!(values[14].1, "1k");
                assert_eq!(values[15].1, "1d");
                assert_eq!(values[17].1, "3d");
                assert_eq!(values[15].0, json!(0));
                assert_eq!(values[17].0, json!(-2));
            }
            _ => panic!(),
        }
        // human_kyu_rank: 20k..1k then 1d..9d
        let human = spec_of("ai:human", "human_kyu_rank");
        match human.kind {
            crate::strategy::ParamKind::Choice(values) => {
                assert_eq!(values.len(), 29);
                assert_eq!(values[0].1, "20k");
                assert_eq!(values[19].1, "1k");
                assert_eq!(values[20].1, "1d");
                assert_eq!(values[28].1, "9d");
            }
            _ => panic!(),
        }
        // pda: -3.0..3.0 step 0.1 with W/B labels
        let pda = spec_of("ai:handicap", "pda");
        match pda.kind {
            crate::strategy::ParamKind::Choice(values) => {
                assert_eq!(values.len(), 61);
                assert_eq!(values[0].1, "W+3.0");
                assert_eq!(values[30].1, "B+0.0");
                assert_eq!(values[60].1, "B+3.0");
                assert_eq!(values[0].0, json!(-3.0));
                assert_eq!(values[60].0, json!(3.0));
            }
            _ => panic!(),
        }
        // lower_bound percentage labels
        let lb = spec_of("ai:p:weighted", "lower_bound");
        match lb.kind {
            crate::strategy::ParamKind::Choice(values) => {
                assert_eq!(values.len(), 7);
                assert_eq!(values[0].1, "0.00%");
                assert_eq!(values[3].1, "0.10%"); // 0.001
                assert_eq!(values[6].1, "5.00%");
            }
            _ => panic!(),
        }
        // float ranges
        let weaken = spec_of("ai:p:weighted", "weaken_fac");
        match weaken.kind {
            crate::strategy::ParamKind::Float { min, max, step } => {
                assert_eq!((min, max, step), (0.5, 3.0, 0.05));
            }
            _ => panic!(),
        }
        let endgame = spec_of("ai:p:local", "endgame");
        match endgame.kind {
            crate::strategy::ParamKind::Float { min, max, step } => {
                assert_eq!((min, max, step), (0.1, 0.75, 0.05));
            }
            _ => panic!(),
        }
        let pick_n = spec_of("ai:p:pick", "pick_n");
        match pick_n.kind {
            crate::strategy::ParamKind::Int { min, max, step } => {
                assert_eq!((min, max, step), (0, 25, 1));
            }
            _ => panic!(),
        }
    }

    #[test]
    fn unknown_strategy_errors() {
        let registry = AiRegistry::with_builtin_strategies();
        let mut game = testkit::game(9);
        let root = game.tree.root;
        game.tree.node_mut(root).analysis.root = Some(testkit::root_info(0.0, 0.5, 10));
        let mut rng = StdRng::seed_from_u64(1);
        assert!(matches!(
            registry.plan_move("ai:nonexistent", &game, root, &json!({}), &mut rng),
            Err(AiError::UnknownStrategy(_))
        ));
    }

    #[test]
    fn registry_plan_move_dispatches_to_strategy() {
        let registry = AiRegistry::with_builtin_strategies();
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(0.0, 0.5, 100),
            vec![
                testkit::move_info("E5", 0, 0.0, 0.5, 80, 0.6, None),
                testkit::move_info("D4", 1, -1.0, 0.47, 20, 0.3, None),
            ],
        );
        let mut rng = StdRng::seed_from_u64(1);
        let plan = registry
            .plan_move("ai:default", &game, root, &json!({}), &mut rng)
            .unwrap();
        assert_eq!(plan.ready().unwrap().mv.to_gtp(), "E5");
        // rank strategy needs policy -> falls back to the default top move
        let plan = registry
            .plan_move(
                "ai:p:rank",
                &game,
                root,
                &json!({"kyu_rank": 5.0}),
                &mut rng,
            )
            .unwrap();
        assert_eq!(plan.ready().unwrap().mv.to_gtp(), "E5");
    }

    #[test]
    fn every_strategy_reports_an_estimate_rank() {
        let registry = AiRegistry::with_builtin_strategies();
        for key in AI_STRATEGIES_RECOMMENDED_ORDER {
            let rank = registry
                .estimate_rank(key, &json!({}))
                .unwrap_or_else(|| panic!("{key} must estimate a rank"));
            assert!(rank.is_finite(), "{key} rank not finite: {rank}");
        }
    }

    #[test]
    fn empty_registry_has_no_strategies() {
        let registry = AiRegistry::empty();
        assert!(registry.list_metadata().is_empty());
        assert!(registry.get("ai:default").is_none());
    }
}
