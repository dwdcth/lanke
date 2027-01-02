//! Human-like SL AI strategies.
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! Human-style AI strategies:
//! `HumanStyleStrategy` registered for both `ai:human` and `ai:pro`.
//!
//! The extra query requests `humanSLProfile` (+ `ignorePreRootHistory: false`)
//! with `maxVisits: 1` — only the human SL policy is needed for sampling.
//! kata_rs deviation from upstream (which runs default visits): capping visits
//! at 1 avoids burning a full search for a policy-only decision.

use kata_core::Move;
use kata_core::analysis::AnalysisData;
use rand::RngCore;
use serde_json::Value;

use crate::error::AiError;
use crate::sampling::{pct, weighted_selection_without_replacement};
use crate::strategy::{
    AiMoveDecision, AiMovePlan, AiStrategy, StrategyCategory, StrategyContext, StrategyMetadata,
};

use super::{bool_param, extra_query_opts, int_param, rank_choice, s_bool, s_f64};

pub struct HumanStyleStrategy {
    /// `"ai:human"` or `"ai:pro"` — the same upstream class serves both.
    pub key: &'static str,
}

impl HumanStyleStrategy {
    pub const fn human() -> Self {
        Self { key: "ai:human" }
    }

    pub const fn pro() -> Self {
        Self { key: "ai:pro" }
    }
}

/// Build the `humanSLProfile` string from settings (ai.py:1574-1586).
fn human_profile(key: &str, settings: &Value) -> String {
    if key == "ai:human" {
        if let Some(explicit) = settings
            .get("human_sl_profile")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            return explicit.to_string();
        }
        let human_kyu_rank = s_f64(settings, "human_kyu_rank", 8.0).round() as i32;
        let human_style = if s_bool(settings, "modern_style", false) {
            "rank"
        } else {
            "preaz"
        };
        let rank_text = if human_kyu_rank <= 0 {
            format!("{}d", 1 - human_kyu_rank)
        } else {
            format!("{human_kyu_rank}k")
        };
        format!("{human_style}_{rank_text}")
    } else {
        let pro_year = s_f64(settings, "pro_year", 1914.0).round() as i32;
        format!("proyear_{pro_year}")
    }
}

