use kata_core::parse_sgf;
use kata_db::{
    CollectionKind, FLAG_USER_EDITED, GameQuery, GameSource, GoDatabase, IngestOutcome,
    PreparedGame, merge_user_db_onto_bundled,
};
use std::ops::Deref;
use std::path::{Path, PathBuf};

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "kata_db_batch3_{name}_{}_{}",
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
fn collection_counts_sync_on_trash_restore_and_purge() {
    let dir = unique_dir("coll_trash");
    let db = GoDatabase::open(&dir).unwrap();
    let cid = db
        .create_or_get_collection("Favorites", CollectionKind::UserFolder)
        .unwrap();
    let sgf = "(;GM[1]FF[4]SZ[19]PB[Alpha]PW[Beta]DT[2025-01-01]RE[B+R];B[pd];W[dd])";
    let IngestOutcome::Inserted(gid) = db.ingest_game(prep(sgf, "g1.sgf"), Some(cid)).unwrap()
    else {
        panic!("expected Inserted");
    };

    let colls = db.list_collections();
    assert_eq!(colls.iter().find(|c| c.id == cid).unwrap().game_count, 1);
    let page = db
        .list_games_paged(&GameQuery {
            collection_id: Some(cid),
            limit: 10,
            ..GameQuery::default()
        })
        .unwrap();
    assert_eq!(page.total_matching, 1);

    db.trash_game(gid).unwrap();
    assert_eq!(
        db.list_collections()
            .iter()
            .find(|c| c.id == cid)
            .unwrap()
            .game_count,
        0
    );
    let page_after_trash = db
        .list_games_paged(&GameQuery {
            collection_id: Some(cid),
            limit: 10,
            ..GameQuery::default()
        })
        .unwrap();
    assert_eq!(page_after_trash.total_matching, 0);
    assert!(page_after_trash.items.is_empty());

    db.restore_game(gid).unwrap();
    assert_eq!(
        db.list_collections()
            .iter()
            .find(|c| c.id == cid)
            .unwrap()
            .game_count,
        1
    );

    // Trash then purge must NOT double-decrement collection count.
    db.trash_game(gid).unwrap();
    db.purge_game(gid).unwrap();
    assert_eq!(
        db.list_collections()
            .iter()
            .find(|c| c.id == cid)
            .unwrap()
            .game_count,
        0
    );
    drop(db);
}

#[test]
fn self_play_counts_once_live_and_after_reopen() {
    let dir = unique_dir("self_play");
    let sgf = "(;GM[1]FF[4]SZ[19]PB[SelfPlayer]PW[SelfPlayer]DT[2025-02-01]RE[B+R];B[pd];W[dd])";
    let gid = {
        let db = GoDatabase::open(&dir).unwrap();
        let IngestOutcome::Inserted(gid) = db.ingest_game(prep(sgf, "self.sgf"), None).unwrap()
        else {
            panic!("expected Inserted");
        };
        let meta = db.get_game_meta(gid).unwrap().unwrap();
        assert_eq!(meta.black_id, meta.white_id);
        let page = db
            .list_games_paged(&GameQuery {
                player_id: Some(meta.black_id),
                limit: 10,
                ..GameQuery::default()
            })
            .unwrap();
        assert_eq!(page.total_matching, 1);
        gid
    };

    let db2 = GoDatabase::open(&dir).unwrap();
    let meta = db2.get_game_meta(gid).unwrap().unwrap();
    let page2 = db2
        .list_games_paged(&GameQuery {
            player_id: Some(meta.black_id),
            limit: 10,
            ..GameQuery::default()
        })
        .unwrap();
    assert_eq!(page2.total_matching, 1);

    db2.trash_game(gid).unwrap();
    let page3 = db2
        .list_games_paged(&GameQuery {
            player_id: Some(meta.black_id),
            limit: 10,
            ..GameQuery::default()
        })
        .unwrap();
    assert_eq!(page3.total_matching, 0);
    drop(db2);
}

