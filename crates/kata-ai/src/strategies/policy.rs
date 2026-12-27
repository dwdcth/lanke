//! Upstream-Source: katrain/core/ai.py (Policy/Weighted strategies)
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! Policy-driven strategies ported from `katrain/core/ai.py`:
//! `PolicyStrategy` (`ai:policy`) and `WeightedStrategy` (`ai:p:weighted`),
//! plus the shared `should_play_top_move` override check.

use kata_core::analysis::AnalysisData;
use kata_core::{BoardSize, Move};
use rand::RngCore;
use serde_json::Value;

use crate::error::AiError;
use crate::rank::{AI_WEIGHTED_ELO, elo_to_rank, interp1d};
use crate::sampling::{pct, policy_ranking, policy_weighted_move};
use crate::strategy::{
    AiMoveDecision, AiMovePlan, AiStrategy, StrategyCategory, StrategyContext, StrategyMetadata,
};

use super::{
    choice_param, default_decision, float_param, int_param, lower_bound_choice, node_analysis,
    numeric_choice, s_f64,
};

/// Port of `AIStrategy.should_play_top_move`.
pub(crate) fn should_play_top_move(
    policy_moves: &[(f32, Move)],
    top_5_pass: bool,
    override_threshold: f64,
    overridetwo: f64,
) -> Option<(Move, String)> {
    let &(top_policy, top_move) = policy_moves.first()?;
    if top_5_pass {
        return Some((
            top_move,
            "Playing top one because one of them is pass.".to_string(),
        ));
    }
    if top_policy as f64 > override_threshold {
        return Some((
            top_move,
            format!(
                "Top policy move has weight > {}, so overriding other strategies.",
                pct(override_threshold, 1)
            ),
        ));
    }
    let second = policy_moves.get(1).map(|&(p, _)| p as f64).unwrap_or(0.0);
    if top_policy as f64 + second > overridetwo {
        return Some((
            top_move,
            format!(
                "Top two policy moves have cumulative weight > {}, so overriding other strategies.",
                pct(overridetwo, 1)
            ),
        ));
    }
    None
}

pub(crate) struct PolicyView {
    pub policy_moves: Vec<(f32, Move)>,
    pub pass_policy: f32,
}

/// `policy_ranking` + `policy[-1]` extraction shared by all policy strategies.
pub(crate) fn policy_view(
    analysis: &AnalysisData,
    size: BoardSize,
    player: kata_core::Color,
) -> Option<PolicyView> {
    let policy = analysis.policy.as_ref()?;
    if policy.is_empty() {
        return None;
    }
    // the pass slot is exactly at flat index size.len() (arrays may carry
    // trailing extras we must not read instead)
    let pass_policy = policy.get(size.len()).copied().unwrap_or(0.0);
    Some(PolicyView {
        policy_moves: policy_ranking(policy, size, player),
        pass_policy,
    })
}

/// Core of `WeightedStrategy.generate_move`, also reused by the opening-move
/// and no-previous-move fallbacks of other strategies.
pub(crate) fn weighted_generate(
    ctx: &StrategyContext<'_>,
    analysis: &AnalysisData,
    pick_override: f64,
    lower_bound: f64,
    weaken_fac: f64,
    rng: &mut dyn RngCore,
) -> Result<AiMoveDecision, AiError> {
    let size = ctx.game.tree.board_size;
    let next = ctx.game.tree.next_player(ctx.node_id);
    let Some(view) = policy_view(analysis, size, next) else {
        // upstream: "No policy data available, falling back to DefaultStrategy"
        return default_decision(ctx, analysis);
    };
    let top_5_pass = view.policy_moves[..5.min(view.policy_moves.len())]
        .iter()
        .any(|(_, mv)| mv.is_pass());
    if let Some((mv, thoughts)) =
        should_play_top_move(&view.policy_moves, top_5_pass, pick_override, 1.0)
    {
        return Ok(AiMoveDecision { mv, thoughts });
    }
    let (mv, thoughts) = policy_weighted_move(&view.policy_moves, lower_bound, weaken_fac, rng);
    Ok(AiMoveDecision { mv, thoughts })
}

