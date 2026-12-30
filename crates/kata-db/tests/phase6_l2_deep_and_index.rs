//! Integration tests for Phase 6: `SYS_PLAYER_OPENING_IDX` lifecycle & query
//! equivalence, plus `PlayerL2DeepStats` / `estimate_rank_band_from_acpl`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use kata_core::parse_sgf;
use kata_db::{
    GameAiEval, GameQuery, GameSource, GoDatabase, IngestOutcome, L2StylePatch, OPENING_DOUBLE_STAR,
    OPENING_STAR_KOMOKU, PreparedGame, StyleQueryConfig, TurnAiCompact,
    estimate_rank_band_from_acpl,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let d = std::env::temp_dir().join(format!(
        "lanke-p6-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn prep(sgf: &str, name: &str) -> PreparedGame {
    let tree = parse_sgf(sgf).unwrap();
    PreparedGame::from_tree(&tree, sgf.as_bytes(), sgf.to_string(), GameSource::ImportFile, name.into())
}

#[test]
fn player_opening_index_tracks_ingest_update_alias_trash_and_purge() {
    let dir = temp_dir("op_idx");
    let db = GoDatabase::open(&dir).unwrap();

    // g1: double-star (Shin vs Ke), g2: star-komoku (Shin vs Ke), g3: double-star (CustomAlias vs Ke)
    let g1_sgf = "(;GM[1]FF[4]SZ[19]PB[Shin Jinseo]PW[Ke Jie]DT[2022-01-01]RE[B+R];B[pd];W[dp];B[pp];W[dd])";
    let g2_sgf = "(;GM[1]FF[4]SZ[19]PB[Shin Jinseo]PW[Ke Jie]DT[2022-02-01]RE[W+R];B[pd];W[dp];B[qp];W[dd])";
    let g3_sgf = "(;GM[1]FF[4]SZ[19]PB[ShinTestAlias99]PW[Ke Jie]DT[2022-03-01]RE[B+R];B[pd];W[dp];B[pp];W[dd];B[fc])";

    let IngestOutcome::Inserted(g1) = db.ingest_game(prep(g1_sgf, "g1"), None).unwrap() else {
        panic!("expected g1 inserted");
    };
    let IngestOutcome::Inserted(g2) = db.ingest_game(prep(g2_sgf, "g2"), None).unwrap() else {
        panic!("expected g2 inserted");
    };
    let IngestOutcome::Inserted(g3) = db.ingest_game(prep(g3_sgf, "g3"), None).unwrap() else {
        panic!("expected g3 inserted");
    };

    let query = |pid: u32, op: u16| {
        db.list_games(&GameQuery {
            player_id: Some(pid),
            opening_code: Some(op),
            limit: 50,
            ..GameQuery::default()
        })
        .unwrap()
    };

    // Initially Shin (#1) has 1 double-star (g1) and 1 star-komoku (g2).
    assert_eq!(query(1, OPENING_DOUBLE_STAR).iter().map(|i| i.meta.game_id).collect::<Vec<_>>(), vec![g1]);
    assert_eq!(query(1, OPENING_STAR_KOMOKU).iter().map(|i| i.meta.game_id).collect::<Vec<_>>(), vec![g2]);
    // White player Ke (#28) also indexed on both double-star games (g3 newer than g1).
    assert_eq!(query(28, OPENING_DOUBLE_STAR).iter().map(|i| i.meta.game_id).collect::<Vec<_>>(), vec![g3, g1]);

    // bind_player_alias migrates g3 from dynamic player to Shin (#1).
    let migrated = db.bind_player_alias("ShinTestAlias99", 1).unwrap();
    assert_eq!(migrated, 1);
    assert_eq!(
        query(1, OPENING_DOUBLE_STAR).iter().map(|i| i.meta.game_id).collect::<Vec<_>>(),
        vec![g3, g1]
    );

    // Trash hides g3 from default list_games; restore brings it back.
    db.trash_game(g3).unwrap();
    assert_eq!(query(1, OPENING_DOUBLE_STAR).iter().map(|i| i.meta.game_id).collect::<Vec<_>>(), vec![g1]);
    db.restore_game(g3).unwrap();
    assert_eq!(query(1, OPENING_DOUBLE_STAR).iter().map(|i| i.meta.game_id).collect::<Vec<_>>(), vec![g3, g1]);

    // update_game_meta rekeys player opening index when PB changes from Shin (#1) to Park (#2).
    db.update_game_metadata(g1, None, Some("Park Junghwan".into()), None, None).unwrap();
    assert_eq!(query(1, OPENING_DOUBLE_STAR).iter().map(|i| i.meta.game_id).collect::<Vec<_>>(), vec![g3]);
    assert_eq!(query(2, OPENING_DOUBLE_STAR).iter().map(|i| i.meta.game_id).collect::<Vec<_>>(), vec![g1]);

    // overwrite_edition_sgf updates opening_code from double-star to star-komoku on g1.
    db.overwrite_edition_sgf(g1, 0, g2_sgf.to_string()).unwrap();
    assert!(query(2, OPENING_DOUBLE_STAR).is_empty());
    assert_eq!(query(2, OPENING_STAR_KOMOKU).iter().map(|i| i.meta.game_id).collect::<Vec<_>>(), vec![g1]);

    // purge_game removes index entries cleanly.
    db.purge_game(g3).unwrap();
    assert!(query(1, OPENING_DOUBLE_STAR).is_empty());

    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn l2_deep_stats_comeback_blown_blunders_solidity_and_rank_band() {
    assert_eq!(estimate_rank_band_from_acpl(0.40), "Pro / 9d+");
    assert_eq!(estimate_rank_band_from_acpl(0.80), "6d–8d");
    assert_eq!(estimate_rank_band_from_acpl(1.20), "3d–5d");
    assert_eq!(estimate_rank_band_from_acpl(1.80), "1d–2d");
    assert_eq!(estimate_rank_band_from_acpl(2.50), "1k–3k");
    assert_eq!(estimate_rank_band_from_acpl(4.00), "4k–7k");
    assert_eq!(estimate_rank_band_from_acpl(6.00), "8k+");

    let dir = temp_dir("l2_deep");
    let db = GoDatabase::open(&dir).unwrap();

    // g1: Shin (B) wins after trailing wr=0.12 at ply 45 (comeback win!) with 1 blunder (loss=7.0).
    // g2: Shin (B) loses after leading wr=0.88 at ply 45 (blown lead!).
    let sgf1 = "(;GM[1]FF[4]SZ[19]PB[Shin Jinseo]PW[Ke Jie]DT[2024-01-01]RE[B+R];B[pd];W[dp];B[pp];W[dd])";
    let sgf2 = "(;GM[1]FF[4]SZ[19]PB[Shin Jinseo]PW[Ke Jie]DT[2024-02-01]RE[W+R];B[pd];W[dp];B[qp];W[dd])";
    let IngestOutcome::Inserted(g1) = db.ingest_game(prep(sgf1, "g1"), None).unwrap() else {
        panic!("g1");
    };
    let IngestOutcome::Inserted(g2) = db.ingest_game(prep(sgf2, "g2"), None).unwrap() else {
        panic!("g2");
    };

    let make_eval = |sig: &str, mid_wr: f32, blunder_loss: f32, own_val: i8| GameAiEval {
        edition_id: 0,
        mainline_sig: sig.into(),
        visits_per_turn: 100,
        board_x: 19,
        board_y: 19,
        turns: (0..60)
            .map(|ply| TurnAiCompact {
                black_winrate: if ply == 45 { mid_wr } else { 0.50 },
                black_score_lead: 0.0,
                score_stdev: 10.0,
                point_loss: if ply == 10 { blunder_loss } else { 0.3 },
                played_order: if ply == 10 && blunder_loss >= 6.0 { 2 } else { 0 },
                candidates: Vec::new(),
            })
            .collect(),
        ownership_snapshots: vec![(100, vec![own_val; 361])],
        updated_ms: 1,
    };

    let patch = |acpl: f32, top1: f32| L2StylePatch {
        avg_delta_stdev: 0.0,
        opening_acpl: acpl,
        middlegame_acpl: acpl,
        endgame_acpl: acpl,
        top1_match_ratio: top1,
    };
    db.put_game_ai_eval_and_backfill(g1, &make_eval("s1", 0.12, 7.0, 80), patch(0.50, 0.70), patch(0.90, 0.55))
        .unwrap();
    db.put_game_ai_eval_and_backfill(g2, &make_eval("s2", 0.88, 0.5, -60), patch(0.80, 0.60), patch(0.60, 0.65))
        .unwrap();

    let cfg = StyleQueryConfig::default();
    let deep = db.player_l2_deep_stats(1, &cfg).unwrap();
    assert_eq!(deep.ai_games, 2);
    assert_eq!(deep.deep_deficit_games, 1);
    assert_eq!(deep.comeback_wins, 1);
    assert_eq!(deep.big_lead_games, 1);
    assert_eq!(deep.blown_leads, 1);
    assert!((deep.top1_match_rate.unwrap() - 0.65).abs() < 1e-4);
    assert!((deep.overall_acpl.unwrap() - 0.65).abs() < 1e-4);
    assert_eq!(deep.estimated_rank_band.as_deref(), Some("6d–8d"));
    // mean(|80|, |-60|) = 70.0%
    assert!((deep.territory_solidity.unwrap() - 70.0).abs() < 1e-3);
    assert!(deep.blunders_per_100.unwrap() > 0.0);

    // Bundle carries identical l2_deep stats.
    let bundle = db.player_analytics_bundle(1, Some(28), &cfg).unwrap();
    assert_eq!(bundle.l2_deep.ai_games, deep.ai_games);
    assert_eq!(bundle.l2_deep.comeback_wins, 1);
    assert_eq!(bundle.l2_deep.blown_leads, 1);

    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn opening_index_case2_meta_merge_and_self_play_dedup() {
    let dir = temp_dir("case2_sp");
    let db = GoDatabase::open(&dir).unwrap();

    // P0-2: First import lacks PB (UNKNOWN), second import adds PB[Shin Jinseo] -> DedupMetaMerged.
    let no_pb = "(;GM[1]FF[4]SZ[19]PW[Ke Jie]DT[2023-05-01]RE[B+R];B[pd];W[dp];B[pp];W[dd])";
    let with_pb = "(;GM[1]FF[4]SZ[19]PB[Shin Jinseo]PW[Ke Jie]DT[2023-05-01]RE[B+R];B[pd];W[dp];B[pp];W[dd])";
    let IngestOutcome::Inserted(gid) = db.ingest_game(prep(no_pb, "no_pb"), None).unwrap() else {
        panic!("expected insert");
    };
    let merged = db.ingest_game(prep(with_pb, "with_pb"), None).unwrap();
    assert!(matches!(merged, IngestOutcome::DedupMetaMerged(id) if id == gid));
    let found = db
        .list_games(&GameQuery {
            player_id: Some(1),
            opening_code: Some(OPENING_DOUBLE_STAR),
            limit: 20,
            ..GameQuery::default()
        })
        .unwrap();
    assert_eq!(found.iter().map(|i| i.meta.game_id).collect::<Vec<_>>(), vec![gid]);

    // P1-3: Self-play (PB == PW) appears once on BOTH covering path and opening index path.
    let self_play = "(;GM[1]FF[4]SZ[19]PB[FineArt]PW[FineArt]DT[2023-06-01]RE[B+R];B[pd];W[dp];B[pp];W[dd];B[cf])";
    let IngestOutcome::Inserted(sp_id) = db.ingest_game(prep(self_play, "sp"), None).unwrap() else {
        panic!("expected self-play insert");
    };
    let by_player = db
        .list_games(&GameQuery {
            player_id: Some(106),
            limit: 20,
            ..GameQuery::default()
        })
        .unwrap();
    let by_op = db
        .list_games(&GameQuery {
            player_id: Some(106),
            opening_code: Some(OPENING_DOUBLE_STAR),
            limit: 20,
            ..GameQuery::default()
        })
        .unwrap();
    assert_eq!(by_player.iter().map(|i| i.meta.game_id).collect::<Vec<_>>(), vec![sp_id]);
    assert_eq!(by_op.iter().map(|i| i.meta.game_id).collect::<Vec<_>>(), vec![sp_id]);

    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}
