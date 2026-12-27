//! Upstream-Source: katrain/core/ai.py (Default/Handicap/Antimirror/Jigo/ScoreLoss)
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! Engine-driven strategies ported from `katrain/core/ai.py`:
//! `DefaultStrategy`, `HandicapStrategy`, `AntimirrorStrategy`,
//! `JigoStrategy`, `ScoreLossStrategy`.

use kata_core::{AnalysisData, Move};
use rand::RngCore;
use serde_json::Value;

use crate::error::AiError;
use crate::rank::{AI_SCORELOSS_ELO, elo_to_rank, interp1d};
use crate::sampling::weighted_selection_without_replacement;
use crate::strategy::{
    AiMoveDecision, AiMovePlan, AiStrategy, StrategyCategory, StrategyContext, StrategyMetadata,
};

use super::{
    bool_param, choice_param, default_decision, extra_query_opts, float_param, format_score_lead,
    format_winrate, node_analysis, numeric_choice, pda_choice, s_bool, s_f64,
};

pub struct DefaultStrategy;

impl AiStrategy for DefaultStrategy {
    fn metadata(&self) -> StrategyMetadata {
        StrategyMetadata {
            key: "ai:default",
            category: StrategyCategory::Engine,
            needs_extra_query: false,
            uses_human_model: false,
            params: Vec::new(),
        }
    }

    fn estimate_rank(&self, _settings: &Value) -> Option<f64> {
        Some(9.0) // AI_STRENGTH[AI_DEFAULT]
    }

    fn plan(
        &self,
        ctx: &StrategyContext<'_>,
        _rng: &mut dyn RngCore,
    ) -> Result<AiMovePlan, AiError> {
        let analysis = node_analysis(ctx)?;
        Ok(AiMovePlan::Ready(default_decision(ctx, analysis)?))
    }

    fn select_from_analysis(
        &self,
        ctx: &StrategyContext<'_>,
        analysis: &AnalysisData,
        _rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, AiError> {
        default_decision(ctx, analysis)
    }
}

/// Shared core of `HandicapStrategy` / `AntimirrorStrategy`: play the top move
/// of the requested extra analysis (`PDA` / `antiMirror` overrides), falling
/// back to the regular node analysis like upstream does on failure.
fn override_analysis_decision(
    ctx: &StrategyContext<'_>,
    analysis: &AnalysisData,
    strategy_label: &str,
    override_label: &str,
) -> Result<AiMoveDecision, AiError> {
    let size = ctx.game.tree.board_size;
    let next = ctx.game.tree.next_player(ctx.node_id);
    let cands = analysis.candidate_moves(next, size);
    if let (Some(root), Some(top)) = (analysis.root.as_ref(), cands.first()) {
        let mv = Move::from_gtp(&top.info.move_gtp, next)?;
        let thoughts = format!(
            "{} strategy found {} moves returned from the engine and chose {} as top move. {} based score {} and win rate {}",
            strategy_label,
            cands.len(),
            mv.to_gtp(),
            override_label,
            format_score_lead(root.score_lead),
            format_winrate(root.winrate)
        );
        Ok(AiMoveDecision { mv, thoughts })
    } else {
        // upstream: "Error getting ... move, falling back to DefaultStrategy"
        let node = ctx.game.tree.node(ctx.node_id);
        default_decision(ctx, &node.analysis)
    }
}

/// Upstream automatic PDA: `min(3, max(-3, -b_stones_advantage * 3/8))` with
/// `MOVE_VALUE = 14`.
fn automatic_pda(ctx: &StrategyContext<'_>) -> f64 {
    const MOVE_VALUE: f64 = 14.0; // could be rules dependent
    let tree = &ctx.game.tree;
    // count BLACK setup stones only (ai.py:409 — AW placements are not handicap)
    let n_handicaps = tree
        .node(tree.root)
        .placements
        .iter()
        .filter(|m| m.player == kata_core::Color::Black)
        .count() as f64;
    let b_stones_advantage =
        f64::max(n_handicaps - 1.0, 0.0) - (tree.komi - MOVE_VALUE / 2.0) / MOVE_VALUE;
    (-b_stones_advantage * (3.0 / 8.0)).clamp(-3.0, 3.0)
}

pub struct HandicapStrategy;

impl AiStrategy for HandicapStrategy {
    fn metadata(&self) -> StrategyMetadata {
        StrategyMetadata {
            key: "ai:handicap",
            category: StrategyCategory::Engine,
            needs_extra_query: true,
            uses_human_model: false,
            params: vec![
                bool_param("automatic", true, true),
                choice_param("pda", pda_choice(), serde_json::json!(0.0), false),
            ],
        }
    }

