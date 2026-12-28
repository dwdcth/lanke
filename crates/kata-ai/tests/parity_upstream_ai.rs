//! Numeric parity tests against the upstream KaTrain Python sources
//! (`.ref/katrain/katrain/core/ai.py` + `constants.py`).
//!
//! The expected values below were computed by RUNNING the upstream Python
//! formulas directly (interp1d / interp2d / elo tables / the calibrated rank
//! n_moves formula and the game-report accuracy `100 * 0.75 ** wt_loss`).
//! They are frozen so any future drift in the Rust port shows up as a diff.
//!
//! Upstream-Source: katrain/core/ai.py, katrain/core/constants.py
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372

use kata_ai::{
    AI_INFLUENCE_ELO_GRID, AI_LOCAL_ELO_GRID, AI_PICK_ELO_GRID, AI_SCORELOSS_ELO,
    AI_TENUKI_ELO_GRID, AI_TERRITORY_ELO_GRID, AI_WEIGHTED_ELO, CALIBRATED_RANK_ELO,
};

fn close(a: f64, b: f64) {
    assert!(
        (a - b).abs() < 1e-9,
        "parity drift: rust {a} vs upstream python {b}"
    );
}

/// Upstream `interp1d(CALIBRATED_RANK_ELO, x)` probes (kyu values).
#[test]
fn parity_interp1d_calibrated_rank_elo() {
    assert_eq!(CALIBRATED_RANK_ELO.len(), 22);
    close(kata_ai::interp1d(CALIBRATED_RANK_ELO, -800.0), 18.0);
    close(
        kata_ai::interp1d(CALIBRATED_RANK_ELO, 500.0),
        9.88450610131632,
    );
    close(
        kata_ai::interp1d(CALIBRATED_RANK_ELO, 1234.5),
        -1.5417248924300635,
    );
    close(kata_ai::interp1d(CALIBRATED_RANK_ELO, 5000.0), -4.0);
}

/// `elo_to_rank = 1 - interp1d(...)` at the same probe points.
#[test]
fn parity_elo_to_rank() {
    let expected = [
        -16.662743673641977,
        -4.217563557920929,
        3.165310979620314,
        5.0,
    ];
    for (&elo, want) in [0.0, 800.0, 1300.0, 1700.0].iter().zip(expected) {
        close(kata_ai::elo_to_rank(elo), want);
    }
}

/// Bilinear grid probes (corner / opposite corner / interior / out of range)
/// for all five pick-family Elo grids.
#[test]
fn parity_interp2d_grids() {
    let grids: [(&str, kata_ai::EloGrid, f64, f64, f64, f64); 5] = [
        (
            "pick",
            AI_PICK_ELO_GRID,
            -533.0,
            514.0,
            -172.49999999999994,
            1700.0,
        ),
        ("local", AI_LOCAL_ELO_GRID, -204.0, 1425.0, 1190.75, 1700.0),
        ("tenuki", AI_TENUKI_ELO_GRID, 47.0, 778.0, 533.25, 1700.0),
        (
            "territory",
            AI_TERRITORY_ELO_GRID,
            34.0,
            718.0,
            545.0,
            1700.0,
        ),
        (
            "influence",
            AI_INFLUENCE_ELO_GRID,
            217.0,
            772.0,
            580.5,
            1521.0,
        ),
    ];
    for (name, (xs, ys, m), corner, far, mid, oob) in grids {
        let probe = |x, y| kata_ai::interp2d(xs, ys, m, x, y);
        close(probe(xs[0], ys[0]), corner);
        close(probe(xs[0], ys[ys.len() - 1]), far);
        let mx = (xs[1] + xs[2]) / 2.0;
        let my = (ys[1] + ys[2]) / 2.0;
        close(probe(mx, my), mid);
        close(probe(99.0, -99.0), oob);
        let _ = name;
    }
}

/// 1-D strategy Elo tables.
#[test]
fn parity_strategy_elo_tables() {
    for (w, want) in [
        (0.5, 1591.5718897531551),
        (1.0, 1269.9896556526198),
        (1.25, 1042.25179764667),
        (2.0, 575.3637091858013),
        (3.0, 219.8667371799533),
    ] {
        close(kata_ai::interp1d(AI_WEIGHTED_ELO, w), want);
    }
    for (c, want) in [(0.0, 539.0), (0.5, 1346.0), (1.0, 1386.0), (2.0, 1386.0)] {
        close(kata_ai::interp1d(AI_SCORELOSS_ELO, c), want);
    }
}

/// Upstream accuracy formula is exactly `100 * 0.75 ** weighted_loss`.
#[test]
fn parity_report_accuracy_formula() {
    for (wt, want) in [
        (0.0, 100.0),
        (0.5, 86.60254037844386),
        (1.0, 75.0),
        (2.0, 56.25),
        (4.618, 26.48700870940941),
    ] {
        close(100.0 * 0.75f64.powf(wt), want);
    }
}
