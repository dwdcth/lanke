//! D4-symmetric corner joseki dictionary, builtin CC0 starter tree, and drill session.

pub mod builtin;
pub mod drill;
pub mod index;
pub mod symmetry;

pub use builtin::{BUILTIN_JOSEKI_META_LICENSE, BUILTIN_JOSEKI_META_NAME, BUILTIN_JOSEKI_SGF};
pub use drill::{DrillOutcome, JosekiDrillSession};
pub use index::{
    JosekiBranch, JosekiCategory, JosekiIndex, JosekiMatch, JosekiOpeningEntry, JosekiPackMeta,
};
pub use symmetry::{
    CornerCanonicalKey, CornerQuadrant, CornerTransform, D4Transform, apply_d4,
    canonicalize_corner, canonicalize_local_stones, inverse_d4,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::BoardState;
    use crate::types::{BoardSize, Color, Coord, Move, Ruleset};

    #[test]
    fn d4_apply_and_inverse_round_trip_all_8_symmetries() {
        let size = BoardSize::square(19);
        for coord in [Coord::new(0, 0), Coord::new(3, 3), Coord::new(2, 16), Coord::new(15, 13)] {
            for sym in D4Transform::ALL {
                let mapped = apply_d4(size, coord, sym);
                let restored = inverse_d4(size, mapped, sym);
                assert_eq!(restored, coord, "sym={} coord={coord:?}", sym.0);
            }
        }
    }

    #[test]
    fn canonical_key_matches_all_four_corners_and_mirrors() {
        let size = BoardSize::square(19);
        let mut sw = BoardState::new(size);
        let _ = sw.play_move(Move::play(Color::Black, 3, 3), &Ruleset::Chinese, true);
        let _ = sw.play_move(Move::play(Color::White, 2, 2), &Ruleset::Chinese, true);

        let mut ne = BoardState::new(size);
        let _ = ne.play_move(Move::play(Color::Black, 15, 15), &Ruleset::Chinese, true);
        let _ = ne.play_move(Move::play(Color::White, 16, 16), &Ruleset::Chinese, true);

        let mut nw = BoardState::new(size);
        let _ = nw.play_move(Move::play(Color::Black, 3, 15), &Ruleset::Chinese, true);
        let _ = nw.play_move(Move::play(Color::White, 2, 16), &Ruleset::Chinese, true);

        let mut se_swap = BoardState::new(size);
        let _ = se_swap.play_move(Move::play(Color::White, 15, 3), &Ruleset::Chinese, true);
        let _ = se_swap.play_move(Move::play(Color::Black, 16, 2), &Ruleset::Chinese, true);

        let (k_sw, _) = canonicalize_corner(&sw, CornerQuadrant::Sw, 9, false);
        let (k_ne, _) = canonicalize_corner(&ne, CornerQuadrant::Ne, 9, false);
        let (k_nw, _) = canonicalize_corner(&nw, CornerQuadrant::Nw, 9, false);
        let (k_se_inv, _) = canonicalize_corner(&se_swap, CornerQuadrant::Se, 9, true);

        assert_eq!(k_sw, k_ne);
        assert_eq!(k_sw, k_nw);
        assert_eq!(k_sw, k_se_inv);
    }

    #[test]
    fn builtin_joseki_lookup_maps_back_to_real_board_coords() {
        let index = JosekiIndex::with_builtin_starter();
        assert!(index.entry_count() >= 10);
        let size = BoardSize::square(19);
        let mut board = BoardState::new(size);
        // Play SW 4-4 (D4 = (3,3)); expect R17-equivalent 3-3 point (2,2) in branches.
        board
            .play_move(Move::play(Color::Black, 3, 3), &Ruleset::Chinese, true)
            .unwrap();
        let matches = index.lookup_corners(&board, 9);
        let sw = matches
            .iter()
            .find(|m| m.quadrant == CornerQuadrant::Sw)
            .expect("SW corner match");
        assert!(
            sw.branches.iter().any(|b| b.board_coord == Some(Coord::new(2, 2))),
            "expected SW 3-3 invasion mapped to (2,2), got {:?}",
            sw.branches
        );
    }

    #[test]
    fn drill_session_tracks_wrong_continue_and_completion() {
        let index = JosekiIndex::with_builtin_starter();
        let mut session =
            JosekiDrillSession::start(&index, Some("星位"), BoardSize::square(19))
                .expect("drill sequence");
        let first = session.expected_next()[0].0;
        let wrong = Coord::new(10, 10);
        assert!(matches!(
            session.step(wrong),
            DrillOutcome::WrongMove { expected, .. } if expected == first
        ));
        assert_eq!(session.mistakes, 1);

        let steps = session.sequence.len();
        for i in 0..steps {
            let next = session.expected_next()[0].0;
            let outcome = session.step(next);
            if i + 1 < steps {
                assert!(matches!(outcome, DrillOutcome::CorrectContinue { .. }));
            } else {
                assert!(matches!(outcome, DrillOutcome::Completed { .. }));
            }
        }
        assert!(session.completed);
    }

    #[test]
    fn multi_corner_sgf_preserves_all_corners_and_window_normalizes() {
        let mut idx = JosekiIndex::empty(9);
        let sgf = "(;GM[1]FF[4]SZ[19](;B[pd]C[星位];W[qc]C[【AI新型】 点三三])(;B[dd]C[左上星位];W[cc]C[【正着】 左上三三]))";
        let meta = JosekiPackMeta {
            name: "multi".into(),
            source: "mem".into(),
            license: "CC0".into(),
            attribution_url: String::new(),
        };
        let added = idx.merge_sgf_str(sgf, meta.clone()).unwrap();
        assert!(added >= 2, "expected entries for multi-corner sgf");
        // Re-merging identical (name, source) dedupes packs list.
        let _ = idx.merge_sgf_str(sgf, meta).unwrap();
        assert_eq!(idx.packs.len(), 1);

        let mut b = BoardState::new(BoardSize::square(19));
        b.play_move(Move::play(Color::Black, 3, 15), &Ruleset::Chinese, true)
            .unwrap();
        // Querying with mismatched windows (7 / 11) must still hit the indexed 9x9 entries.
        for win in [7, 9, 11] {
            let matches = idx.lookup_corners(&b, win);
            assert!(
                matches.iter().any(|m| m.quadrant == CornerQuadrant::Nw),
                "expected NW match with caller window={win}: {matches:?}"
            );
        }
    }

    #[test]
    fn opening_catalog_lists_builtin_patterns_with_ne_coords() {
        let idx = JosekiIndex::with_builtin_starter();
        let size = BoardSize::square(19);
        let catalog = idx.opening_catalog(size);
        assert!(
            catalog.len() >= 14,
            "expected >= 14 built-in starter patterns, got {}: {catalog:?}",
            catalog.len()
        );
        for entry in &catalog {
            assert!(!entry.family.is_empty());
            assert_ne!(
                entry.family, "CC0 原创基础定式起步树",
                "root pack comment must not override opening family: {entry:?}"
            );
            assert!(!entry.setup_moves.is_empty());
            assert!(entry.continuation_count >= 1, "entry={entry:?}");
            for &(c, _) in &entry.setup_moves {
                assert!(size.contains(c), "out of bounds coord {c:?}");
                assert!(c.x * 2 >= size.x && c.y * 2 >= size.y, "expected NE coord {c:?}");
            }
        }
    }
}