    fn estimate_rank(&self, _settings: &Value) -> Option<f64> {
        Some(9.0)
    }

    fn plan(
        &self,
        ctx: &StrategyContext<'_>,
        _rng: &mut dyn RngCore,
    ) -> Result<AiMovePlan, AiError> {
        let pda = if s_bool(ctx.settings, "automatic", true) {
            automatic_pda(ctx)
        } else {
            s_f64(ctx.settings, "pda", 0.0)
        };
        let opts = extra_query_opts(vec![
            ("playoutDoublingAdvantage".into(), serde_json::json!(pda)),
            (
                "playoutDoublingAdvantagePla".into(),
                serde_json::json!("BLACK"),
            ),
        ]);
        Ok(AiMovePlan::NeedQuery {
            opts,
            strategy_key: "ai:handicap",
        })
    }

    fn select_from_analysis(
        &self,
        ctx: &StrategyContext<'_>,
        analysis: &AnalysisData,
        _rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, AiError> {
        override_analysis_decision(ctx, analysis, "Handicap", "PDA")
    }
}

pub struct AntimirrorStrategy;

impl AiStrategy for AntimirrorStrategy {
    fn metadata(&self) -> StrategyMetadata {
        StrategyMetadata {
            key: "ai:antimirror",
            category: StrategyCategory::Engine,
            needs_extra_query: true,
            uses_human_model: false,
            params: Vec::new(),
        }
    }

    fn estimate_rank(&self, _settings: &Value) -> Option<f64> {
        Some(9.0) // AI_STRENGTH[AI_ANTIMIRROR]
    }

    fn plan(
        &self,
        _ctx: &StrategyContext<'_>,
        _rng: &mut dyn RngCore,
    ) -> Result<AiMovePlan, AiError> {
        let opts = extra_query_opts(vec![("antiMirror".into(), serde_json::json!(true))]);
        Ok(AiMovePlan::NeedQuery {
            opts,
            strategy_key: "ai:antimirror",
        })
    }

    fn select_from_analysis(
        &self,
        ctx: &StrategyContext<'_>,
        analysis: &AnalysisData,
        _rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, AiError> {
        override_analysis_decision(ctx, analysis, "AntiMirror", "antiMirror")
    }
}

fn jigo_decision(
    ctx: &StrategyContext<'_>,
    analysis: &AnalysisData,
    target_score: f64,
) -> Result<AiMoveDecision, AiError> {
    let size = ctx.game.tree.board_size;
    let next = ctx.game.tree.next_player(ctx.node_id);
    let cands = analysis.candidate_moves(next, size);
    if cands.is_empty() {
        return Ok(AiMoveDecision {
            mv: Move::pass(next),
            thoughts: "No candidate moves found, passing".to_string(),
        });
    }
    let top_gtp = cands[0].info.move_gtp.clone();
    let sign = next.sign();
    let best = cands
        .iter()
        .min_by(|a, b| {
            let da = (sign * a.info.score_lead - target_score).abs();
            let db = (sign * b.info.score_lead - target_score).abs();
            da.total_cmp(&db)
        })
        .expect("non-empty");
    let aimove = Move::from_gtp(&best.info.move_gtp, next)?;
    let thoughts = format!(
        "Jigo strategy found {} candidate moves (best {}) and chose {} as closest to 0.5 point win",
        cands.len(),
        top_gtp,
        aimove.to_gtp()
    );
    Ok(AiMoveDecision {
        mv: aimove,
        thoughts,
    })
}

pub struct JigoStrategy;

impl AiStrategy for JigoStrategy {
    fn metadata(&self) -> StrategyMetadata {
        StrategyMetadata {
            key: "ai:jigo",
            category: StrategyCategory::Engine,
            needs_extra_query: false,
            uses_human_model: false,
            params: vec![float_param("target_score", 0.5, -30.0, 30.0, 0.5, false)],
        }
    }

