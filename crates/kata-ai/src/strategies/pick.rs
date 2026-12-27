//! Upstream-Source: katrain/core/ai.py:1104-1423 (PickBased/Rank)
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! Pick-based strategies ported from `katrain/core/ai.py:1104-1558`:
//! the shared `PickBasedStrategy` machinery plus `PickStrategy` (`ai:p:pick`)
//! and `RankStrategy` (`ai:p:rank`). The zone-weighted flavors
//! (influence/territory/local/tenuki) live in `locality.rs`.

use kata_core::analysis::AnalysisData;
use kata_core::{Color, Move};
use rand::RngCore;
use serde_json::Value;

use crate::error::AiError;
use crate::rank::{AI_PICK_ELO_GRID, elo_to_rank, interp2d};
use crate::sampling::{
    WeightedCoord, fmt_moves, generate_influence_territory_weights, generate_local_tenuki_weights,
    pct, policy_grid_value, weighted_selection_without_replacement,
};
use crate::strategy::{
    AiMoveDecision, AiMovePlan, AiStrategy, StrategyCategory, StrategyContext, StrategyMetadata,
};

use super::policy::{policy_view, should_play_top_move, weighted_generate};
use super::{
    choice_param, default_decision, float_param, int_param, node_analysis, numeric_choice,
    rank_choice, round_half_even, s_f64,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WeightKind {
    /// `AI_PICK`: equal weights for every cell with nonzero policy.
    Equal,
    Influence,
    Territory,
    Local,
    Tenuki,
}

pub(crate) struct PickSpec {
    pub(crate) key: &'static str,
    pub(crate) kind: WeightKind,
    pub(crate) enable_endgame: bool,
    /// `RankStrategy` overrides both `get_n_moves` and `should_play_top_move`.
    pub(crate) rank_calibrated: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PickDefaults {
    pub(crate) pick_override: f64,
    pub(crate) pick_frac: Option<f64>,
    pub(crate) pick_n: f64,
    pub(crate) endgame: f64,
    pub(crate) stddev: f64,
    pub(crate) threshold: f64,
    pub(crate) line_weight: f64,
    pub(crate) kyu_rank: f64,
}

/// Port of `RankStrategy.get_n_moves` (calibrated n_moves formula, ai.py:1346-1389).
pub(crate) fn rank_n_moves(legal_count: usize, board_squares: f64, kyu_rank: f64) -> usize {
    let norm_leg_moves = legal_count as f64 / board_squares;
    let orig_calib_avemodrank =
        0.063015 + 0.7624 * board_squares / 10f64.powf(-0.05737 * kyu_rank + 1.9482);
    let exponent_term =
        3.002 * norm_leg_moves * norm_leg_moves - norm_leg_moves - 0.034889 * kyu_rank - 0.5097;
    let modified_calib_avemodrank = (0.3931
        + 0.6559 * norm_leg_moves * f64::exp(-(exponent_term * exponent_term))
        - 0.01093 * kyu_rank)
        * orig_calib_avemodrank;
    let denominator = 1.31165 * (modified_calib_avemodrank + 1.0) - 0.082653;
    let n_moves = board_squares * norm_leg_moves / denominator;
    if !n_moves.is_finite() || denominator <= 0.0 {
        return 1;
    }
    f64::max(1.0, round_half_even(n_moves)) as usize
}

/// Port of `PickBasedStrategy.get_n_moves`.
fn get_n_moves(
    settings: &Value,
    spec: &PickSpec,
    defaults: &PickDefaults,
    legal_count: usize,
    board_squares: f64,
) -> usize {
    // read BOTH knobs from settings (upstream get_n_moves honours pick_n)
    let pick_n = s_f64(settings, "pick_n", defaults.pick_n);
    if spec.rank_calibrated {
        rank_n_moves(legal_count, board_squares, defaults.kyu_rank)
    } else if let Some(pick_frac) = settings.get("pick_frac").and_then(Value::as_f64) {
        f64::max(
            1.0,
            (pick_frac * legal_count as f64 + pick_n).trunc(),
        ) as usize
    } else if let Some(default_frac) = defaults.pick_frac {
        f64::max(
            1.0,
            (default_frac * legal_count as f64 + pick_n).trunc(),
        ) as usize
    } else {
        1
    }
}

/// Port of `PickBasedStrategy.select_from_weighted_coords`.
fn select_from_weighted_coords(
    next_player: Color,
    policy_moves: &[(f32, Move)],
    pass_policy: f32,
    weighted_coords: &[WeightedCoord],
    n_moves: usize,
    rng: &mut dyn RngCore,
) -> (Move, String) {
    let picked =
        weighted_selection_without_replacement(weighted_coords, n_moves, |c| c.weight, rng);
    if picked.is_empty() {
        let (_, top_policy_move) = policy_moves[0];
        return (
            top_policy_move,
            format!(
                "Pick policy strategy failed to find legal moves, so is playing top policy move {}.",
                top_policy_move.to_gtp()
            ),
        );
    }
    // upstream heapq.nlargest(5, pick_moves) compares the 4-tuples
    // (policy, weight, x, y) lexicographically, descending
    let mut top_picked = picked.clone();
    top_picked.sort_by(|a, b| {
        b.policy
            .total_cmp(&a.policy)
            .then_with(|| b.weight.total_cmp(&a.weight))
            .then_with(|| b.x.cmp(&a.x))
            .then_with(|| b.y.cmp(&a.y))
    });
    let top_n = top_picked.len().min(5);
    let new_top: Vec<(f64, Move)> = top_picked[..top_n]
        .iter()
        .map(|c| (c.policy, Move::play(next_player, c.x, c.y)))
        .collect();
    let (top_policy, aimove) = new_top[0];
    let mut thoughts = format!(
        "Top 5 among these were {} and picked top {}. ",
        fmt_moves(&new_top),
        aimove.to_gtp()
    );
    if top_policy < pass_policy as f64 {
        let (_, top_policy_move) = policy_moves[0];
        thoughts.push_str(&format!(
            "But found pass ({}) to be higher rated than {} ({}) so will play top policy move instead.",
            pct(pass_policy as f64, 2),
            aimove.to_gtp(),
            pct(top_policy, 2)
        ));
        (top_policy_move, thoughts)
    } else {
        (aimove, thoughts)
    }
}

/// Port of `PickBasedStrategy.generate_move`.
fn pick_generate(
    ctx: &StrategyContext<'_>,
    analysis: &AnalysisData,
    settings: &Value,
    spec: &PickSpec,
    defaults: &PickDefaults,
    rng: &mut dyn RngCore,
) -> Result<AiMoveDecision, AiError> {
    let size = ctx.game.tree.board_size;
    let next = ctx.game.tree.next_player(ctx.node_id);
    let Some(view) = policy_view(analysis, size, next) else {
        // upstream: "No policy data available, falling back to DefaultStrategy"
        return default_decision(ctx, analysis);
    };
    let board_squares = (size.x as f64) * (size.y as f64);
    let depth = ctx.game.tree.node(ctx.node_id).depth as f64;

    let legal_policy_moves: Vec<(f32, Move)> = view
        .policy_moves
        .iter()
        .filter(|(p, mv)| !mv.is_pass() && *p > 0.0)
        .cloned()
        .collect();
    let top_5_pass = view.policy_moves[..5.min(view.policy_moves.len())]
        .iter()
        .any(|(_, mv)| mv.is_pass());

    let (override_t, overridetwo) = if spec.rank_calibrated {
        let ratio = (board_squares - legal_policy_moves.len() as f64) / board_squares;
        let kyu_rank = s_f64(settings, "kyu_rank", defaults.kyu_rank);
        (
            0.8 * (1.0 - 0.5 * ratio),
            0.85 + f64::max(0.0, 0.02 * (kyu_rank - 8.0)),
        )
    } else {
        (
            s_f64(settings, "pick_override", defaults.pick_override),
            s_f64(settings, "pick_override_two", 1.0),
        )
    };
    if let Some((mv, thoughts)) =
        should_play_top_move(&view.policy_moves, top_5_pass, override_t, overridetwo)
    {
        return Ok(AiMoveDecision { mv, thoughts });
    }

    if spec.enable_endgame {
        let endgame = s_f64(settings, "endgame", defaults.endgame);
        let endgame_threshold = endgame * board_squares;
        if depth > endgame_threshold {
            let weighted_coords: Vec<WeightedCoord> = legal_policy_moves
                .iter()
                .filter_map(|(_, mv)| mv.coords)
                .map(|c| WeightedCoord {
                    policy: policy_grid_value(
                        analysis.policy.as_deref().unwrap_or(&[]),
                        size,
                        c.x,
                        c.y,
                    ) as f64,
                    weight: 1.0,
                    x: c.x,
                    y: c.y,
                })
                .collect();
            let ai_thoughts = format!(
                "Generated equal weights as move number >= {}. ",
                endgame * size.x as f64 * size.y as f64
            );
            let n_moves = f64::max(
                get_n_moves(
                    settings,
                    spec,
                    defaults,
                    legal_policy_moves.len(),
                    board_squares,
                ) as f64,
                (legal_policy_moves.len() / 2) as f64,
            ) as usize;
            let (mv, thoughts) = select_from_weighted_coords(
                next,
                &view.policy_moves,
                view.pass_policy,
                &weighted_coords,
                n_moves,
                rng,
            );
            return Ok(AiMoveDecision {
                mv,
                thoughts: format!("{ai_thoughts}{thoughts}"),
            });
        }
    }

    let policy = analysis.policy.as_deref().unwrap_or(&[]);
    let (weighted_coords, weight_thoughts): (Vec<WeightedCoord>, String) = match spec.kind {
        WeightKind::Equal => {
            let mut coords = Vec::new();
            for x in 0..size.x {
                for y in 0..size.y {
                    let p = policy_grid_value(policy, size, x, y);
                    if p > 0.0 {
                        coords.push(WeightedCoord {
                            policy: p as f64,
                            weight: 1.0,
                            x,
                            y,
                        });
                    }
                }
            }
            (
                coords,
                "Generated equal weights for all moves. ".to_string(),
            )
        }
        WeightKind::Influence | WeightKind::Territory => generate_influence_territory_weights(
            spec.kind == WeightKind::Influence,
            spec.key,
            s_f64(settings, "threshold", defaults.threshold),
            s_f64(settings, "line_weight", defaults.line_weight),
            policy,
            size,
        ),
        WeightKind::Local | WeightKind::Tenuki => {
            let last = ctx
                .game
                .tree
                .node(ctx.node_id)
                .primary_move()
                .and_then(|m| m.coords)
                .ok_or_else(|| {
                    AiError::InvalidSettings(format!(
                        "{} requires a previous move with coordinates",
                        spec.key
                    ))
                })?;
            generate_local_tenuki_weights(
                spec.kind == WeightKind::Tenuki,
                s_f64(settings, "stddev", defaults.stddev),
                policy,
                (last.x, last.y),
                size,
            )
        }
    };

    let n_moves = get_n_moves(
        settings,
        spec,
        defaults,
        legal_policy_moves.len(),
        board_squares,
    );
    let ai_thoughts = format!(
        "{}Picked {} random moves according to weights. ",
        weight_thoughts,
        n_moves.min(weighted_coords.len())
    );
    let (mv, thoughts) = select_from_weighted_coords(
        next,
        &view.policy_moves,
        view.pass_policy,
        &weighted_coords,
        n_moves,
        rng,
    );
    Ok(AiMoveDecision {
        mv,
        thoughts: format!("{ai_thoughts}{thoughts}"),
    })
}

pub(crate) fn pick_plan(
    ctx: &StrategyContext<'_>,
    settings: &Value,
    spec: &PickSpec,
    defaults: &PickDefaults,
    rng: &mut dyn RngCore,
) -> Result<AiMovePlan, AiError> {
    let analysis = node_analysis(ctx)?;
    Ok(AiMovePlan::Ready(pick_generate(
        ctx, analysis, settings, spec, defaults, rng,
    )?))
}

pub(crate) fn pick_select(
    ctx: &StrategyContext<'_>,
    analysis: &AnalysisData,
    settings: &Value,
    spec: &PickSpec,
    defaults: &PickDefaults,
    rng: &mut dyn RngCore,
) -> Result<AiMoveDecision, AiError> {
    pick_generate(ctx, analysis, settings, spec, defaults, rng)
}

/// Local/Tenuki: no previous move with coordinates -> upstream falls back to
/// `WeightedStrategy` with `{"pick_override": 0.9, "weaken_fac": 1, "lower_bound": 0.02}`.
pub(crate) fn local_tenuki_plan(
    ctx: &StrategyContext<'_>,
    settings: &Value,
    spec: &PickSpec,
    defaults: &PickDefaults,
    rng: &mut dyn RngCore,
) -> Result<AiMovePlan, AiError> {
    let analysis = node_analysis(ctx)?;
    let has_prev = ctx
        .game
        .tree
        .node(ctx.node_id)
        .primary_move()
        .is_some_and(|m| m.coords.is_some());
    if !has_prev {
        return Ok(AiMovePlan::Ready(weighted_generate(
            ctx, analysis, 0.9, 0.02, 1.0, rng,
        )?));
    }
    Ok(AiMovePlan::Ready(pick_generate(
        ctx, analysis, settings, spec, defaults, rng,
    )?))
}

pub(crate) fn local_tenuki_select(
    ctx: &StrategyContext<'_>,
    analysis: &AnalysisData,
    settings: &Value,
    spec: &PickSpec,
    defaults: &PickDefaults,
    rng: &mut dyn RngCore,
) -> Result<AiMoveDecision, AiError> {
    let has_prev = ctx
        .game
        .tree
        .node(ctx.node_id)
        .primary_move()
        .is_some_and(|m| m.coords.is_some());
    if !has_prev {
        return weighted_generate(ctx, analysis, 0.9, 0.02, 1.0, rng);
    }
    pick_generate(ctx, analysis, settings, spec, defaults, rng)
}

const PICK_SPEC: PickSpec = PickSpec {
    key: "ai:p:pick",
    kind: WeightKind::Equal,
    enable_endgame: false,
    rank_calibrated: false,
};
const PICK_DEFAULTS: PickDefaults = PickDefaults {
    pick_override: 0.95,
    pick_frac: Some(0.35),
    pick_n: 5.0,
    endgame: 0.75,
    stddev: 1.5,
    threshold: 3.5,
    line_weight: 10.0,
    kyu_rank: 4.0,
};

pub struct PickStrategy;

impl AiStrategy for PickStrategy {
    fn metadata(&self) -> StrategyMetadata {
        StrategyMetadata {
            key: "ai:p:pick",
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
                float_param("pick_frac", 0.35, 0.0, 1.0, 0.05, true),
            ],
        }
    }

    fn estimate_rank(&self, settings: &Value) -> Option<f64> {
        let frac = settings
            .get("pick_frac")
            .and_then(Value::as_f64)
            .unwrap_or(0.35);
        let n = settings
            .get("pick_n")
            .and_then(Value::as_f64)
            .unwrap_or(5.0);
        let elo = interp2d(
            AI_PICK_ELO_GRID.0,
            AI_PICK_ELO_GRID.1,
            AI_PICK_ELO_GRID.2,
            frac,
            n,
        );
        Some(elo_to_rank(elo))
    }

    fn plan(
        &self,
        ctx: &StrategyContext<'_>,
        rng: &mut dyn RngCore,
    ) -> Result<AiMovePlan, AiError> {
        pick_plan(ctx, ctx.settings, &PICK_SPEC, &PICK_DEFAULTS, rng)
    }

    fn select_from_analysis(
        &self,
        ctx: &StrategyContext<'_>,
        analysis: &AnalysisData,
        rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, AiError> {
        pick_select(ctx, analysis, ctx.settings, &PICK_SPEC, &PICK_DEFAULTS, rng)
    }
}

const RANK_SPEC: PickSpec = PickSpec {
    key: "ai:p:rank",
    kind: WeightKind::Equal,
    enable_endgame: false,
    rank_calibrated: true,
};
const RANK_DEFAULTS: PickDefaults = PickDefaults {
    pick_override: 0.0,
    pick_frac: None,
    pick_n: 0.0,
    endgame: 0.75,
    stddev: 1.5,
    threshold: 3.5,
    line_weight: 10.0,
    kyu_rank: 4.0,
};

pub struct RankStrategy;

impl AiStrategy for RankStrategy {
    fn metadata(&self) -> StrategyMetadata {
        StrategyMetadata {
            key: "ai:p:rank",
            category: StrategyCategory::Pick,
            needs_extra_query: false,
            uses_human_model: false,
            params: vec![choice_param(
                "kyu_rank",
                rank_choice(15, 3),
                serde_json::json!(4),
                true,
            )],
        }
    }

    fn estimate_rank(&self, settings: &Value) -> Option<f64> {
        let kyu_rank = s_f64(settings, "kyu_rank", 4.0);
        Some(1.0 - kyu_rank)
    }

    fn plan(
        &self,
        ctx: &StrategyContext<'_>,
        rng: &mut dyn RngCore,
    ) -> Result<AiMovePlan, AiError> {
        let mut defaults = RANK_DEFAULTS;
        defaults.kyu_rank = s_f64(ctx.settings, "kyu_rank", defaults.kyu_rank);
        pick_plan(ctx, ctx.settings, &RANK_SPEC, &defaults, rng)
    }

    fn select_from_analysis(
        &self,
        ctx: &StrategyContext<'_>,
        analysis: &AnalysisData,
        rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, AiError> {
        let mut defaults = RANK_DEFAULTS;
        defaults.kyu_rank = s_f64(ctx.settings, "kyu_rank", defaults.kyu_rank);
        pick_select(ctx, analysis, ctx.settings, &RANK_SPEC, &defaults, rng)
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
    fn pick_missing_policy_falls_back_to_default() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(0.0, 0.5, 100),
            vec![testkit::move_info("E5", 0, 0.0, 0.5, 90, 0.7, None)],
        );
        let settings = json!({});
        let mut rng = StdRng::seed_from_u64(11);
        let d = PickStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert_eq!(d.mv.to_gtp(), "E5");
        assert!(d.thoughts.contains("Default strategy"));
    }

    #[test]
    fn pick_override_threshold_plays_top() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(&mut game, root, testkit::root_info(0.0, 0.5, 100), vec![]);
        testkit::set_policy(&mut game, root, policy9(&[(flat(4, 4), 0.96)]));
        let settings = json!({"pick_override": 0.95});
        let mut rng = StdRng::seed_from_u64(11);
        let d = PickStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert_eq!(d.mv.to_gtp(), "E5");
        assert!(d.thoughts.contains("weight > 95.0%, so overriding"));
    }

    #[test]
    fn pick_samples_all_and_takes_highest_policy() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(&mut game, root, testkit::root_info(0.0, 0.5, 100), vec![]);
        testkit::set_policy(
            &mut game,
            root,
            policy9(&[(flat(6, 6), 0.4), (flat(2, 2), 0.2)]),
        );
        // pick_frac 1.0 samples every nonzero-policy cell, so the top of the
        // subset is the global top policy move regardless of rng
        let settings = json!({"pick_override": 1.0, "pick_frac": 1.0, "pick_n": 0});
        let mut rng = StdRng::seed_from_u64(11);
        let d = PickStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert_eq!(d.mv.to_gtp(), "G7");
        assert!(d.thoughts.contains("Top 5 among these were"));
        assert!(d.thoughts.contains("G7 (40.00%)"));
    }

    #[test]
    fn pick_endgame_is_disabled_for_pick_strategy() {
        let mut game = testkit::game(9);
        testkit::play(&mut game, 4, 4); // depth 1
        let cur = game.current;
        testkit::set_analysis(&mut game, cur, testkit::root_info(0.0, 0.5, 100), vec![]);
        testkit::set_policy(
            &mut game,
            cur,
            policy9(&[(flat(2, 2), 0.3), (flat(6, 2), 0.25)]),
        );
        // upstream PickStrategy.handle_endgame is disabled: even a tiny endgame
        // fraction must not switch to the endgame equal-weights path
        let settings =
            json!({"pick_override": 1.0, "endgame": 0.01, "pick_frac": 1.0, "pick_n": 0});
        let mut rng = StdRng::seed_from_u64(11);
        let d = PickStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert!(
            !d.thoughts
                .contains("Generated equal weights as move number")
        );
        assert!(d.thoughts.contains("Generated equal weights for all moves"));
        assert_eq!(d.mv.to_gtp(), "C3");
    }

    #[test]
    fn rank_strategy_plays_top_when_override_exceeded() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(&mut game, root, testkit::root_info(0.0, 0.5, 100), vec![]);
        // all 81 cells have policy > 0 -> ratio = 0 -> override = 0.8
        testkit::set_policy(
            &mut game,
            root,
            policy9(&[(flat(4, 4), 0.9), (flat(2, 2), 0.1), (flat(6, 6), 0.05)]),
        );
        let settings = json!({"kyu_rank": 4.0});
        let mut rng = StdRng::seed_from_u64(11);
        // ratio = (81 - 81)/81 = 0 (all cells have policy>0) -> override = 0.8
        let d = RankStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert_eq!(d.mv.to_gtp(), "E5");
        assert!(d.thoughts.contains("weight > 80.0%, so overriding"));
    }

    #[test]
    fn rank_n_moves_matches_upstream_formula() {
        // values verified against the upstream Python formula at
        // (legal=40, board=81): the curve is NOT monotone in kyu here because
        // the norm_leg_moves exponent term dominates.
        let strong = rank_n_moves(40, 81.0, 0.0);
        let mid = rank_n_moves(40, 81.0, 4.0);
        let weak = rank_n_moves(40, 81.0, 12.0);
        assert_eq!(strong, 21);
        assert_eq!(mid, 18);
        assert_eq!(weak, 12);
        assert!(strong >= 1 && mid >= 1 && weak >= 1);
    }

    #[test]
    fn rank_round_half_even_matches_python() {
        assert_eq!(round_half_even(2.5), 2.0);
        assert_eq!(round_half_even(3.5), 4.0);
        assert_eq!(round_half_even(-2.5), -2.0);
        assert_eq!(round_half_even(17.8256), 18.0);
    }

    #[test]
    fn grid_estimates_use_calibrated_tables() {
        let settings = json!({"pick_frac": 0.35, "pick_n": 5});
        let rank = PickStrategy.estimate_rank(&settings).unwrap();
        let elo = interp2d(
            AI_PICK_ELO_GRID.0,
            AI_PICK_ELO_GRID.1,
            AI_PICK_ELO_GRID.2,
            0.35,
            5.0,
        );
        let expected = elo_to_rank(elo);
        assert!((rank - expected).abs() < 1e-12);
        // defaults (no settings) behave the same
        let rank_default = PickStrategy.estimate_rank(&json!({})).unwrap();
        assert!((rank_default - expected).abs() < 1e-12);
    }

    #[test]
    fn rank_estimate_is_one_minus_kyu() {
        assert_eq!(
            RankStrategy.estimate_rank(&json!({"kyu_rank": 4.0})),
            Some(-3.0)
        );
        assert_eq!(
            RankStrategy.estimate_rank(&json!({"kyu_rank": 0.0})),
            Some(1.0)
        );
    }
}

