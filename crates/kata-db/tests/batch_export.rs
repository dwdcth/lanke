use kata_core::{BoardSize, Color, DojoProblem, DojoTopic, Move, SrsCard, parse_sgf};
use kata_db::{
    CollectionKind, GameQuery, GameSource, GoDatabase, IngestOutcome, PreparedGame,
    export_collections_dir, export_collections_zip, export_dojo_problems_dir,
    export_dojo_problems_zip, export_games_dir, export_games_zip, export_sgf_bundle_zip,
};

use std::ops::Deref;
use std::path::{Path, PathBuf};

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "kata_db_batch_export_{name}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl AsRef<Path> for TempDirGuard {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Deref for TempDirGuard {
    type Target = Path;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_dir(name: &str) -> TempDirGuard {
    TempDirGuard::new(name)
}

fn prep(sgf: &str, label: &str) -> PreparedGame {
    let tree = parse_sgf(sgf).unwrap();
    PreparedGame::from_tree(
        &tree,
        sgf.as_bytes(),
        sgf.to_string(),
        GameSource::ImportFile,
        label.into(),
    )
}

#[test]
fn batch_export_games_active_and_trashed_and_dedup_filenames() {
    let dir = unique_dir("games");
    let db = GoDatabase::open(dir.join("db")).unwrap();
    let sgf1 = "(;GM[1]FF[4]SZ[19]PB[Alpha]PW[Beta]DT[2025-01-01]RE[B+R];B[pd];W[dd])";
    let sgf2 = "(;GM[1]FF[4]SZ[19]PB[Gamma]PW[Delta]DT[2025-01-02]RE[W+R];B[qd];W[dp])";
    let IngestOutcome::Inserted(g1) = db.ingest_game(prep(sgf1, "g1.sgf"), None).unwrap() else {
        panic!("expected Inserted");
    };
    let IngestOutcome::Inserted(g2) = db.ingest_game(prep(sgf2, "g2.sgf"), None).unwrap() else {
        panic!("expected Inserted");
    };
    db.trash_game(g2).unwrap();

    let active_ids = db.list_matching_game_ids(&GameQuery::default(), 100).unwrap();
    assert_eq!(active_ids, vec![g1]);

    let trash_ids = db
        .list_matching_game_ids(
            &GameQuery {
                only_trashed: true,
                ..GameQuery::default()
            },
            100,
        )
        .unwrap();
    assert_eq!(trash_ids, vec![g2]);

    // Export both active and trashed games to ZIP and folder.
    let zip_path = dir.join("games.zip");
    let n_zip = export_games_zip(&db, &[g1, g2, g1], &zip_path).unwrap();
    assert_eq!(n_zip, 2);
    let mut zr = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
    assert_eq!(zr.len(), 2);
    for i in 0..zr.len() {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut zr.by_index(i).unwrap(), &mut s).unwrap();
        assert!(parse_sgf(&s).is_ok());
    }

    let out_dir = dir.join("games_out");
    let n_dir = export_games_dir(&db, &[g1, g2], &out_dir).unwrap();
    assert_eq!(n_dir, 2);
    let files: Vec<_> = std::fs::read_dir(&out_dir).unwrap().collect();
    assert_eq!(files.len(), 2);

    // Collision deduplication inside export_sgf_bundle_zip.
    let dup_zip = dir.join("dup.zip");
    let n_dup = export_sgf_bundle_zip(
        &[
            ("same.sgf".into(), sgf1.as_bytes().to_vec()),
            ("same.sgf".into(), sgf2.as_bytes().to_vec()),
        ],
        &dup_zip,
    )
    .unwrap();
    assert_eq!(n_dup, 2);
    let zr_dup = zip::ZipArchive::new(std::fs::File::open(&dup_zip).unwrap()).unwrap();
    assert_eq!(zr_dup.len(), 2);
}