    fn estimate_rank(&self, _settings: &Value) -> Option<f64> {
        Some(9.0) // upstream ai_rank_estimation lumps AI_JIGO with AI_DEFAULT
    }

    fn plan(
        &self,
        ctx: &StrategyContext<'_>,
        _rng: &mut dyn RngCore,
    ) -> Result<AiMovePlan, AiError> {
        let analysis = node_analysis(ctx)?;
        let target = s_f64(ctx.settings, "target_score", 0.5);
        Ok(AiMovePlan::Ready(jigo_decision(ctx, analysis, target)?))
    }

    fn select_from_analysis(
        &self,
        ctx: &StrategyContext<'_>,
        analysis: &AnalysisData,
        _rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, AiError> {
        let target = s_f64(ctx.settings, "target_score", 0.5);
        jigo_decision(ctx, analysis, target)
    }
}

fn scoreloss_decision(
    ctx: &StrategyContext<'_>,
    analysis: &AnalysisData,
    strength: f64,
    rng: &mut dyn RngCore,
) -> Result<AiMoveDecision, AiError> {
    let size = ctx.game.tree.board_size;
    let next = ctx.game.tree.next_player(ctx.node_id);
    let cands = analysis.candidate_moves(next, size);
    if cands.is_empty() {
        return Ok(AiMoveDecision {
            mv: Move::pass(next),
            thoughts: "No candidate moves found, passing".to_string(),
        });
    }
    let top_cand = Move::from_gtp(&cands[0].info.move_gtp, next)?;
    if top_cand.is_pass() {
        return Ok(AiMoveDecision {
            mv: top_cand,
            thoughts: "Top move is pass, so passing regardless of strategy.".to_string(),
        });
    }
    let c = strength;
    let mut items: Vec<(f64, f64, Move)> = Vec::with_capacity(cands.len());
    for d in &cands {
        let mv = Move::from_gtp(&d.info.move_gtp, next)?;
        let points_lost = d.points_lost;
        let weight = f64::exp(f64::min(200.0, -c * f64::max(0.0, points_lost)));
        items.push((points_lost, weight, mv));
    }
    let picked = weighted_selection_without_replacement(&items, 1, |it| it.1, rng);
    let (points_lost, weight, aimove) = picked[0];
    let thoughts = format!(
        "ScoreLoss strategy found {} candidate moves (best {}) and chose {} (weight {:.3}, point loss {:.1}) based on score weights.",
        items.len(),
        top_cand.to_gtp(),
        aimove.to_gtp(),
        weight,
        points_lost
    );
    Ok(AiMoveDecision {
        mv: aimove,
        thoughts,
    })
}

pub struct ScoreLossStrategy;

impl AiStrategy for ScoreLossStrategy {
    fn metadata(&self) -> StrategyMetadata {
        StrategyMetadata {
            key: "ai:scoreloss",
            category: StrategyCategory::Engine,
            needs_extra_query: false,
            uses_human_model: false,
            params: vec![choice_param(
                "strength",
                numeric_choice(&[0.0, 0.05, 0.1, 0.15, 0.2, 0.25, 0.3, 0.4, 0.5, 1.0]),
                serde_json::json!(0.2),
                true,
            )],
        }
    }

