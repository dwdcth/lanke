//! L2 KataGo deep analysis archive (`games_ext[EXT_AI_EVAL]`) and debiasing
//! feature extractor (`avg_delta_stdev`, 3-stage ACPL, `top1_match_ratio`,
//! quantized `i8` ownership snapshots), plus instant tree hydration.
//!
//! Pure Rust with zero `tokio` dependency and zero second KataGo process:
//! extracts directly from an already-analyzed `kata_core::GameTree`.

use kata_core::{Color, GameTree, Move, MoveInfo, NodeId, RootInfo, mainline_sig};
use serde::{Deserialize, Serialize};

use crate::schema::now_unix_ms;

#[derive(Debug, Clone, Copy)]
pub struct L2EvalConfig {
    pub opening_end_ply: usize,
    pub middlegame_end_ply: usize,
    pub stdev_max_ply: usize,
    pub single_move_loss_cap: f32,
    pub acpl_garbage_wr_margin: f32,
    pub stdev_competitive_margin: f32,
    pub max_loss_for_stdev: f32,
    pub candidate_loss_window: f32,
    pub min_candidate_visits: u32,
    pub keep_top_candidates: usize,
    pub store_ownership_checkpoints: bool,
}

impl Default for L2EvalConfig {
    fn default() -> Self {
        Self {
            opening_end_ply: 50,
            middlegame_end_ply: 150,
            stdev_max_ply: 180,
            single_move_loss_cap: 30.0,
            acpl_garbage_wr_margin: 0.02,
            stdev_competitive_margin: 0.05,
            max_loss_for_stdev: 1.2,
            candidate_loss_window: 1.0,
            min_candidate_visits: 5,
            keep_top_candidates: 4,
            store_ownership_checkpoints: true,
        }
    }
}

