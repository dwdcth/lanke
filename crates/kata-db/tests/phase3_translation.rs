//! Phase 3 integration tests:
//! 1. Deterministic `node_path_for` across mainline & branches.
//! 2. `SYS_PHRASE_CACHE` dedup across games (0 LLM calls for cached phrases).
//! 3. Batch JSON parsing (with markdown fences), `games_ext[b'T']` persistence,
//!    `FLAG_HAS_I18N`, and `overwrite_edition_sgf` invalidation.
//! 4. GTP coordinate integrity validator (valid preserved, mutated/dropped/
//!    hallucinated rejected & NOT cached, falls back to original).
//! 5. Cooperative cancellation mid-batch.
//! 6. `apply_translation_to_tree` & `export_translated_sgf` move/branch safety.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use kata_core::{Lang, parse_sgf};
use kata_db::{
    GameSource, GoDatabase, IngestOutcome, PreparedGame, TranslationViewMode,
    apply_translation_to_tree, collect_translatable_units, export_translated_sgf,
    extract_gtp_coords, node_path_for, translate_tree_with, validate_coord_integrity,
};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("lanke_db_p3_{tag}_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn prep(sgf: &str, label: &str) -> PreparedGame {
    let tree = parse_sgf(sgf).unwrap();
    PreparedGame::from_tree(&tree, sgf.as_bytes(), sgf.to_string(), GameSource::ImportFile, label.into())
}

#[test]
fn node_path_and_coord_integrity_validator() {
    let sgf = "(;GM[1]FF[4]SZ[19]C[Root];B[pd](;W[dd]C[Main]);(;W[dp]C[Var]))";
    let tree = parse_sgf(sgf).unwrap();
    assert_eq!(node_path_for(&tree, tree.root), Some(String::new()));
    let n_b = tree.node(tree.root).children[0];
    assert_eq!(node_path_for(&tree, n_b), Some("0".to_string()));
    let n_main = tree.node(n_b).children[0];
    let n_var = tree.node(n_b).children[1];
    assert_eq!(node_path_for(&tree, n_main), Some("0.0".to_string()));
    assert_eq!(node_path_for(&tree, n_var), Some("0.1".to_string()));

    // Valid GTP coords (case-insensitive, excludes I, ignores word-embedded tokens like C3PO/K100).
    let coords = extract_gtp_coords("黑q16扳，白R14断，非坐标C3PO/K100/I5");
    assert_eq!(coords.len(), 2);
    assert!(coords.contains("Q16") && coords.contains("R14"));

    assert!(validate_coord_integrity("Play Q16 then D4.", "在 Q16 落子，然后 D4。"));
    // Mutated coord rejected!
    assert!(!validate_coord_integrity("Play Q16.", "在 Q15 落子。"));
    // Dropped coord rejected!
    assert!(!validate_coord_integrity("Play Q16.", "在此处落子。"));
    // Hallucinated coord rejected!
    assert!(!validate_coord_integrity("Good shape.", "好形，应该下 R16。"));
}

