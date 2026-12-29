//! Phase 4 integration tests:
//! 1. L2 KataGo extraction math: positive/negative `avg_delta_stdev`, forced
//!    single choice -> NaN, garbage-time filtering, `played_order == 0` zero
//!    loss, fallback `root.score_stdev`, `i8` ownership quantization, and
//!    incomplete tree returning `None`.
//! 2. Atomic `put_game_ai_eval_and_backfill` preserving L1 fields and unlocking
//!    L2 radar `sharpness` & ACPLs after 3+ games, instant hydration without
//!    overwriting existing analysis, and zero orphan rows after `purge_game`.
//! 3. `EXT_COACH` JSON persistence, legacy migration compatibility, and
//!    `overwrite_edition_sgf` preserving AI/Coach on comment-only edits while
//!    invalidating them on mainline move changes.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use kata_core::{GameTree, MoveInfo, RootInfo, mainline_sig, parse_sgf};
use kata_db::{
    GameSource, GoDatabase, IngestOutcome, L2EvalConfig, PreparedGame, StyleQueryConfig,
    collect_mainline_nodes, extract_l2_from_analyzed_tree, hydrate_tree_from_ai_eval,
};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("lanke_db_p4_{tag}_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn prep(sgf: &str, label: &str) -> PreparedGame {
    let tree = parse_sgf(sgf).unwrap();
    PreparedGame::from_tree(&tree, sgf.as_bytes(), sgf.to_string(), GameSource::ImportFile, label.into())
}

fn attach_root(tree: &mut GameTree, nid: kata_core::NodeId, wr: f64, lead: f64, stdev: f64, visits: u64, own: Option<Vec<f32>>) {
    let n = tree.node_mut(nid);
    n.analysis.root = Some(RootInfo {
        current_player: "B".into(),
        winrate: wr,
        score_lead: lead,
        score_stdev: stdev,
        visits,
        ..RootInfo::default()
    });
    n.analysis.ownership = own;
    n.analysis.completed = true;
}

#[allow(clippy::too_many_arguments)]
fn add_cand(tree: &mut GameTree, nid: kata_core::NodeId, gtp: &str, order: i32, visits: u64, wr: f64, lead: f64, stdev: f64) {
    tree.node_mut(nid).analysis.moves.insert(
        gtp.to_string(),
        MoveInfo {
            move_gtp: gtp.to_string(),
            order,
            visits,
            winrate: wr,
            score_lead: lead,
            score_stdev: stdev,
            ..MoveInfo::default()
        },
    );
}