/// Compact per-game KataGo archive persisted in `games_ext[EXT_AI_EVAL]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameAiEval {
    pub edition_id: u16,
    pub mainline_sig: String,
    pub visits_per_turn: u32,
    pub board_x: u8,
    pub board_y: u8,
    pub turns: Vec<TurnAiCompact>,
    /// Key-turn ownership snapshots quantized from `[-1.0, 1.0]` to `i8 [-100, 100]`.
    pub ownership_snapshots: Vec<(u16, Vec<i8>)>,
    pub updated_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TurnAiCompact {
    pub black_winrate: f32,
    pub black_score_lead: f32,
    pub score_stdev: f32,
    /// Point loss of the played move leaving this turn (`0.0` for the terminal node).
    pub point_loss: f32,
    /// Rank of the played move among KataGo candidates (`0` = top choice, `u16::MAX` = absent).
    pub played_order: u16,
    pub candidates: Vec<CandidateCompact>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CandidateCompact {
    /// `0xFF` denotes pass.
    pub mv_x: u8,
    pub mv_y: u8,
    pub visits: u32,
    pub black_winrate: f32,
    pub black_score_lead: f32,
    pub score_stdev: f32,
}

/// Per-side L2 style patch merged into `PerGameStyleVec` without modifying L1 fields.
/// Empty stages emit `f32::NAN`, matching `aggregator.rs` `is_finite()` gating.
#[derive(Debug, Clone, Copy)]
pub struct L2StylePatch {
    pub avg_delta_stdev: f32,
    pub opening_acpl: f32,
    pub middlegame_acpl: f32,
    pub endgame_acpl: f32,
    pub top1_match_ratio: f32,
}

impl Default for L2StylePatch {
    fn default() -> Self {
        Self {
            avg_delta_stdev: f32::NAN,
            opening_acpl: f32::NAN,
            middlegame_acpl: f32::NAN,
            endgame_acpl: f32::NAN,
            top1_match_ratio: f32::NAN,
        }
    }
}

#[derive(Default)]
struct SideL2Accum {
    open_loss_sum: f64,
    open_cnt: u32,
    mid_loss_sum: f64,
    mid_cnt: u32,
    end_loss_sum: f64,
    end_cnt: u32,

    top1_hits: u32,
    eval_plies: u32,

    delta_stdev_sum: f64,
    delta_stdev_cnt: u32,
}

impl SideL2Accum {
    fn finalize(&self) -> L2StylePatch {
        let mean_or_nan = |sum: f64, cnt: u32| -> f32 {
            if cnt > 0 {
                (sum / f64::from(cnt)) as f32
            } else {
                f32::NAN
            }
        };
        L2StylePatch {
            avg_delta_stdev: mean_or_nan(self.delta_stdev_sum, self.delta_stdev_cnt),
            opening_acpl: mean_or_nan(self.open_loss_sum, self.open_cnt),
            middlegame_acpl: mean_or_nan(self.mid_loss_sum, self.mid_cnt),
            endgame_acpl: mean_or_nan(self.end_loss_sum, self.end_cnt),
            top1_match_ratio: if self.eval_plies > 0 {
                self.top1_hits as f32 / self.eval_plies as f32
            } else {
                f32::NAN
            },
        }
    }
}

/// Walk the canonical mainline (`children.first()`, matching `kata_core::mainline_sig`).
pub fn collect_mainline_nodes(tree: &GameTree) -> Vec<NodeId> {
    let mut nodes = vec![tree.root];
    let mut cur = tree.root;
    while let Some(&next) = tree.node(cur).children.first() {
        nodes.push(next);
        cur = next;
    }
    nodes
}

/// Extract a compact `GameAiEval` and per-side L2 style patches from a fully
/// analyzed `GameTree`. Returns `None` if the tree has no moves or any mainline
/// node is missing `analysis.root`.
pub fn extract_l2_from_analyzed_tree(
    tree: &GameTree,
    edition_id: u16,
    cfg: &L2EvalConfig,
) -> Option<(GameAiEval, L2StylePatch, L2StylePatch)> {
    let nodes = collect_mainline_nodes(tree);
    if nodes.len() < 2 {
        return None;
    }
    // Require complete mainline root analysis before persisting an L2 archive.
    let mut min_visits = u64::MAX;
    for &nid in &nodes {
        let root = tree.node(nid).analysis.root.as_ref()?;
        min_visits = min_visits.min(root.visits);
    }
    let visits_per_turn = min_visits.min(u64::from(u32::MAX)) as u32;
    let last_turn_idx = nodes.len() - 1;

    let mut black_acc = SideL2Accum::default();
    let mut white_acc = SideL2Accum::default();
    let mut compact_turns = Vec::with_capacity(nodes.len());
    let mut ownership_snapshots = Vec::new();

    for t in 0..nodes.len() {
        let cur_node = tree.node(nodes[t]);
        let cur_root = cur_node.analysis.root.as_ref()?;

        if cfg.store_ownership_checkpoints
            && (t == 70 || t == last_turn_idx || t % 50 == 0)
            && let Some(own) = cur_node.analysis.ownership.as_ref()
        {
            let quantized: Vec<i8> = own
                .iter()
                .map(|&v| (v.clamp(-1.0, 1.0) * 100.0).round() as i8)
                .collect();
            ownership_snapshots.push((t.min(usize::from(u16::MAX)) as u16, quantized));
        }

        let mut sorted_cands: Vec<&MoveInfo> = cur_node.analysis.moves.values().collect();
        sorted_cands.sort_by(|a, b| {
            let oa = if a.order < 0 { i32::MAX } else { a.order };
            let ob = if b.order < 0 { i32::MAX } else { b.order };
            oa.cmp(&ob).then_with(|| b.visits.cmp(&a.visits))
        });

        let compact_cands: Vec<CandidateCompact> = sorted_cands
            .iter()
            .take(cfg.keep_top_candidates)
            .map(|m| {
                let (mv_x, mv_y) = Move::from_gtp(&m.move_gtp, Color::Black)
                    .ok()
                    .and_then(|mv| mv.coords)
                    .map_or((0xFF, 0xFF), |c| (c.x, c.y));
                CandidateCompact {
                    mv_x,
                    mv_y,
                    visits: m.visits.min(u64::from(u32::MAX)) as u32,
                    black_winrate: m.winrate as f32,
                    black_score_lead: m.score_lead as f32,
                    score_stdev: m.score_stdev as f32,
                }
            })
            .collect();

        if t == last_turn_idx {
            compact_turns.push(TurnAiCompact {
                black_winrate: cur_root.winrate as f32,
                black_score_lead: cur_root.score_lead as f32,
                score_stdev: cur_root.score_stdev as f32,
                point_loss: 0.0,
                played_order: u16::MAX,
                candidates: compact_cands,
            });
            break;
        }

        let next_node = tree.node(nodes[t + 1]);
        let next_root = next_node.analysis.root.as_ref()?;
        let Some(played_mv) = next_node.primary_move() else {
            compact_turns.push(TurnAiCompact {
                black_winrate: cur_root.winrate as f32,
                black_score_lead: cur_root.score_lead as f32,
                score_stdev: cur_root.score_stdev as f32,
                point_loss: 0.0,
                played_order: u16::MAX,
                candidates: compact_cands,
            });
            continue;
        };

        let player = played_mv.player;
        let sign: f64 = match player {
            Color::Black => 1.0,
            Color::White => -1.0,
        };
        let played_gtp = played_mv.to_gtp();
        let matched_cand = sorted_cands
            .iter()
            .copied()
            .find(|m| m.move_gtp.eq_ignore_ascii_case(&played_gtp));
        let played_order = matched_cand
            .and_then(|m| (m.order >= 0).then(|| m.order.min(i32::from(u16::MAX) - 1) as u16))
            .unwrap_or(u16::MAX);

        let raw_loss = sign * (cur_root.score_lead - next_root.score_lead);
        let point_loss = if played_order == 0 {
            0.0
        } else {
            raw_loss.clamp(0.0, f64::from(cfg.single_move_loss_cap))
        };

        if !played_mv.is_pass() {
            let player_wr_before = match player {
                Color::Black => cur_root.winrate,
                Color::White => 1.0 - cur_root.winrate,
            };
            let acc = match player {
                Color::Black => &mut black_acc,
                Color::White => &mut white_acc,
            };

            let acpl_lo = f64::from(cfg.acpl_garbage_wr_margin);
            if player_wr_before >= acpl_lo && player_wr_before <= 1.0 - acpl_lo {
                acc.eval_plies += 1;
                if played_order == 0 {
                    acc.top1_hits += 1;
                }
                if t < cfg.opening_end_ply {
                    acc.open_loss_sum += point_loss;
                    acc.open_cnt += 1;
                } else if t < cfg.middlegame_end_ply {
                    acc.mid_loss_sum += point_loss;
                    acc.mid_cnt += 1;
                } else {
                    acc.end_loss_sum += point_loss;
                    acc.end_cnt += 1;
                }
            }

            let stdev_lo = f64::from(cfg.stdev_competitive_margin);
            if t < cfg.stdev_max_ply
                && point_loss <= f64::from(cfg.max_loss_for_stdev)
                && player_wr_before >= stdev_lo
                && player_wr_before <= 1.0 - stdev_lo
                && !sorted_cands.is_empty()
            {
                let top1 = sorted_cands[0];
                let best_player_score = sign * top1.score_lead;
                let mut weighted_stdev_sum = 0.0_f64;
                let mut weight_sum = 0.0_f64;
                let mut near_optimal_count = 0usize;

                for &m in &sorted_cands {
                    let m_player_score = sign * m.score_lead;
                    let loss_vs_top1 = best_player_score - m_player_score;
                    if m.order == 0
                        || (loss_vs_top1 <= f64::from(cfg.candidate_loss_window)
                            && m.visits >= u64::from(cfg.min_candidate_visits))
                    {
                        let w = m.visits.max(1) as f64;
                        weighted_stdev_sum += w * m.score_stdev;
                        weight_sum += w;
                        near_optimal_count += 1;
                    }
                }

                let is_forced_single_choice = near_optimal_count <= 1 && played_order == 0;
                if !is_forced_single_choice && weight_sum > 0.0 {
                    let ref_stdev = weighted_stdev_sum / weight_sum;
                    let delta = match matched_cand {
                        Some(m) if m.visits >= u64::from(cfg.min_candidate_visits) => {
                            m.score_stdev - ref_stdev
                        }
                        _ => next_root.score_stdev - cur_root.score_stdev,
                    };
                    if delta.is_finite() {
                        acc.delta_stdev_sum += delta;
                        acc.delta_stdev_cnt += 1;
                    }
                }
            }
        }

        compact_turns.push(TurnAiCompact {
            black_winrate: cur_root.winrate as f32,
            black_score_lead: cur_root.score_lead as f32,
            score_stdev: cur_root.score_stdev as f32,
            point_loss: point_loss as f32,
            played_order,
            candidates: compact_cands,
        });
    }

    let eval = GameAiEval {
        edition_id,
        mainline_sig: mainline_sig(tree),
        visits_per_turn,
        board_x: tree.board_size.x,
        board_y: tree.board_size.y,
        turns: compact_turns,
        ownership_snapshots,
        updated_ms: now_unix_ms(),
    };
    Some((eval, black_acc.finalize(), white_acc.finalize()))
}

/// Populate missing `node.analysis` slots along the mainline from a cached
/// `GameAiEval` without overwriting existing analysis. Returns hydrated node count.
pub fn hydrate_tree_from_ai_eval(tree: &mut GameTree, eval: &GameAiEval) -> usize {
    if eval.mainline_sig != mainline_sig(tree) {
        return 0;
    }
    let nodes = collect_mainline_nodes(tree);
    if nodes.len() != eval.turns.len() {
        return 0;
    }
    let mut hydrated = 0usize;
    for (t, &nid) in nodes.iter().enumerate() {
        let existing = &tree.node(nid).analysis;
        if existing.root.is_some() || !existing.moves.is_empty() {
            continue;
        }
        let turn = &eval.turns[t];
        let next_player = tree.next_player(nid);
        let cur_player_str = next_player.as_str().to_string();
        let own = eval
            .ownership_snapshots
            .iter()
            .find(|(idx, _)| usize::from(*idx) == t)
            .map(|(_, q)| q.iter().map(|&v| f32::from(v) / 100.0).collect());

        let node = tree.node_mut(nid);
        node.analysis.root = Some(RootInfo {
            current_player: cur_player_str,
            winrate: f64::from(turn.black_winrate),
            score_lead: f64::from(turn.black_score_lead),
            score_stdev: f64::from(turn.score_stdev),
            visits: u64::from(eval.visits_per_turn),
            ..RootInfo::default()
        });
        node.analysis.moves.clear();
        for (ord, cand) in turn.candidates.iter().enumerate() {
            let mv = if cand.mv_x == 0xFF && cand.mv_y == 0xFF {
                Move::pass(next_player)
            } else {
                Move::play(next_player, cand.mv_x, cand.mv_y)
            };
            let gtp = mv.to_gtp();
            node.analysis.moves.insert(
                gtp.clone(),
                MoveInfo {
                    move_gtp: gtp,
                    visits: u64::from(cand.visits),
                    winrate: f64::from(cand.black_winrate),
                    score_lead: f64::from(cand.black_score_lead),
                    score_stdev: f64::from(cand.score_stdev),
                    order: ord as i32,
                    ..MoveInfo::default()
                },
            );
        }
        node.analysis.ownership = own;
        node.analysis.completed = true;
        hydrated += 1;
    }
    hydrated
}
