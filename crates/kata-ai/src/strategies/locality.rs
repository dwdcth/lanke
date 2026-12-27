//! Upstream-Source: katrain/core/ai.py (Influence/Territory/Local/Tenuki)
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! Zone-weighted pick strategies ported from `katrain/core/ai.py`:
//! `InfluenceStrategy`, `TerritoryStrategy`, `LocalStrategy`, `TenukiStrategy`
//! (weight generation differs; the pick machinery lives in `pick.rs`).

use kata_core::analysis::AnalysisData;
use rand::RngCore;
use serde_json::Value;

use crate::error::AiError;
use crate::rank::{
    AI_INFLUENCE_ELO_GRID, AI_LOCAL_ELO_GRID, AI_TENUKI_ELO_GRID, AI_TERRITORY_ELO_GRID,
    elo_to_rank, interp2d,
};
use crate::strategy::{
    AiMoveDecision, AiMovePlan, AiStrategy, StrategyCategory, StrategyContext, StrategyMetadata,
};

use super::pick::{
    PickDefaults, PickSpec, WeightKind, local_tenuki_plan, local_tenuki_select, pick_plan,
    pick_select,
};
use super::{choice_param, float_param, int_param, numeric_choice};

const INFLUENCE_SPEC: PickSpec = PickSpec {
    key: "ai:p:influence",
    kind: WeightKind::Influence,
    enable_endgame: true,
    rank_calibrated: false,
};
const INFLUENCE_DEFAULTS: PickDefaults = PickDefaults {
    pick_override: 0.95,
    pick_frac: Some(0.3),
    pick_n: 5.0,
    endgame: 0.4,
    stddev: 1.5,
    threshold: 3.5,
    line_weight: 10.0,
    kyu_rank: 4.0,
};

pub struct InfluenceStrategy;

impl AiStrategy for InfluenceStrategy {
    fn metadata(&self) -> StrategyMetadata {
        StrategyMetadata {
            key: "ai:p:influence",
            category: StrategyCategory::Pick,
            needs_extra_query: false,
            uses_human_model: false,
            params: vec![
                choice_param(
                    "pick_override",
                    numeric_choice(&[0.0, 0.5, 0.6, 0.7, 0.8, 0.85, 0.9, 0.95, 0.99, 1.0]),
                    serde_json::json!(0.95),
                    false,
                ),
                int_param("pick_n", 5, 0, 25, 1, true),
                float_param("pick_frac", 0.3, 0.0, 1.0, 0.05, true),
                choice_param(
                    "threshold",
                    numeric_choice(&[2.0, 2.5, 3.0, 3.5, 4.0, 4.5]),
                    serde_json::json!(3.5),
                    false,
                ),
                int_param("line_weight", 10, 0, 10, 1, false),
                float_param("endgame", 0.4, 0.1, 0.75, 0.05, false),
            ],
        }
    }

    fn estimate_rank(&self, settings: &Value) -> Option<f64> {
        grid_estimate_rank(settings, AI_INFLUENCE_ELO_GRID, 0.3, 5.0)
    }

    fn plan(
        &self,
        ctx: &StrategyContext<'_>,
        rng: &mut dyn RngCore,
    ) -> Result<AiMovePlan, AiError> {
        pick_plan(ctx, ctx.settings, &INFLUENCE_SPEC, &INFLUENCE_DEFAULTS, rng)
    }

    fn select_from_analysis(
        &self,
        ctx: &StrategyContext<'_>,
        analysis: &AnalysisData,
        rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, AiError> {
        pick_select(
            ctx,
            analysis,
            ctx.settings,
            &INFLUENCE_SPEC,
            &INFLUENCE_DEFAULTS,
            rng,
        )
    }
}

const TERRITORY_SPEC: PickSpec = PickSpec {
    key: "ai:p:territory",
    kind: WeightKind::Territory,
    enable_endgame: true,
    rank_calibrated: false,
};
const TERRITORY_DEFAULTS: PickDefaults = PickDefaults {
    pick_override: 0.95,
    pick_frac: Some(0.3),
    pick_n: 5.0,
    endgame: 0.4,
    stddev: 1.5,
    threshold: 3.5,
    line_weight: 2.0,
    kyu_rank: 4.0,
};

pub struct TerritoryStrategy;

impl AiStrategy for TerritoryStrategy {
    fn metadata(&self) -> StrategyMetadata {
        StrategyMetadata {
            key: "ai:p:territory",
            category: StrategyCategory::Pick,
            needs_extra_query: false,
            uses_human_model: false,
            params: vec![
                choice_param(
                    "pick_override",
                    numeric_choice(&[0.0, 0.5, 0.6, 0.7, 0.8, 0.85, 0.9, 0.95, 0.99, 1.0]),
                    serde_json::json!(0.95),
                    false,
                ),
                int_param("pick_n", 5, 0, 25, 1, true),
                float_param("pick_frac", 0.3, 0.0, 1.0, 0.05, true),
                choice_param(
                    "threshold",
                    numeric_choice(&[2.0, 2.5, 3.0, 3.5, 4.0, 4.5]),
                    serde_json::json!(3.5),
                    false,
                ),
                int_param("line_weight", 2, 0, 10, 1, false),
                float_param("endgame", 0.4, 0.1, 0.75, 0.05, false),
            ],
        }
    }

