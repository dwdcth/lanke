//! Upstream-Source: katrain/core/game.py:723-762 (selfplay setup-position move pick)
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//!
//! Pure-function extraction of the `target_b_advantage` branch of upstream
//! `Game.selfplay`'s `analyze_and_play` callback: while setting up a position,
//! pick each move so the score lead tracks a linear ramp from the anchor
//! (current) node towards `target_b_advantage` by move `until_move`.
//!
//! The surrounding control flow stays with the caller (Wave 2 wiring):
//! upstream stops the setup once `node.depth >= until_move` or the engine's
//! top move is `pass` (game.py:724-726) and owns the loop that feeds the
//! picked move back into the engine (game.py:762-788).

use kata_core::CandidateMove;
use rand::RngCore;

/// The move chosen for one self-play setup step, echoing the picked
/// candidate's engine data (`info.move_gtp` / `info.score_lead` /
/// `points_lost`).
#[derive(Debug, Clone, PartialEq)]
pub struct SelfplaySetupPick {
    pub move_gtp: String,
    pub score_lead: f64,
    pub points_lost: f64,
}

/// Pick the next setup move for self-play aimed at a target score
/// (upstream `game.py:723-762`, the `target_b_advantage` branch).
///
/// * `anchor_depth` / `anchor_score` — depth and score lead of the anchor
///   (current) node the setup started from (`cn.depth` / `cn.score`).
/// * `node_depth` / `node_score` — depth and score lead of the node being
///   played from (`node.depth` / `node.score`).
/// * `candidates` — that node's analysed candidate moves.
/// * `until_move` — depth at which the setup ends.
/// * `target_b_advantage` — score lead (B perspective) to reach by then.
///
/// Returns `None` when `candidates` is empty.
#[allow(clippy::too_many_arguments)]
pub fn selfplay_setup_pick_move(
    anchor_depth: usize,
    anchor_score: f64,
    node_depth: usize,
    node_score: f64,
    candidates: &[CandidateMove],
    until_move: usize,
    target_b_advantage: f64,
    rng: &mut dyn RngCore,
) -> Option<SelfplaySetupPick> {
    if candidates.is_empty() {
        return None;
    }
    // Rust-side guard (upstream stops the whole setup when the engine's top
    // move is `pass`, game.py:724-726 — that stop belongs to the caller's
    // loop): once the top candidate is a real move, trailing `pass` entries
    // must not be picked, because upstream aborts on any picked pass
    // (game.py:756-759) without having meant to stop.
    let pool: Vec<CandidateMove> = if candidates[0].info.move_gtp.eq_ignore_ascii_case("pass") {
        candidates.to_vec()
    } else {
        candidates
            .iter()
            .enumerate()
            .filter(|&(i, c)| i == 0 || !c.info.move_gtp.eq_ignore_ascii_case("pass"))
            .map(|(_, c)| c.clone())
            .collect()
    };
    if pool.is_empty() {
        return None;
    }

    // game.py:727-729 — linear ramp from the anchor score towards the target.
    // Guard (Rust-side): the live setup flow guarantees
    // `until_move > node.depth >= cn.depth`, so the divisor is >= 1 upstream,
    // but a pure function can be handed `until_move <= anchor_depth` where
    // upstream would raise ZeroDivisionError. The ramp degenerates there, so
    // aim straight at the final target and force the argmin branch below
    // ("far away from target, just push it closer").
    let degenerate_interval = until_move <= anchor_depth;
    let target_score = if degenerate_interval {
        target_b_advantage
    } else {
        // clamp the ramp step so a late node (node_depth >= until_move,
        // impossible in the upstream flow) cannot overshoot past the final
        // target; a node above the anchor (node_depth < anchor_depth) keeps
        // step 1 so the maths stays panic-free
        let interval = (until_move - anchor_depth) as isize;
        let steps = (node_depth as isize - anchor_depth as isize + 1).clamp(1, interval);
        anchor_score + steps as f64 * (target_b_advantage - anchor_score) / interval as f64
    };
    // game.py:730-731. Upstream computes `0.5 + (until_move - node.depth) *
    // 0.15` relying on node.depth < until_move; clamp the term at 0 for the
    // pure-function contract so a late node cannot shrink the band.
    let max_loss = 5.0;
    let stddev = (0.5 + until_move.saturating_sub(node_depth) as f64 * 0.15).min(3.0);

    let picked = if !degenerate_interval && (node_score - target_score).abs() < 3.0 * stddev {
        // game.py:733-743 — close enough to the ramp: weighted pick among
        // acceptable candidates (points_lost < max_loss, first slot always in)
        let acceptable: Vec<CandidateMove> = pool
            .iter()
            .enumerate()
            .filter(|&(i, c)| c.points_lost < max_loss || i == 0)
            .map(|(_, c)| c.clone())
            .collect();
        let dist = |c: &CandidateMove| (c.info.score_lead - target_score).abs();
        let acceptable_is_empty = acceptable.is_empty();
        let all_weights_underflow = !acceptable_is_empty
            && acceptable.iter().all(|c| {
                setup_weight(
                    c.info.score_lead,
                    c.points_lost,
                    target_score,
                    stddev,
                    max_loss,
                ) <= 0.0
            });
        if acceptable_is_empty {
            // filtered down to nothing (cannot happen with pool[0] kept, but
            // stay panic-free): closest to the target
            pool.into_iter()
                .min_by(|a, b| dist(a).total_cmp(&dist(b)))?
        } else if all_weights_underflow {
            // every gaussian weight underflowed to zero (score leads far
            // beyond the band): a weighted draw would degenerate into a
            // uniform random pick — choose the closest to the target instead
            acceptable
                .into_iter()
                .min_by(|a, b| dist(a).total_cmp(&dist(b)))?
        } else {
            crate::sampling::weighted_selection_without_replacement(
                &acceptable,
                1,
                |c| {
                    setup_weight(
                        c.info.score_lead,
                        c.points_lost,
                        target_score,
                        stddev,
                        max_loss,
                    )
                },
                rng,
            )
            .into_iter()
            .next()?
        }
    } else {
        // game.py:750-751 — far from the target: play the candidate whose
        // score lead is closest (Python min() keeps the first of equal minima,
        // matching Iterator::min_by)
        let dist = |c: &CandidateMove| (c.info.score_lead - target_score).abs();
        pool.iter()
            .min_by(|a, b| dist(a).total_cmp(&dist(b)))?
            .clone()
    };
    Some(SelfplaySetupPick {
        move_gtp: picked.info.move_gtp.clone(),
        score_lead: picked.info.score_lead,
        points_lost: picked.points_lost,
    })
}

