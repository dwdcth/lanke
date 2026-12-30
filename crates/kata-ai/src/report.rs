//! Upstream-Source: katrain/core/ai.py:111-175 (game_report)
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! Game report analytics, ported from `katrain/core/ai.py:111-173`
//! (`game_report`) and adapted to the frozen `GameReport` structure.

use kata_core::analysis::CandidateMove;
use kata_core::{ADDITIONAL_MOVE_ORDER, Color, Game, NodeId, evaluation_class};
use kata_core::{BoardSize, GameTree};

use crate::rank::{AI_SCORELOSS_ELO, elo_to_rank, interp1d};

#[derive(Debug, Clone, Default)]
pub struct PlayerReportStats {
    pub num_moves: usize,
    pub accuracy: Option<f64>,
    pub mean_point_loss: f64,
    pub aim_weighted_loss: f64,
    pub max_point_loss: f64,
    pub estimated_rank: Option<f64>,
    /// Per-move difficulty average (prior-weighted expected loss, 0..1).
    pub complexity: f64,
    /// Count of AI responses whose top-3 candidates matched the played move.
    pub ai_top3_matches: usize,
    /// Count of AI responses whose top-5 candidates matched the played move.
    pub ai_top5_matches: usize,
    /// Composite Hawk Eye match score (0..=100) blending accuracy, Top-1 and Top-3 rates.
    pub hawk_eye_score: Option<f64>,
    /// Mistake histogram indexed by ASCENDING severity:
    /// `[0]` = best tier (< smallest threshold) … `[n-1]` = worst (>= largest).
    pub mistake_buckets: Vec<usize>,
    pub top_move_matches: usize,
}

#[derive(Debug, Clone)]
pub struct GameReport {
    pub black: PlayerReportStats,
    pub white: PlayerReportStats,
    pub thresholds: Vec<f64>,
    pub depth_filter: Option<(usize, usize)>,
}

/// Main-branch node list starting at the current node (upstream
/// `ai.py:112-116`: `cn.nodes_from_root` + `while cn.children:
/// cn = cn.children[0]`).
fn mainline_nodes(tree: &GameTree, from: NodeId) -> Vec<NodeId> {
    // upstream walks the RAW first child — insertion order, before any
    // teaching-mode auto_undo reordering — so a branch that `ordered_children`
    // would hoist to the front (auto_undo == Some(false)) must not steer the
    // report away from the actual main line
    let mut nodes = tree.nodes_from_root(from);
    let mut cur = from;
    while let Some(&first_child) = tree.node(cur).children.first() {
        nodes.push(first_child);
        cur = first_child;
    }
    nodes
}

/// Convert fractional depth bounds (of the board area) into absolute move
/// depths, matching the upstream Game Report tabs: Opening (0.0, 0.14),
/// Midgame (0.14, 0.4), Endgame (0.4, 10.0).
pub fn depth_filter_from_fractions(board_size: BoardSize, lo: f64, hi: f64) -> (usize, usize) {
    let squares = board_size.x as f64 * board_size.y as f64;
    (
        (lo * squares).ceil() as usize,
        (hi * squares).ceil() as usize,
    )
}

#[derive(Default)]
struct PlayerAccumulator {
    point_losses: Vec<f64>,
    weights: Vec<(f64, f64)>, // (complexity weight, adjusted weight)
    buckets: Vec<usize>,
    top_move_matches: usize,
    ai_top3_matches: usize,
    ai_top5_matches: usize,
    cand_losses: Vec<f64>,
    cand_priors: Vec<f64>,
}