#[test]
fn phrase_cache_fence_parsing_fallback_persistence_and_invalidation() {
    let dir = temp_dir("cache_persist");
    let db = GoDatabase::open(&dir).unwrap();

    let sgf1 = "(;GM[1]FF[4]SZ[19]EV[春兰杯]C[黑Q16尖顶好手];B[pd]C[正解];W[dd]C[失败];B[pp]C[正解];W[dp]C[12345])";
    let IngestOutcome::Inserted(gid1) = db.ingest_game(prep(sgf1, "g1"), None).unwrap() else {
        panic!("expected g1 insert");
    };
    let t1 = parse_sgf(sgf1).unwrap();
    let cancel = AtomicBool::new(false);

    // Note: `"12345"` has no letters so it is skipped; `"正解"` appears twice and is deduped!
    // Fake LLM returns fenced JSON with ONE hallucinated coord on `"黑Q16尖顶好手"` (Q16 -> Q15).
    let (tr1, stats1) = translate_tree_with(
        Some(&db),
        &t1,
        0,
        Lang::En,
        "mock-llm",
        &cancel,
        |_sys, usr| {
            let req: serde_json::Map<String, serde_json::Value> =
                serde_json::from_str(usr).unwrap();
            let mut resp = serde_json::Map::new();
            for (k, v) in req {
                let s = v.as_str().unwrap();
                let out = match s {
                    "春兰杯" => "Chunlan Cup",
                    "正解" => "Correct",
                    "失败" => "Failure",
                    "黑Q16尖顶好手" => "Black Q15 kosumi tesuji", // BAD coord!
                    _ => "Other",
                };
                resp.insert(k, serde_json::Value::String(out.into()));
            }
            Ok(format!("```json\n{}\n```", serde_json::Value::Object(resp)))
        },
    )
    .unwrap();

    assert_eq!(stats1.total_units, 5); // EV + root C + 3 text node Cs ("12345" skipped)
    assert_eq!(stats1.llm_translated, 3); // 春兰杯, 正解, 失败
    assert_eq!(stats1.coord_fallbacks, 1); // 黑Q16尖顶好手 fell back to original!
    assert_eq!(tr1.event.as_deref(), Some("Chunlan Cup"));
    assert_eq!(tr1.node_comments.get("").map(String::as_str), Some("黑Q16尖顶好手"));
    assert_eq!(tr1.node_comments.get("0").map(String::as_str), Some("Correct"));
    assert_eq!(tr1.node_comments.get("0.0.0").map(String::as_str), Some("Correct"));
    // Coord-fallback phrase must NOT be cached.
    assert!(
        db.get_cached_phrase(kata_db::lang_to_id(Lang::En), "黑Q16尖顶好手")
            .unwrap()
            .is_none()
    );

    // Persist translation -> sets FLAG_HAS_I18N.
    db.put_game_translation(gid1, &tr1).unwrap();
    assert!(db.get_game_meta(gid1).unwrap().unwrap().has_i18n());
    let loaded = db.get_game_translation(gid1, Lang::En).unwrap().unwrap();
    assert_eq!(loaded.event.as_deref(), Some("Chunlan Cup"));

    // Game 2 reuses `"正解"` and `"失败"` -> 0 LLM calls needed!
    let sgf2 = "(;GM[1]FF[4]SZ[19];B[pd]C[正解];W[dd]C[失败])";
    let t2 = parse_sgf(sgf2).unwrap();
    let mut llm_calls = 0usize;
    let (_tr2, stats2) = translate_tree_with(
        Some(&db),
        &t2,
        0,
        Lang::En,
        "mock-llm",
        &cancel,
        |_s, _u| {
            llm_calls += 1;
            Ok("{}".into())
        },
    )
    .unwrap();
    assert_eq!(llm_calls, 0);
    assert_eq!(stats2.phrase_cache_hits, 2);

    // Export translated & bilingual SGF preserves all moves & variations.
    let out_tr = dir.join("out_en.sgf");
    let out_bi = dir.join("out_bi.sgf");
    export_translated_sgf(&db, gid1, 0, Lang::En, TranslationViewMode::Translated, &out_tr).unwrap();
    export_translated_sgf(&db, gid1, 0, Lang::En, TranslationViewMode::Bilingual, &out_bi).unwrap();
    let tr_tree = parse_sgf(&std::fs::read_to_string(&out_tr).unwrap()).unwrap();
    assert_eq!(tr_tree.node(tr_tree.root).get_property("EV"), Some("Chunlan Cup"));
    assert_eq!(tr_tree.nodes.len(), t1.nodes.len());
    let bi_applied = apply_translation_to_tree(&t1, &tr1, TranslationViewMode::Bilingual);
    let n0 = bi_applied.node(bi_applied.root).children[0];
    assert_eq!(bi_applied.node(n0).note.as_str(), "Correct\n---\n正解");

    // Overwriting edition 0 SGF clears stale translation & FLAG_HAS_I18N!
    let edited = "(;GM[1]FF[4]SZ[19]EV[新赛事];B[pd]C[改动后])";
    db.overwrite_edition_sgf(gid1, 0, edited.into()).unwrap();
    assert!(!db.get_game_meta(gid1).unwrap().unwrap().has_i18n());
    assert!(db.get_game_translation(gid1, Lang::En).unwrap().is_none());
}