    fn estimate_rank(&self, settings: &Value) -> Option<f64> {
        grid_estimate_rank(settings, AI_TERRITORY_ELO_GRID, 0.3, 5.0)
    }

    fn plan(
        &self,
        ctx: &StrategyContext<'_>,
        rng: &mut dyn RngCore,
    ) -> Result<AiMovePlan, AiError> {
        pick_plan(ctx, ctx.settings, &TERRITORY_SPEC, &TERRITORY_DEFAULTS, rng)
    }

    fn select_from_analysis(
        &self,
        ctx: &StrategyContext<'_>,
        analysis: &AnalysisData,
        rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, AiError> {
        pick_select(
            ctx,
            analysis,
            ctx.settings,
            &TERRITORY_SPEC,
            &TERRITORY_DEFAULTS,
            rng,
        )
    }
}

const LOCAL_SPEC: PickSpec = PickSpec {
    key: "ai:p:local",
    kind: WeightKind::Local,
    enable_endgame: true,
    rank_calibrated: false,
};
const LOCAL_DEFAULTS: PickDefaults = PickDefaults {
    pick_override: 0.95,
    pick_frac: Some(0.0),
    pick_n: 15.0,
    endgame: 0.5,
    stddev: 1.5,
    threshold: 3.5,
    line_weight: 10.0,
    kyu_rank: 4.0,
};

pub struct LocalStrategy;

impl AiStrategy for LocalStrategy {
    fn metadata(&self) -> StrategyMetadata {
        StrategyMetadata {
            key: "ai:p:local",
            category: StrategyCategory::Pick,
            needs_extra_query: false,
            uses_human_model: false,
            params: vec![
                choice_param(
                    "pick_override",
                    numeric_choice(&[0.0, 0.5, 0.6, 0.7, 0.8, 0.85, 0.9, 0.95, 0.99, 1.0]),
                    serde_json::json!(0.95),
                    false,
                ),
                float_param("stddev", 1.5, 0.0, 10.0, 0.5, false),
                int_param("pick_n", 15, 0, 25, 1, true),
                float_param("pick_frac", 0.0, 0.0, 1.0, 0.05, true),
                float_param("endgame", 0.5, 0.1, 0.75, 0.05, false),
            ],
        }
    }

    fn estimate_rank(&self, settings: &Value) -> Option<f64> {
        grid_estimate_rank(settings, AI_LOCAL_ELO_GRID, 0.0, 15.0)
    }

    fn plan(
        &self,
        ctx: &StrategyContext<'_>,
        rng: &mut dyn RngCore,
    ) -> Result<AiMovePlan, AiError> {
        local_tenuki_plan(ctx, ctx.settings, &LOCAL_SPEC, &LOCAL_DEFAULTS, rng)
    }

    fn select_from_analysis(
        &self,
        ctx: &StrategyContext<'_>,
        analysis: &AnalysisData,
        rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, AiError> {
        local_tenuki_select(
            ctx,
            analysis,
            ctx.settings,
            &LOCAL_SPEC,
            &LOCAL_DEFAULTS,
            rng,
        )
    }
}

const TENUKI_SPEC: PickSpec = PickSpec {
    key: "ai:p:tenuki",
    kind: WeightKind::Tenuki,
    enable_endgame: true,
    rank_calibrated: false,
};
const TENUKI_DEFAULTS: PickDefaults = PickDefaults {
    pick_override: 0.85,
    pick_frac: Some(0.4),
    pick_n: 5.0,
    endgame: 0.45,
    stddev: 7.5,
    threshold: 3.5,
    line_weight: 10.0,
    kyu_rank: 4.0,
};

pub struct TenukiStrategy;

impl AiStrategy for TenukiStrategy {
    fn metadata(&self) -> StrategyMetadata {
        StrategyMetadata {
            key: "ai:p:tenuki",
            category: StrategyCategory::Pick,
            needs_extra_query: false,
            uses_human_model: false,
            params: vec![
                choice_param(
                    "pick_override",
                    numeric_choice(&[0.0, 0.5, 0.6, 0.7, 0.8, 0.85, 0.9, 0.95, 0.99, 1.0]),
                    serde_json::json!(0.85),
                    false,
                ),
                float_param("stddev", 7.5, 0.0, 10.0, 0.5, false),
                int_param("pick_n", 5, 0, 25, 1, true),
                float_param("pick_frac", 0.4, 0.0, 1.0, 0.05, true),
                float_param("endgame", 0.45, 0.1, 0.75, 0.05, false),
            ],
        }
    }