impl PlayerAccumulator {
    fn finalize(self, thresholds_len: usize) -> PlayerReportStats {
        let n = self.point_losses.len();
        if n == 0 {
            return PlayerReportStats {
                num_moves: 0,
                accuracy: None,
                mean_point_loss: 0.0,
                aim_weighted_loss: 0.0,
                max_point_loss: 0.0,
                estimated_rank: None,
                complexity: 0.0,
                ai_top3_matches: 0,
                ai_top5_matches: 0,
                hawk_eye_score: None,
                mistake_buckets: vec![0; thresholds_len],
                top_move_matches: 0,
            };
        }
        let sum_adj: f64 = self.weights.iter().map(|(_, aw)| aw).sum();
        let wt_loss = if sum_adj > 0.0 {
            self.point_losses
                .iter()
                .zip(self.weights.iter().map(|(_, aw)| *aw))
                .map(|(s, aw)| s * aw)
                .sum::<f64>()
                / sum_adj
        } else {
            0.0
        };
        let mean = self.point_losses.iter().sum::<f64>() / n as f64;
        let complexity = self.weights.iter().map(|(cw, _)| *cw).sum::<f64>() / n as f64;
        let accuracy = 100.0 * 0.75f64.powf(wt_loss);
        let top1_pct = self.top_move_matches as f64 * 100.0 / n as f64;
        let top3_pct = self.ai_top3_matches as f64 * 100.0 / n as f64;
        let hawk_eye_score = (0.50 * accuracy + 0.25 * top1_pct + 0.25 * top3_pct).clamp(0.0, 100.0);
        PlayerReportStats {
            num_moves: n,
            accuracy: Some(accuracy),
            mean_point_loss: mean,
            aim_weighted_loss: wt_loss,
            max_point_loss: self.point_losses.iter().copied().fold(0.0, f64::max),
            estimated_rank: estimate_player_rank(mean, &self.cand_losses, &self.cand_priors),
            complexity,
            ai_top3_matches: self.ai_top3_matches,
            ai_top5_matches: self.ai_top5_matches,
            hawk_eye_score: Some(hawk_eye_score),
            mistake_buckets: self.buckets,
            top_move_matches: self.top_move_matches,
        }
    }
}

/// Prior-weighted expected mean point loss of a scoreloss bot with strength `c`
/// over the recorded candidate distributions.
fn expected_loss(strength: f64, losses: &[f64], priors: &[f64]) -> f64 {
    let mut numerator = 0.0;
    let mut denominator = 0.0;
    for (&raw_pl, &prior) in losses.iter().zip(priors.iter()) {
        let pl = raw_pl.max(0.0);
        let w = prior * f64::exp(-strength * pl);
        numerator += pl * w;
        denominator += w;
    }
    if denominator > 0.0 {
        numerator / denominator
    } else {
        0.0
    }
}

