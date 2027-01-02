//! Ownership-based AI strategies.
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! Ownership-based AI strategies:
//! `OwnershipBaseStrategy` settledness machinery plus `SimpleOwnershipStrategy`
//! (`ai:simple`) and `SettleStonesStrategy` (`ai:settle`).

use kata_core::analysis::AnalysisData;
use kata_core::{BoardSize, Color, Coord, Move};
use rand::RngCore;
use serde_json::Value;
use std::collections::HashSet;

use crate::error::AiError;
use crate::strategy::{
    AiMoveDecision, AiMovePlan, AiStrategy, StrategyCategory, StrategyContext, StrategyMetadata,
};

use super::{float_param, int_param, node_analysis, s_f64, s_usize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettlednessKind {
    /// `ai:simple` — sum of |ownership| over the player's cells.
    TerritorySum,
    /// `ai:settle` — sum of |ownership| under the player's stones on the board.
    StonesOnBoard,
}

/// `OwnershipBaseStrategy.settledness` for `ai:simple`.
fn settledness_territory(ownership: &[f32], player_sign: f64) -> f64 {
    ownership
        .iter()
        .filter(|o| player_sign * **o as f64 > 0.0)
        .map(|o| o.abs() as f64)
        .sum()
}

/// `SettleStonesStrategy.settledness`: sums |ownership| under the player's
/// stones. Upstream reads `ownership_grid[x][y]` — a transposition of the
/// `grid[y][x]` layout; kata_rs exposes `ai:settle` as a first-class bot, so
/// we read the REAL stone cell (strictly better, safe on rectangular boards).
fn settledness_stones(
    ownership: &[f32],
    size: BoardSize,
    stones: &[Move],
    player: Option<Color>,
) -> f64 {
    let Some(player) = player else {
        return 0.0;
    };
    let sx = size.x as usize;
    let sy = size.y as usize;
    let mut total = 0.0;
    for s in stones.iter().filter(|s| s.player == player && !s.is_pass()) {
        let coord = s.coords.expect("non-pass stone");
        if coord.x as usize >= sx || coord.y as usize >= sy {
            continue;
        }
        let val = crate::sampling::policy_grid_value(ownership, size, coord.x, coord.y);
        total += val.abs() as f64;
    }
    total
}

/// `OwnershipBaseStrategy.is_attachment`: orthogonally adjacent to an opponent
/// (last mover) stone while having no own stones within distance 2.
fn is_attachment(
    coord: Coord,
    stones: &HashSet<(i32, i32, Option<Color>)>,
    cn_player: Option<Color>,
    next_player: Color,
) -> bool {
    let (mx, my) = (coord.x as i32, coord.y as i32);
    let mut attach_opponent_stones = 0;
    for dx in [-1i32, 0, 1] {
        for dy in [-1i32, 0, 1] {
            if dx.abs() + dy.abs() != 1 {
                continue;
            }
            if stones.contains(&(mx + dx, my + dy, cn_player)) {
                attach_opponent_stones += 1;
            }
        }
    }
    let mut nearby_own_stones = 0;
    for dx in [-2i32, 0, 1, 2] {
        // upstream iterates dy over [-3, 0, 1, 2]; the -3 can never satisfy
        // |dx|+|dy| <= 2, so we keep the exact same effective offsets
        for dy in [-3i32, 0, 1, 2] {
            if dx.abs() + dy.abs() > 2 {
                continue;
            }
            if stones.contains(&(mx + dx, my + dy, Some(next_player))) {
                nearby_own_stones += 1;
            }
        }
    }
    attach_opponent_stones >= 1 && nearby_own_stones == 0
}

fn chebyshev(a: Coord, b: Coord) -> i32 {
    (a.x as i32 - b.x as i32)
        .abs()
        .max((a.y as i32 - b.y as i32).abs())
}

/// `OwnershipBaseStrategy.is_tenuki` (ai.py:653-664): the candidate is a
/// tenuki only when BOTH recent nodes carry real moves and both sit at
/// Chebyshev distance >= 5. A missing node / pass makes it NOT a tenuki
/// (upstream `not any(not node or not move or is_pass or dist < 5)`).
fn is_tenuki(coord: Coord, recent: [Option<Coord>; 2]) -> bool {
    recent
        .iter()
        .all(|prev| prev.is_some_and(|p| chebyshev(coord, p) >= 5))
}

#[derive(Debug, Clone)]
struct SettledCandidate {
    mv: Move,
    own_settled: f64,
    opp_settled: f64,
    is_attach: bool,
    is_tenuki: bool,
    points_lost: f64,
    visits: u64,
    score: f64,
}

/// Port of `OwnershipBaseStrategy.get_moves_with_settledness`.
fn moves_with_settledness(
    ctx: &StrategyContext<'_>,
    analysis: &AnalysisData,
    settings: &Value,
    kind: SettlednessKind,
) -> Result<Vec<SettledCandidate>, AiError> {
    let tree = &ctx.game.tree;
    let size = tree.board_size;
    let next = tree.next_player(ctx.node_id);
    let sign = next.sign();
    // root / placement nodes have no move: attachments compare against the
    // opponent of the player to move (upstream `cn.player or next.opponent`)
    let cn_player = tree
        .node(ctx.node_id)
        .player()
        .or_else(|| Some(next.opponent()));

    let max_points_lost = s_f64(settings, "max_points_lost", 1.75);
    let min_visits = s_usize(settings, "min_visits", 3);
    let attach_penalty = s_f64(settings, "attach_penalty", 1.0);
    let tenuki_penalty = s_f64(settings, "tenuki_penalty", 0.5);
    let settled_weight = s_f64(settings, "settled_weight", 1.0);
    let opponent_fac = s_f64(settings, "opponent_fac", 0.5);

    let stones: Vec<Move> = ctx.game.board.stones();
    let stone_set: HashSet<(i32, i32, Option<Color>)> = stones
        .iter()
        .map(|s| {
            (
                s.coords.map(|c| c.x as i32).unwrap_or(-1),
                s.coords.map(|c| c.y as i32).unwrap_or(-1),
                Some(s.player),
            )
        })
        .collect();
    let recent = [
        tree.node(ctx.node_id).primary_move().and_then(|m| m.coords),
        tree.node(ctx.node_id)
            .parent
            .and_then(|p| tree.node(p).primary_move())
            .and_then(|m| m.coords),
    ];

    let cands = analysis.candidate_moves(next, size);
    let mut out = Vec::new();
    for d in &cands {
        if d.points_lost >= max_points_lost {
            continue;
        }
        let Some(ownership) = d.info.ownership.as_ref() else {
            continue;
        };
        if !(d.info.order <= 1 || d.info.visits as usize >= min_visits) {
            continue;
        }
        let mv = Move::from_gtp(&d.info.move_gtp, next)?;
        if mv.is_pass() && d.points_lost > 0.75 {
            continue;
        }
        let (own_settled, opp_settled) = match kind {
            SettlednessKind::TerritorySum => (
                settledness_territory(ownership, sign),
                settledness_territory(ownership, -sign),
            ),
            SettlednessKind::StonesOnBoard => (
                settledness_stones(ownership, size, &stones, Some(next)),
                settledness_stones(ownership, size, &stones, cn_player),
            ),
        };
        let (is_attach, is_tenk) = match mv.coords {
            Some(coord) => (
                is_attachment(coord, &stone_set, cn_player, next),
                is_tenuki(coord, recent),
            ),
            None => (false, false),
        };
        let score = d.points_lost
            + attach_penalty * (is_attach as u8 as f64)
            + tenuki_penalty * (is_tenk as u8 as f64)
            - settled_weight * (own_settled + opponent_fac * opp_settled);
        out.push(SettledCandidate {
            mv,
            own_settled,
            opp_settled,
            is_attach,
            is_tenuki: is_tenk,
            points_lost: d.points_lost,
            visits: d.info.visits,
            score,
        });
    }
    out.sort_by(|a, b| a.score.total_cmp(&b.score));
    Ok(out)
}

fn ownership_decision(
    ctx: &StrategyContext<'_>,
    analysis: &AnalysisData,
    settings: &Value,
    kind: SettledKindBundle,
) -> Result<AiMoveDecision, AiError> {
    let tree = &ctx.game.tree;
    let size = tree.board_size;
    let next = tree.next_player(ctx.node_id);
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
    let moves = moves_with_settledness(ctx, analysis, settings, kind.kind)?;
    if moves.is_empty() {
        return Err(AiError::InvalidSettings(
            "No moves found - are you using an older KataGo with no per-move ownership info?"
                .to_string(),
        ));
    }
    let top_n = moves.len().min(5);
    let cands_text: Vec<String> = moves[..top_n]
        .iter()
        .map(|m| {
            format!(
                "{} ({:.1} pt lost, {} visits, {:.1} settledness, {:.1} opponent settledness{}{})",
                m.mv.to_gtp(),
                m.points_lost,
                m.visits,
                m.own_settled,
                m.opp_settled,
                if m.is_attach { ", attachment" } else { "" },
                if m.is_tenuki { ", tenuki" } else { "" }
            )
        })
        .collect();
    let thoughts = format!(
        "{} strategy. Top 5 Candidates {} ",
        kind.strategy_key,
        cands_text.join(", ")
    );
    Ok(AiMoveDecision {
        mv: moves[0].mv,
        thoughts,
    })
}

struct SettledKindBundle {
    strategy_key: &'static str,
    kind: SettlednessKind,
}

pub struct SimpleOwnershipStrategy;

pub struct SettleStonesStrategy;

fn ownership_params() -> Vec<crate::strategy::ParamSpec> {
    vec![
        float_param("max_points_lost", 1.75, 0.0, 5.0, 0.1, true),
        int_param("min_visits", 3, 1, 9, 1, true),
        float_param("settled_weight", 1.0, 0.0, 4.0, 0.25, false),
        float_param("opponent_fac", 0.5, -2.0, 1.0, 0.1, false),
        float_param("attach_penalty", 1.0, -1.0, 5.0, 0.1, false),
        float_param("tenuki_penalty", 0.5, -1.0, 5.0, 0.1, false),
    ]
}

impl AiStrategy for SimpleOwnershipStrategy {
    fn metadata(&self) -> StrategyMetadata {
        StrategyMetadata {
            key: "ai:simple",
            category: StrategyCategory::Engine,
            needs_extra_query: false,
            uses_human_model: false,
            params: ownership_params(),
        }
    }

    fn estimate_rank(&self, _settings: &Value) -> Option<f64> {
        Some(2.0) // AI_STRENGTH[AI_SIMPLE_OWNERSHIP]
    }

    fn plan(
        &self,
        ctx: &StrategyContext<'_>,
        _rng: &mut dyn RngCore,
    ) -> Result<AiMovePlan, AiError> {
        let analysis = node_analysis(ctx)?;
        if !analysis.moves.values().any(|m| m.ownership.is_some()) {
            let mut opts = kata_engine::QueryOptions::standard();
            opts.ownership = Some(true);
            opts.include_moves_ownership = Some(true);
            return Ok(AiMovePlan::NeedQuery {
                opts,
                strategy_key: "ai:simple",
            });
        }
        let bundle = SettledKindBundle {
            strategy_key: "ai:simple",
            kind: SettlednessKind::TerritorySum,
        };
        Ok(AiMovePlan::Ready(ownership_decision(
            ctx,
            analysis,
            ctx.settings,
            bundle,
        )?))
    }

    fn select_from_analysis(
        &self,
        ctx: &StrategyContext<'_>,
        analysis: &AnalysisData,
        _rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, AiError> {
        let bundle = SettledKindBundle {
            strategy_key: "ai:simple",
            kind: SettlednessKind::TerritorySum,
        };
        ownership_decision(ctx, analysis, ctx.settings, bundle)
    }
}

impl AiStrategy for SettleStonesStrategy {
    fn metadata(&self) -> StrategyMetadata {
        StrategyMetadata {
            key: "ai:settle",
            category: StrategyCategory::Engine,
            needs_extra_query: false,
            uses_human_model: false,
            // upstream config.json has no "ai:settle" section; we mirror the
            // ai:simple defaults so the strategy works out of the box
            params: ownership_params(),
        }
    }

    fn estimate_rank(&self, _settings: &Value) -> Option<f64> {
        Some(2.0) // AI_STRENGTH[AI_SETTLE_STONES]
    }

    fn plan(
        &self,
        ctx: &StrategyContext<'_>,
        _rng: &mut dyn RngCore,
    ) -> Result<AiMovePlan, AiError> {
        let analysis = node_analysis(ctx)?;
        if !analysis.moves.values().any(|m| m.ownership.is_some()) {
            let mut opts = kata_engine::QueryOptions::standard();
            opts.ownership = Some(true);
            opts.include_moves_ownership = Some(true);
            return Ok(AiMovePlan::NeedQuery {
                opts,
                strategy_key: "ai:settle",
            });
        }
        let bundle = SettledKindBundle {
            strategy_key: "ai:settle",
            kind: SettlednessKind::StonesOnBoard,
        };
        Ok(AiMovePlan::Ready(ownership_decision(
            ctx,
            analysis,
            ctx.settings,
            bundle,
        )?))
    }

    fn select_from_analysis(
        &self,
        ctx: &StrategyContext<'_>,
        analysis: &AnalysisData,
        _rng: &mut dyn RngCore,
    ) -> Result<AiMoveDecision, AiError> {
        let bundle = SettledKindBundle {
            strategy_key: "ai:settle",
            kind: SettlednessKind::StonesOnBoard,
        };
        ownership_decision(ctx, analysis, ctx.settings, bundle)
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

    /// Fill an ownership vector with `value` except a dead zone of 0s.
    fn own_vec(value: f32) -> Vec<f32> {
        vec![value; 81]
    }

    #[test]
    fn simple_prefers_high_settledness_for_next_player() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        // next player is Black: positive ownership counts as own territory
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(0.0, 0.5, 200),
            vec![
                testkit::move_info(
                    "E5",
                    0,
                    0.0,
                    0.5,
                    120,
                    0.5,
                    Some(own_vec(0.05)), // low settledness
                ),
                testkit::move_info(
                    "C3",
                    1,
                    -1.0,
                    0.48,
                    40,
                    0.3,
                    Some(own_vec(0.8)), // high settledness wins
                ),
            ],
        );
        let settings = json!({});
        let mut rng = StdRng::seed_from_u64(1);
        let d = SimpleOwnershipStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert_eq!(d.mv.to_gtp(), "C3");
        assert!(d.thoughts.contains("ai:simple strategy. Top 5 Candidates"));
        assert!(d.thoughts.contains("settledness"));
    }

    #[test]
    fn simple_white_counts_negative_ownership() {
        let mut game = testkit::game(9);
        testkit::play(&mut game, 4, 4); // Black E5; next player White
        let cur = game.current;
        testkit::set_analysis(
            &mut game,
            cur,
            testkit::root_info(0.0, 0.5, 200),
            vec![
                testkit::move_info(
                    "D4",
                    0,
                    0.0,
                    0.5,
                    120,
                    0.5,
                    Some(own_vec(0.9)), // positive -> black cells, worthless for W
                ),
                testkit::move_info(
                    "Q16",
                    1,
                    -1.0,
                    0.48,
                    40,
                    0.3,
                    Some(own_vec(-0.7)), // negative -> white territory
                ),
            ],
        );
        let settings = json!({});
        let mut rng = StdRng::seed_from_u64(1);
        let d = SimpleOwnershipStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert_eq!(d.mv.to_gtp(), "Q16");
    }

    #[test]
    fn simple_attachment_penalty_applies() {
        let mut game = testkit::game(9);
        testkit::play(&mut game, 4, 4); // Black E5 (cn.player = Black), next = White
        testkit::set_stones(&mut game, &[(4, 4, Color::Black)]);
        let cur = game.current;
        // D5 (3,4) is adjacent to the black stone and has no white stones nearby
        testkit::set_analysis(
            &mut game,
            cur,
            testkit::root_info(0.0, 0.5, 200),
            vec![
                testkit::move_info("D5", 0, 0.0, 0.5, 120, 0.5, Some(own_vec(-0.5))),
                testkit::move_info("A1", 1, -1.2, 0.47, 40, 0.3, Some(own_vec(-0.4))),
            ],
        );
        let settings = json!({"attach_penalty": 5.0});
        let mut rng = StdRng::seed_from_u64(1);
        let d = SimpleOwnershipStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        // D5: 0 + 5*1 - 1*(40.5 + 0.5*40.5) = -55.75 vs A1: -1.2 - 1*(32.4+16.2) = -49.8;
        // D5 has the lower (better) score despite the penalty
        assert_eq!(d.mv.to_gtp(), "D5");
        assert!(d.thoughts.contains("attachment"));
    }

    #[test]
    fn simple_tenuki_penalty_marks_far_moves() {
        let mut game = testkit::game(9);
        testkit::play(&mut game, 2, 2); // last-1 move C3 (B)
        testkit::play(&mut game, 2, 6); // last move C7 (W), still far from J9
        testkit::set_stones(&mut game, &[(2, 2, Color::Black), (2, 6, Color::White)]);
        let cur = game.current; // next = Black
        // J9 (8,8) is at chebyshev distance 6 from C3 -> tenuki; D4-ish moves are not
        testkit::set_analysis(
            &mut game,
            cur,
            testkit::root_info(0.0, 0.5, 200),
            vec![
                testkit::move_info("J9", 0, 0.0, 0.5, 120, 0.5, Some(own_vec(-0.4))),
                testkit::move_info("D3", 1, -0.2, 0.49, 40, 0.3, Some(own_vec(-0.45))),
            ],
        );
        let settings = json!({"tenuki_penalty": 3.0});
        let mut rng = StdRng::seed_from_u64(1);
        let d = SimpleOwnershipStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        // J9: 0 + 3*1 - (32.4 + 0.5*32.4) = -45.6 ; D3: -0.2 - (36.45 + 18.2) = -54.85
        // D3 has the lower (better) score; J9 only wins once the penalty is huge
        assert_eq!(d.mv.to_gtp(), "D3");
        assert!(d.thoughts.contains("tenuki"));

        // with a huge penalty the nearby move wins
        let settings = json!({"tenuki_penalty": 100.0});
        let mut rng = StdRng::seed_from_u64(1);
        let d = SimpleOwnershipStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert_eq!(d.mv.to_gtp(), "D3");
    }

    #[test]
    fn simple_skips_moves_over_max_points_lost() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(0.0, 0.5, 200),
            vec![
                testkit::move_info("E5", 0, 0.0, 0.5, 120, 0.5, Some(own_vec(0.9))),
                testkit::move_info("C3", 1, -5.0, 0.3, 40, 0.3, Some(own_vec(1.0))),
            ],
        );
        let settings = json!({"max_points_lost": 1.0});
        let mut rng = StdRng::seed_from_u64(1);
        let d = SimpleOwnershipStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert_eq!(d.mv.to_gtp(), "E5"); // C3 skipped: 5.0 >= max_points_lost
    }

    #[test]
    fn simple_errors_without_per_move_ownership() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(0.0, 0.5, 200),
            vec![
                testkit::move_info("E5", 0, 0.0, 0.5, 120, 0.5, None),
                testkit::move_info("C3", 1, -1.0, 0.48, 40, 0.3, None),
            ],
        );
        let settings = json!({});
        let mut rng = StdRng::seed_from_u64(1);
        let plan = SimpleOwnershipStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap();
        assert!(matches!(
            plan,
            AiMovePlan::NeedQuery { opts, strategy_key: "ai:simple" }
                if opts.include_moves_ownership == Some(true)
        ));
        let err = SimpleOwnershipStrategy
            .select_from_analysis(
                &ctx(&game, &settings),
                &game.tree.node(root).analysis,
                &mut rng,
            )
            .unwrap_err();
        assert!(
            matches!(err, AiError::InvalidSettings(ref msg) if msg.contains("per-move ownership"))
        );
    }

    #[test]
    fn simple_top_pass_shortcircuits() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(0.0, 0.5, 200),
            vec![testkit::move_info(
                "pass",
                0,
                0.0,
                0.5,
                120,
                0.5,
                Some(own_vec(0.5)),
            )],
        );
        let settings = json!({});
        let mut rng = StdRng::seed_from_u64(1);
        let d = SimpleOwnershipStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        assert!(d.mv.is_pass());
        assert!(d.thoughts.contains("passing regardless of strategy"));
    }

    #[test]
    fn settle_uses_stones_on_board_ownership() {
        let mut game = testkit::game(9);
        testkit::play(&mut game, 4, 4); // Black E5 on the board
        testkit::set_stones(&mut game, &[(4, 4, Color::Black)]);
        let cur = game.current; // next = White, no white stones on the board yet
        // ownership grids: for A the cell under the black stone is solid (0.9),
        // for B it is neutral (0.1)
        let mut own_a = vec![0.2f32; 81];
        let mut own_b = vec![0.2f32; 81];
        // flat index of (x=4,y=4): (9-1-4)*9 + 4 = 4*9+4 = 40 (transposed access is identical here)
        own_a[40] = 0.9;
        own_b[40] = 0.1;
        testkit::set_analysis(
            &mut game,
            cur,
            testkit::root_info(0.0, 0.5, 200),
            vec![
                testkit::move_info("A1", 0, 0.0, 0.5, 120, 0.5, Some(own_a)),
                testkit::move_info("B1", 1, -0.3, 0.48, 40, 0.3, Some(own_b)),
            ],
        );
        let settings = json!({"opponent_fac": 1.0});
        let mut rng = StdRng::seed_from_u64(1);
        let d = SettleStonesStrategy
            .plan(&ctx(&game, &settings), &mut rng)
            .unwrap()
            .ready()
            .unwrap();
        // A1: 0 - 1*(0 + 1*0.9) = -0.9 ; B1: -0.3 - 1*(0 + 1*0.1) = -0.4 -> A1 wins
        assert_eq!(d.mv.to_gtp(), "A1");
        assert!(d.thoughts.contains("ai:settle strategy."));
    }
}