fn human_decision(
    ctx: &StrategyContext<'_>,
    analysis: &AnalysisData,
    rng: &mut dyn RngCore,
) -> Result<AiMoveDecision, AiError> {
    let Some(human_policy) = analysis.human_policy.as_ref() else {
        return Err(AiError::HumanPolicyUnavailable);
    };
    if human_policy.is_empty() {
        return Err(AiError::HumanPolicyUnavailable);
    }
    let size = ctx.game.tree.board_size;
    let next = ctx.game.tree.next_player(ctx.node_id);
    let mut moves: Vec<(Move, f32)> = Vec::new();
    for x in 0..size.x {
        for y in 0..size.y {
            let idx = (size.y - 1 - y) as usize * size.x as usize + x as usize;
            if let Some(&p) = human_policy.get(idx)
                && p > 0.0
            {
                moves.push((Move::play(next, x, y), p));
            }
        }
    }
    if human_policy.len() > size.len() && human_policy[human_policy.len() - 1] > 0.0 {
        moves.push((Move::pass(next), human_policy[human_policy.len() - 1]));
    }
    if moves.is_empty() {
        return Err(AiError::HumanPolicyUnavailable);
    }
    let mut top_moves = moves.clone();
    top_moves.sort_by(|a, b| b.1.total_cmp(&a.1));
    let top_n = top_moves.len().min(5);
    let top_moves_str = (0..top_n)
        .map(|i| {
            format!(
                "#{}: {} - {}",
                i + 1,
                top_moves[i].0.to_gtp(),
                pct(top_moves[i].1 as f64, 1)
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let picked = weighted_selection_without_replacement(&moves, 1, |m| m.1 as f64, rng);
    let (mv, prob) = picked[0];
    let selected_rank = top_moves
        .iter()
        .position(|(m, _)| *m == mv)
        .map(|ix| (ix + 1).to_string())
        .unwrap_or_else(|| "ERROR: move not found in ranking".to_string());
    let thoughts = format!(
        "\n{top_moves_str}\n\nPlayed move {} ({}) as the #{selected_rank} top move.",
        mv.to_gtp(),
        pct(prob as f64, 1)
    );
    Ok(AiMoveDecision { mv, thoughts })
}

impl AiStrategy for HumanStyleStrategy {
    fn metadata(&self) -> StrategyMetadata {
        let params = if self.key == "ai:human" {
            vec![
                super::choice_param(
                    "human_kyu_rank",
                    rank_choice(20, 9),
                    serde_json::json!(8),
                    false,
                ),
                bool_param("modern_style", false, false),
            ]
        } else {
            vec![int_param("pro_year", 1914, 1800, 2023, 1, false)]
        };
        StrategyMetadata {
            key: self.key,
            category: StrategyCategory::Human,
            needs_extra_query: true,
            uses_human_model: true,
            params,
        }
    }

    fn estimate_rank(&self, settings: &Value) -> Option<f64> {
        if self.key == "ai:human" {
            let kyu = s_f64(settings, "human_kyu_rank", 8.0);
            Some(1.0 - kyu)
        } else {
            Some(9.0) // upstream ai_rank_estimation groups AI_PRO with AI_DEFAULT
        }
    }

    fn plan(
        &self,
        ctx: &StrategyContext<'_>,
        _rng: &mut dyn RngCore,
    ) -> Result<AiMovePlan, AiError> {
        let profile = human_profile(self.key, ctx.settings);
        let mut opts = extra_query_opts(vec![
            ("humanSLProfile".into(), serde_json::json!(profile)),
            ("ignorePreRootHistory".into(), serde_json::json!(false)),
        ]);
        opts.visits = Some(1); // human policy only needs a single visit
        opts.include_policy = true;
        Ok(AiMovePlan::NeedQuery {
            opts,
            strategy_key: self.key,
        })
    }

    fn select_from_analysis(
        &self,
        ctx: &StrategyContext<'_>,
        analysis: &AnalysisData,
        rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, AiError> {
        human_decision(ctx, analysis, rng)
    }
}

#[cfg(test)]
mod tests {
    use super::super::testkit;
    use super::*;
    use kata_core::{BoardSize, Game};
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

    #[test]
    fn profile_strings_match_upstream() {
        assert_eq!(
            human_profile(
                "ai:human",
                &json!({"human_kyu_rank": 8, "modern_style": false})
            ),
            "preaz_8k"
        );
        assert_eq!(
            human_profile(
                "ai:human",
                &json!({"human_kyu_rank": 8, "modern_style": true})
            ),
            "rank_8k"
        );
        assert_eq!(
            human_profile("ai:human", &json!({"human_kyu_rank": 0.0})),
            "preaz_1d"
        );
        assert_eq!(
            human_profile(
                "ai:human",
                &json!({"human_kyu_rank": -3.0, "modern_style": true})
            ),
            "rank_4d"
        );
        assert_eq!(human_profile("ai:human", &json!({})), "preaz_8k");
        assert_eq!(
            human_profile("ai:pro", &json!({"pro_year": 1914})),
            "proyear_1914"
        );
        assert_eq!(human_profile("ai:pro", &json!({})), "proyear_1914");
    }

    #[test]
    fn human_plan_requests_profile_with_single_visit() {
        let game = testkit::game(9);
        let settings = json!({"human_kyu_rank": 5, "modern_style": true});
        let mut rng = StdRng::seed_from_u64(2);
        match HumanStyleStrategy::human()
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
        {
            AiMovePlan::NeedQuery { opts, strategy_key } => {
                assert_eq!(strategy_key, "ai:human");
                assert_eq!(
                    opts.extra_settings["humanSLProfile"],
                    serde_json::json!("rank_5k")
                );
                assert_eq!(
                    opts.extra_settings["ignorePreRootHistory"],
                    serde_json::json!(false)
                );
                assert_eq!(opts.visits, Some(1));
                assert!(opts.include_policy);
                assert_eq!(opts.priority, kata_core::PRIORITY_EXTRA_AI_QUERY);
            }
            AiMovePlan::Ready(_) => panic!("human needs a query"),
        }
    }

    #[test]
    fn pro_plan_requests_proyear_profile() {
        let game = testkit::game(9);
        let settings = json!({"pro_year": 2000});
        let mut rng = StdRng::seed_from_u64(2);
        match HumanStyleStrategy::pro()
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
        {
            AiMovePlan::NeedQuery { opts, strategy_key } => {
                assert_eq!(strategy_key, "ai:pro");
                assert_eq!(
                    opts.extra_settings["humanSLProfile"],
                    serde_json::json!("proyear_2000")
                );
            }
            AiMovePlan::Ready(_) => panic!(),
        }
    }

    #[test]
    fn missing_human_policy_errors_cleanly() {
        let game = testkit::game(9);
        let settings = json!({});
        let mut rng = StdRng::seed_from_u64(2);
        assert!(matches!(
            HumanStyleStrategy::human().select_from_analysis(
                &ctx(&game, &settings),
                &AnalysisData::default(),
                &mut rng
            ),
            Err(AiError::HumanPolicyUnavailable)
        ));
        let empty = AnalysisData {
            human_policy: Some(Vec::new()),
            ..AnalysisData::default()
        };
        assert!(matches!(
            HumanStyleStrategy::human().select_from_analysis(
                &ctx(&game, &settings),
                &empty,
                &mut rng
            ),
            Err(AiError::HumanPolicyUnavailable)
        ));
    }

    fn human_policy9(entries: &[(usize, f32)]) -> Vec<f32> {
        let mut p = vec![0.0f32; 82];
        for &(ix, v) in entries {
            p[ix] = v;
        }
        p
    }

    #[test]
    fn samples_deterministically_from_human_policy() {
        let game = testkit::game(9);
        let settings = json!({});
        // flat positions: (4,4) -> idx (9-1-4)*9+4 = 40 ; (2,2) -> 56 ; (6,6) -> 8
        let analysis = AnalysisData {
            human_policy: Some(human_policy9(&[(40, 0.5), (56, 0.3), (8, 0.2)])),
            ..AnalysisData::default()
        };
        let mut rng1 = StdRng::seed_from_u64(21);
        let d1 = HumanStyleStrategy::human()
            .select_from_analysis(&ctx(&game, &settings), &analysis, &mut rng1)
            .unwrap();
        let mut rng2 = StdRng::seed_from_u64(21);
        let d2 = HumanStyleStrategy::human()
            .select_from_analysis(&ctx(&game, &settings), &analysis, &mut rng2)
            .unwrap();
        assert_eq!(d1.mv, d2.mv);
        assert!(["E5", "C3", "J9"].contains(&d1.mv.to_gtp().as_str()));
        assert!(d1.thoughts.contains("#1: E5 - 50.0%"));
        assert!(d1.thoughts.contains("Played move"));
        assert!(d1.thoughts.contains("#3 top move"));
    }

    #[test]
    fn pass_is_playable_when_it_has_mass() {
        let game = testkit::game(9);
        let settings = json!({});
        let mut analysis = AnalysisData::default();
        let mut p = human_policy9(&[]);
        p[81] = 1.0; // all probability on pass
        analysis.human_policy = Some(p);
        let mut rng = StdRng::seed_from_u64(21);
        let d = HumanStyleStrategy::pro()
            .select_from_analysis(&ctx(&game, &settings), &analysis, &mut rng)
            .unwrap();
        assert!(d.mv.is_pass());
        assert!(d.thoughts.contains("#1: pass - 100.0%"));
    }

    #[test]
    fn all_zero_policy_errors() {
        let game = testkit::game(9);
        let settings = json!({});
        let analysis = AnalysisData {
            human_policy: Some(vec![0.0f32; 82]),
            ..AnalysisData::default()
        };
        let mut rng = StdRng::seed_from_u64(21);
        assert!(matches!(
            HumanStyleStrategy::human().select_from_analysis(
                &ctx(&game, &settings),
                &analysis,
                &mut rng
            ),
            Err(AiError::HumanPolicyUnavailable)
        ));
    }

    #[test]
    fn estimate_ranks() {
        assert_eq!(
            HumanStyleStrategy::human().estimate_rank(&json!({"human_kyu_rank": 8.0})),
            Some(-7.0)
        );
        assert_eq!(
            HumanStyleStrategy::human().estimate_rank(&json!({"human_kyu_rank": 0.0})),
            Some(1.0)
        );
        assert_eq!(
            HumanStyleStrategy::pro().estimate_rank(&json!({})),
            Some(9.0)
        );
    }

    #[test]
    fn policy_layout_is_top_row_first() {
        // KataGo human policy length for 19x19 incl. the pass slot
        assert_eq!(BoardSize::square(19).len() + 1, 362);
        assert_eq!(BoardSize::square(9).len() + 1, 82);
    }

    #[test]
    fn metadata_keys_and_categories() {
        let human = HumanStyleStrategy::human().metadata();
        assert_eq!(human.key, "ai:human");
        assert_eq!(human.category, StrategyCategory::Human);
        assert!(human.needs_extra_query);
        assert!(human.uses_human_model);
        assert_eq!(human.params.len(), 2);
        let pro = HumanStyleStrategy::pro().metadata();
        assert_eq!(pro.key, "ai:pro");
        assert_eq!(pro.params.len(), 1);
    }
}

#[cfg(test)]
mod size19_tests {
    use super::super::testkit;
    use super::*;
    use crate::strategy::AiStrategy;
    use kata_core::Game;
    use rand::SeedableRng;
    use rand::rngs::StdRng;
    use serde_json::json;

    fn ctx<'a>(game: &'a Game, settings: &'a serde_json::Value) -> StrategyContext<'a> {
        StrategyContext {
            game,
            node_id: game.current,
            settings,
        }
    }

    fn human_policy19(hit: &[(usize, f32)]) -> Vec<f32> {
        let mut policy = vec![0.0f32; 19 * 19 + 1];
        for &(ix, p) in hit {
            policy[ix] = p;
        }
        policy
    }

    #[test]
    fn human_indexing_covers_all_361_intersections_19x19() {
        // flat index of A1 (x=0,y=0, bottom-left): row 18 from the top
        let a1 = 18 * 19;
        // T19 (x=18,y=18): row 0 from the top, column 18
        let t19 = 18;
        let game = testkit::game(19);
        let analysis = AnalysisData {
            human_policy: Some(human_policy19(&[(a1, 0.6), (t19, 0.4)])),
            ..AnalysisData::default()
        };
        let settings = json!({});
        for (key, strategy) in [
            ("ai:human", HumanStyleStrategy::human()),
            ("ai:pro", HumanStyleStrategy::pro()),
        ] {
            let mut rng = StdRng::seed_from_u64(7);
            let d = strategy
                .select_from_analysis(&ctx(&game, &settings), &analysis, &mut rng)
                .unwrap_or_else(|e| panic!("{key}: {e}"));
            assert!(
                ["A1", "T19"].contains(&d.mv.to_gtp().as_str()),
                "{key}: got {}",
                d.mv.to_gtp()
            );
        }
    }

    #[test]
    fn human_every_intersection_reachable_no_panic() {
        // one stone at a time across the full flat array: must never panic
        for ix in 0..361 {
            let game = testkit::game(19);
            let analysis = AnalysisData {
                human_policy: Some(human_policy19(&[(ix, 1.0)])),
                ..AnalysisData::default()
            };
            let settings = json!({});
            let mut rng = StdRng::seed_from_u64(ix as u64);
            let d = HumanStyleStrategy::human()
                .select_from_analysis(&ctx(&game, &settings), &analysis, &mut rng)
                .expect("single-hit policy always yields a move");
            let (x, y) = (d.mv.coords.unwrap().x, d.mv.coords.unwrap().y);
            // flat top-first layout: ix = (18 - y) * 19 + x
            assert_eq!(ix, (18 - y as usize) * 19 + x as usize);
        }
    }
}