/// Per-candidate sampling weight (game.py:736-739):
/// `exp(-0.5 * (|scoreLead - target| / stddev)^2)
///     * exp(-0.5 * (min(0, pointsLost) / maxLoss)^2)`.
///
/// Upstream quirk kept verbatim: the loss factor uses `min(0, pointsLost)`,
/// so ordinary losses (points_lost >= 0) get factor `exp(0) = 1` while
/// *gaining* moves (points_lost < 0) are squared-punished like losses. This
/// intentional replication of upstream behaviour is not a sign slip.
fn setup_weight(
    score_lead: f64,
    points_lost: f64,
    target_score: f64,
    stddev: f64,
    max_loss: f64,
) -> f64 {
    let d = (score_lead - target_score) / stddev;
    let l = points_lost.min(0.0) / max_loss;
    f64::exp(-0.5 * d * d) * f64::exp(-0.5 * l * l)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kata_core::MoveInfo;
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    fn cand(gtp: &str, order: i32, score_lead: f64, points_lost: f64) -> CandidateMove {
        CandidateMove {
            info: MoveInfo {
                move_gtp: gtp.to_string(),
                order,
                score_lead,
                ..MoveInfo::default()
            },
            points_lost,
            relative_points_lost: 0.0,
            winrate_lost: 0.0,
        }
    }

    #[test]
    fn weight_formula_matches_upstream_including_min_zero_quirk() {
        // plain losses are NOT punished by the loss factor (min(0, pl) = 0)
        assert!((setup_weight(0.0, 4.9, 0.0, 3.0, 5.0) - 1.0).abs() < 1e-12);
        // gaining moves ARE squared-punished: min(0, -5)/5 = -1 -> exp(-0.5)
        assert!((setup_weight(0.0, -5.0, 0.0, 3.0, 5.0) - f64::exp(-0.5)).abs() < 1e-12);
        // distance term: 1 stddev away halves into exp(-0.5)
        assert!((setup_weight(3.0, 0.0, 0.0, 3.0, 5.0) - f64::exp(-0.5)).abs() < 1e-12);
        // combined factors multiply
        let combined = setup_weight(-3.0, -2.5, 0.0, 3.0, 5.0);
        let expect = f64::exp(-0.5) * f64::exp(-0.5 * 0.25);
        assert!((combined - expect).abs() < 1e-12);
    }

    #[test]
    fn gaussian_branch_filters_high_loss_but_keeps_first() {
        // anchor 0 at depth 0, aim 0 by move 20 -> target 0, stddev
        // min(3, 0.5 + 19*0.15) = 3, node score 0 sits inside the band
        let candidates = vec![
            cand("D4", 0, 8.8, 10.0), // i == 0: above max_loss but always kept
            cand("Q16", 1, 0.1, 7.0), // closest to target, but filtered (loss >= 5)
            cand("C3", 2, 1.0, 0.5),
            cand("A1", 3, -1.0, -1.0), // gain move: quirk-punished weight
        ];
        for seed in 0..100u64 {
            let mut rng = StdRng::seed_from_u64(seed);
            let pick = selfplay_setup_pick_move(0, 0.0, 1, 0.0, &candidates, 20, 0.0, &mut rng)
                .expect("non-empty candidates");
            assert_ne!(
                pick.move_gtp, "Q16",
                "filtered candidate picked at seed {seed}"
            );
            assert!(["D4", "C3", "A1"].contains(&pick.move_gtp.as_str()));
            // the pick echoes the source candidate's engine data verbatim
            let src = candidates
                .iter()
                .find(|c| c.info.move_gtp == pick.move_gtp)
                .unwrap();
            assert_eq!(pick.score_lead, src.info.score_lead);
            assert_eq!(pick.points_lost, src.points_lost);
        }
    }

    #[test]
    fn gaussian_branch_first_candidate_survives_filter_alone() {
        // every candidate loses >= max_loss: only the i == 0 slot remains,
        // so the pick is fully deterministic despite the rng draw
        let candidates = vec![
            cand("D4", 0, 0.0, 6.0),
            cand("E5", 1, 0.0, 6.0),
            cand("C3", 2, 0.5, 9.0),
        ];
        for seed in 0..50u64 {
            let mut rng = StdRng::seed_from_u64(seed);
            let pick = selfplay_setup_pick_move(0, 0.0, 1, 0.0, &candidates, 20, 0.0, &mut rng)
                .expect("non-empty candidates");
            assert_eq!(pick.move_gtp, "D4");
        }
    }

    #[test]
    fn argmin_branch_picks_closest_score_lead() {
        // ramp from 0 towards +10 by move 10 at depth 5 -> target 6.0,
        // stddev 1.25, node score 0 is 6.0 away > 3*1.25 -> argmin branch
        let candidates = vec![
            cand("D4", 0, -2.0, 0.1),
            cand("E5", 1, 5.5, 0.2),
            cand("Q16", 2, 4.0, 0.0),
        ];
        let mut rng = StdRng::seed_from_u64(1);
        let pick = selfplay_setup_pick_move(0, 0.0, 5, 0.0, &candidates, 10, 10.0, &mut rng)
            .expect("non-empty candidates");
        assert_eq!(pick.move_gtp, "E5");
        assert_eq!(pick.score_lead, 5.5);
        assert_eq!(pick.points_lost, 0.2);
    }

    #[test]
    fn argmin_branch_tie_prefers_first_candidate() {
        // both candidates sit 1.0 from target 6.0: Python min() keeps the first
        let candidates = vec![cand("D4", 0, 5.0, 0.0), cand("E5", 1, 7.0, 0.0)];
        let mut rng = StdRng::seed_from_u64(2);
        let pick = selfplay_setup_pick_move(0, 0.0, 5, 0.0, &candidates, 10, 10.0, &mut rng)
            .expect("non-empty candidates");
        assert_eq!(pick.move_gtp, "D4");
    }

    #[test]
    fn degenerate_interval_guard_falls_back_to_deterministic_argmin() {
        // until_move == anchor_depth would divide by zero upstream
        // (game.py:727-729); the guard aims straight at the final target and
        // forces argmin even though node_score sits exactly on the target (the
        // gaussian band would otherwise hold and sample both candidates)
        let candidates = vec![cand("D4", 0, 4.0, 0.0), cand("E5", 1, 3.5, 0.0)];
        for seed in 0..100u64 {
            let mut rng = StdRng::seed_from_u64(seed);
            let pick = selfplay_setup_pick_move(5, 0.0, 3, 4.0, &candidates, 5, 4.0, &mut rng)
                .expect("non-empty candidates");
            assert_eq!(pick.move_gtp, "D4", "seed {seed}");
        }
        // until_move < anchor_depth is guarded the same way
        let mut rng = StdRng::seed_from_u64(7);
        let pick = selfplay_setup_pick_move(8, 0.0, 3, 4.0, &candidates, 5, 4.0, &mut rng)
            .expect("non-empty candidates");
        assert_eq!(pick.move_gtp, "D4");
    }

    #[test]
    fn empty_candidates_return_none() {
        let mut rng = StdRng::seed_from_u64(11);
        // gaussian-band parameters
        assert!(selfplay_setup_pick_move(0, 0.0, 1, 0.0, &[], 20, 0.0, &mut rng).is_none());
        // argmin-branch parameters
        assert!(selfplay_setup_pick_move(0, 0.0, 5, 0.0, &[], 10, 10.0, &mut rng).is_none());
    }

    #[test]
    fn same_seed_yields_identical_pick() {
        let candidates = vec![
            cand("D4", 0, 0.2, 4.9),
            cand("C3", 1, -0.3, 0.5),
            cand("A1", 2, 0.9, 1.0),
        ];
        let mut rng_a = StdRng::seed_from_u64(4242);
        let mut rng_b = StdRng::seed_from_u64(4242);
        let a = selfplay_setup_pick_move(0, 0.0, 1, 0.0, &candidates, 20, 0.0, &mut rng_a);
        let b = selfplay_setup_pick_move(0, 0.0, 1, 0.0, &candidates, 20, 0.0, &mut rng_b);
        assert_eq!(a, b);
        assert!(a.is_some());
    }

    #[test]
    fn pass_candidates_beyond_the_top_are_excluded() {
        // the engine's top move is a real move: trailing "pass" entries must
        // never be picked (upstream aborts the setup on any picked pass)
        let candidates = vec![
            cand("D4", 0, 8.0, 0.1),
            cand("pass", 1, 8.1, 0.2),
            cand("C3", 2, 7.9, 0.3),
        ];
        for seed in 0..100u64 {
            let mut rng = StdRng::seed_from_u64(seed);
            let pick = selfplay_setup_pick_move(0, 0.0, 1, 0.0, &candidates, 20, 0.0, &mut rng)
                .expect("non-empty candidates");
            assert_ne!(pick.move_gtp, "pass", "pass picked at seed {seed}");
        }
        // the argmin branch filters passes the same way
        let candidates = vec![
            cand("D4", 0, 5.0, 0.1),
            cand("pass", 1, 6.0, 0.2), // closest to target but excluded
        ];
        let mut rng = StdRng::seed_from_u64(5);
        let pick = selfplay_setup_pick_move(0, 0.0, 5, 0.0, &candidates, 10, 10.0, &mut rng)
            .expect("non-empty candidates");
        assert_eq!(pick.move_gtp, "D4");
        // when the TOP candidate is the pass the list is passed through: the
        // caller's loop owns the stop decision (game.py:724-726)
        let candidates = vec![cand("pass", 0, 8.0, 0.1), cand("D4", 1, 7.9, 0.2)];
        let mut rng = StdRng::seed_from_u64(1);
        let pick = selfplay_setup_pick_move(0, 0.0, 1, 0.0, &candidates, 20, 0.0, &mut rng)
            .expect("non-empty candidates");
        assert!(["pass", "D4"].contains(&pick.move_gtp.as_str()));
    }

    #[test]
    fn gaussian_underflow_picks_closest_instead_of_uniform() {
        // stddev bottoms out at 0.5 when node_depth == until_move, so score
        // leads of a few hundred points make every gaussian weight underflow
        // to zero — the pick must be the closest candidate, not a uniform
        // random draw
        let candidates = vec![
            cand("D4", 0, -200.0, 0.0),
            cand("Q16", 1, -180.0, 0.0),
            cand("C3", 2, -190.0, 0.0),
        ];
        for seed in 0..50u64 {
            let mut rng = StdRng::seed_from_u64(seed);
            let pick = selfplay_setup_pick_move(0, 0.0, 5, 10.2, &candidates, 5, 10.0, &mut rng)
                .expect("non-empty candidates");
            assert_eq!(pick.move_gtp, "Q16", "closest candidate, seed {seed}");
        }
    }

    #[test]
    fn late_node_ramp_step_is_clamped_to_the_interval() {
        // node_depth == until_move: the ramp must aim exactly at the final
        // target, not one step past it (unclamped: 6*10/5 = 12 -> E5 wins)
        let candidates = vec![cand("D4", 0, 10.0, 0.0), cand("E5", 1, 12.0, 0.0)];
        let mut rng = StdRng::seed_from_u64(3);
        let pick = selfplay_setup_pick_move(0, 0.0, 5, 0.0, &candidates, 5, 10.0, &mut rng)
            .expect("non-empty candidates");
        assert_eq!(pick.move_gtp, "D4");
    }
}