    fn estimate_rank(&self, settings: &Value) -> Option<f64> {
        let strength = s_f64(settings, "strength", 0.2);
        Some(elo_to_rank(interp1d(AI_SCORELOSS_ELO, strength)))
    }

    fn plan(
        &self,
        ctx: &StrategyContext<'_>,
        rng: &mut dyn RngCore,
    ) -> Result<AiMovePlan, AiError> {
        let analysis = node_analysis(ctx)?;
        let strength = s_f64(ctx.settings, "strength", 0.2);
        Ok(AiMovePlan::Ready(scoreloss_decision(
            ctx, analysis, strength, rng,
        )?))
    }

    fn select_from_analysis(
        &self,
        ctx: &StrategyContext<'_>,
        analysis: &AnalysisData,
        rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, AiError> {
        let strength = s_f64(ctx.settings, "strength", 0.2);
        scoreloss_decision(ctx, analysis, strength, rng)
    }
}

#[cfg(test)]
mod tests {
    use super::super::testkit;
    use super::*;
    use crate::rank::CALIBRATED_RANK_ELO;
    use kata_core::{Color, Game};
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

    fn seeded() -> StdRng {
        StdRng::seed_from_u64(2024)
    }

    #[test]
    fn default_strategy_picks_top_move() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(0.0, 0.5, 100),
            vec![
                testkit::move_info("E5", 0, 0.0, 0.5, 80, 0.6, None),
                testkit::move_info("D4", 1, -1.5, 0.47, 20, 0.3, None),
            ],
        );
        let settings = json!({});
        let mut rng = seeded();
        let plan = DefaultStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap();
        match plan {
            AiMovePlan::Ready(d) => {
                assert_eq!(d.mv.to_gtp(), "E5");
                assert!(d.thoughts.contains("found 2 moves"));
                assert!(d.thoughts.contains("chose E5 as top move"));
            }
            AiMovePlan::NeedQuery { .. } => panic!("default needs no query"),
        }
    }

    #[test]
    fn default_strategy_missing_analysis_errors() {
        let game = testkit::game(9);
        let settings = json!({});
        let mut rng = seeded();
        assert!(matches!(
            DefaultStrategy.plan(&ctx(&game, &settings), &mut rng),
            Err(AiError::AnalysisMissing)
        ));
    }

    #[test]
    fn default_strategy_passes_without_root() {
        let game = testkit::game(9);
        let settings = json!({});
        let mut rng = seeded();
        let d = DefaultStrategy
            .select_from_analysis(&ctx(&game, &settings), &AnalysisData::default(), &mut rng)
            .unwrap();
        assert!(d.mv.is_pass());
        assert!(d.thoughts.contains("found 0 moves"));
    }

    #[test]
    fn handicap_automatic_pda_matches_upstream_formula() {
        let mut game = testkit::game(9);
        game.tree.komi = 0.5;
        let root = game.tree.root;
        for (x, y) in [(2, 6), (6, 2), (2, 2), (6, 6)] {
            game.tree
                .node_mut(root)
                .placements
                .push(Move::play(Color::Black, x, y));
        }
        let settings = json!({"automatic": true});
        let mut rng = seeded();
        match HandicapStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
        {
            AiMovePlan::NeedQuery { opts, strategy_key } => {
                assert_eq!(strategy_key, "ai:handicap");
                assert_eq!(opts.priority, kata_core::PRIORITY_EXTRA_AI_QUERY);
                assert_eq!(opts.ownership, Some(false));
                // n_handicaps=4, komi=0.5: adv = 3 - (0.5-7)/14 = 3.464285...; pda = -1.2991...
                let pda = opts.extra_settings["playoutDoublingAdvantage"]
                    .as_f64()
                    .unwrap();
                assert!((pda - (-(3.0 - (0.5 - 7.0) / 14.0) * 0.375)).abs() < 1e-12);
                assert!((pda - -1.2991071428571428).abs() < 1e-9);
                assert_eq!(
                    opts.extra_settings["playoutDoublingAdvantagePla"],
                    serde_json::json!("BLACK")
                );
            }
            AiMovePlan::Ready(_) => panic!("handicap needs a query"),
        }
    }