    fn estimate_rank(&self, settings: &Value) -> Option<f64> {
        grid_estimate_rank(settings, AI_TENUKI_ELO_GRID, 0.4, 5.0)
    }

    fn plan(
        &self,
        ctx: &StrategyContext<'_>,
        rng: &mut dyn RngCore,
    ) -> Result<AiMovePlan, AiError> {
        local_tenuki_plan(ctx, ctx.settings, &TENUKI_SPEC, &TENUKI_DEFAULTS, rng)
    }

    fn select_from_analysis(
        &self,
        ctx: &StrategyContext<'_>,
        analysis: &AnalysisData,
        rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, AiError> {
        local_tenuki_select(
            ctx,
            analysis,
            ctx.settings,
            &TENUKI_SPEC,
            &TENUKI_DEFAULTS,
            rng,
        )
    }
}

fn grid_estimate_rank(
    settings: &Value,
    grid: crate::rank::EloGrid,
    default_frac: f64,
    default_n: f64,
) -> Option<f64> {
    let frac = settings
        .get("pick_frac")
        .and_then(Value::as_f64)
        .unwrap_or(default_frac);
    let n = settings
        .get("pick_n")
        .and_then(Value::as_f64)
        .unwrap_or(default_n);
    let elo = interp2d(grid.0, grid.1, grid.2, frac, n);
    Some(elo_to_rank(elo))
}

#[cfg(test)]
mod tests {
    use super::super::testkit;
    use super::*;
    use kata_core::Game;
    use rand::SeedableRng;
    use rand::rngs::StdRng;
    use serde_json::json;

    fn ctx<'a>(game: &'a Game, settings: &'a Value) -> StrategyContext<'a> {
        StrategyContext {
            game,
            node_id: game.current,
            settings,
        }
    }

    fn policy9(entries: &[(usize, f32)]) -> Vec<f32> {
        let mut p = vec![0.001f32; 82];
        for &(ix, v) in entries {
            p[ix] = v;
        }
        p[81] = 0.0;
        p
    }

    fn flat(x: usize, y: usize) -> usize {
        (8 - y) * 9 + x
    }

    #[test]
    fn influence_endgame_path_activates() {
        let mut game = testkit::game(9);
        testkit::play(&mut game, 4, 4); // depth 1
        let cur = game.current;
        testkit::set_analysis(&mut game, cur, testkit::root_info(0.0, 0.5, 100), vec![]);
        testkit::set_policy(&mut game, cur, policy9(&[(flat(2, 2), 0.3)]));
        let settings =
            json!({"pick_override": 1.0, "endgame": 0.01, "pick_frac": 1.0, "pick_n": 0});
        let mut rng = StdRng::seed_from_u64(11);
        let d = InfluenceStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert!(
            d.thoughts
                .contains("Generated equal weights as move number >= 0.809")
        );
        assert_eq!(d.mv.to_gtp(), "C3");
    }

    #[test]
    fn influence_weights_appear_in_thoughts() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(&mut game, root, testkit::root_info(0.0, 0.5, 100), vec![]);
        testkit::set_policy(&mut game, root, policy9(&[(flat(4, 4), 0.3)]));
        let settings = json!({"pick_override": 1.0, "pick_frac": 1.0, "pick_n": 0, "threshold": 3.5, "line_weight": 10});
        let mut rng = StdRng::seed_from_u64(11);
        let d = InfluenceStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert!(
            d.thoughts
                .contains("Generated weights for ai:p:influence according to weight factor 10")
        );
        assert_eq!(d.mv.to_gtp(), "E5"); // only nonzero-policy cell
    }

