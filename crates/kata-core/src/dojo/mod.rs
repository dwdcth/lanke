//! Tsumego/Tesuji/Endgame Dojo: problem library, SM-2 scheduler, and mistake extractor.

pub mod builtin;
pub mod extract;
pub mod problem;
pub mod srs;

pub use builtin::builtin_starter_problems;
pub use extract::extract_mistake_problem;
pub use problem::{DojoLibrary, DojoProblem, DojoTopic};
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
}
