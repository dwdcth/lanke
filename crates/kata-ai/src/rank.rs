//! Upstream-Source: katrain/core/constants.py (calibrated Elo tables) + ai.py interp
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! Calibrated Elo/rank tables and interpolation helpers, ported 1:1 from
//! `katrain/core/constants.py` (v1.21.0) and `katrain/core/ai.py`.
//!
//! All numeric constants are copied verbatim from upstream — do not tweak them
//! by hand; re-diff against `.ref/katrain/katrain/core/constants.py` instead.

use kata_core::Lang;

/// Elo -> kyu calibration table (kyu rank: 18 = 18 kyu, -4 = 4 dan).
/// Upstream: `CALIBRATED_RANK_ELO`.
pub const CALIBRATED_RANK_ELO: &[(f64, f64)] = &[
    (-21.679482223451032, 18.0),
    (42.60243194422105, 17.0),
    (106.88434611189314, 16.0),
    (171.16626027956522, 15.0),
    (235.44817444723742, 14.0),
    (299.7300886149095, 13.0),
    (364.0120027825817, 12.0),
    (428.2939169502538, 11.0),
    (492.5758311179259, 10.0),
    (556.8577452855981, 9.0),
    (621.1396594532702, 8.0),
    (685.4215736209424, 7.0),
    (749.7034877886144, 6.0),
    (813.9854019562865, 5.0),
    (878.2673161239586, 4.0),
    (942.5492302916308, 3.0),
    (1006.8311444593029, 2.0),
    (1071.113058626975, 1.0),
    (1135.3949727946472, 0.0),
    (1199.6768869623193, -1.0),
    (1263.9588011299913, -2.0),
    (1700.0, -4.0),
];

/// Upstream: `AI_WEIGHTED_ELO` — (weaken_fac, elo).
pub const AI_WEIGHTED_ELO: &[(f64, f64)] = &[
    (0.5, 1591.5718897531551),
    (1.0, 1269.9896556526198),
    (1.25, 1042.25179764667),
    (1.5, 848.9410084463602),
    (1.75, 630.1483212024823),
    (2.0, 575.3637091858013),
    (2.5, 410.9747543504796),
    (3.0, 219.8667371799533),
];

/// Upstream: `AI_SCORELOSS_ELO` — (strength, elo).
pub const AI_SCORELOSS_ELO: &[(f64, f64)] = &[
    (0.0, 539.0),
    (0.05, 625.0),
    (0.1, 859.0),
    (0.2, 1035.0),
    (0.3, 1201.0),
    (0.4, 1299.0),
    (0.5, 1346.0),
    (0.75, 1374.0),
    (1.0, 1386.0),
];

/// Elo grid for one pick-based strategy: (pick_frac axis, pick_n axis, matrix).
/// `matrix[pick_n_index][pick_frac_index]`, matching upstream
/// `interp2d((xs, ys, matrix), x=pick_frac, y=pick_n)`.
pub type EloGrid = (&'static [f64], &'static [f64], &'static [&'static [f64]]);

const PICK_FRAC_AXIS: &[f64] = &[0.0, 0.05, 0.1, 0.2, 0.3, 0.5, 0.75, 1.0];
const PICK_N_AXIS: &[f64] = &[0.0, 5.0, 10.0, 15.0, 25.0, 50.0];

/// Upstream: `AI_LOCAL_ELO_GRID`.
pub const AI_LOCAL_ELO_GRID: EloGrid = (
    PICK_FRAC_AXIS,
    PICK_N_AXIS,
    &[
        &[
            -204.0, 791.0, 1154.0, 1372.0, 1402.0, 1473.0, 1700.0, 1700.0,
        ],
        &[
            174.0, 1094.0, 1191.0, 1384.0, 1435.0, 1522.0, 1700.0, 1700.0,
        ],
        &[
            619.0, 1155.0, 1323.0, 1390.0, 1450.0, 1558.0, 1700.0, 1700.0,
        ],
        &[
            975.0, 1289.0, 1332.0, 1401.0, 1461.0, 1575.0, 1700.0, 1700.0,
        ],
        &[
            1344.0, 1348.0, 1358.0, 1467.0, 1477.0, 1616.0, 1700.0, 1700.0,
        ],
        &[
            1425.0, 1474.0, 1489.0, 1524.0, 1571.0, 1700.0, 1700.0, 1700.0,
        ],
    ],
);