#[test]
fn batch_export_collections_and_dojo_problems() {
    let dir = unique_dir("coll_dojo");
    let db = GoDatabase::open(dir.join("db")).unwrap();
    let c1 = db
        .create_or_get_collection("BookA", CollectionKind::UserFolder)
        .unwrap();
    let c2 = db
        .create_or_get_collection("BookB", CollectionKind::UserFolder)
        .unwrap();
    let sgf1 = "(;GM[1]FF[4]SZ[19]PB[A]PW[B];B[pd];W[dd])";
    let sgf2 = "(;GM[1]FF[4]SZ[19]PB[C]PW[D];B[qd];W[dp])";
    let IngestOutcome::Inserted(g1) = db.ingest_game(prep(sgf1, "g1.sgf"), Some(c1)).unwrap()
    else {
        panic!("expected Inserted");
    };
    let IngestOutcome::Inserted(g2) = db.ingest_game(prep(sgf2, "g2.sgf"), Some(c2)).unwrap()
    else {
        panic!("expected Inserted");
    };
    // Shared game across both collections must only be exported once.
    db.add_game_to_collection(g1, 0, c2).unwrap();

    let cz = dir.join("colls.zip");
    assert_eq!(export_collections_zip(&db, &[c1, c2], &cz).unwrap(), 2);
    let cd = dir.join("colls_dir");
    assert_eq!(export_collections_dir(&db, &[c1, c2], &cd).unwrap(), 2);
    assert_eq!(std::fs::read_dir(&cd).unwrap().count(), 2);
    let _ = g2;

    // Dojo problems (one with solution tree, one bare setup-only).
    let pk = db.create_or_get_dojo_pack("TestPack", false).unwrap();
    let p_tree = DojoProblem {
        id: "t1".into(),
        title: "TreeProblem".into(),
        topic: DojoTopic::LifeDeath,
        rank_label: "3k".into(),
        board_size: BoardSize::square(9),
        first_player: Color::Black,
        komi: 0.0,
        roi: Some((0, 4, 0, 4)),
        setup_stones: vec![Move::play(Color::Black, 2, 2)],
        solution_tree_sgf: "(;GM[1]SZ[9];B[cd]C[正解])".into(),
        source_note: "src".into(),
        source_game_gen: None,
        lesson_brief: None,
        srs: SrsCard::default(),
    };
    let p_bare = DojoProblem {
        id: "t2".into(),
        title: "BareProblem".into(),
        topic: DojoTopic::Tesuji,
        rank_label: "1d".into(),
        board_size: BoardSize::square(9),
        first_player: Color::White,
        komi: 0.0,
        roi: None,
        setup_stones: vec![Move::play(Color::White, 3, 3)],
        solution_tree_sgf: String::new(),
        source_note: "bare note".into(),
        source_game_gen: None,
        lesson_brief: None,
        srs: SrsCard::default(),
    };
    db.ingest_dojo_problem(pk, p_tree, false).unwrap();
    db.ingest_dojo_problem(pk, p_bare, true).unwrap();

    let all_ids = db.list_matching_dojo_ids(Some(pk), None, 100).unwrap();
    assert_eq!(all_ids.len(), 2);
    let ld_ids = db
        .list_matching_dojo_ids(Some(pk), Some(DojoTopic::LifeDeath), 100)
        .unwrap();
    assert_eq!(ld_ids.len(), 1);

    let dz = dir.join("dojo.zip");
    assert_eq!(export_dojo_problems_zip(&db, &all_ids, &dz).unwrap(), 2);
    let mut zr = zip::ZipArchive::new(std::fs::File::open(&dz).unwrap()).unwrap();
    let mut saw_bare_white_setup = false;
    let mut saw_tree_black_setup = false;
    for i in 0..zr.len() {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut zr.by_index(i).unwrap(), &mut s).unwrap();
        let parsed = parse_sgf(&s).unwrap_or_else(|e| panic!("exported dojo SGF must parse ({e}): {s}"));
        let root = parsed.node(parsed.root);
        let gn = root.get_property("GN").unwrap_or("");
        if gn == "BareProblem" {
            assert!(
                root.placements.iter().any(|m| m.player == Color::White && m.coords == Some(kata_core::Coord::new(3, 3))),
                "BareProblem export lost white setup stone: {s}"
            );
            saw_bare_white_setup = true;
        } else if gn == "TreeProblem" {
            assert!(
                root.placements.iter().any(|m| m.player == Color::Black && m.coords == Some(kata_core::Coord::new(2, 2))),
                "TreeProblem export lost black setup stone: {s}"
            );
            saw_tree_black_setup = true;
        }
    }
    assert!(saw_bare_white_setup && saw_tree_black_setup);
    let dd = dir.join("dojo_dir");
    assert_eq!(export_dojo_problems_dir(&db, &all_ids, &dd).unwrap(), 2);
    assert_eq!(std::fs::read_dir(&dd).unwrap().count(), 2);
}