    #[test]
    fn handicap_fixed_pda_passthrough() {
        let game = testkit::game(9);
        let settings = json!({"automatic": false, "pda": 2.5});
        let mut rng = seeded();
        match HandicapStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
        {
            AiMovePlan::NeedQuery { opts, .. } => {
                assert!(
                    (opts.extra_settings["playoutDoublingAdvantage"]
                        .as_f64()
                        .unwrap()
                        - 2.5)
                        .abs()
                        < 1e-9
                );
            }
            AiMovePlan::Ready(_) => panic!(),
        }
    }

    #[test]
    fn handicap_selects_top_from_extra_analysis() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(-3.0, 0.3, 500),
            vec![
                testkit::move_info("C3", 0, -3.0, 0.3, 400, 0.5, None),
                testkit::move_info("G7", 1, -5.0, 0.2, 100, 0.2, None),
            ],
        );
        let extra = testkit::standalone_analysis(
            testkit::root_info(6.0, 0.75, 800),
            vec![
                testkit::move_info("E5", 0, 6.0, 0.75, 700, 0.6, None),
                testkit::move_info("D4", 1, 4.0, 0.7, 100, 0.3, None),
            ],
        );
        let settings = json!({});
        let mut rng = seeded();
        let d = HandicapStrategy
            .select_from_analysis(&ctx(&game, &settings), &extra, &mut rng)
            .unwrap();
        assert_eq!(d.mv.to_gtp(), "E5");
        assert!(d.thoughts.contains("Handicap strategy found 2 moves"));
        assert!(d.thoughts.contains("PDA based score B+6.0"));
        assert!(d.thoughts.contains("win rate B 75.0%"));
    }