#[test]
fn l2_extraction_math_filters_and_ownership_quantization() {
    let sgf = "(;GM[1]FF[4]SZ[19]PB[Shin]PW[Ke];B[pd];W[dd];B[pp])";
    let mut tree = parse_sgf(sgf).unwrap();
    let cfg = L2EvalConfig::default();

    // Missing analysis returns None.
    assert!(extract_l2_from_analyzed_tree(&tree, 0, &cfg).is_none());

    let nodes = collect_mainline_nodes(&tree);
    assert_eq!(nodes.len(), 4);
    let own0: Vec<f32> = (0..361).map(|i| if i % 2 == 0 { 0.876 } else { -0.452 }).collect();

    // Turn 0 (Black plays Q16 = pd): near-optimal pair C4 (stdev 12) vs Q16 (stdev 20) -> B delta_stdev = +4.0!
    attach_root(&mut tree, nodes[0], 0.52, 0.5, 16.0, 200, Some(own0));
    add_cand(&mut tree, nodes[0], "C4", 0, 100, 0.53, 0.6, 12.0);
    add_cand(&mut tree, nodes[0], "Q16", 1, 100, 0.52, 0.4, 20.0);

    // Turn 1 (White plays D16 = dd): forced single choice (order 0, only candidate) -> W delta_stdev = NaN!
    // Also played_order == 0 guarantees point_loss == 0.0 despite root score drift.
    attach_root(&mut tree, nodes[1], 0.52, 0.4, 20.0, 200, None);
    add_cand(&mut tree, nodes[1], "D16", 0, 190, 0.52, 0.4, 19.0);
    add_cand(&mut tree, nodes[1], "R4", 1, 10, 0.10, 15.0, 25.0); // terrible move (loss > 1.0)

    // Turn 2 (Black plays Q4 = pp): garbage-time winrate 0.995 -> excluded from ACPL & delta_stdev!
    attach_root(&mut tree, nodes[2], 0.995, 25.0, 8.0, 200, None);
    add_cand(&mut tree, nodes[2], "Q4", 0, 200, 0.995, 25.0, 8.0);

    // Terminal turn 3 with ownership snapshot (last_turn_idx).
    attach_root(&mut tree, nodes[3], 0.996, 25.5, 7.5, 200, Some(vec![0.5; 361]));

    let (eval, b_patch, w_patch) = extract_l2_from_analyzed_tree(&tree, 0, &cfg).expect("complete tree");
    assert_eq!(eval.visits_per_turn, 200);
    assert_eq!(eval.turns.len(), 4);
    assert_eq!(eval.ownership_snapshots.len(), 2); // turn 0 (%50==0) and turn 3 (last)
    assert_eq!(eval.ownership_snapshots[0].0, 0);
    assert_eq!(eval.ownership_snapshots[0].1[0], 88); // 0.876 * 100 rounded
    assert_eq!(eval.ownership_snapshots[0].1[1], -45); // -0.452 * 100 rounded

    assert!((b_patch.avg_delta_stdev - 4.0).abs() < 1e-3, "got {}", b_patch.avg_delta_stdev);
    assert!((b_patch.opening_acpl - 0.1).abs() < 1e-3, "got {}", b_patch.opening_acpl);
    assert!(b_patch.middlegame_acpl.is_nan());
    assert!(b_patch.endgame_acpl.is_nan());
    assert!((b_patch.top1_match_ratio - 0.0).abs() < 1e-6);

    assert!(w_patch.avg_delta_stdev.is_nan(), "forced move must yield NaN, got {}", w_patch.avg_delta_stdev);
    assert_eq!(eval.turns[1].played_order, 0);
    assert_eq!(eval.turns[1].point_loss, 0.0);
    assert!((w_patch.top1_match_ratio - 1.0).abs() < 1e-6);

    // Fallback root stdev test when played move is absent from moveInfos (low-visit cold move).
    let mut tree_fb = parse_sgf("(;GM[1]FF[4]SZ[19]PB[Shin]PW[Ke];B[pd])").unwrap();
    let nf = collect_mainline_nodes(&tree_fb);
    attach_root(&mut tree_fb, nf[0], 0.50, 0.0, 14.0, 100, None);
    add_cand(&mut tree_fb, nf[0], "D4", 0, 50, 0.50, 0.0, 14.0);
    add_cand(&mut tree_fb, nf[0], "C4", 1, 50, 0.50, 0.0, 14.0);
    attach_root(&mut tree_fb, nf[1], 0.50, 0.0, 11.5, 100, None); // stdev drops -2.5
    let (_, b_fb, _) = extract_l2_from_analyzed_tree(&tree_fb, 0, &cfg).unwrap();
    assert!((b_fb.avg_delta_stdev - (-2.5)).abs() < 1e-3);

    // White positive point-loss (sign = -1) & single_move_loss_cap (30.0) clamp.
    let mut tree_w = parse_sgf("(;GM[1]FF[4]SZ[19]PB[Shin]PW[Ke];B[pd];W[dd])").unwrap();
    let nw = collect_mainline_nodes(&tree_w);
    attach_root(&mut tree_w, nw[0], 0.50, 0.0, 12.0, 100, None);
    add_cand(&mut tree_w, nw[0], "Q16", 0, 100, 0.50, 0.0, 12.0);
    attach_root(&mut tree_w, nw[1], 0.50, 0.0, 12.0, 100, None);
    add_cand(&mut tree_w, nw[1], "C4", 0, 90, 0.50, 0.0, 12.0);
    add_cand(&mut tree_w, nw[1], "D16", 1, 10, 0.05, 45.0, 18.0);
    attach_root(&mut tree_w, nw[2], 0.05, 45.0, 18.0, 100, None); // Black jumped +45 => White lost 45 (clamped to 30)
    let (ev_w, _, wp_w) = extract_l2_from_analyzed_tree(&tree_w, 0, &cfg).unwrap();
    assert_eq!(ev_w.turns[1].played_order, 1);
    assert!((ev_w.turns[1].point_loss - 30.0).abs() < 1e-4);
    assert!((wp_w.opening_acpl - 30.0).abs() < 1e-4);
}