#[test]
fn translation_honors_cooperative_cancel_and_staleness_hash() {
    let sgf = "(;GM[1]FF[4]SZ[19];B[pd]C[First note];W[dd]C[Second note])";
    let tree = parse_sgf(sgf).unwrap();
    let (_, h1) = collect_translatable_units(&tree);
    let tree_changed = parse_sgf("(;GM[1]FF[4]SZ[19];B[pd]C[Changed note];W[dd]C[Second note])").unwrap();
    let (_, h2) = collect_translatable_units(&tree_changed);
    assert_ne!(h1, h2);

    let cancel = AtomicBool::new(true);
    let res = translate_tree_with(
        None,
        &tree,
        0,
        Lang::En,
        "mock",
        &cancel,
        |_s, _u| Ok("{}".into()),
    );
    assert!(res.is_err());
}

#[test]
fn review_regressions_edition_mismatch_orphan_purge_and_escape_roundtrip() {
    let dir = temp_dir("p3_regs");
    let db = GoDatabase::open(&dir).unwrap();

    let sgf0 = "(;GM[1]FF[4]SZ[19]C[Orig root];B[pd]C[Note 0])";
    let sgf1 = "(;GM[1]FF[4]SZ[19]C[Edition one];B[pd]C[Note 1])";
    let IngestOutcome::Inserted(gid) = db.ingest_game(prep(sgf0, "g0"), None).unwrap() else {
        panic!("expected insert");
    };
    let IngestOutcome::NewEdition(gid2, ed1) = db.ingest_game(prep(sgf1, "g1"), None).unwrap() else {
        panic!("expected new edition");
    };
    assert_eq!(gid, gid2);

    // Build translation for edition 0 with special SGF characters (']', literal '\n', '---').
    let t0 = parse_sgf(sgf0).unwrap();
    let (_, hash0) = collect_translatable_units(&t0);
    let mut node_comments = std::collections::BTreeMap::new();
    let tricky = "Line 1 [bracket]\\slash\n---\nLine 2";
    node_comments.insert(String::new(), tricky.to_string());
    node_comments.insert("0".to_string(), "Translated ] note".to_string());
    let tr = kata_db::GameTranslation {
        edition_id: 0,
        target_lang_id: kata_db::lang_to_id(Lang::En),
        source_content_hash: hash0,
        model_name: "mock".into(),
        event: None,
        game_name: None,
        game_comment: None,
        node_comments,
        updated_ms: 1,
    };
    db.put_game_translation(gid, &tr).unwrap();

    // P1-1: export_translated_sgf must reject mismatched edition_id.
    let out_mismatch = dir.join("mismatch.sgf");
    let err = export_translated_sgf(
        &db,
        gid,
        ed1,
        Lang::En,
        TranslationViewMode::Translated,
        &out_mismatch,
    )
    .unwrap_err();
    assert!(matches!(err, kata_db::DbError::NotFound(_)));
    assert!(!out_mismatch.exists());

    // Escape roundtrip through export + parse_sgf.
    let out_ok = dir.join("escape_ok.sgf");
    export_translated_sgf(
        &db,
        gid,
        0,
        Lang::En,
        TranslationViewMode::Translated,
        &out_ok,
    )
    .unwrap();
    let reparsed = parse_sgf(&std::fs::read_to_string(&out_ok).unwrap()).unwrap();
    assert_eq!(reparsed.node(reparsed.root).note, tricky);
    let n0 = reparsed.node(reparsed.root).children[0];
    assert_eq!(reparsed.node(n0).note, "Translated ] note");

    // P1-2: late put_game_translation after purge_game must NOT leave an orphan row.
    db.trash_game(gid).unwrap();
    db.purge_game(gid).unwrap();
    db.put_game_translation(gid, &tr).unwrap();
    assert!(db.get_game_translation(gid, Lang::En).unwrap().is_none());
}
