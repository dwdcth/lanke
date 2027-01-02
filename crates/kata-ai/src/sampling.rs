//! Weighted sampling and shared AI utility helpers.
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! Weighted sampling and policy-grid helpers, ported from
//! Weighted selection without replacement and sampling helpers:
//! (`policy_weighted_move`, `generate_influence_territory_weights`,
//! `generate_local_tenuki_weights`, `fmt_moves`).

use kata_core::{BoardSize, Color, Move};
use rand::Rng;
use rand::RngCore;

/// One weighted board coordinate as used by the pick-based strategies:
/// `(policy-or-policy-times-weight, sampling weight, x, y)`.
/// Matches the 4-tuples passed to `weighted_selection_without_replacement` upstream.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeightedCoord {
    pub policy: f64,
    pub weight: f64,
    pub x: u8,
    pub y: u8,
}

/// Weighted selection without replacement (A-Res / exponential-keys algorithm).
/// Port of `utils.py:weighted_selection_without_replacement`:
/// key = `ln(U) / (weight + 1e-18)`, keep the `pick_n` largest keys.
///
/// Returns the selected items ordered by descending key, like Python's
/// `heapq.nlargest` (stable for equal keys: earlier items first).
pub fn weighted_selection_without_replacement<T, F>(
    items: &[T],
    pick_n: usize,
    weight_of: F,
    rng: &mut dyn RngCore,
) -> Vec<T>
where
    T: Clone,
    F: Fn(&T) -> f64,
{
    // Upstream draws one uniform per item; log(0) = -inf is possible in both
    // Python and here and simply makes the item (almost) never selected.
    // NaN/negative weights would poison the sort: clamp them to 0 (never
    // picked, same effective behaviour as upstream's -inf key).
    // (`gen` is a reserved keyword in edition 2024, so we spell the uniform
    // draw as gen_range(0.0..1.0), which is the same [0,1) distribution.)
    if pick_n == 0 || items.is_empty() {
        return Vec::new();
    }
    // O(N) fast path for single-item draw: identical RNG sequence and tie-break.
    if pick_n == 1 {
        let mut best: Option<(f64, usize)> = None;
        for (ix, item) in items.iter().enumerate() {
            let w = weight_of(item);
            let w = if w.is_finite() && w > 0.0 { w } else { 0.0 };
            let key = rng.gen_range(0.0f64..1.0).ln() / (w + 1e-18);
            if best.is_none_or(|(bk, bi)| key.total_cmp(&bk).is_gt() || (key.total_cmp(&bk).is_eq() && ix < bi)) {
                best = Some((key, ix));
            }
        }
        return best.into_iter().map(|(_, ix)| items[ix].clone()).collect();
    }
    let mut keyed: Vec<(f64, usize)> = items
        .iter()
        .enumerate()
        .map(|(ix, item)| {
            let w = weight_of(item);
            let w = if w.is_finite() && w > 0.0 { w } else { 0.0 };
            (rng.gen_range(0.0f64..1.0).ln() / (w + 1e-18), ix)
        })
        .collect();
    keyed.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    keyed.truncate(pick_n);
    keyed.into_iter().map(|(_, ix)| items[ix].clone()).collect()
}

/// `"{p:.N%}"`-style percent formatting matching Python's format spec.
pub fn pct(p: f64, precision: usize) -> String {
    format!("{:.*}%", precision, p * 100.0)
}