fn make_32_move_sgf(first_b: &str, date: &str) -> String {
    let mut s = format!("(;GM[1]FF[4]SZ[19]PB[Shin Jinseo]PW[Ke Jie]DT[{date}];B[{first_b}]");
    let cols = b"abcdefghjklmnopqrst";
    // Build 31 additional non-colliding moves (avoiding row 'd' where first_b sits).
    for (idx, ply) in (1..32).enumerate() {
        let color = if ply % 2 == 0 { "B" } else { "W" };
        let c = cols[idx % 15] as char;
        let r_idx = (idx / 15) * 3;
        let r = (b'a' + r_idx as u8) as char;
        // Skip first_b collision just in case (SGF 'a'..'s', row 'd' = 3).
        let coord = if format!("{c}{r}") == first_b {
            "ss".to_string()
        } else {
            format!("{c}{r}")
        };
        s.push_str(&format!(";{color}[{coord}]"));
    }
    s.push(')');
    s
}

#[test]
fn l2_atomic_backfill_hydration_coach_cache_and_invalidation() {
    let dir = temp_dir("backfill_coach");
    let db = GoDatabase::open(&dir).unwrap();
    let cfg = L2EvalConfig::default();

    let mut gids = Vec::new();
    let sgfs = [
        make_32_move_sgf("pd", "2025-01-01"),
        make_32_move_sgf("qd", "2025-01-02"),
        make_32_move_sgf("pc", "2025-01-03"),
    ];
    for (i, sgf) in sgfs.iter().enumerate() {
        let IngestOutcome::Inserted(gid) = db.ingest_game(prep(sgf, &format!("g{i}")), None).unwrap() else {
            panic!("expected insert");
        };
        gids.push(gid);
        let mut tree = parse_sgf(sgf).unwrap();
        let ns = collect_mainline_nodes(&tree);
        for (t, &nid) in ns.iter().enumerate() {
            let own = (t == 0 || t == ns.len() - 1).then(|| vec![if t == 0 { 0.25 } else { -0.5 }; 361]);
            attach_root(&mut tree, nid, 0.52, 0.5, 15.0 + (t % 2) as f64, 150, own);
            if t == 0 {
                let b_mv = tree.node(ns[1]).primary_move().unwrap().to_gtp();
                add_cand(&mut tree, nid, "C4", 0, 80, 0.53, 0.6, 12.0);
                add_cand(&mut tree, nid, &b_mv, 1, 70, 0.51, 0.3, 18.0);
            } else if t + 1 < ns.len() {
                let mv = tree.node(ns[t + 1]).primary_move().unwrap().to_gtp();
                add_cand(&mut tree, nid, &mv, 0, 150, 0.52, 0.5, 15.0);
            }
        }
        let (eval, bp, wp) = extract_l2_from_analyzed_tree(&tree, 0, &cfg).unwrap();
        assert!(db.put_game_ai_eval_and_backfill(gid, &eval, bp, wp).unwrap());
        assert!(db.get_game_meta(gid).unwrap().unwrap().is_ai_analyzed());
    }

    // L2 profile unlocks sharpness & opening_acpl after 3 analyzed games while keeping L1 territory intact.
    let shin_id = db.get_game_meta(gids[0]).unwrap().unwrap().black_id;
    let prof = db.player_style_profile(shin_id, &StyleQueryConfig::default()).unwrap();
    assert_eq!(prof.ai_games, 3);
    assert!(prof.sharpness.is_some());
    assert!(prof.opening_acpl.is_some());
    assert!(prof.territory.is_finite());

    // Hydration fills empty nodes without overwriting pre-existing analysis.
    let saved_eval = db.get_game_ai_eval(gids[0]).unwrap().unwrap();
    let mut fresh = parse_sgf(&sgfs[0]).unwrap();
    let fnodes = collect_mainline_nodes(&fresh);
    attach_root(&mut fresh, fnodes[0], 0.77, 9.9, 5.0, 999, None);
    let hydrated = hydrate_tree_from_ai_eval(&mut fresh, &saved_eval);
    assert_eq!(hydrated, fnodes.len() - 1); // all nodes except node 0 hydrated!
    assert!((fresh.node(fnodes[0]).analysis.winrate().unwrap() - 0.77).abs() < 1e-6);
    assert!((fresh.node(fnodes[1]).analysis.winrate().unwrap() - 0.52).abs() < 1e-5);
    assert_eq!(
        fresh
            .node(*fnodes.last().unwrap())
            .analysis
            .ownership
            .as_ref()
            .unwrap()[0],
        -0.5
    );

    // Coach cache round-trip + comment-only overwrite preserves AI & Coach.
    let sig0 = mainline_sig(&fresh);
    let coach_json = serde_json::json!({ "cv": 11, "sg": sig0, "entries": { "1": "Good opening" } });
    let coach_bytes = serde_json::to_vec(&coach_json).unwrap();
    assert!(db.put_game_coach_json(gids[0], &coach_bytes).unwrap());
    assert!(db.get_game_meta(gids[0]).unwrap().unwrap().has_coach());
    assert_eq!(db.get_game_coach_json(gids[0]).unwrap().unwrap(), coach_bytes);

    let comment_only = sgfs[0].replace("DT[2025-01-01]", "DT[2025-01-01]C[New note]");
    db.overwrite_edition_sgf(gids[0], 0, comment_only).unwrap();
    let m_after_comment = db.get_game_meta(gids[0]).unwrap().unwrap();
    assert!(m_after_comment.is_ai_analyzed());
    assert!(m_after_comment.has_coach());
    // P2-1: L2 style row survives comment-only overwrite.
    let prof_after_comment = db
        .player_style_profile(shin_id, &StyleQueryConfig::default())
        .unwrap();
    assert_eq!(prof_after_comment.ai_games, 3);

    // Hydration rejects sig mismatch without modifying tree.
    let mut wrong_tree = parse_sgf(&sgfs[0].replace(";B[pd]", ";B[dp]")).unwrap();
    assert_eq!(hydrate_tree_from_ai_eval(&mut wrong_tree, &saved_eval), 0);
    assert!(!wrong_tree.node(wrong_tree.root).analysis.exists());

    // Mainline move edit clears both stale AI eval and stale Coach cache.
    let moved_line = sgfs[0].replace(";B[pd]", ";B[dp]");
    db.overwrite_edition_sgf(gids[0], 0, moved_line).unwrap();
    let m_after_move = db.get_game_meta(gids[0]).unwrap().unwrap();
    assert!(!m_after_move.is_ai_analyzed());
    assert!(!m_after_move.has_coach());
    assert!(db.get_game_ai_eval(gids[0]).unwrap().is_none());
    assert!(db.get_game_coach_json(gids[0]).unwrap().is_none());

    // Late AI & Coach writes after purge create zero orphan rows.
    let gid_p = gids[1];
    db.trash_game(gid_p).unwrap();
    db.purge_game(gid_p).unwrap();
    let (_, bp, wp) = extract_l2_from_analyzed_tree(&fresh, 0, &cfg).unwrap();
    assert!(!db.put_game_ai_eval_and_backfill(gid_p, &saved_eval, bp, wp).unwrap());
    assert!(!db.put_game_coach_json(gid_p, &coach_bytes).unwrap());
    assert!(db.get_game_ai_eval(gid_p).unwrap().is_none());
    assert!(db.get_game_coach_json(gid_p).unwrap().is_none());
}