    #[test]
    fn territory_weights_appear_in_thoughts() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(&mut game, root, testkit::root_info(0.0, 0.5, 100), vec![]);
        testkit::set_policy(&mut game, root, policy9(&[(flat(4, 4), 0.3)]));
        let settings = json!({"pick_override": 1.0, "pick_frac": 1.0, "pick_n": 0, "threshold": 3.5, "line_weight": 2});
        let mut rng = StdRng::seed_from_u64(11);
        let d = TerritoryStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert!(
            d.thoughts
                .contains("Generated weights for ai:p:territory according to weight factor 2")
        );
        assert_eq!(d.mv.to_gtp(), "E5");
    }

    #[test]
    fn local_without_previous_move_falls_back_to_weighted() {
        let mut game = testkit::game(9);
        let root = game.tree.root; // no move at root
        testkit::set_analysis(&mut game, root, testkit::root_info(0.0, 0.5, 100), vec![]);
        testkit::set_policy(&mut game, root, policy9(&[(flat(4, 4), 0.95)]));
        let settings = json!({});
        let mut rng = StdRng::seed_from_u64(11);
        let d = LocalStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        // weighted fallback with pick_override 0.9 -> top policy move E5
        assert_eq!(d.mv.to_gtp(), "E5");
        assert!(d.thoughts.contains("overriding other strategies"));
    }

    #[test]
    fn local_with_previous_move_uses_gaussian() {
        let mut game = testkit::game(9);
        testkit::play(&mut game, 4, 4);
        let cur = game.current;
        testkit::set_analysis(&mut game, cur, testkit::root_info(0.0, 0.5, 100), vec![]);
        testkit::set_policy(
            &mut game,
            cur,
            policy9(&[(flat(4, 5), 0.3), (flat(0, 0), 0.05)]),
        );
        let settings = json!({"pick_override": 1.0, "pick_frac": 1.0, "pick_n": 0, "stddev": 1.5});
        let mut rng = StdRng::seed_from_u64(11);
        let d = LocalStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert!(d.thoughts.contains("gaussian with variance 2.25"));
        // every cell is sampled (pick_frac 1.0); the pick is the highest-policy
        // cell of the subset, which is E6 regardless of weights
        assert_eq!(d.mv.to_gtp(), "E6");
    }

    #[test]
    fn tenuki_with_previous_move_uses_one_minus_gaussian() {
        let mut game = testkit::game(9);
        testkit::play(&mut game, 4, 4);
        let cur = game.current;
        testkit::set_analysis(&mut game, cur, testkit::root_info(0.0, 0.5, 100), vec![]);
        testkit::set_policy(
            &mut game,
            cur,
            policy9(&[(flat(4, 5), 0.3), (flat(0, 0), 0.05)]),
        );
        let settings = json!({"pick_override": 1.0, "pick_frac": 1.0, "pick_n": 0, "stddev": 1.5});
        let mut rng = StdRng::seed_from_u64(11);
        let d = TenukiStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert!(d.thoughts.contains("gaussian with variance 2.25"));
        assert_eq!(d.mv.to_gtp(), "E6");
    }

    #[test]
    fn grid_estimates_use_calibrated_tables() {
        let settings = json!({"pick_frac": 0.35, "pick_n": 5});
        let rank = InfluenceStrategy.estimate_rank(&settings).unwrap();
        let elo = interp2d(
            AI_INFLUENCE_ELO_GRID.0,
            AI_INFLUENCE_ELO_GRID.1,
            AI_INFLUENCE_ELO_GRID.2,
            0.35,
            5.0,
        );
        let expected = elo_to_rank(elo);
        assert!((rank - expected).abs() < 1e-12);
        // default settings (config defaults frac 0.3 / n 5) behave the same
        let rank_default = InfluenceStrategy.estimate_rank(&json!({})).unwrap();
        let elo_default = interp2d(
            AI_INFLUENCE_ELO_GRID.0,
            AI_INFLUENCE_ELO_GRID.1,
            AI_INFLUENCE_ELO_GRID.2,
            0.3,
            5.0,
        );
        assert!((rank_default - elo_to_rank(elo_default)).abs() < 1e-12);
        // local strategy defaults use its own grid (frac 0.0 / n 15)
        let local_rank = LocalStrategy.estimate_rank(&json!({})).unwrap();
        let local_elo = interp2d(
            AI_LOCAL_ELO_GRID.0,
            AI_LOCAL_ELO_GRID.1,
            AI_LOCAL_ELO_GRID.2,
            0.0,
            15.0,
        );
        assert!((local_rank - elo_to_rank(local_elo)).abs() < 1e-12);
    }
}