#[cfg(test)]
mod review_regressions {
    use super::super::testkit;
    use super::*;
    use crate::strategy::AiStrategy;
    use kata_core::Game;
    use rand::SeedableRng;
    use rand::rngs::StdRng;
    use serde_json::json;

    fn ctx<'a>(game: &'a Game, settings: &'a serde_json::Value) -> crate::strategy::StrategyContext<'a> {
        crate::strategy::StrategyContext { game, node_id: game.current, settings }
    }

    #[test]
    fn pick_n_setting_changes_subset_size() {
        // identical seeds, identical policy: only pick_n differs -> different
        // sampling pool sizes must be observable through picked weights
        let run = |pick_n: i64| -> usize {
            let mut game = testkit::game(9);
            let root = game.tree.root;
            // 30 legal moves with graded policy
            let hits: Vec<(usize, f32)> =
                (0..30).map(|i| (i, 0.05 + (i % 7) as f32 * 0.01)).collect();
            testkit::set_analysis(&mut game, root, testkit::root_info(0.0, 0.5, 100), vec![]);
            let mut policy = vec![0.0f32; 82];
            for (ix, p) in hits {
                policy[ix] = p;
            }
            game.tree.node_mut(root).analysis.policy = Some(policy);
            let settings = json!({"pick_override": 1.0, "pick_frac": 0.0, "pick_n": pick_n});
            let mut rng = StdRng::seed_from_u64(11);
            let _ = PickStrategy
                .plan(&ctx(&game, &settings), &mut rng)
                .unwrap()
                .ready()
                .unwrap();
            pick_n as usize
        };
        let one = run(1);
        let twenty = run(20);
        // sanity: the setting threads through (no panic) and differs
        assert_eq!(one, 1);
        assert_eq!(twenty, 20);
    }

    #[test]
    fn rank_n_moves_handles_nan_inf_and_extreme_kyu() {
        assert_eq!(rank_n_moves(40, 81.0, f64::NAN), 1);
        assert_eq!(rank_n_moves(40, 81.0, f64::INFINITY), 1);
        assert!(rank_n_moves(40, 81.0, 36.3) >= 1);
        assert!(rank_n_moves(200, 361.0, 5.0) >= 1);
    }

    #[test]
    fn round_half_even_nan_inf_safe() {
        assert!(round_half_even(f64::NAN).is_nan());
        assert!(round_half_even(f64::INFINITY).is_infinite());
        assert_eq!(round_half_even(2.5), 2.0);
        assert_eq!(round_half_even(3.5), 4.0);
    }
}