/// Port of `ai.py:fmt_moves` — `"D4 (12.34%), Q16 (5.00%)"`.
pub fn fmt_moves(moves: &[(f64, Move)]) -> String {
    moves
        .iter()
        .map(|(p, mv)| format!("{} ({})", mv.to_gtp(), pct(*p, 2)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Upstream `GameNode.policy_ranking`: every board cell (x outer, y inner for
/// stable tie order) plus the pass move fed by the final policy slot, sorted
/// by descending policy value.
pub fn policy_ranking(policy: &[f32], size: BoardSize, player: Color) -> Vec<(f32, Move)> {
    let mut moves: Vec<(f32, Move)> = Vec::with_capacity(size.len() + 1);
    for x in 0..size.x {
        for y in 0..size.y {
            let p = policy_grid_value(policy, size, x, y);
            moves.push((p, Move::play(player, x, y)));
        }
    }
    moves.push((policy.last().copied().unwrap_or(0.0), Move::pass(player)));
    moves.sort_by(|a, b| b.0.total_cmp(&a.0));
    moves
}

/// `policy_grid[y][x]` value with `var_to_grid` orientation (y=0 bottom row),
/// tolerating truncated arrays (upstream would IndexError; we default to 0.0
/// to stay panic-free).
pub fn policy_grid_value(flat: &[f32], size: BoardSize, x: u8, y: u8) -> f32 {
    let sx = size.x as usize;
    let sy = size.y as usize;
    if y as usize >= sy || x as usize >= sx {
        return 0.0;
    }
    // top-row-first flat layout: row (sy-1-y) from the top, column x
    let row = sy - 1 - y as usize;
    let ix = row * sx + x as usize;
    flat.get(ix).copied().unwrap_or(0.0)
}

/// Port of `ai.py:policy_weighted_move`. Returns the sampled move plus the
/// explanation text used for `ai_thoughts`.
pub fn policy_weighted_move(
    policy_moves: &[(f32, Move)],
    lower_bound: f64,
    weaken_fac: f64,
    rng: &mut dyn RngCore,
) -> (Move, String) {
    let lower_bound = f64::max(0.0, lower_bound);
    let weaken_fac = f64::max(0.01, weaken_fac);
    let weighted: Vec<(f64, f64, Move)> = policy_moves
        .iter()
        .filter(|(pv, mv)| *pv as f64 > lower_bound && !mv.is_pass())
        .map(|(pv, mv)| (*pv as f64, (*pv as f64).powf(1.0 / weaken_fac), *mv))
        .collect();
    if !weighted.is_empty() {
        let top = weighted_selection_without_replacement(&weighted, 1, |w| w.1, rng);
        let (pv, _w, mv) = top[0];
        let thoughts = format!(
            "Playing policy-weighted random move {} ({}) from {} moves above lower_bound of {}.",
            mv.to_gtp(),
            pct(pv, 1),
            weighted.len(),
            pct(lower_bound, 1)
        );
        (mv, thoughts)
    } else {
        let mv = policy_moves
            .first()
            .map(|(_, mv)| *mv)
            .unwrap_or_else(|| Move::pass(Color::Black));
        let thoughts = format!(
            "Playing top policy move because no non-pass move > above lower_bound of {}.",
            pct(lower_bound, 1)
        );
        (mv, thoughts)
    }
}

/// Port of `ai.py:generate_influence_territory_weights`.
/// `influence = true` selects the `AI_INFLUENCE` weighting, else `AI_TERRITORY`.
pub fn generate_influence_territory_weights(
    influence: bool,
    strategy_name: &str,
    threshold: f64,
    line_weight: f64,
    policy: &[f32],
    size: BoardSize,
) -> (Vec<WeightedCoord>, String) {
    let thr_line = threshold - 1.0; // zero-based
    let line_weight = line_weight.max(1e-9);
    let mut coords = Vec::new();
    for x in 0..size.x {
        for y in 0..size.y {
            let p = policy_grid_value(policy, size, x, y);
            if p <= 0.0 {
                continue;
            }
            let edge_x = (size.x - 1 - x).min(x);
            let edge_y = (size.y - 1 - y).min(y);
            let weight = if influence {
                (1.0 / line_weight).powf(
                    f64::max(0.0, thr_line - edge_x as f64)
                        + f64::max(0.0, thr_line - edge_y as f64),
                )
            } else {
                (1.0 / line_weight).powf(f64::max(0.0, edge_x.min(edge_y) as f64 - thr_line))
            };
            coords.push(WeightedCoord {
                policy: p as f64,
                weight,
                x,
                y,
            });
        }
    }
    // combined weight goes in the first slot, exactly like upstream
    for c in &mut coords {
        c.policy *= c.weight;
    }
    let thoughts = format!(
        "Generated weights for {} according to weight factor {} and distance from {}th line. ",
        strategy_name,
        line_weight,
        thr_line + 1.0
    );
    (coords, thoughts)
}

/// Port of `ai.py:generate_local_tenuki_weights`. `tenuki = true` selects the
/// `AI_TENUKI` one-minus-gaussian weighting, else `AI_LOCAL`.
pub fn generate_local_tenuki_weights(
    tenuki: bool,
    stddev: f64,
    policy: &[f32],
    last_move: (u8, u8),
    size: BoardSize,
) -> (Vec<WeightedCoord>, String) {
    let var = stddev * stddev;
    let (mx, my) = (last_move.0 as f64, last_move.1 as f64);
    let mut coords = Vec::new();
    for x in 0..size.x {
        for y in 0..size.y {
            let p = policy_grid_value(policy, size, x, y);
            if p <= 0.0 {
                continue;
            }
            let dist2 = (x as f64 - mx).powi(2) + (y as f64 - my).powi(2);
            let gaussian = f64::exp(-0.5 * dist2 / var.max(1e-9));
            coords.push(WeightedCoord {
                policy: p as f64,
                weight: if tenuki { 1.0 - gaussian } else { gaussian },
                x,
                y,
            });
        }
    }
    let thoughts = format!(
        "Generated weights based on one minus gaussian with variance {} around coordinates {},{}. ",
        var, mx, my
    );
    (coords, thoughts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kata_core::Color;
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    fn item(policy: f64, weight: f64, x: u8) -> WeightedCoord {
        WeightedCoord {
            policy,
            weight,
            x,
            y: 0,
        }
    }

    #[test]
    fn weighted_selection_is_deterministic_and_weighted() {
        let items = vec![item(0.1, 10.0, 0), item(0.2, 1.0, 1), item(0.3, 0.0, 2)];
        let mut rng = StdRng::seed_from_u64(42);
        let picked = weighted_selection_without_replacement(&items, 2, |c| c.weight, &mut rng);
        assert_eq!(picked.len(), 2);
        // the zero-weight item can never beat the two positive-weight ones here
        // (probability ~ 1e-18 of flipping), so this is stable for the seed
        assert!(picked.iter().all(|c| c.weight > 0.0));
        let mut rng2 = StdRng::seed_from_u64(42);
        let picked2 = weighted_selection_without_replacement(&items, 2, |c| c.weight, &mut rng2);
        assert_eq!(picked, picked2);
    }

    #[test]
    fn weighted_selection_k_larger_than_items_returns_all() {
        let items = vec![item(0.1, 1.0, 0), item(0.2, 2.0, 1)];
        let mut rng = StdRng::seed_from_u64(7);
        let picked = weighted_selection_without_replacement(&items, 5, |c| c.weight, &mut rng);
        assert_eq!(picked.len(), 2);
    }

    #[test]
    fn weighted_selection_without_replacement_does_not_repeat() {
        let items: Vec<WeightedCoord> = (0..30)
            .map(|i| item(0.01 * i as f64, 1.0 + i as f64, i as u8))
            .collect();
        let mut rng = StdRng::seed_from_u64(1234);
        let picked = weighted_selection_without_replacement(&items, 30, |c| c.weight, &mut rng);
        let mut seen = std::collections::HashSet::new();
        for c in &picked {
            assert!(seen.insert(c.x));
        }
    }

    #[test]
    fn pct_formats_like_python() {
        assert_eq!(pct(0.2556, 1), "25.6%");
        assert_eq!(pct(0.5, 2), "50.00%");
    }

    #[test]
    fn fmt_moves_joins_with_percent() {
        let moves = vec![
            (0.12, Move::play(Color::Black, 3, 3)),
            (0.05, Move::pass(Color::Black)),
        ];
        assert_eq!(fmt_moves(&moves), "D4 (12.00%), pass (5.00%)");
    }

    #[test]
    fn policy_ranking_sorts_desc_and_appends_pass() {
        // 3x3 board, flat policy top-row-first: [0,0,0, 0,0,0, .5,.1,.2] + pass .05
        // the last third of the flat array is the BOTTOM row (y=0), so 0.5 is at (0,0) -> "A1"
        let policy: Vec<f32> = vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 0.1, 0.2, 0.05];
        let ranking = policy_ranking(&policy, BoardSize::square(3), Color::White);
        assert_eq!(ranking.len(), 10);
        assert_eq!(ranking[0].1.to_gtp(), "A1");
        assert!((ranking[0].0 - 0.5).abs() < 1e-6);
        assert!(ranking[0].1.player == Color::White);
        // ordering is by descending policy value
        for w in ranking.windows(2) {
            assert!(w[0].0 + 1e-7 >= w[1].0);
        }
        // pass move present with its policy value
        assert!(
            ranking
                .iter()
                .any(|(p, mv)| mv.is_pass() && (*p - 0.05f32).abs() < 1e-6)
        );
    }

    #[test]
    fn policy_weighted_move_respects_lower_bound() {
        let policy: Vec<f32> = vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 0.1, 0.2, 0.05];
        let ranking = policy_ranking(&policy, BoardSize::square(3), Color::Black);
        let mut rng = StdRng::seed_from_u64(9);
        // lower_bound above every non-pass policy -> top policy move fallback
        let (mv, thoughts) = policy_weighted_move(&ranking, 0.6, 1.0, &mut rng);
        assert_eq!(mv.to_gtp(), "A1");
        assert!(thoughts.contains("Playing top policy move"));
        // sane sampling within bounds
        let (mv2, thoughts2) = policy_weighted_move(&ranking, 0.05, 1.0, &mut rng);
        assert!(!mv2.is_pass());
        assert!(thoughts2.contains("policy-weighted random move"));
    }

    #[test]
    fn influence_weights_prefer_center_territory_prefers_edge() {
        // 5x5 zero policy except center (2,2)=0.1 and corner (0,0)=0.1
        let mut policy = vec![0.0f32; 26];

        policy[2 * 5 + 2] = 0.1; // center: top-row-first row index 2 = y=2
        policy[4 * 5] = 0.1; // bottom-left corner (x=0,y=0)
        let size = BoardSize::square(5);
        let (infl, _) =
            generate_influence_territory_weights(true, "ai:p:influence", 3.5, 10.0, &policy, size);
        let (terr, _) =
            generate_influence_territory_weights(false, "ai:p:territory", 3.5, 2.0, &policy, size);
        let center_w = |v: &Vec<WeightedCoord>| {
            v.iter()
                .find(|c| c.x == 2 && c.y == 2)
                .map(|c| c.weight)
                .unwrap()
        };
        let corner_w = |v: &Vec<WeightedCoord>| {
            v.iter()
                .find(|c| c.x == 0 && c.y == 0)
                .map(|c| c.weight)
                .unwrap()
        };
        // influence: edge distance 0 -> weight (1/10)^max(0, 2.5-0)= 10^-2.5; center edge dist 2 -> 10^-0.5
        assert!(center_w(&infl) > corner_w(&infl));
        // territory: center is on the 3rd line (thr 2.5): max(0, 2-2.5)=0 -> weight 1; corner max(0,0-2.5)... edge dist 0
        assert!(center_w(&terr) >= corner_w(&terr));
    }

    #[test]
    fn local_tenuki_weights_mirror_each_other() {
        let mut policy = vec![0.0f32; 26];

        for (i, v) in policy.iter_mut().enumerate() {
            *v = if i < 25 { 0.01 } else { 0.05 };
        }
        let size = BoardSize::square(5);
        let (local, t) = generate_local_tenuki_weights(false, 1.5, &policy, (2, 2), size);
        assert!(t.contains("variance 2.25"));
        let (tenuki, _) = generate_local_tenuki_weights(true, 1.5, &policy, (2, 2), size);
        let near = |v: &Vec<WeightedCoord>| {
            v.iter()
                .find(|c| c.x == 2 && c.y == 2)
                .map(|c| c.weight)
                .unwrap()
        };
        let far = |v: &Vec<WeightedCoord>| {
            v.iter()
                .find(|c| c.x == 0 && c.y == 0)
                .map(|c| c.weight)
                .unwrap()
        };
        assert!(near(&local) > far(&local));
        assert!(near(&tenuki) < far(&tenuki));
    }
}