#[test]
fn alias_search_remove_alias_and_collection_crud() {
    let dir = unique_dir("alias_coll");
    let db = GoDatabase::open(&dir).unwrap();
    let sgf = "(;GM[1]FF[4]SZ[19]PB[HeroName]PW[Opponent]DT[2025-03-01]RE[B+R];B[pd];W[dd])";
    let IngestOutcome::Inserted(gid) = db.ingest_game(prep(sgf, "h.sgf"), None).unwrap() else {
        panic!("expected Inserted");
    };
    let meta = db.get_game_meta(gid).unwrap().unwrap();

    db.bind_player_alias("ShadowFox", meta.black_id).unwrap();
    let found = db
        .list_games_paged(&GameQuery {
            text: "shadowfox".into(),
            limit: 10,
            ..GameQuery::default()
        })
        .unwrap();
    assert_eq!(found.total_matching, 1);

    assert!(db.remove_player_alias(meta.black_id, "ShadowFox").unwrap());
    let after = db
        .list_games_paged(&GameQuery {
            text: "shadowfox".into(),
            limit: 10,
            ..GameQuery::default()
        })
        .unwrap();
    assert_eq!(after.total_matching, 0);

    let cid = db
        .create_or_get_collection("OldBook", CollectionKind::UserFolder)
        .unwrap();
    db.add_game_to_collection(gid, 0, cid).unwrap();
    db.rename_collection(cid, "NewBook").unwrap();
    assert_eq!(
        db.list_collections()
            .iter()
            .find(|c| c.id == cid)
            .unwrap()
            .name,
        "NewBook"
    );
    assert_eq!(
        db.list_collections()
            .iter()
            .find(|c| c.id == cid)
            .unwrap()
            .game_count,
        1
    );

    db.remove_game_from_collection(gid, cid).unwrap();
    assert_eq!(
        db.list_collections()
            .iter()
            .find(|c| c.id == cid)
            .unwrap()
            .game_count,
        0
    );

    db.add_game_to_collection(gid, 0, cid).unwrap();
    let unlinked = db.delete_collection(cid).unwrap();
    assert_eq!(unlinked, 1);
    assert!(db.list_collections().iter().all(|c| c.id != cid));
    assert!(db.get_game_meta(gid).unwrap().unwrap().collections.is_empty());

    drop(db);
}