pub struct WeightedStrategy;

impl AiStrategy for WeightedStrategy {
    fn metadata(&self) -> StrategyMetadata {
        StrategyMetadata {
            key: "ai:p:weighted",
            category: StrategyCategory::Policy,
            needs_extra_query: false,
            uses_human_model: false,
            params: vec![
                float_param("weaken_fac", 1.25, 0.5, 3.0, 0.05, true),
                choice_param(
                    "pick_override",
                    numeric_choice(&[0.0, 0.5, 0.6, 0.7, 0.8, 0.85, 0.9, 0.95, 0.99, 1.0]),
                    serde_json::json!(1.0),
                    false,
                ),
                choice_param(
                    "lower_bound",
                    lower_bound_choice(),
                    serde_json::json!(0.001),
                    false,
                ),
            ],
        }
    }

    fn estimate_rank(&self, settings: &Value) -> Option<f64> {
        let weaken_fac = s_f64(settings, "weaken_fac", 1.25);
        Some(elo_to_rank(interp1d(AI_WEIGHTED_ELO, weaken_fac)))
    }

    fn plan(
        &self,
        ctx: &StrategyContext<'_>,
        rng: &mut dyn RngCore,
    ) -> Result<AiMovePlan, AiError> {
        let analysis = node_analysis(ctx)?;
        let pick_override = s_f64(ctx.settings, "pick_override", 1.0);
        let lower_bound = s_f64(ctx.settings, "lower_bound", 0.001);
        let weaken_fac = s_f64(ctx.settings, "weaken_fac", 1.25);
        Ok(AiMovePlan::Ready(weighted_generate(
            ctx,
            analysis,
            pick_override,
            lower_bound,
            weaken_fac,
            rng,
        )?))
    }

    fn select_from_analysis(
        &self,
        ctx: &StrategyContext<'_>,
        analysis: &AnalysisData,
        rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, AiError> {
        let pick_override = s_f64(ctx.settings, "pick_override", 1.0);
        let lower_bound = s_f64(ctx.settings, "lower_bound", 0.001);
        let weaken_fac = s_f64(ctx.settings, "weaken_fac", 1.25);
        weighted_generate(ctx, analysis, pick_override, lower_bound, weaken_fac, rng)
    }
}

fn policy_generate(
    ctx: &StrategyContext<'_>,
    analysis: &AnalysisData,
    opening_moves: f64,
    rng: &mut dyn RngCore,
) -> Result<AiMoveDecision, AiError> {
    let size = ctx.game.tree.board_size;
    let next = ctx.game.tree.next_player(ctx.node_id);
    let Some(view) = policy_view(analysis, size, next) else {
        // upstream: "No policy data available, falling back to DefaultStrategy"
        return default_decision(ctx, analysis);
    };
    let depth = ctx.game.tree.node(ctx.node_id).depth as f64;
    if depth <= opening_moves {
        // upstream: WeightedStrategy with {"pick_override": 0.9, "weaken_fac": 1, "lower_bound": 0.02}
        return weighted_generate(ctx, analysis, 0.9, 0.02, 1.0, rng);
    }
    let top_5_pass = view.policy_moves[..5.min(view.policy_moves.len())]
        .iter()
        .any(|(_, mv)| mv.is_pass());
    if top_5_pass {
        let (_, mv) = view.policy_moves[0];
        return Ok(AiMoveDecision {
            mv,
            thoughts: "Playing top one because one of them is pass.".to_string(),
        });
    }
    let (_, mv) = view.policy_moves[0];
    Ok(AiMoveDecision {
        mv,
        thoughts: format!("Playing top policy move {}.", mv.to_gtp()),
    })
}

pub struct PolicyStrategy;

impl AiStrategy for PolicyStrategy {
    fn metadata(&self) -> StrategyMetadata {
        StrategyMetadata {
            key: "ai:policy",
            category: StrategyCategory::Policy,
            needs_extra_query: false,
            uses_human_model: false,
            params: vec![int_param("opening_moves", 22, 0, 50, 1, false)],
        }
    }