/// Upstream: `AI_TENUKI_ELO_GRID`.
pub const AI_TENUKI_ELO_GRID: EloGrid = (
    PICK_FRAC_AXIS,
    PICK_N_AXIS,
    &[
        &[47.0, 335.0, 530.0, 678.0, 830.0, 1070.0, 1376.0, 1700.0],
        &[99.0, 469.0, 546.0, 707.0, 855.0, 1090.0, 1413.0, 1700.0],
        &[327.0, 513.0, 605.0, 745.0, 875.0, 1110.0, 1424.0, 1700.0],
        &[429.0, 519.0, 620.0, 754.0, 900.0, 1130.0, 1435.0, 1700.0],
        &[492.0, 607.0, 682.0, 797.0, 1000.0, 1208.0, 1454.0, 1700.0],
        &[778.0, 830.0, 909.0, 949.0, 1169.0, 1461.0, 1483.0, 1700.0],
    ],
);

/// Upstream: `AI_TERRITORY_ELO_GRID`.
pub const AI_TERRITORY_ELO_GRID: EloGrid = (
    PICK_FRAC_AXIS,
    PICK_N_AXIS,
    &[
        &[34.0, 383.0, 566.0, 748.0, 980.0, 1264.0, 1527.0, 1700.0],
        &[131.0, 450.0, 586.0, 826.0, 995.0, 1280.0, 1537.0, 1700.0],
        &[291.0, 517.0, 627.0, 850.0, 1010.0, 1310.0, 1547.0, 1700.0],
        &[454.0, 526.0, 696.0, 870.0, 1038.0, 1340.0, 1590.0, 1700.0],
        &[491.0, 603.0, 747.0, 890.0, 1050.0, 1390.0, 1635.0, 1700.0],
        &[718.0, 841.0, 1039.0, 1076.0, 1332.0, 1523.0, 1700.0, 1700.0],
    ],
);

/// Upstream: `AI_INFLUENCE_ELO_GRID`.
pub const AI_INFLUENCE_ELO_GRID: EloGrid = (
    PICK_FRAC_AXIS,
    PICK_N_AXIS,
    &[
        &[217.0, 439.0, 572.0, 768.0, 960.0, 1227.0, 1449.0, 1521.0],
        &[302.0, 551.0, 580.0, 800.0, 1028.0, 1257.0, 1470.0, 1529.0],
        &[388.0, 572.0, 619.0, 839.0, 1077.0, 1305.0, 1490.0, 1561.0],
        &[467.0, 591.0, 764.0, 878.0, 1097.0, 1390.0, 1530.0, 1591.0],
        &[539.0, 622.0, 815.0, 953.0, 1120.0, 1420.0, 1560.0, 1601.0],
        &[772.0, 912.0, 958.0, 1145.0, 1318.0, 1511.0, 1577.0, 1623.0],
    ],
);

/// Upstream: `AI_PICK_ELO_GRID`.
pub const AI_PICK_ELO_GRID: EloGrid = (
    PICK_FRAC_AXIS,
    PICK_N_AXIS,
    &[
        &[-533.0, -515.0, -355.0, 234.0, 650.0, 1147.0, 1546.0, 1700.0],
        &[-531.0, -450.0, -69.0, 347.0, 670.0, 1182.0, 1550.0, 1700.0],
        &[-450.0, -311.0, 140.0, 459.0, 693.0, 1252.0, 1555.0, 1700.0],
        &[-365.0, -82.0, 265.0, 508.0, 864.0, 1301.0, 1619.0, 1700.0],
        &[-113.0, 273.0, 363.0, 641.0, 983.0, 1486.0, 1700.0, 1700.0],
        &[514.0, 670.0, 870.0, 1128.0, 1305.0, 1550.0, 1700.0, 1700.0],
    ],
);