#[test]
fn merge_preserves_flag_user_edited_across_multiple_upgrades() {
    let dir = unique_dir("merge_user_edited");
    let target = dir.join("user_db");
    let b1 = dir.join("bundled_r1");
    let b2 = dir.join("bundled_r2");
    let b3 = dir.join("bundled_r3");

    let base_sgf = "(;GM[1]FF[4]SZ[19]PB[Alpha]PW[Beta]DT[2025-01-01]RE[B+R];B[pd];W[dd])";
    let edited_sgf = "(;GM[1]FF[4]SZ[19]PB[Alpha]PW[Beta]DT[2025-01-01]RE[B+R];B[pd]C[user note];W[dd])";

    // Build bundled r1 with one game in bundled collection "CoreBook".
    {
        let db = GoDatabase::open(&b1).unwrap();
        let cid = db.create_or_get_collection("CoreBook", CollectionKind::Book).unwrap();
        let _ = db.ingest_game(prep(base_sgf, "g1.sgf"), Some(cid)).unwrap();
        db.persist().unwrap();
    }
    // Seed user DB from r1 and edit the game so FLAG_USER_EDITED is set.
    merge_user_db_onto_bundled(&target, &b1).unwrap();
    {
        let db = GoDatabase::open(&target).unwrap();
        let list = db.list_games(&GameQuery::default()).unwrap();
        assert_eq!(list.len(), 1);
        let gid = list[0].meta.game_id;
        let ed = list[0].edition_id;
        db.overwrite_edition_sgf(gid, ed, edited_sgf.to_string()).unwrap();
        let meta = db.get_game_meta(gid).unwrap().unwrap();
        assert_ne!(meta.flags & FLAG_USER_EDITED, 0, "edit must set FLAG_USER_EDITED");
        db.persist().unwrap();
    }

    // Build bundled r2 and r3 with same collection name and updated stock game.
    let r2_sgf = "(;GM[1]FF[4]SZ[19]PB[Gamma]PW[Delta]DT[2025-02-01]RE[W+R];B[qd];W[dp])";
    for bdir in [&b2, &b3] {
        let db = GoDatabase::open(bdir).unwrap();
        let cid = db.create_or_get_collection("CoreBook", CollectionKind::Book).unwrap();
        let _ = db.ingest_game(prep(r2_sgf, "r2.sgf"), Some(cid)).unwrap();
        db.persist().unwrap();
    }

    // Upgrade r1 -> r2: user-edited game AND FLAG_USER_EDITED must survive.
    merge_user_db_onto_bundled(&target, &b2).unwrap();
    {
        let db = GoDatabase::open(&target).unwrap();
        let list = db.list_games(&GameQuery::default()).unwrap();
        let edited = list
            .iter()
            .find(|g| g.meta.pb_raw == "Alpha")
            .expect("user-edited game must survive r1->r2");
        assert_ne!(
            edited.meta.flags & FLAG_USER_EDITED,
            0,
            "FLAG_USER_EDITED must propagate during r1->r2 merge"
        );
        let ed = db.get_game_edition(edited.meta.game_id, edited.edition_id).unwrap().unwrap();
        assert!(String::from_utf8_lossy(&ed.utf8_sgf).contains("user note"));
        db.persist().unwrap();
    }

    // Upgrade r2 -> r3 without re-editing: user edit must STILL survive!
    merge_user_db_onto_bundled(&target, &b3).unwrap();
    {
        let db = GoDatabase::open(&target).unwrap();
        let list = db.list_games(&GameQuery::default()).unwrap();
        let edited = list
            .iter()
            .find(|g| g.meta.pb_raw == "Alpha")
            .expect("user-edited game must survive r2->r3");
        assert_ne!(edited.meta.flags & FLAG_USER_EDITED, 0);
        let ed = db.get_game_edition(edited.meta.game_id, edited.edition_id).unwrap().unwrap();
        assert!(String::from_utf8_lossy(&ed.utf8_sgf).contains("user note"));
    }
}

#[test]
fn trash_paged_offset_respects_player_filter() {
    let dir = unique_dir("trash_player_offset");
    let db = GoDatabase::open(&dir).unwrap();
    let mut target_pid = None;
    let second_moves = ["cc", "cd", "ce", "cf", "cg", "ch"];
    for i in 0..6u32 {
        let (pb, pw) = if i % 2 == 0 {
            ("TargetStar", "OtherA")
        } else {
            ("OtherB", "OtherC")
        };
        let m2 = second_moves[i as usize];
        let sgf = format!(
            "(;GM[1]FF[4]SZ[19]PB[{pb}]PW[{pw}]DT[2025-01-{:02}]RE[B+R];B[aa];W[{m2}])",
            i + 1
        );
        let IngestOutcome::Inserted(gid) = db.ingest_game(prep(&sgf, &format!("g{i}.sgf")), None).unwrap()
        else {
            panic!("expected Inserted");
        };
        if i == 0 {
            target_pid = Some(db.get_game_meta(gid).unwrap().unwrap().black_id);
        }
        db.trash_game(gid).unwrap();
    }

    let q_all = GameQuery {
        only_trashed: true,
        player_id: target_pid,
        limit: 100,
        ..GameQuery::default()
    };
    let expected = db.list_games(&q_all).unwrap();
    assert_eq!(expected.len(), 3);

    let paged = db
        .list_games_paged(&GameQuery {
            only_trashed: true,
            player_id: target_pid,
            offset: 1,
            limit: 10,
            ..GameQuery::default()
        })
        .unwrap();
    assert_eq!(paged.total_matching, 3);
    assert_eq!(paged.items.len(), 2);
    let paged_ids: Vec<u64> = paged.items.iter().map(|g| g.meta.game_id).collect();
    let expected_ids: Vec<u64> = expected.iter().skip(1).map(|g| g.meta.game_id).collect();
    assert_eq!(paged_ids, expected_ids);
}