    fn estimate_rank(&self, _settings: &Value) -> Option<f64> {
        Some(5.0) // AI_STRENGTH[AI_POLICY]
    }

    fn plan(
        &self,
        ctx: &StrategyContext<'_>,
        rng: &mut dyn RngCore,
    ) -> Result<AiMovePlan, AiError> {
        let analysis = node_analysis(ctx)?;
        let opening_moves = s_f64(ctx.settings, "opening_moves", 22.0);
        Ok(AiMovePlan::Ready(policy_generate(
            ctx,
            analysis,
            opening_moves,
            rng,
        )?))
    }

    fn select_from_analysis(
        &self,
        ctx: &StrategyContext<'_>,
        analysis: &AnalysisData,
        rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, AiError> {
        let opening_moves = s_f64(ctx.settings, "opening_moves", 22.0);
        policy_generate(ctx, analysis, opening_moves, rng)
    }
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

    /// 9x9 policy vector with given probabilities at flat positions.
    fn policy9(entries: &[(usize, f32)]) -> Vec<f32> {
        let mut p = vec![0.001f32; 82];
        for &(ix, v) in entries {
            p[ix] = v;
        }
        p[81] = 0.0; // pass slot
        p
    }

    fn flat(x: usize, y: usize) -> usize {
        (8 - y) * 9 + x
    }

    #[test]
    fn weighted_missing_policy_falls_back_to_default() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(0.0, 0.5, 100),
            vec![testkit::move_info("E5", 0, 0.0, 0.5, 90, 0.7, None)],
        );
        let settings = json!({});
        let mut rng = StdRng::seed_from_u64(3);
        let d = WeightedStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert_eq!(d.mv.to_gtp(), "E5");
        assert!(d.thoughts.contains("Default strategy"));
    }

