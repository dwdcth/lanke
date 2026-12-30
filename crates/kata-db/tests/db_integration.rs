use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use kata_core::{BoardSize, Color, DojoProblem, DojoTopic, Move, SrsCard, parse_sgf};
use kata_db::{
    CollectionKind, DbError, EXT_COACH, GameQuery, GameSource, GoDatabase, IngestOutcome,
    PreparedGame, export_collection_zip, export_game_sgf, extract_db_zip_to_dir,
    import_external_db_to_default, import_path, is_db_zip_archive, is_valid_db_dir,
    merge_user_db_onto_bundled, migrate_legacy_records, seed_db_from_bundle_if_empty,
};

fn temp_dir(tag: &str) -> PathBuf {
    static CTR: AtomicU64 = AtomicU64::new(0);
    let n = CTR.fetch_add(1, Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("lanke-db-test-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn prep(sgf: &str, label: &str) -> PreparedGame {
    let tree = parse_sgf(sgf).unwrap();
    PreparedGame::from_tree(&tree, sgf.as_bytes(), sgf.to_string(), GameSource::ImportFile, label.into())
}

#[test]
fn four_tier_dedup_multi_edition_and_collection_binding() {
    let dir = temp_dir("dedup");
    let db = GoDatabase::open(&dir).unwrap();
    let c_cwi = db.create_or_get_collection("CWI", CollectionKind::Book).unwrap();
    let c_wu = db.create_or_get_collection("吴清源名局精解", CollectionKind::Book).unwrap();
    let c_dup = db.create_or_get_collection("镜像收藏", CollectionKind::Book).unwrap();

    let base = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[吴清源]PW[木谷实];B[pd];W[dd];B[pp];W[dp])";
    let g1 = db.ingest_game(prep(base, "cwi/base.sgf"), Some(c_cwi)).unwrap();
    let IngestOutcome::Inserted(gid) = g1 else {
        panic!("expected Inserted, got {g1:?}");
    };

    // Tier 1: exact same raw bytes in another collection -> DedupRaw, links collection
    let g2 = db.ingest_game(prep(base, "dup/base.sgf"), Some(c_dup)).unwrap();
    assert_eq!(g2, IngestOutcome::DedupRaw(gid));

    // Tier 2: D4-rotated (90° CW: (pd,dd,pp,dp) -> (pp,pd,dp,dd)) bare copy with extra metadata EV/DT -> DedupMetaMerged
    let rotated_bare = "(;GM[1]FF[4]CA[UTF-8]SZ[19]EV[十番棋]DT[1939-09-28]PB[吴清源]PW[木谷实];B[pp];W[pd];B[dp];W[dd])";
    let g3 = db.ingest_game(prep(rotated_bare, "meta.sgf"), Some(c_dup)).unwrap();
    assert_eq!(g3, IngestOutcome::DedupMetaMerged(gid));
    let meta = db.get_game_meta(gid).unwrap().unwrap();
    assert_eq!(meta.event, "十番棋");
    assert_eq!(meta.played_date, 19390928);
    assert_eq!(meta.edition_count, 1);

    // Tier 4: rotated copy WITH distinct commentary -> NewEdition preserving native coords!
    let rotated_annotated = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[吴清源]PW[木谷实]C[吴清源精解：开局即展开心理战];B[pp];W[pd];B[dp];W[dd])";
    let g4 = db.ingest_game(prep(rotated_annotated, "wu/game1.sgf"), Some(c_wu)).unwrap();
    let IngestOutcome::NewEdition(gid2, ed_id) = g4 else {
        panic!("expected NewEdition, got {g4:?}");
    };
    assert_eq!(gid2, gid);
    assert_eq!(ed_id, 1);

    // Collection `c_wu` MUST point directly to edition 1, while `c_cwi` points to edition 0!
    let wu_rows = db
        .list_games(&GameQuery {
            collection_id: Some(c_wu),
            ..GameQuery::default()
        })
        .unwrap();
    assert_eq!(wu_rows.len(), 1);
    assert_eq!(wu_rows[0].edition_id, 1);
    let cwi_rows = db
        .list_games(&GameQuery {
            collection_id: Some(c_cwi),
            ..GameQuery::default()
        })
        .unwrap();
    assert_eq!(cwi_rows.len(), 1);
    assert_eq!(cwi_rows[0].edition_id, 0);

    // Edition 1 preserved its native coordinate orientation (`;B[pp]`) and commentary intact!
    let ed1 = db.get_game_edition(gid, 1).unwrap().unwrap();
    let ed1_txt = String::from_utf8(ed1.utf8_sgf).unwrap();
    assert!(ed1_txt.contains("吴清源精解") && ed1_txt.contains(";B[pp]"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn prefix60_partial_upgrades_and_preserves_commented_partial() {
    let dir = temp_dir("prefix60");
    let db = GoDatabase::open(&dir).unwrap();

    // Unique 70-move sequence
    let mut moves = Vec::new();
    for y in 1..10u8 {
        for x in 1..9u8 {
            if moves.len() >= 70 {
                break;
            }
            let c = if moves.len() % 2 == 0 { "B" } else { "W" };
            let sq = format!("{}{}", (b'a' + x) as char, (b'a' + y) as char);
            moves.push(format!(";{c}[{sq}]"));
        }
    }
    let short_sgf = format!(
        "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[A]PW[B]C[半盘解说]{})",
        moves[..62].join("")
    );
    let full_sgf = format!(
        "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[A]PW[B]RE[B+R]{})",
        moves[..70].join("")
    );

    let IngestOutcome::Inserted(gid) = db.ingest_game(prep(&short_sgf, "short.sgf"), None).unwrap()
    else {
        panic!("expected insert");
    };
    let out = db.ingest_game(prep(&full_sgf, "full.sgf"), None).unwrap();
    assert_eq!(out, IngestOutcome::UpgradedPartial(gid));

    let meta = db.get_game_meta(gid).unwrap().unwrap();
    assert_eq!(meta.move_count, 70);
    assert_eq!(meta.edition_count, 2, "commented partial must be archived as edition 1");
    let ed1 = db.get_game_edition(gid, 1).unwrap().unwrap();
    assert!(String::from_utf8(ed1.utf8_sgf).unwrap().contains("半盘解说"));

    // Symmetric case: ingesting a shorter partial AFTER the fuller 70-move game must NOT duplicate!
    let partial_later = format!(
        "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[A]PW[B]C[后入库的残谱注]{})",
        moves[..61].join("")
    );
    let out2 = db.ingest_game(prep(&partial_later, "late_short.sgf"), None).unwrap();
    assert!(matches!(out2, IngestOutcome::NewEdition(id, 2) if id == gid), "got {out2:?}");
    assert_eq!(db.stats().unwrap().total_games, 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn trash_restore_purge_lock_export_and_legacy_migration() {
    let dir = temp_dir("lifecycle");
    let db = GoDatabase::open(&dir).unwrap();

    // Dual-open must fail with Locked
    assert!(matches!(GoDatabase::open(&dir), Err(DbError::Locked(_))));

    let cid = db.create_or_get_collection("测试集", CollectionKind::Book).unwrap();
    let sgf = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[黑方]PW[白方]DT[2026-01-02];B[pd];W[dd])";
    let IngestOutcome::Inserted(gid) = db.ingest_game(prep(sgf, "g.sgf"), Some(cid)).unwrap()
    else {
        panic!("expected insert");
    };

    db.trash_game(gid).unwrap();
    assert_eq!(db.list_games(&GameQuery::default()).unwrap().len(), 0);
    assert_eq!(
        db.list_games(&GameQuery {
            only_trashed: true,
            ..GameQuery::default()
        })
        .unwrap()
        .len(),
        1
    );
    db.restore_game(gid).unwrap();
    assert_eq!(db.list_games(&GameQuery::default()).unwrap().len(), 1);

    // Export SGF + ZIP
    let out_sgf = dir.join("out.sgf");
    let out_zip = dir.join("out.zip");
    export_game_sgf(&db, gid, 0, &out_sgf).unwrap();
    assert!(std::fs::read_to_string(&out_sgf).unwrap().contains("PB[黑方]"));
    assert_eq!(export_collection_zip(&db, cid, &out_zip).unwrap(), 1);

    // Purge cleans dedup_idx so re-importing inserts fresh
    db.purge_game(gid).unwrap();
    assert_eq!(db.stats().unwrap().total_games, 0);
    assert!(matches!(
        db.ingest_game(prep(sgf, "g2.sgf"), Some(cid)).unwrap(),
        IngestOutcome::Inserted(_)
    ));

    // Legacy migration attaches .coach.json without deleting original
    let legacy_dir = temp_dir("legacy");
    let legacy_sgf = legacy_dir.join("old.sgf");
    let legacy_coach = legacy_dir.join("old.coach.json");
    std::fs::write(&legacy_sgf, "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[旧谱]PW[对手];B[qd];W[dp])").unwrap();
    std::fs::write(&legacy_coach, r#"{"cv":1,"notes":[]}"#).unwrap();
    let rep = migrate_legacy_records(&db, &legacy_dir).unwrap();
    assert_eq!(rep.inserted, 1);
    assert!(legacy_sgf.exists(), "original legacy file must never be deleted");
    let rows = db
        .list_games(&GameQuery {
            text: "旧谱".into(),
            ..GameQuery::default()
        })
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].meta.has_coach());
    assert!(db.get_ext(EXT_COACH, rows[0].meta.game_id).unwrap().is_some());

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&legacy_dir);
}

#[test]
fn dojo_store_d4_dedup_and_srs_update() {
    let dir = temp_dir("dojo");
    let db = GoDatabase::open(&dir).unwrap();
    let pid = db.create_or_get_dojo_pack("测试题库", false).unwrap();

    let mk = |id: &str, stones: Vec<Move>| DojoProblem {
        id: id.into(),
        title: id.into(),
        topic: DojoTopic::LifeDeath,
        rank_label: "5K".into(),
        board_size: BoardSize::square(19),
        first_player: Color::Black,
        komi: 0.0,
        roi: None,
        setup_stones: stones,
        solution_tree_sgf: "(;GM[1]FF[4]SZ[19];B[aa])".into(),
        source_note: "test".into(),
        source_game_gen: None,
        lesson_brief: None,
        srs: SrsCard::default(),
    };
    let d1 = db
        .ingest_dojo_problem(pid, mk("p1", vec![Move::play(Color::Black, 2, 2)]), false)
        .unwrap()
        .expect("inserted");
    // Rotated corner (16, 16) is D4-equivalent -> deduplicated!
    let d2 = db
        .ingest_dojo_problem(pid, mk("p2", vec![Move::play(Color::Black, 16, 16)]), false)
        .unwrap();
    assert!(d2.is_none());

    let srs = SrsCard {
        reps: 3,
        ..SrsCard::default()
    };
    db.update_dojo_srs(d1, srs).unwrap();
    let fetched = db.get_dojo_problem(d1).unwrap().unwrap();
    assert_eq!(fetched.problem.srs.reps, 3);
    assert_eq!(
        db.list_dojo_problems(Some(DojoTopic::LifeDeath), Some(pid), 0, 20)
            .unwrap()
            .len(),
        1
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn randomized_encoding_stress_fixture_imports_cleanly() {
    let manifest_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../dist/prepared_packs/encoding_stress_manifest.json");
    let zip_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../dist/prepared_packs/encoding_stress_fixture.zip");
    if !zip_path.exists() || !manifest_path.exists() {
        eprintln!("skipping external encoding stress fixture (not generated on disk)");
        return;
    }

    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
    let dir = temp_dir("enc_fixture");
    let db = GoDatabase::open(&dir).unwrap();
    let report = import_path(&db, &zip_path, Some("编码压测")).unwrap();
    assert_eq!(
        report.skipped_broken, 0,
        "broken entries: {:?}",
        report.errors
    );
    assert!(report.skipped_junk >= 4, "must ignore __MACOSX / ._* / .DS_Store / empty");

    let expected_games = manifest["expected_games"].as_u64().unwrap() as usize;
    assert_eq!(
        report.inserted
            + report.dedup_raw
            + report.dedup_meta_merged
            + report.new_editions
            + report.upgraded_partial,
        expected_games,
        "report={report:?}"
    );

    // Spot-check every named expectation in the manifest!
    let all = db
        .list_games(&GameQuery {
            limit: 500,
            ..GameQuery::default()
        })
        .unwrap();
    let mut texts = Vec::with_capacity(all.len());
    for g in &all {
        for ed_id in 0..g.meta.edition_count {
            let ed = db.get_game_edition(g.meta.game_id, ed_id).unwrap().unwrap();
            texts.push((g.meta.clone(), String::from_utf8_lossy(&ed.utf8_sgf).into_owned()));
        }
    }
    for case in manifest["cases"].as_array().unwrap() {
        if case["expect_ignore"].as_bool().unwrap_or(false) {
            continue;
        }
        let entry = case["entry"].as_str().unwrap();
        if let Some(pb) = case.get("pb").and_then(|v| v.as_str()) {
            let found = texts.iter().any(|(m, t)| m.pb_raw == pb || t.contains(pb));
            assert!(found, "missing expected PB {pb:?} for {entry}");
        }
        if let Some(cm) = case.get("comment_contains").and_then(|v| v.as_str()) {
            let found = texts.iter().any(|(_, t)| t.contains(cm));
            assert!(found, "missing expected comment {cm:?} for {entry}");
        }
    }

    // Verify PL[1] -> Black, PL[2] -> White (may be stored as secondary editions of same move sequence)
    let pl1 = texts.iter().find(|(_, t)| t.contains("黑先测试")).expect("PL[1]");
    assert_eq!(parse_sgf(&pl1.1).unwrap().initial_player, Color::Black);
    let pl2 = texts.iter().find(|(_, t)| t.contains("白先测试")).expect("PL[2]");
    assert_eq!(parse_sgf(&pl2.1).unwrap().initial_player, Color::White);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn parse_sgf_date_handles_single_digit_and_edge_cases() {
    use kata_db::schema::parse_sgf_date;
    assert_eq!(parse_sgf_date("1996-5-3"), 19960503);
    assert_eq!(parse_sgf_date("2025.1.9"), 20250109);
    assert_eq!(parse_sgf_date("2025/06/12"), 20250612);
    assert_eq!(parse_sgf_date("19960503"), 19960503);
    assert_eq!(parse_sgf_date("2025-06"), 20250600);
    assert_eq!(parse_sgf_date("2025"), 20250000);
    assert_eq!(parse_sgf_date("2025年3月7日"), 20250307);
    assert_eq!(parse_sgf_date("invalid"), 0);
    assert_eq!(parse_sgf_date("2025-13-45"), 0);
}

#[test]
fn distinct_variation_moves_create_separate_edition_and_overwrite_refreshes_dedup() {
    let dir = temp_dir("var_overwrite");
    let db = GoDatabase::open(&dir).unwrap();

    // P1-1: identical mainline & comments & topology, DIFFERENT variation move (`B[pp]` vs `B[qq]`)
    let v1 = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[A]PW[B];B[pd](;W[dd])(;W[dp]))";
    let v2 = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[A]PW[B];B[pd](;W[dd])(;W[pp]))";
    let IngestOutcome::Inserted(gid) = db.ingest_game(prep(v1, "v1.sgf"), None).unwrap() else {
        panic!("expected insert");
    };
    let out = db.ingest_game(prep(v2, "v2.sgf"), None).unwrap();
    assert_eq!(out, IngestOutcome::NewEdition(gid, 1));
    assert_eq!(db.stats().unwrap().total_editions, 2);

    // P1-2: overwrite edition 0 with brand-new game B -> re-importing original v1 must NOT ghost-dedup!
    let replacement = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[C]PW[D];B[qd];W[dc];B[cp])";
    db.overwrite_edition_sgf(gid, 0, replacement.to_string()).unwrap();
    assert_eq!(db.get_game_meta(gid).unwrap().unwrap().move_count, 3);
    let reimport = db.ingest_game(prep(v1, "v1_again.sgf"), None).unwrap();
    assert!(
        matches!(reimport, IngestOutcome::Inserted(id) if id != gid),
        "re-importing original v1 after overwrite must insert fresh, got {reimport:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ingest_batch_560_items_with_dups_and_incremental_stats_and_non_square() {
    let dir = temp_dir("batch560");
    let db = GoDatabase::open(&dir).unwrap();
    let cid = db.create_or_get_collection("Batch560", CollectionKind::Book).unwrap();

    // Generate 560 unique 2-move games (> 500 chunk boundary) + 5 within-batch duplicates
    let mut items = Vec::with_capacity(565);
    let coords: Vec<(u8, u8)> = (0..19u8)
        .flat_map(|x| (0..19u8).map(move |y| (x, y)))
        .collect();
    for i in 0..560usize {
        let (x1, y1) = coords[i % coords.len()];
        let (x2, y2) = coords[(i / 19 + 7) % coords.len()];
        // Avoid identical move on same intersection
        let (x2, y2) = if (x1, y1) == (x2, y2) {
            ((x2 + 1) % 19, y2)
        } else {
            (x2, y2)
        };
        let sgf = format!(
            "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[P{i}]PW[Q{i}];B[{}{}];W[{}{}])",
            (b'a' + x1) as char,
            (b'a' + y1) as char,
            (b'a' + x2) as char,
            (b'a' + y2) as char
        );
        items.push(prep(&sgf, &format!("g_{i}.sgf")));
        if i % 120 == 0 {
            items.push(prep(&sgf, &format!("dup_{i}.sgf")));
        }
    }
    let outcomes = db.ingest_batch(items, Some(cid)).unwrap();
    let inserted = outcomes
        .iter()
        .filter(|o| matches!(o, IngestOutcome::Inserted(_)))
        .count();
    let stats = db.stats().unwrap();
    assert_eq!(stats.total_games, inserted as u64);
    assert_eq!(stats.total_editions, inserted as u64);
    let colls = db.list_collections();
    assert_eq!(colls[0].game_count, inserted as u64);

    // Trash 3, verify O(1) stats + secondary trash index, then empty_trash
    db.trash_game(1).unwrap();
    db.trash_game(2).unwrap();
    db.trash_game(3).unwrap();
    assert_eq!(db.stats().unwrap().trashed_games, 3);
    assert_eq!(
        db.list_games(&GameQuery {
            only_trashed: true,
            limit: 20,
            ..GameQuery::default()
        })
        .unwrap()
        .len(),
        3
    );
    assert_eq!(db.empty_trash().unwrap(), 3);
    assert_eq!(db.stats().unwrap().trashed_games, 0);
    assert_eq!(db.stats().unwrap().total_games, inserted as u64 - 3);
    assert_eq!(db.list_collections()[0].game_count, inserted as u64 - 3);

    // Non-square 9x13 board: 180° rotation must dedup cleanly without panic
    let ns1 = "(;GM[1]FF[4]CA[UTF-8]SZ[9:13]PB[X]PW[Y];B[bb];W[cc])";
    let ns2 = "(;GM[1]FF[4]CA[UTF-8]SZ[9:13]PB[X]PW[Y];B[hl];W[gk])";
    let IngestOutcome::Inserted(nsid) = db.ingest_game(prep(ns1, "ns1.sgf"), None).unwrap() else {
        panic!("expected insert");
    };
    assert_eq!(
        db.ingest_game(prep(ns2, "ns2.sgf"), None).unwrap(),
        IngestOutcome::DedupMetaMerged(nsid)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn zip_importer_rejects_oversized_entry_bomb() {
    use std::io::Write as _;
    let dir = temp_dir("zipbomb");
    let db = GoDatabase::open(&dir).unwrap();
    let zp = dir.join("huge.zip");
    {
        let file = std::fs::File::create(&zp).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("bomb.sgf", opts).unwrap();
        // Write 65 MiB of '(' padding -> compresses tiny, exceeds MAX_ZIP_ENTRY_BYTES (64 MiB)
        let block = vec![b' '; 1024 * 1024];
        for _ in 0..65 {
            zw.write_all(&block).unwrap();
        }
        zw.finish().unwrap();
    }
    let err = import_path(&db, &zp, Some("Bomb")).unwrap_err();
    assert!(matches!(err, DbError::Invalid(_)), "expected Invalid cap error, got {err:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn sample_dojo(id: &str, col: u8, row: u8) -> DojoProblem {
    DojoProblem {
        id: id.into(),
        title: id.into(),
        topic: DojoTopic::LifeDeath,
        rank_label: "5K".into(),
        board_size: BoardSize::square(19),
        first_player: Color::Black,
        komi: 0.0,
        roi: None,
        setup_stones: vec![
            Move::play(Color::Black, col, row),
            Move::play(Color::White, col + 1, row + 2),
        ],
        solution_tree_sgf: "(;GM[1]FF[4]SZ[19];B[aa])".into(),
        source_note: "test".into(),
        source_game_gen: None,
        lesson_brief: None,
        srs: SrsCard::default(),
    }
}

#[test]
fn compact_preserves_data() {
    let dir = temp_dir("compact");
    {
        let db = GoDatabase::open(&dir).unwrap();
        let cid = db.create_or_get_collection("CompactTest", CollectionKind::Book).unwrap();
        let sgf = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[Alpha]PW[Beta];B[pd];W[dd];B[pp];W[dp])";
        assert!(matches!(
            db.ingest_game(prep(sgf, "compact.sgf"), Some(cid)).unwrap(),
            IngestOutcome::Inserted(_)
        ));
        let pid = db.create_or_get_dojo_pack("PackA", false).unwrap();
        assert!(db.ingest_dojo_problem(pid, sample_dojo("p1", 1, 1), false).unwrap().is_some());
        db.compact().unwrap();
        let st = db.stats().unwrap();
        assert_eq!(st.total_games, 1);
        assert_eq!(st.total_dojo_problems, 1);
        assert_eq!(st.total_collections, 1);
    }
    let reopened = GoDatabase::open(&dir).unwrap();
    let st = reopened.stats().unwrap();
    assert_eq!(st.total_games, 1);
    assert_eq!(st.total_dojo_problems, 1);
    assert_eq!(st.total_collections, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn seed_db_from_bundle_if_empty_cases() {
    let root = temp_dir("seed");
    let bundled = root.join("bundled_db");
    {
        let db = GoDatabase::open(&bundled).unwrap();
        let cid = db.create_or_get_collection("Bundled", CollectionKind::Book).unwrap();
        let sgf = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[SeedB]PW[SeedW];B[pd];W[dd];B[pp])";
        assert!(matches!(
            db.ingest_game(prep(sgf, "seed.sgf"), Some(cid)).unwrap(),
            IngestOutcome::Inserted(_)
        ));
        let pid = db.create_or_get_dojo_pack("SeedPack", false).unwrap();
        assert!(db.ingest_dojo_problem(pid, sample_dojo("sp1", 2, 2), false).unwrap().is_some());
        db.compact().unwrap();
    }
    // Ensure lock files exist in bundled fixture so we verify skipping them.
    let _ = std::fs::write(bundled.join("lock"), b"");
    let _ = std::fs::write(bundled.join(".lanke.lock"), b"");

    // 1. Target does not exist -> seeds and skips lock files.
    let t1 = root.join("t1_missing");
    assert!(seed_db_from_bundle_if_empty(&t1, &bundled).unwrap());
    assert!(!t1.join("lock").exists());
    assert!(!t1.join(".lanke.lock").exists());
    {
        let db = GoDatabase::open(&t1).unwrap();
        let st = db.stats().unwrap();
        assert_eq!(st.total_games, 1);
        assert_eq!(st.total_dojo_problems, 1);
        assert_eq!(st.total_collections, 1);
    }

    // 2. Target is an already-initialized empty DB -> replaced with bundled DB.
    let t2 = root.join("t2_empty");
    {
        let db = GoDatabase::open(&t2).unwrap();
        assert_eq!(db.stats().unwrap().total_games, 0);
        assert_eq!(db.stats().unwrap().total_dojo_problems, 0);
    }
    assert!(seed_db_from_bundle_if_empty(&t2, &bundled).unwrap());
    {
        let db = GoDatabase::open(&t2).unwrap();
        let st = db.stats().unwrap();
        assert_eq!(st.total_games, 1);
        assert_eq!(st.total_dojo_problems, 1);
    }

    // 3. Target already has 1 game -> never overwritten.
    let t3 = root.join("t3_has_game");
    {
        let db = GoDatabase::open(&t3).unwrap();
        let sgf = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[UserB]PW[UserW];B[qd];W[dc])";
        assert!(matches!(
            db.ingest_game(prep(sgf, "user.sgf"), None).unwrap(),
            IngestOutcome::Inserted(_)
        ));
    }
    assert!(!seed_db_from_bundle_if_empty(&t3, &bundled).unwrap());
    {
        let db = GoDatabase::open(&t3).unwrap();
        let st = db.stats().unwrap();
        assert_eq!(st.total_games, 1);
        assert_eq!(st.total_dojo_problems, 0);
        assert_eq!(db.get_game_meta(1).unwrap().unwrap().pb_raw, "UserB");
    }

    // 4. Target already has 1 dojo problem (with 0 games) -> never overwritten.
    let t4 = root.join("t4_has_dojo");
    {
        let db = GoDatabase::open(&t4).unwrap();
        let pid = db.create_or_get_dojo_pack("UserPack", false).unwrap();
        assert!(db.ingest_dojo_problem(pid, sample_dojo("up1", 3, 3), false).unwrap().is_some());
    }
    assert!(!seed_db_from_bundle_if_empty(&t4, &bundled).unwrap());
    {
        let db = GoDatabase::open(&t4).unwrap();
        let st = db.stats().unwrap();
        assert_eq!(st.total_games, 0);
        assert_eq!(st.total_dojo_problems, 1);
    }

    // 5. Target is currently locked -> returns Err(DbError::Locked(_)).
    let t5 = root.join("t5_locked");
    let _held = GoDatabase::open(&t5).unwrap();
    let lock_res = seed_db_from_bundle_if_empty(&t5, &bundled);
    assert!(matches!(lock_res, Err(DbError::Locked(_))), "expected Locked, got {lock_res:?}");
    drop(_held);

    // 6. Bundled dir missing/invalid -> Ok(false).
    let t6 = root.join("t6_missing_bundle");
    assert!(!seed_db_from_bundle_if_empty(&t6, &root.join("does_not_exist")).unwrap());
    assert!(!t6.exists());

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn merge_user_db_onto_bundled_preserves_user_games_and_extensions() {
    let root = temp_dir("merge_bundled");
    let bundled = root.join("bundled_db");
    {
        let db = GoDatabase::open(&bundled).unwrap();
        let bc = db.create_or_get_collection("ProGames", CollectionKind::Book).unwrap();
        let g1 = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[柯洁]PW[AlphaGo];B[pd];W[dd];B[pp];W[dp])";
        let g2 = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[吴清源]PW[木谷实];B[qd];W[dc];B[pq];W[dq];B[co])";
        assert!(matches!(db.ingest_game(prep(g1, "b1.sgf"), Some(bc)).unwrap(), IngestOutcome::Inserted(_)));
        assert!(matches!(db.ingest_game(prep(g2, "b2.sgf"), Some(bc)).unwrap(), IngestOutcome::Inserted(_)));
        let pid = db.create_or_get_dojo_pack("BundledDojo", false).unwrap();
        assert!(db.ingest_dojo_problem(pid, sample_dojo("bd1", 2, 2), false).unwrap().is_some());
        db.compact().unwrap();
    }

    let user_dir = root.join("user_db");
    {
        let db = GoDatabase::open(&user_dir).unwrap();
        let uc = db.create_or_get_collection("MyCustom", CollectionKind::UserFolder).unwrap();
        let ug = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[wonfun]PW[柯洁];B[cp];W[ep];B[eq];W[dq];B[fq];W[fp])";
        let IngestOutcome::Inserted(ugid) =
            db.ingest_game(prep(ug, "user1.sgf"), Some(uc)).unwrap()
        else {
            panic!("expected user game insert");
        };
        assert!(db.put_game_coach_json(ugid, br#"{"summary":"good"}"#).unwrap());
        let up = db.create_or_get_dojo_pack("MyDojo", false).unwrap();
        assert!(db.ingest_dojo_problem(up, sample_dojo("ud1", 5, 5), false).unwrap().is_some());
    }

    let rep = merge_user_db_onto_bundled(&user_dir, &bundled).unwrap();
    assert_eq!(rep.preserved_games, 1);
    assert_eq!(rep.preserved_dojo, 1);
    assert_eq!(rep.total_games, 3);
    assert_eq!(rep.total_dojo, 2);

    let merged = GoDatabase::open(&user_dir).unwrap();
    assert!(merged.is_bundled_seed_merged());
    let st = merged.stats().unwrap();
    assert_eq!(st.total_games, 3);
    assert_eq!(st.total_dojo_problems, 2);
    let colls = merged.list_collections();
    assert!(colls.iter().any(|c| c.name == "ProGames"));
    assert!(colls.iter().any(|c| c.name == "MyCustom"));
    let user_items = merged
        .list_games(&GameQuery {
            text: "wonfun".into(),
            limit: 10,
            ..GameQuery::default()
        })
        .unwrap();
    assert_eq!(user_items.len(), 1);
    let coach = merged.get_game_coach_json(user_items[0].meta.game_id).unwrap();
    assert_eq!(coach.as_deref(), Some(br#"{"summary":"good"}"#.as_slice()));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn merge_user_db_onto_bundled_upgrades_revision_and_drops_old_bundled_mojibake() {
    let root = temp_dir("merge_rev");
    let r1 = root.join("bundled_r1");
    {
        let db = GoDatabase::open(&r1).unwrap();
        let bc = db.create_or_get_collection("ProGames", CollectionKind::Book).unwrap();
        let bad = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[\u{FFFD}?艺指导B]PW[AlphaGo];B[pd];W[dd];B[pp];W[dp])";
        assert!(matches!(
            db.ingest_game(prep(bad, "bad.sgf"), Some(bc)).unwrap(),
            IngestOutcome::Inserted(_)
        ));
        let pid = db.create_or_get_dojo_pack("BundledDojo", false).unwrap();
        assert!(db.ingest_dojo_problem(pid, sample_dojo("bd1", 2, 2), false).unwrap().is_some());
        db.compact().unwrap();
    }

    let user_dir = root.join("user_db");
    assert!(seed_db_from_bundle_if_empty(&user_dir, &r1).unwrap());
    {
        let db = GoDatabase::open(&user_dir).unwrap();
        let uc = db.create_or_get_collection("MyCustom", CollectionKind::UserFolder).unwrap();
        let ug = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[UserA]PW[UserB];B[cp];W[ep];B[eq];W[dq];B[fq];W[fp])";
        let IngestOutcome::Inserted(ugid) =
            db.ingest_game(prep(ug, "u1.sgf"), Some(uc)).unwrap()
        else {
            panic!("expected user insert");
        };
        assert!(db.put_game_coach_json(ugid, br#"{"ok":true}"#).unwrap());
        let srs = SrsCard {
            reps: 2,
            ..SrsCard::default()
        };
        db.update_dojo_srs(1, srs).unwrap();
        db.persist().unwrap();
    }

    let r2 = root.join("bundled_r2");
    {
        let db = GoDatabase::open(&r2).unwrap();
        let bc = db.create_or_get_collection("ProGames", CollectionKind::Book).unwrap();
        let clean = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[绝艺指导B]PW[AlphaGo];B[pd];W[dd];B[pp];W[dp])";
        assert!(matches!(
            db.ingest_game(prep(clean, "clean.sgf"), Some(bc)).unwrap(),
            IngestOutcome::Inserted(_)
        ));
        let pid = db.create_or_get_dojo_pack("BundledDojo", false).unwrap();
        assert!(db.ingest_dojo_problem(pid, sample_dojo("bd1", 2, 2), false).unwrap().is_some());
        db.compact().unwrap();
    }
    std::fs::write(r2.join("seed_rev"), "r2\n").unwrap();

    let rep = merge_user_db_onto_bundled(&user_dir, &r2).unwrap();
    assert_eq!(rep.preserved_games, 1);
    assert_eq!(rep.preserved_dojo, 0);
    assert_eq!(rep.total_games, 2);
    assert_eq!(rep.total_dojo, 1);

    let upgraded = GoDatabase::open(&user_dir).unwrap();
    assert_eq!(upgraded.bundled_seed_rev().as_deref(), Some("r2"));
    assert!(upgraded.list_players("\u{FFFD}", 50).is_empty());
    // "绝艺指导B" intentionally folds into seed entity #106 "绝艺" (FineArt).
    assert!(
        upgraded
            .list_players("绝艺", 10)
            .iter()
            .any(|p| p.entity.player_id == 106 && p.entity.canonical_name == "绝艺" && p.game_count == 1)
    );
    let user_items = upgraded
        .list_games(&GameQuery {
            text: "UserA".into(),
            limit: 10,
            ..GameQuery::default()
        })
        .unwrap();
    assert_eq!(user_items.len(), 1);
    assert_eq!(
        upgraded
            .get_game_coach_json(user_items[0].meta.game_id)
            .unwrap()
            .as_deref(),
        Some(br#"{"ok":true}"#.as_slice())
    );
    assert_eq!(upgraded.get_dojo_problem(1).unwrap().unwrap().problem.srs.reps, 2);
    let _ = std::fs::remove_dir_all(&root);
}

fn zip_dir_to_file(src_dir: &std::path::Path, zip_path: &std::path::Path, wrapper: Option<&str>) {
    use std::io::Write as _;
    let file = std::fs::File::create(zip_path).unwrap();
    let mut zw = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);

    fn walk(
        zw: &mut zip::ZipWriter<std::fs::File>,
        base: &std::path::Path,
        cur: &std::path::Path,
        wrapper: Option<&str>,
        opts: zip::write::SimpleFileOptions,
    ) {
        for entry in std::fs::read_dir(cur).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let rel = path.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
            let archive_name = match wrapper {
                Some(w) => format!("{w}/{rel}"),
                None => rel,
            };
            if path.is_dir() {
                walk(zw, base, &path, wrapper, opts);
            } else if path.is_file() {
                zw.start_file(archive_name, opts).unwrap();
                let bytes = std::fs::read(&path).unwrap();
                zw.write_all(&bytes).unwrap();
            }
        }
    }

    walk(&mut zw, src_dir, src_dir, wrapper, opts);
    zw.finish().unwrap();
}

#[test]
fn external_db_zip_detect_extract_and_import_to_default() {
    let root = temp_dir("ext_db_zip");
    let ext_db = root.join("ext_db");
    {
        let db = GoDatabase::open(&ext_db).unwrap();
        let cid = db.create_or_get_collection("ExtPack", CollectionKind::Book).unwrap();
        let g1 = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[ExtBlack]PW[ExtWhite];B[pd];W[dd];B[pp];W[dp])";
        assert!(matches!(
            db.ingest_game(prep(g1, "ext1.sgf"), Some(cid)).unwrap(),
            IngestOutcome::Inserted(_)
        ));
        let pid = db.create_or_get_dojo_pack("ExtDojo", false).unwrap();
        assert!(db.ingest_dojo_problem(pid, sample_dojo("ed1", 2, 2), false).unwrap().is_some());
        db.compact().unwrap();
    }
    assert!(is_valid_db_dir(&ext_db));
    assert!(!is_valid_db_dir(&root));

    // Wrapped DB zip is detected and extracts cleanly (skipping locks).
    let wrapped_zip = root.join("lanke_db_wrapped.zip");
    zip_dir_to_file(&ext_db, &wrapped_zip, Some("lanke_db_full"));
    assert!(is_db_zip_archive(&wrapped_zip));

    // Regular SGF zip is NOT detected as a fjall DB archive.
    let sgf_zip = root.join("plain_games.zip");
    {
        use std::io::Write as _;
        let mut zw = zip::ZipWriter::new(std::fs::File::create(&sgf_zip).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("game1.sgf", opts).unwrap();
        zw.write_all(b"(;GM[1]SZ[19];B[pd])").unwrap();
        zw.finish().unwrap();
    }
    assert!(!is_db_zip_archive(&sgf_zip));

    let extracted = root.join("extracted_db");
    extract_db_zip_to_dir(&wrapped_zip, &extracted).unwrap();
    assert!(is_valid_db_dir(&extracted));
    assert!(!extracted.join("lock").exists());
    assert!(!extracted.join(".lanke.lock").exists());
    {
        let reopened = GoDatabase::open(&extracted).unwrap();
        assert_eq!(reopened.stats().unwrap().total_games, 1);
        assert_eq!(reopened.stats().unwrap().total_dojo_problems, 1);
    }

    // Importing DB zip into a populated default DB preserves existing user game
    // and leaves the source zip untouched.
    let default_db = root.join("default_db");
    {
        let db = GoDatabase::open(&default_db).unwrap();
        let uc = db.create_or_get_collection("MyGames", CollectionKind::UserFolder).unwrap();
        let ug = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[LocalUser]PW[Opponent];B[cp];W[ep];B[eq];W[dq])";
        assert!(matches!(
            db.ingest_game(prep(ug, "local.sgf"), Some(uc)).unwrap(),
            IngestOutcome::Inserted(_)
        ));
        db.persist().unwrap();
    }
    let rep = import_external_db_to_default(&wrapped_zip, &default_db).unwrap();
    assert_eq!(rep.preserved_games, 1);
    assert_eq!(rep.total_games, 2);
    assert_eq!(rep.total_dojo, 1);
    assert!(wrapped_zip.is_file());
    {
        let db = GoDatabase::open(&default_db).unwrap();
        assert_eq!(
            db.list_games(&GameQuery {
                text: "LocalUser".into(),
                limit: 10,
                ..GameQuery::default()
            })
            .unwrap()
            .len(),
            1
        );
        assert_eq!(
            db.list_games(&GameQuery {
                text: "ExtBlack".into(),
                limit: 10,
                ..GameQuery::default()
            })
            .unwrap()
            .len(),
            1
        );
    }

    // Importing directly from an external directory also merges cleanly.
    let default_db2 = root.join("default_db2");
    let rep2 = import_external_db_to_default(&ext_db, &default_db2).unwrap();
    assert_eq!(rep2.total_games, 1);
    assert_eq!(rep2.total_dojo, 1);
    assert!(matches!(
        import_external_db_to_default(&default_db2, &default_db2),
        Err(DbError::Invalid(_))
    ));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn paged_games_and_players_filters_and_sorting() {
    use kata_db::{GameResultFilter, PlayerQuery, PlayerSort};
    let dir = temp_dir("paged_filters");
    let db = GoDatabase::open(&dir).unwrap();
    let cid = db.create_or_get_collection("Mix", CollectionKind::Book).unwrap();

    // 4 games across eras, results, board sizes, variations, and coach/comment flags.
    let g1 = "(;GM[1]FF[4]SZ[19]PB[Shin Jinseo]PW[Ke Jie]DT[2024-05-01]RE[B+R];B[pd];W[dd]C[nice])";
    let g2 = "(;GM[1]FF[4]SZ[19]PB[Cho Chikun]PW[Lee Sedol]DT[1998-03-10]RE[W+2.5];B[dp](;W[pd])(;W[dd]))";
    let g3 = "(;GM[1]FF[4]SZ[9]PB[Ke Jie]PW[Shin Jinseo]DT[2015-08-20]RE[0];B[ee];W[ce])";
    let g4 = "(;GM[1]FF[4]SZ[13]PB[Cho Chikun]PW[Ke Jie]DT[2005-01-02]RE[W+R];B[dd];W[jj])";
    for (s, lbl) in [(g1, "g1"), (g2, "g2"), (g3, "g3"), (g4, "g4")] {
        let out = db.ingest_game(prep(s, lbl), Some(cid)).unwrap();
        if lbl == "g1"
            && let IngestOutcome::Inserted(id) = out
        {
            db.put_game_coach_json(id, br#"{"s":"ok"}"#).unwrap();
        }
    }

    // Unfiltered paged + sort order (desc vs asc).
    let p_desc = db
        .list_games_paged(&GameQuery {
            limit: 2,
            offset: 0,
            ..GameQuery::default()
        })
        .unwrap();
    assert_eq!(p_desc.total_matching, 4);
    assert!(!p_desc.total_capped);
    assert_eq!(p_desc.items[0].meta.played_date, 20_240_501);
    let p_desc_2 = db
        .list_games_paged(&GameQuery {
            limit: 2,
            offset: 2,
            ..GameQuery::default()
        })
        .unwrap();
    assert_eq!(p_desc_2.items[1].meta.played_date, 19_980_310);
    let p_asc = db
        .list_games_paged(&GameQuery {
            limit: 2,
            sort_asc: true,
            ..GameQuery::default()
        })
        .unwrap();
    assert_eq!(p_asc.items[0].meta.played_date, 19_980_310);

    // Flag & result & era filters.
    assert_eq!(
        db.list_games_paged(&GameQuery {
            only_variations: true,
            ..GameQuery::default()
        })
        .unwrap()
        .total_matching,
        1
    );
    assert_eq!(
        db.list_games_paged(&GameQuery {
            only_coach: true,
            ..GameQuery::default()
        })
        .unwrap()
        .total_matching,
        1
    );
    assert_eq!(
        db.list_games_paged(&GameQuery {
            result_filter: GameResultFilter::WhiteWin,
            ..GameQuery::default()
        })
        .unwrap()
        .total_matching,
        2
    );
    assert_eq!(
        db.list_games_paged(&GameQuery {
            result_filter: GameResultFilter::Counted,
            ..GameQuery::default()
        })
        .unwrap()
        .total_matching,
        1
    );
    assert_eq!(
        db.list_games_paged(&GameQuery {
            result_filter: GameResultFilter::Jigo,
            ..GameQuery::default()
        })
        .unwrap()
        .total_matching,
        1
    );
    assert_eq!(
        db.list_games_paged(&GameQuery {
            date_min: Some(20_100_101),
            date_max: Some(20_191_231),
            ..GameQuery::default()
        })
        .unwrap()
        .total_matching,
        1
    );

    // Players paged: region + min_games + sort.
    let kr_page = db.list_players_paged(&PlayerQuery {
        region: "KR".into(),
        min_games: 1,
        sort: PlayerSort::GamesDesc,
        offset: 0,
        limit: 10,
        ..PlayerQuery::default()
    });
    assert!(kr_page.total_matching >= 2);
    assert!(kr_page.items.iter().all(|p| p.entity.country == "KR"));
    let min3 = db.list_players_paged(&PlayerQuery {
        min_games: 3,
        limit: 10,
        ..PlayerQuery::default()
    });
    assert_eq!(min3.total_matching, 1); // Ke Jie has 3 games.
    let by_name = db.list_players_paged(&PlayerQuery {
        min_games: 1,
        sort: PlayerSort::NameAsc,
        limit: 2,
        ..PlayerQuery::default()
    });
    assert_eq!(by_name.items.len(), 2);
    assert!(
        by_name.items[0].entity.canonical_name.to_lowercase()
            <= by_name.items[1].entity.canonical_name.to_lowercase()
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sample_calibrated_dojo_problems_matches_closest_kyu_and_excludes_used() {
    let dir = temp_dir("dojo_sample");
    let db = GoDatabase::open(&dir).unwrap();
    let pid = db.create_or_get_dojo_pack("Calib", false).unwrap();

    let mk = |id: &str, x: u8, y: u8, rank: &str, topic: DojoTopic, sgf: &str| {
        let mut p = sample_dojo(id, x, y);
        p.rank_label = rank.into();
        p.topic = topic;
        p.solution_tree_sgf = sgf.into();
        p
    };
    let d1 = db
        .ingest_dojo_problem(pid, mk("c1", 2, 2, "10k", DojoTopic::LifeDeath, "(;GM[1]SZ[9];B[cd]C[【正解】])"), false)
        .unwrap()
        .unwrap();
    let _d2 = db
        .ingest_dojo_problem(pid, mk("c2", 3, 2, "2d", DojoTopic::LifeDeath, "(;GM[1]SZ[9];B[dd]C[【正解】])"), false)
        .unwrap()
        .unwrap();
    let _d3 = db
        .ingest_dojo_problem(pid, mk("c3", 4, 2, "10k", DojoTopic::Tesuji, "(;GM[1]SZ[9];B[ee]C[【正解】])"), false)
        .unwrap()
        .unwrap();
    // Unparseable rank or empty solution tree must be skipped.
    let _d4 = db
        .ingest_dojo_problem(pid, mk("c4", 5, 2, "???", DojoTopic::LifeDeath, "(;GM[1]SZ[9];B[ff]C[【正解】])"), false)
        .unwrap();
    let _d5 = db
        .ingest_dojo_problem(pid, mk("c5", 6, 2, "10k", DojoTopic::LifeDeath, ""), false)
        .unwrap();

    let mut excl = std::collections::HashSet::new();
    let res = db
        .sample_calibrated_dojo_problems(9.5, Some(DojoTopic::LifeDeath), &excl, 2)
        .unwrap();
    assert_eq!(res.len(), 2);
    assert_eq!(res[0].0, d1);
    assert!((res[0].1 - 10.0).abs() < 1e-9);

    excl.insert(d1);
    let res2 = db
        .sample_calibrated_dojo_problems(9.5, Some(DojoTopic::LifeDeath), &excl, 2)
        .unwrap();
    assert_eq!(res2.len(), 1);
    assert_ne!(res2[0].0, d1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn decode_zip_entry_name_and_fox_chessid_index() {
    use kata_db::decode_zip_entry_name;

    // UTF-8, GBK, Shift-JIS, Big5 ZIP filenames
    assert_eq!(decode_zip_entry_name("烂柯棋道.sgf".as_bytes(), false), "烂柯棋道.sgf");
    let (gbk, _, _) = encoding_rs::GBK.encode("围棋名人战决赛第一局.sgf");
    assert_eq!(decode_zip_entry_name(&gbk, false), "围棋名人战决赛第一局.sgf");
    let (sjis, _, _) = encoding_rs::SHIFT_JIS.encode("本因坊戦挑戦手合第一局.sgf");
    assert_eq!(decode_zip_entry_name(&sjis, false), "本因坊戦挑戦手合第一局.sgf");
    let (big5, _, _) = encoding_rs::BIG5.encode("圍棋棋聖戰決賽第一局.sgf");
    assert_eq!(decode_zip_entry_name(&big5, false), "圍棋棋聖戰決賽第一局.sgf");

    // FoxWQ pure-DB ingest, lookup, list, dedup, and trash filtering
    let dir = std::env::temp_dir().join(format!("lanke-fox-db-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let db = GoDatabase::open(&dir).unwrap();
    let sgf = "(;GM[1]FF[4]SZ[19]PB[FoxA]PW[FoxB]RE[B+R];B[pd];W[dd];B[pp];W[dp])";
    let (gid1, ed1, _) = db
        .ingest_fox_game(
            "fox_9001",
            sgf,
            "野狐下载",
            "fox_9001.sgf".into(),
            kata_core::Ruleset::Chinese,
        )
        .unwrap();
    assert_eq!(db.lookup_fox_chessid("fox_9001").unwrap(), Some((gid1, ed1)));
    assert!(db.list_fox_chessids().unwrap().contains("fox_9001"));

    // Duplicate ingest maps to the same game_id without duplicating rows.
    let (gid2, _, _) = db
        .ingest_fox_game(
            "fox_9001",
            sgf,
            "野狐下载",
            "fox_9001.sgf".into(),
            kata_core::Ruleset::Chinese,
        )
        .unwrap();
    assert_eq!(gid1, gid2);

    // Trashing removes the game from lookup_fox_chessid and list_fox_chessids.
    db.trash_game(gid1).unwrap();
    assert_eq!(db.lookup_fox_chessid("fox_9001").unwrap(), None);
    assert!(!db.list_fox_chessids().unwrap().contains("fox_9001"));

    let _ = std::fs::remove_dir_all(&dir);
}