/// kata_rs extension filling the frozen `estimated_rank` field: invert the
/// calibrated `AI_SCORELOSS_ELO` curve by finding the scoreloss strength whose
/// expected prior-weighted loss matches the player's mean point loss, then map
/// the Elo through `CALIBRATED_RANK_ELO` (1 - kyu). Upstream leaves per-player
/// rank estimation out of `game_report` entirely.
fn estimate_player_rank(mean_point_loss: f64, losses: &[f64], priors: &[f64]) -> Option<f64> {
    if losses.is_empty() || priors.is_empty() {
        return None;
    }
    let target = mean_point_loss;
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    let e_lo = expected_loss(lo, losses, priors);
    let e_hi = expected_loss(hi, losses, priors);
    // degenerate candidate distributions (e.g. every loss identical) cannot
    // be inverted — the monotone bracket vanished
    if e_lo <= e_hi + 1e-12 {
        return None;
    }
    let strength = if target >= e_lo {
        lo
    } else if target <= e_hi {
        hi
    } else {
        for _ in 0..48 {
            let mid = 0.5 * (lo + hi);
            if expected_loss(mid, losses, priors) > target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    };
    let elo = interp1d(AI_SCORELOSS_ELO, strength);
    Some(elo_to_rank(elo))
}

/// Port of upstream `game_report(game, thresholds, depth_filter)`.
///
/// `depth_filter` holds absolute move-depth bounds `[lo, hi)`; upstream callers
/// convert their board-area fractions (`ceil(frac * x * y)`) before calling.
pub fn generate_game_report(
    game: &Game,
    thresholds: &[f64],
    depth_filter: Option<(usize, usize)>,
) -> GameReport {
    let tree = &game.tree;
    let (lo, hi) = depth_filter.unwrap_or((0, usize::MAX));
    let mut acc = [PlayerAccumulator::default(), PlayerAccumulator::default()];
    acc[Color::Black.index()].buckets = vec![0; thresholds.len()];
    acc[Color::White.index()].buckets = vec![0; thresholds.len()];

    for nid in mainline_nodes(tree, game.current) {
        let node = tree.node(nid);
        let (Some(mv), false) = (node.primary_move(), node.is_root()) else {
            continue;
        };
        if !(lo <= node.depth && node.depth < hi) {
            continue;
        }
        let Some(raw_points_lost) = tree.points_lost(nid) else {
            continue; // upstream: nodes without points_lost are skipped entirely
        };
        let points_lost = f64::max(0.0, raw_points_lost);
        let player = mv.player;
        let bucket = thresholds
            .len()
            .saturating_sub(1)
            .saturating_sub(evaluation_class(points_lost, thresholds));
        let Some(parent_id) = node.parent else {
            continue;
        };
        let player_acc = &mut acc[player.index()];
        player_acc.point_losses.push(points_lost);
        if bucket < player_acc.buckets.len() {
            player_acc.buckets[bucket] += 1;
        }

        let parent_node = tree.node(parent_id);
        let cands = parent_node
            .analysis
            .candidate_moves(tree.next_player(parent_id), tree.board_size);
        let filtered_cands: Vec<&CandidateMove> = cands
            .iter()
            .filter(|c| c.info.order < ADDITIONAL_MOVE_ORDER && c.info.prior > 0.0)
            .collect();
        let sum_prior: f64 = filtered_cands.iter().map(|c| c.info.prior).sum();
        let weighted_loss: f64 = filtered_cands
            .iter()
            .map(|c| f64::max(c.points_lost, 0.0) * c.info.prior)
            .sum();
        // complexity capped at 1; adj_weight between 0.05 - 1
        let weight = (weighted_loss / if sum_prior > 0.0 { sum_prior } else { 1e-6 }).min(1.0);
        let adj_weight = f64::max(weight, points_lost / 4.0).clamp(0.05, 1.0);
        player_acc.weights.push((weight, adj_weight));
        for cand in &filtered_cands {
            player_acc.cand_losses.push(cand.points_lost);
            player_acc.cand_priors.push(cand.info.prior);
        }
        // upstream ai.py:146-151: both engine-agreement counters are gated on
        // the PARENT analysis being complete
        if parent_node.analysis.is_complete() {
            if let Some(top) = cands.first()
                && top.info.move_gtp == mv.to_gtp()
            {
                player_acc.top_move_matches += 1;
            }
            // AI Top5 (upstream `ai_approved_move_count`, ai.py:148-151): the
            // played move is the engine's #1, or sits within the five best
            // candidates while losing < 0.5 points (CandidateMove keeps
            // upstream's sign convention: points_lost >= 0 marks a loss)
            if cands.iter().any(|c| {
                c.info.move_gtp == mv.to_gtp()
                    && (c.info.order == 0 || (c.info.order < 3 && c.points_lost < 0.5))
            }) {
                player_acc.ai_top3_matches += 1;
            }
            if cands.iter().any(|c| {
                c.info.move_gtp == mv.to_gtp()
                    && (c.info.order == 0 || (c.info.order < 5 && c.points_lost < 0.5))
            }) {
                player_acc.ai_top5_matches += 1;
            }
        }
    }

    let black = std::mem::take(&mut acc[Color::Black.index()]).finalize(thresholds.len());
    let white = std::mem::take(&mut acc[Color::White.index()]).finalize(thresholds.len());
    GameReport {
        black,
        white,
        thresholds: thresholds.to_vec(),
        depth_filter,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strategies::testkit;

    const THRESHOLDS: &[f64] = &[12.0, 6.0, 3.0, 1.5, 0.5, 0.0];

    #[test]
    fn empty_game_reports_zeroes() {
        let game = testkit::game(9);
        let report = generate_game_report(&game, THRESHOLDS, None);
        assert_eq!(report.black.ai_top3_matches, 0);
        assert!(report.black.hawk_eye_score.is_none());
        assert_eq!(report.white.ai_top3_matches, 0);
        assert!(report.white.hawk_eye_score.is_none());
        assert_eq!(report.black.num_moves, 0);
        assert_eq!(report.white.num_moves, 0);
        assert_eq!(report.black.mistake_buckets, vec![0; 6]);
        assert!(report.black.accuracy.is_none());
        assert!(report.black.estimated_rank.is_none());
        assert_eq!(report.thresholds, THRESHOLDS.to_vec());
        assert!(report.depth_filter.is_none());
    }

    /// Two-move game: B plays E5 (loses 1.0), W plays C3 (loses 0.5).
    fn two_move_game() -> Game {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        let n1 = testkit::play(&mut game, 4, 4); // B E5
        let n2 = testkit::play(&mut game, 2, 2); // W C3
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(0.0, 0.5, 100),
            vec![
                testkit::move_info("E5", 0, 0.0, 0.5, 60, 0.6, None),
                testkit::move_info("D4", 1, -2.0, 0.45, 30, 0.3, None),
            ],
        );
        testkit::set_analysis(
            &mut game,
            n1,
            testkit::root_info(-1.0, 0.45, 100),
            vec![
                testkit::move_info("C3", 0, -1.0, 0.45, 50, 0.5, None),
                testkit::move_info("Q16", 1, 0.5, 0.4, 30, 0.5, None),
            ],
        );
        testkit::set_analysis(
            &mut game,
            n2,
            testkit::root_info(-0.5, 0.47, 100),
            vec![testkit::move_info("A1", 0, -0.5, 0.47, 50, 0.9, None)],
        );
        game.set_current_node(root).expect("jump to root");
        game
    }

    #[test]
    fn report_counts_moves_and_losses_per_player() {
        let game = two_move_game();
        let report = generate_game_report(&game, THRESHOLDS, None);
        assert_eq!(report.black.num_moves, 1);
        assert_eq!(report.white.num_moves, 1);
        assert!((report.black.mean_point_loss - 1.0).abs() < 1e-9);
        assert!((report.white.mean_point_loss - 0.5).abs() < 1e-9);
        assert!((report.black.max_point_loss - 1.0).abs() < 1e-9);
        // top move matches: both played the engine's #1 candidate
        assert_eq!(report.black.top_move_matches, 1);
        assert_eq!(report.white.top_move_matches, 1);
    }

    #[test]
    fn report_accuracy_and_aim_weighted_loss() {
        let game = two_move_game();
        let report = generate_game_report(&game, THRESHOLDS, None);
        // black: weight = (0*0.6 + 2.0*0.3)/0.9 = 2/3; adj = max(2/3, 0.25) = 2/3
        // wt_loss = (1.0 * 2/3) / (2/3) = 1.0 -> accuracy 75
        assert!((report.black.aim_weighted_loss - 1.0).abs() < 1e-9);
        assert!((report.black.accuracy.unwrap() - 75.0).abs() < 1e-9);
        // white: weight = (0*0.5 + 1.5*0.5)/1.0 = 0.75; adj = max(0.75, 0.125) = 0.75
        // wt_loss = 0.5 -> accuracy 100*0.75^0.5
        assert!((report.white.aim_weighted_loss - 0.5).abs() < 1e-9);
        assert!((report.white.accuracy.unwrap() - 100.0 * 0.75f64.powf(0.5)).abs() < 1e-9);
    }

    #[test]
    fn report_mistake_buckets() {
        let game = two_move_game();
        let report = generate_game_report(&game, THRESHOLDS, None);
        // black loses 1.0: class 4 (1.5 > 1.0 >= 0.5) -> bucket 6-1-4 = 1
        assert_eq!(report.black.mistake_buckets, vec![0, 1, 0, 0, 0, 0]);
        // white loses 0.5: class 4 as well
        assert_eq!(report.white.mistake_buckets, vec![0, 1, 0, 0, 0, 0]);
    }

    #[test]
    fn report_estimated_rank_is_calibrated() {
        let game = two_move_game();
        let report = generate_game_report(&game, THRESHOLDS, None);
        // black mean 1.0 exceeds E(c=0) = 2/3 -> strength clamps to 0 -> elo 539
        // kyu between 10 and 9 anchors -> rank about -8.28 (9.3k)
        let black_rank = report.black.estimated_rank.unwrap();
        assert!(
            black_rank < -8.0 && black_rank > -8.6,
            "black rank {black_rank}"
        );
        // white mean 0.5 inverts to roughly strength 0.46 -> elo ~1327 -> ~3.3 dan
        let white_rank = report.white.estimated_rank.unwrap();
        assert!(
            white_rank > 3.0 && white_rank < 3.6,
            "white rank {white_rank}"
        );
    }

    #[test]
    fn depth_filter_restricts_moves() {
        let game = two_move_game();
        let report = generate_game_report(&game, THRESHOLDS, Some((2, 3)));
        assert_eq!(report.black.num_moves, 0);
        assert_eq!(report.white.num_moves, 1);
        assert_eq!(report.depth_filter, Some((2, 3)));
        let report = generate_game_report(&game, THRESHOLDS, Some((0, 2)));
        assert_eq!(report.black.num_moves, 1);
        assert_eq!(report.white.num_moves, 0);
    }

    #[test]
    fn incomplete_parent_analysis_skips_top_move_match() {
        let mut game = two_move_game();
        let n1 = NodeId(1);
        // mark white's parent (node 1) analysis as not-completed
        game.tree.node_mut(n1).analysis.completed = false;
        let report = generate_game_report(&game, THRESHOLDS, None);
        assert_eq!(report.black.top_move_matches, 1);
        assert_eq!(report.white.top_move_matches, 0);
    }

    #[test]
    fn nodes_without_analysis_are_skipped() {
        let mut game = testkit::game(9);
        let n1 = testkit::play(&mut game, 4, 4);
        let root = game.tree.root;
        // root has analysis, node 1 does not -> no stats at all
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(0.0, 0.5, 100),
            vec![testkit::move_info("E5", 0, 0.0, 0.5, 60, 0.6, None)],
        );
        game.set_current_node(n1).expect("jump");
        let report = generate_game_report(&game, THRESHOLDS, None);
        assert_eq!(report.black.num_moves, 0);
    }

    #[test]
    fn mainline_extends_beyond_current_node() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        let n1 = testkit::play(&mut game, 4, 4);
        testkit::play(&mut game, 2, 2);
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(0.0, 0.5, 100),
            vec![testkit::move_info("E5", 0, 0.0, 0.5, 60, 0.6, None)],
        );
        testkit::set_analysis(
            &mut game,
            n1,
            testkit::root_info(-1.0, 0.45, 100),
            vec![testkit::move_info("C3", 0, -1.0, 0.45, 50, 0.5, None)],
        );
        // even from the root, the whole main branch is reported
        game.set_current_node(root).expect("jump");
        let report = generate_game_report(&game, THRESHOLDS, None);
        // node 2 has no analysis -> skipped; node 1 counted
        assert_eq!(report.black.num_moves, 1);
        assert_eq!(report.white.num_moves, 0);
    }

    /// B plays a move whose parent candidate has the given order/loss.
    fn played_move_candidate_game(order: i32, cand_score_lead: f64) -> Game {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        let n1 = testkit::play(&mut game, 3, 3); // B D4 (the played move)
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(0.0, 0.5, 100),
            vec![
                testkit::move_info("E5", 0, 0.0, 0.5, 60, 0.6, None),
                testkit::move_info("D4", order, cand_score_lead, 0.45, 30, 0.3, None),
            ],
        );
        // the node's own analysis root score feeds tree.points_lost
        testkit::set_analysis(
            &mut game,
            n1,
            testkit::root_info(cand_score_lead, 0.45, 100),
            vec![testkit::move_info(
                "C3",
                0,
                cand_score_lead,
                0.45,
                50,
                0.5,
                None,
            )],
        );
        game.set_current_node(root).expect("jump to root");
        game
    }

    #[test]
    fn top5_requires_low_order_or_top_move() {
        // order 6 with only 0.3 points lost: cheap, but outside the top 5 ->
        // upstream ai.py:148-151 does not approve it
        let game = played_move_candidate_game(6, -0.3);
        let report = generate_game_report(&game, THRESHOLDS, None);
        assert_eq!(report.black.num_moves, 1);
        assert_eq!(report.black.ai_top5_matches, 0);
        assert_eq!(report.black.top_move_matches, 0); // E5 was the engine's #1

        // order 3 with 0.4 points lost: within the top 5 and < 0.5 loss ->
        // approved even though it is not the top move
        let game = played_move_candidate_game(3, -0.4);
        let report = generate_game_report(&game, THRESHOLDS, None);
        assert_eq!(report.black.num_moves, 1);
        assert_eq!(report.black.ai_top5_matches, 1);
        assert_eq!(report.black.top_move_matches, 0);

        // order 3 but 0.6 points lost: cheap-enough rank, too costly
        let game = played_move_candidate_game(3, -0.6);
        let report = generate_game_report(&game, THRESHOLDS, None);
        assert_eq!(report.black.ai_top5_matches, 0);
    }

    #[test]
    fn incomplete_parent_analysis_skips_top1_and_top5() {
        let mut game = two_move_game();
        let n1 = NodeId(1);
        // mark white's parent (node 1) analysis as not-completed
        game.tree.node_mut(n1).analysis.completed = false;
        let report = generate_game_report(&game, THRESHOLDS, None);
        // black's parent (root) is complete -> both counters advance
        assert_eq!(report.black.top_move_matches, 1);
        assert_eq!(report.black.ai_top5_matches, 1);
        // white's parent never finished -> neither counter advances
        assert_eq!(report.white.top_move_matches, 0);
        assert_eq!(report.white.ai_top5_matches, 0);
    }

    #[test]
    fn mainline_follows_raw_first_child_not_auto_undo_order() {
        let mut game = testkit::game(9);
        let root = game.tree.root;
        let n1 = testkit::play(&mut game, 4, 4); // B E5 — real main line
        let n2 = testkit::play(&mut game, 2, 2); // W C3
        game.set_current_node(root).expect("jump to root");
        let n3 = testkit::play(&mut game, 3, 3); // B D4 — teaching-mode retry
        game.tree.node_mut(n3).auto_undo = Some(false);
        // ordered_children(root) = [n3, n1] (auto_undo == Some(false) sorts
        // first), but the report must keep walking the raw children[0] == n1
        // (upstream ai.py:114-115)
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(0.0, 0.5, 100),
            vec![testkit::move_info("E5", 0, 0.0, 0.5, 60, 0.6, None)],
        );
        testkit::set_analysis(
            &mut game,
            n1,
            testkit::root_info(-0.1, 0.45, 100),
            vec![testkit::move_info("C3", 0, -0.1, 0.45, 50, 0.5, None)],
        );
        testkit::set_analysis(
            &mut game,
            n2,
            testkit::root_info(-0.2, 0.47, 100),
            vec![testkit::move_info("A1", 0, -0.2, 0.47, 50, 0.9, None)],
        );
        game.set_current_node(root).expect("jump to root");
        let report = generate_game_report(&game, THRESHOLDS, None);
        // E5 (n1) and C3 (n2) counted; the hoisted D4 branch (n3, analysed
        // nowhere) contributes nothing
        assert_eq!(report.black.num_moves, 1);
        assert_eq!(report.white.num_moves, 1);
        assert_eq!(report.black.top_move_matches, 1);
        assert_eq!(report.black.ai_top3_matches, 1);
        assert_eq!(report.black.ai_top5_matches, 1);
        let b_he = report.black.hawk_eye_score.expect("black hawk eye");
        assert!((0.0..=100.0).contains(&b_he));
        assert_eq!(report.white.top_move_matches, 1);
        assert_eq!(report.white.ai_top3_matches, 1);
        assert_eq!(report.white.ai_top5_matches, 1);
        let w_he = report.white.hawk_eye_score.expect("white hawk eye");
        assert!((0.0..=100.0).contains(&w_he));
        assert!(report.black.top_move_matches <= report.black.ai_top3_matches);
        assert!(report.black.ai_top3_matches <= report.black.ai_top5_matches);
    }
}