    #[test]
    fn handicap_falls_back_to_node_analysis_when_extra_empty() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(0.0, 0.5, 100),
            vec![testkit::move_info("D4", 0, 0.0, 0.5, 90, 0.7, None)],
        );
        let settings = json!({});
        let mut rng = seeded();
        let d = HandicapStrategy
            .select_from_analysis(&ctx(&game, &settings), &AnalysisData::default(), &mut rng)
            .unwrap();
        assert_eq!(d.mv.to_gtp(), "D4");
    }

    #[test]
    fn antimirror_requests_anti_mirror() {
        let game = testkit::game(9);
        let settings = json!({});
        let mut rng = seeded();
        match AntimirrorStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
        {
            AiMovePlan::NeedQuery { opts, strategy_key } => {
                assert_eq!(strategy_key, "ai:antimirror");
                assert_eq!(opts.extra_settings["antiMirror"], serde_json::json!(true));
            }
            AiMovePlan::Ready(_) => panic!(),
        }
        let mut game2 = testkit::game(9);
        let game2_root = game2.tree.root;
        testkit::set_analysis(
            &mut game2,
            game2_root,
            testkit::root_info(1.0, 0.55, 200),
            vec![testkit::move_info("Q16", 0, 1.0, 0.55, 150, 0.4, None)],
        );
        let extra = testkit::standalone_analysis(
            testkit::root_info(2.0, 0.6, 300),
            vec![testkit::move_info("D16", 0, 2.0, 0.6, 250, 0.5, None)],
        );
        let mut rng = seeded();
        let d = AntimirrorStrategy
            .select_from_analysis(&ctx(&game2, &settings), &extra, &mut rng)
            .unwrap();
        assert_eq!(d.mv.to_gtp(), "D16");
        assert!(d.thoughts.contains("antiMirror based score B+2.0"));
    }

    #[test]
    fn jigo_picks_closest_to_target() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(0.0, 0.5, 100),
            vec![
                testkit::move_info("D4", 0, 5.0, 0.6, 80, 0.5, None),
                testkit::move_info("E5", 1, 0.6, 0.5, 15, 0.3, None),
                testkit::move_info("pass", 2, -2.0, 0.45, 5, 0.2, None),
            ],
        );
        let settings = json!({"target_score": 0.5});
        let mut rng = seeded();
        let plan = JigoStrategy.plan(&ctx(&game, &settings), &mut rng).unwrap();
        match plan {
            AiMovePlan::Ready(d) => {
                assert_eq!(d.mv.to_gtp(), "E5");
                assert!(d.thoughts.contains("closest to 0.5 point win"));
            }
            AiMovePlan::NeedQuery { .. } => panic!(),
        }
    }

    #[test]
    fn jigo_white_sign_flips_scores() {
        let mut game = testkit::game(9);
        testkit::play(&mut game, 4, 4); // Black E5, next player is White
        let cur = game.current;
        // next player is White (sign -1): candidate scoreLeads are from B's view
        testkit::set_analysis(
            &mut game,
            cur,
            testkit::root_info(2.0, 0.4, 100),
            vec![
                testkit::move_info("D4", 0, 1.0, 0.42, 80, 0.5, None), // sign*1.0 = -1.0
                testkit::move_info("Q16", 1, -3.0, 0.38, 20, 0.3, None), // sign*-3 = 3.0
            ],
        );
        let settings = json!({"target_score": 2.5});
        let mut rng = seeded();
        let d = JigoStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .expect("ready");
        assert_eq!(d.mv.to_gtp(), "Q16");
    }

    #[test]
    fn scoreloss_is_deterministic_per_seed() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(0.0, 0.5, 100),
            vec![
                testkit::move_info("D4", 0, 0.0, 0.5, 80, 0.5, None),
                testkit::move_info("E5", 1, -1.5, 0.48, 10, 0.3, None),
                testkit::move_info("Q16", 2, -5.0, 0.4, 5, 0.2, None),
            ],
        );
        let settings = json!({"strength": 0.2});
        let mut rng1 = seeded();
        let d1 = ScoreLossStrategy
            .plan(&ctx(&game, &settings), &mut rng1)
            .unwrap()
            .ready()
            .unwrap();
        let mut rng2 = seeded();
        let d2 = ScoreLossStrategy
            .plan(&ctx(&game, &settings), &mut rng2)
            .unwrap()
            .ready()
            .unwrap();
        assert_eq!(d1.mv, d2.mv);
        assert!(["D4", "E5", "Q16"].contains(&d1.mv.to_gtp().as_str()));
        assert!(d1.thoughts.contains("based on score weights"));
    }

    #[test]
    fn scoreloss_top_pass_returns_pass() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(0.0, 0.5, 100),
            vec![
                testkit::move_info("pass", 0, 0.0, 0.5, 80, 0.6, None),
                testkit::move_info("E5", 1, -1.0, 0.48, 10, 0.3, None),
            ],
        );
        let settings = json!({});
        let mut rng = seeded();
        let d = ScoreLossStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert!(d.mv.is_pass());
        assert!(d.thoughts.contains("passing regardless of strategy"));
    }

    #[test]
    fn scoreloss_no_candidates_passes() {
        let game = testkit::game(9);
        let settings = json!({});
        let mut rng = seeded();
        let d = ScoreLossStrategy
            .select_from_analysis(&ctx(&game, &settings), &AnalysisData::default(), &mut rng)
            .unwrap();
        assert!(d.mv.is_pass());
    }

    #[test]
    fn scoreloss_estimate_rank_uses_calibrated_table() {
        let settings = json!({"strength": 0.2});
        let rank = ScoreLossStrategy.estimate_rank(&settings).unwrap();
        // elo 1035 sits between kyu 2 (1006.83) and kyu 1 (1071.11)
        let expected = 1.0 - interp1d(CALIBRATED_RANK_ELO, 1035.0);
        assert!((rank - expected).abs() < 1e-12);
    }
}
