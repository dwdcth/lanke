//! Tsumego/Tesuji/Endgame Dojo: problem library, SM-2 scheduler, and mistake extractor.

pub mod builtin;
pub mod curriculum;
pub mod extract;
pub mod problem;
pub mod srs;

pub use builtin::{builtin_extended_dojo_problems, builtin_starter_problems};
pub use curriculum::builtin_classroom_lessons;
pub use extract::{build_dojo_problem_from_edit, extract_mistake_problem};
pub use problem::{BUILTIN_CLASSIC_PACKS, BuiltinClassicPack, DojoLibrary, DojoProblem, DojoTopic};
pub use srs::{ReviewRating, SrsCard};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::{AnalysisResponse, MoveInfo, RootInfo};
    use crate::game::Game;
    use crate::types::{BoardSize, Color, Move, Ruleset};

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "kata_rs_dojo_{tag}_{}_{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sm2_progression_floor_and_lapse_reset() {
        let mut card = SrsCard::default();
        assert!(card.is_due(0));
        card.review(ReviewRating::Good, 1_000);
        assert_eq!(card.reps, 1);
        assert_eq!(card.interval_days, 1);
        card.review(ReviewRating::Good, 2_000);
        assert_eq!(card.reps, 2);
        assert_eq!(card.interval_days, 6);
        let prev_due = card.next_due_ms;
        assert!(prev_due > 2_000);
        assert!(!card.is_due(2_000));

        card.review(ReviewRating::Again, 3_000);
        assert_eq!(card.reps, 0);
        assert_eq!(card.lapses, 1);
        assert!(card.ease_factor >= 1.3);

        for _ in 0..20 {
            card.review(ReviewRating::Again, 4_000);
        }
        assert!(card.ease_factor >= 1.3, "ease factor floor must hold");
    }

    #[test]
    fn extract_mistake_keeps_original_plus_frame_and_rejects_root() {
        let mut game = Game::new(BoardSize::square(9), 7.5, Ruleset::Chinese, 0);
        let root = game.tree.root;
        assert!(extract_mistake_problem(&game, root, false, 4, None).is_err());

        let m1 = game.play(Move::play(Color::Black, 2, 2), true).unwrap();
        let resp = AnalysisResponse {
            id: "r1".into(),
            root_info: Some(RootInfo {
                current_player: "W".into(),
                score_lead: 0.0,
                winrate: 0.5,
                visits: 100,
                ..RootInfo::default()
            }),
            move_infos: vec![MoveInfo {
                move_gtp: "G7".into(),
                order: 0,
                visits: 80,
                winrate: 0.5,
                score_lead: 0.0,
                ..MoveInfo::default()
            }],
            ..AnalysisResponse::default()
        };
        game.tree
            .set_analysis(m1, &resp, None, false, None, false);
        let m2 = game.play(Move::play(Color::White, 1, 1), true).unwrap();

        let prob = extract_mistake_problem(&game, m2, false, 3, None).expect("extract");
        assert_eq!(prob.topic, DojoTopic::FromMistake);
        assert_eq!(prob.first_player, Color::White);
        assert!(prob.roi.is_some());
        assert!(
            prob.setup_stones
                .iter()
                .any(|s| s.coords == Some(crate::types::Coord::new(2, 2))),
            "original stone must be kept in setup_stones"
        );
        assert!(prob.setup_stones.len() > 1, "frame stones must be appended");
        assert!(prob.solution_tree_sgf.contains("【正解】"));
        assert!(prob.solution_tree_sgf.contains("【失败】"));
        assert_eq!(prob.source_game_gen, Some(game.game_gen));
    }

    #[test]
    fn dojo_library_crud_starters_and_traversal_reject() {
        let dir = temp_dir("lib");
        let lib = DojoLibrary::new(dir.clone());
        let seeded = lib.ensure_builtin_starters().unwrap();
        assert_eq!(seeded, 6);
        assert_eq!(lib.ensure_builtin_starters().unwrap(), 0);
        assert_eq!(lib.list().unwrap().len(), 6);
        assert_eq!(lib.due_problems(1_000).unwrap().len(), 6);

        for bad in ["../escape", "a/b", "CON", "nul.x", ".hidden", ""] {
            assert!(DojoLibrary::safe_problem_id(bad).is_err(), "should reject {bad}");
        }

        let mut first = lib.list().unwrap()[0].clone();
        first.srs.review(ReviewRating::Easy, 10_000);
        lib.save(&first).unwrap();
        let reloaded = lib.load(&first.id).unwrap();
        assert_eq!(reloaded.srs.reps, 1);
        assert_eq!(lib.due_problems(10_000).unwrap().len(), 5);

        lib.delete(&first.id).unwrap();
        assert_eq!(lib.list().unwrap().len(), 5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn classroom_lessons_are_legal_seed_idempotently_and_preserve_srs() {
        let dir = temp_dir("classroom");
        let lib = DojoLibrary::new(dir.clone());
        let lessons = builtin_classroom_lessons();
        assert_eq!(lessons.len(), 16);
        for lesson in &lessons {
            let mut board = crate::board::BoardState::new(lesson.board_size);
            for mv in &lesson.setup_stones {
                board
                    .play_move(*mv, &Ruleset::Chinese, true)
                    .unwrap_or_else(|e| panic!("illegal setup in {}: {e}", lesson.id));
            }
            let tree = crate::sgf::parse_sgf(&lesson.solution_tree_sgf)
                .unwrap_or_else(|e| panic!("invalid sgf in {}: {e}", lesson.id));
            let correct_child = tree
                .node(tree.root)
                .children
                .iter()
                .find(|&&cid| tree.node(cid).note.contains("【正解】"))
                .unwrap_or_else(|| panic!("missing 【正解】 in {}", lesson.id));
            let mv = tree
                .node(*correct_child)
                .primary_move()
                .expect("solution move");
            board
                .play_move(mv, &Ruleset::Chinese, true)
                .unwrap_or_else(|e| panic!("illegal solution move in {}: {e}", lesson.id));
            assert!(lesson.lesson_brief.as_deref().is_some_and(|s| !s.is_empty()));
        }

        assert_eq!(lib.ensure_classroom_lessons().unwrap(), 16);
        assert_eq!(lib.ensure_classroom_lessons().unwrap(), 0);
        let mut l1 = lib.load("lesson_01_capture").unwrap();
        l1.srs.review(ReviewRating::Good, 5_000);
        lib.save(&l1).unwrap();
        assert_eq!(lib.ensure_classroom_lessons().unwrap(), 0);
        assert_eq!(lib.load("lesson_01_capture").unwrap().srs.reps, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extended_dojo_problems_are_legal_and_seed_idempotently() {
        let dir = temp_dir("extended_dojo");
        let lib = DojoLibrary::new(dir.clone());
        let ext = builtin_extended_dojo_problems();
        assert_eq!(ext.len(), 18);
        for prob in &ext {
            let mut board = crate::board::BoardState::new(prob.board_size);
            for mv in &prob.setup_stones {
                board
                    .play_move(*mv, &Ruleset::Chinese, true)
                    .unwrap_or_else(|e| panic!("illegal setup in {}: {e}", prob.id));
            }
            let tree = crate::sgf::parse_sgf(&prob.solution_tree_sgf)
                .unwrap_or_else(|e| panic!("invalid sgf in {}: {e}", prob.id));
            let correct_child = tree
                .node(tree.root)
                .children
                .iter()
                .find(|&&cid| {
                    let n = &tree.node(cid).note;
                    n.contains("【正解】") || n.contains("【劫】")
                })
                .unwrap_or_else(|| panic!("missing 【正解】/【劫】 in {}", prob.id));
            let mv = tree
                .node(*correct_child)
                .primary_move()
                .expect("solution move");
            board
                .play_move(mv, &Ruleset::Chinese, true)
                .unwrap_or_else(|e| panic!("illegal solution move in {}: {e}", prob.id));
        }
        assert_eq!(lib.ensure_extended_starters().unwrap(), 18);
        assert_eq!(lib.ensure_extended_starters().unwrap(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn builtin_classic_packs_load_all_1050_positions_with_roi() {
        let dir = temp_dir("classic_packs");
        let lib = DojoLibrary::new(dir.clone());
        assert_eq!(lib.load_builtin_classic_pack("xxqj").unwrap(), 347);
        assert_eq!(lib.load_builtin_classic_pack("xxqj").unwrap(), 0);
        let sample = lib.load("xxqj-001").unwrap();
        assert!(!sample.setup_stones.is_empty());
        assert!(sample.roi.is_some());
        assert!(sample.title.contains("玄玄棋经"));
        assert_eq!(lib.load_builtin_classic_pack("gokyoshumyo").unwrap(), 520);
        assert_eq!(lib.load_builtin_classic_pack("hatsuyoron").unwrap(), 183);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_sgf_collection_splits_multi_tree_pack() {
        let dir = temp_dir("import_pack");
        let sgf_path = dir.join("my_pack.sgf");
        std::fs::write(
            &sgf_path,
            "(;GM[1]FF[4]SZ[9]GN[第一题]AB[ee];B[ed])(;GM[1]FF[4]SZ[9]GN[第二题]AB[dd];B[dc])(;GM[1]FF[4]SZ[9]C[第三题说明];B[cc])",
        )
        .unwrap();
        let lib = DojoLibrary::new(dir.join("lib"));
        let imported = lib
            .import_sgf_collection(&sgf_path, DojoTopic::LifeDeath)
            .unwrap();
        assert_eq!(imported.len(), 3);
        assert_eq!(imported[0].id, "my_pack-001");
        assert_eq!(imported[0].title, "第一题");
        assert_eq!(imported[1].title, "第二题");
        assert_eq!(imported[2].title, "第三题说明");
        assert_eq!(lib.list().unwrap().len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_builtin_dojo_file_is_quarantined_and_self_heals() {
        let dir = temp_dir("dojo_corrupt_heal");
        let lib = DojoLibrary::new(dir.clone());
        assert_eq!(lib.ensure_classroom_lessons().unwrap(), 16);
        let corrupt = dir.join("lesson_01_capture.dojo.json");
        std::fs::write(&corrupt, "{not-valid-json").unwrap();
        // `ensure_classroom_lessons` quarantines the bad file and re-seeds it.
        assert_eq!(lib.ensure_classroom_lessons().unwrap(), 1);
        assert!(dir.join("lesson_01_capture.dojo.json.corrupt.bak").is_file());
        assert!(lib.load("lesson_01_capture").is_ok());
        // `list()` also quarantines arbitrary corrupt `.dojo.json` files.
        let bad = dir.join("custom_bad.dojo.json");
        std::fs::write(&bad, "broken").unwrap();
        let listed = lib.list().unwrap();
        assert!(listed.iter().any(|p| p.id == "lesson_01_capture"));
        assert!(!bad.exists());
        assert!(dir.join("custom_bad.dojo.json.corrupt.bak").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