    #[test]
    fn weighted_override_threshold_plays_top() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(0.0, 0.5, 100),
            vec![testkit::move_info("E5", 0, 0.0, 0.5, 90, 0.7, None)],
        );
        testkit::set_policy(&mut game, root, policy9(&[(flat(4, 4), 0.95)]));
        let settings = json!({"pick_override": 0.9, "weaken_fac": 1.0, "lower_bound": 0.001});
        let mut rng = StdRng::seed_from_u64(3);
        let d = WeightedStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert_eq!(d.mv.to_gtp(), "E5");
        assert!(d.thoughts.contains("weight > 90.0%, so overriding"));
    }

    #[test]
    fn weighted_combined_threshold_stays_at_default_one() {
        // upstream WeightedStrategy calls should_play_top_move without
        // overridetwo, so it stays at the default 1.0 and 0.4+0.45 does not
        // trigger the combined override -> weighted sampling path
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(&mut game, root, testkit::root_info(0.0, 0.5, 100), vec![]);
        testkit::set_policy(
            &mut game,
            root,
            policy9(&[(flat(4, 4), 0.4), (flat(2, 2), 0.45)]),
        );
        let settings = json!({"pick_override": 0.5, "pick_override_two": 0.8, "lower_bound": 0.01, "weaken_fac": 1.0});
        let mut rng1 = StdRng::seed_from_u64(5);
        let d1 = WeightedStrategy
            .plan(&ctx(&game, &settings), &mut rng1)
            .unwrap()
            .ready()
            .unwrap();
        let mut rng2 = StdRng::seed_from_u64(5);
        let d2 = WeightedStrategy
            .plan(&ctx(&game, &settings), &mut rng2)
            .unwrap()
            .ready()
            .unwrap();
        assert_eq!(d1.mv, d2.mv);
        assert!(["C3", "E5"].contains(&d1.mv.to_gtp().as_str()));
        assert!(d1.thoughts.contains("policy-weighted random move"));
    }

    #[test]
    fn weighted_sampling_is_deterministic() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(&mut game, root, testkit::root_info(0.0, 0.5, 100), vec![]);
        testkit::set_policy(
            &mut game,
            root,
            policy9(&[(flat(4, 4), 0.3), (flat(2, 2), 0.25), (flat(6, 6), 0.2)]),
        );
        let settings = json!({"pick_override": 1.0, "lower_bound": 0.01, "weaken_fac": 1.0});
        let mut rng1 = StdRng::seed_from_u64(77);
        let d1 = WeightedStrategy
            .plan(&ctx(&game, &settings), &mut rng1)
            .unwrap()
            .ready()
            .unwrap();
        let mut rng2 = StdRng::seed_from_u64(77);
        let d2 = WeightedStrategy
            .plan(&ctx(&game, &settings), &mut rng2)
            .unwrap()
            .ready()
            .unwrap();
        assert_eq!(d1.mv, d2.mv);
        assert!(["E5", "C3", "G7"].contains(&d1.mv.to_gtp().as_str()));
        assert!(d1.thoughts.contains("policy-weighted random move"));
    }

    #[test]
    fn weighted_all_below_lower_bound_plays_top_policy() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(&mut game, root, testkit::root_info(0.0, 0.5, 100), vec![]);
        testkit::set_policy(&mut game, root, policy9(&[(flat(4, 4), 0.3)]));
        let settings = json!({"pick_override": 1.0, "lower_bound": 0.5, "weaken_fac": 1.0});
        let mut rng = StdRng::seed_from_u64(3);
        let d = WeightedStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert_eq!(d.mv.to_gtp(), "E5");
        assert!(
            d.thoughts
                .contains("Playing top policy move because no non-pass move")
        );
    }

    #[test]
    fn policy_in_opening_uses_weighted_fallback() {
        let mut game = testkit::game(9);
        testkit::play(&mut game, 4, 4); // depth 1
        let cur = game.current;
        testkit::set_analysis(&mut game, cur, testkit::root_info(0.0, 0.5, 100), vec![]);
        testkit::set_policy(&mut game, cur, policy9(&[(flat(2, 2), 0.95)]));
        let settings = json!({"opening_moves": 22});
        let mut rng = StdRng::seed_from_u64(3);
        let d = PolicyStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        // weighted fallback with pick_override 0.9 -> top policy move C3
        assert_eq!(d.mv.to_gtp(), "C3");
        assert!(d.thoughts.contains("overriding other strategies"));
    }

    #[test]
    fn policy_after_opening_plays_top_policy_move() {
        let mut game = testkit::game(9);
        testkit::play(&mut game, 4, 4);
        testkit::play(&mut game, 2, 2);
        let cur = game.current; // depth 2, next = Black
        testkit::set_analysis(&mut game, cur, testkit::root_info(0.0, 0.5, 100), vec![]);
        testkit::set_policy(&mut game, cur, policy9(&[(flat(6, 6), 0.55)]));
        let settings = json!({"opening_moves": 1});
        let mut rng = StdRng::seed_from_u64(3);
        let d = PolicyStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert_eq!(d.mv.to_gtp(), "G7");
        assert!(d.thoughts.contains("Playing top policy move G7."));
    }

    #[test]
    fn policy_pass_in_top_five_plays_top() {
        let mut game = testkit::game(9);
        testkit::play(&mut game, 4, 4);
        testkit::play(&mut game, 2, 2);
        let cur = game.current;
        testkit::set_analysis(&mut game, cur, testkit::root_info(0.0, 0.5, 100), vec![]);
        let mut p = policy9(&[(flat(6, 6), 0.2)]);
        p[81] = 0.5; // pass with high probability -> lands in the top 5
        testkit::set_policy(&mut game, cur, p);
        let settings = json!({"opening_moves": 0});
        let mut rng = StdRng::seed_from_u64(3);
        let d = PolicyStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert!(d.mv.is_pass());
        assert!(
            d.thoughts
                .contains("Playing top one because one of them is pass.")
        );
    }

    #[test]
    fn weighted_estimate_rank_interpolates_table() {
        let settings = json!({"weaken_fac": 1.0});
        let rank = WeightedStrategy.estimate_rank(&settings).unwrap();
        let expected = 1.0 - interp1d(crate::rank::CALIBRATED_RANK_ELO, 1269.9896556526198);
        assert!((rank - expected).abs() < 1e-12);
    }
}