/// Index + clamped interpolation factor for a sorted ascending axis.
/// Port of upstream `ai.py:interp_ix` (advances while `lst[i+1] < x`, clamps `t` to `[0,1]`).
pub fn interp_ix(lst: &[f64], x: f64) -> (usize, f64) {
    if lst.len() < 2 {
        return (0, 0.0);
    }
    let mut i = 0usize;
    while i + 1 < lst.len() - 1 && lst[i + 1] < x {
        i += 1;
    }
    let span = lst[i + 1] - lst[i];
    let t = ((x - lst[i]) / span).clamp(0.0, 1.0);
    (i, t)
}

/// Piecewise-linear interpolation over `(x, y)` points, clamped at both ends.
/// Port of upstream `ai.py:interp1d`.
pub fn interp1d(points: &[(f64, f64)], x: f64) -> f64 {
    if points.is_empty() {
        return 0.0;
    }
    if points.len() == 1 {
        return points[0].1;
    }
    let xs: Vec<f64> = points.iter().map(|p| p.0).collect();
    let (i, t) = interp_ix(&xs, x);
    (1.0 - t) * points[i].1 + t * points[i + 1].1
}

/// Bilinear interpolation over a `grid[y_index][x_index]` table, clamped at the borders.
/// Port of upstream `ai.py:interp2d`.
pub fn interp2d(xs: &[f64], ys: &[f64], grid: &[&[f64]], x: f64, y: f64) -> f64 {
    if xs.len() < 2 || ys.len() < 2 || grid.len() < 2 {
        return 0.0;
    }
    let (i, t) = interp_ix(xs, x);
    let (j, s) = interp_ix(ys, y);
    let row_j = grid.get(j).copied().unwrap_or(&[]);
    let row_j1 = grid.get(j + 1).copied().unwrap_or(&[]);
    let m_ji = row_j.get(i).copied().unwrap_or(0.0);
    let m_ji1 = row_j.get(i + 1).copied().unwrap_or(0.0);
    let m_j1i = row_j1.get(i).copied().unwrap_or(0.0);
    let m_j1i1 = row_j1.get(i + 1).copied().unwrap_or(0.0);
    m_ji * (1.0 - t) * (1.0 - s) + m_ji1 * t * (1.0 - s) + m_j1i * (1.0 - t) * s + m_j1i1 * t * s
}

/// Convert a calibrated Elo to a KaTrain "rank" value (dan-style: `1 - kyu`),
/// exactly like `ai_rank_estimation`'s `interp1d(CALIBRATED_RANK_ELO, elo)` step.
pub fn elo_to_rank(elo: f64) -> f64 {
    1.0 - interp1d(CALIBRATED_RANK_ELO, elo)
}