#[cfg(test)]
mod rectangular_tests {
    use super::*;
    use crate::strategy::AiStrategy;
    use kata_core::{Game, Ruleset};
    use rand::SeedableRng;
    use rand::rngs::StdRng;
    use serde_json::json;

    fn ctx<'a>(
        game: &'a Game,
        settings: &'a serde_json::Value,
    ) -> crate::strategy::StrategyContext<'a> {
        crate::strategy::StrategyContext {
            game,
            node_id: game.current,
            settings,
        }
    }

    #[test]
    fn settle_rectangular_boards_no_panic() {
        for (x, y) in [(9u8, 5u8), (5, 9)] {
            let mut game = Game::new(BoardSize::new(x, y), 6.5, Ruleset::Japanese, 0);
            let root = game.tree.root;
            let squares = (x as usize) * (y as usize);
            // uniform-ish ownership under every stone
            let ownership: Vec<f32> = (0..squares)
                .map(|i| if i % 2 == 0 { 0.3 } else { -0.3 })
                .collect();
            let mut analysis = AnalysisData {
                ownership: Some(ownership.clone()),
                ..AnalysisData::default()
            };
            analysis.root = Some(kata_core::analysis::RootInfo {
                score_lead: 0.0,
                winrate: 0.5,
                visits: 50,
                ..Default::default()
            });
            analysis.moves.insert(
                "pass".into(),
                kata_core::MoveInfo {
                    move_gtp: "pass".into(),
                    order: 0,
                    visits: 50,
                    pv: vec!["pass".into()],
                    ..Default::default()
                },
            );
            game.tree.node_mut(root).analysis = analysis;
            let settings = json!({});
            let mut rng = StdRng::seed_from_u64(3);
            let _ = SettleStonesStrategy
                .select_from_analysis(
                    &ctx(&game, &settings),
                    &game.tree.node(root).analysis,
                    &mut rng,
                )
                .unwrap();
        }
    }
}