pub fn format_rank_label(rank: f64, lang: Lang) -> String {
    if !rank.is_finite() {
        return "-".to_string();
    }
    let rounded = rank.round() as i32;
    if rounded >= 1 {
        format!("{rounded}{}", kata_core::tr(lang, "strength:dan"))
    } else {
        format!("{}{}", 1 - rounded, kata_core::tr(lang, "strength:kyu"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interp1d_hits_grid_nodes_exactly() {
        assert!((interp1d(AI_WEIGHTED_ELO, 1.0) - 1269.9896556526198).abs() < 1e-9);
        assert!((interp1d(AI_SCORELOSS_ELO, 0.0) - 539.0).abs() < 1e-9);
        assert!((interp1d(AI_SCORELOSS_ELO, 0.75) - 1374.0).abs() < 1e-9);
    }

    #[test]
    fn interp1d_interpolates_interior() {
        // midpoint between (0.5, 1591.5718897531551) and (1.0, 1269.9896556526198)
        let expected = (1591.5718897531551 + 1269.9896556526198) / 2.0;
        assert!((interp1d(AI_WEIGHTED_ELO, 0.75) - expected).abs() < 1e-9);
        // quarter point between (0.05, 625) and (0.1, 859)
        assert!((interp1d(AI_SCORELOSS_ELO, 0.0625) - (0.75 * 625.0 + 0.25 * 859.0)).abs() < 1e-9);
    }

    #[test]
    fn interp1d_clamps_at_boundaries() {
        assert!((interp1d(AI_SCORELOSS_ELO, -5.0) - 539.0).abs() < 1e-9);
        assert!((interp1d(AI_WEIGHTED_ELO, 10.0) - 219.8667371799533).abs() < 1e-9);
        assert!((interp1d(CALIBRATED_RANK_ELO, f64::NEG_INFINITY) - 18.0).abs() < 1e-9);
    }

    #[test]
    fn interp_ix_matches_upstream_scan() {
        let xs = [0.0, 0.05, 0.1, 0.2, 0.3, 0.5, 0.75, 1.0];
        assert_eq!(interp_ix(&xs, -1.0), (0, 0.0));
        assert_eq!(interp_ix(&xs, 0.05), (0, 1.0)); // exact node -> next segment start
        let (i, t) = interp_ix(&xs, 0.15);
        assert_eq!(i, 2);
        assert!((t - 0.5).abs() < 1e-12);
        let (i, t) = interp_ix(&xs, 2.0);
        assert_eq!(i, xs.len() - 2);
        assert!((t - 1.0).abs() < 1e-12);
    }

    #[test]
    fn interp2d_corners_and_center() {
        let (xs, ys, m) = AI_PICK_ELO_GRID;
        assert!((interp2d(xs, ys, m, 0.0, 0.0) - (-533.0)).abs() < 1e-9);
        assert!((interp2d(xs, ys, m, 1.0, 50.0) - 1700.0).abs() < 1e-9);
        assert!((interp2d(xs, ys, m, 0.0, 50.0) - 514.0).abs() < 1e-9);
        // center of four cells: m[0][2..4] x m[0..2]
        let expected = (-355.0 + 234.0 + -69.0 + 347.0) / 4.0;
        assert!((interp2d(xs, ys, m, 0.15, 2.5) - expected).abs() < 1e-9);
        // out-of-range clamps to the last segment end node (upstream verified)
        assert!((interp2d(xs, ys, m, 5.0, -3.0) - 1700.0).abs() < 1e-9);
    }

    #[test]
    fn elo_to_rank_maps_table_ends() {
        assert!((elo_to_rank(1700.0) - 5.0).abs() < 1e-9); // table cap kyu -4 (4 dan) -> rank 5
        assert!((elo_to_rank(-100.0) - (-17.0)).abs() < 1e-9); // 18 kyu
        // 1035 elo (scoreloss strength 0.2) lies between kyu 2 and kyu 1 anchors
        let rank = elo_to_rank(1035.0);
        assert!(rank > 1.0 - 2.0 && rank < 1.0 - 1.0);
    }

    #[test]
    fn rank_labels_kyu_and_dan() {
        assert_eq!(format_rank_label(5.0, Lang::En), "5d");
        assert_eq!(format_rank_label(5.0, Lang::ZhCn), "5段");
        assert_eq!(format_rank_label(0.4, Lang::En), "1k");
        assert_eq!(format_rank_label(0.4, Lang::ZhCn), "1级");
        assert_eq!(format_rank_label(-17.2, Lang::En), "18k");
        assert_eq!(format_rank_label(-17.2, Lang::ZhCn), "18级");
        assert_eq!(format_rank_label(5.0, Lang::ZhTw), "5段");
        assert_eq!(format_rank_label(0.4, Lang::ZhTw), "1級");
        assert_eq!(format_rank_label(5.0, Lang::Jp), "5段");
        assert_eq!(format_rank_label(0.4, Lang::Jp), "1級");
        assert_eq!(format_rank_label(5.0, Lang::Ko), "5단");
        assert_eq!(format_rank_label(0.4, Lang::Ko), "1급");
        assert_eq!(format_rank_label(5.0, Lang::De), "5d");
        assert_eq!(format_rank_label(0.4, Lang::De), "1k");
        assert_eq!(format_rank_label(f64::NAN, Lang::En), "-");
    }

    #[test]
    fn elo_grids_have_consistent_shape() {
        for grid in [
            AI_LOCAL_ELO_GRID,
            AI_TENUKI_ELO_GRID,
            AI_TERRITORY_ELO_GRID,
            AI_INFLUENCE_ELO_GRID,
            AI_PICK_ELO_GRID,
        ] {
            assert_eq!(grid.1.len(), grid.2.len());
            for row in grid.2 {
                assert_eq!(grid.0.len(), row.len());
            }
        }
    }
}
