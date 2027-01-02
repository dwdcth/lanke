//! Hybrid Dojo problem judge (SGF solution tree first + KataGo ROI analysis fallback).

use serde::{Deserialize, Serialize};

use kata_core::{AnalysisData, BoardSize, Color, Coord, GameTree, Move, NodeId, RegionOfInterest, var_to_grid};

/// Verdict returned after a student plays one move inside a Dojo problem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DojoVerdict {
    Solved {
        note_zh: String,
    },
    Continue {
        reply: Option<Move>,
        note_zh: String,
    },
    Ko {
        reply: Option<Move>,
        note_zh: String,
    },
    Failed {
        refutation: Option<Move>,
        note_zh: String,
    },
}

/// First judge pass: match `played` against children of `current` in the SGF
/// solution tree. Returns `None` when the student stepped outside the tree so
/// callers can fall back to [`judge_from_analysis`].
pub fn judge_from_solution_tree(
    tree: &GameTree,
    current: NodeId,
    played: Coord,
) -> Option<(NodeId, DojoVerdict)> {
    if current.0 >= tree.nodes.len() {
        return None;
    }
    let child_id = tree.node(current).children.iter().copied().find(|&cid| {
        tree.node(cid)
            .primary_move()
            .and_then(|m| m.coords)
            == Some(played)
    })?;
    let cnode = tree.node(child_id);
    let comment = cnode.note.trim();
    let upper = comment.to_ascii_uppercase();
    // Classify Failed first so negated phrases like "非正解" / "不正解" or
    // mixed comments like "【失败】…正解在别处" never misclassify as Solved.
    let is_failed = comment.contains("【失败】")
        || comment.contains("此非正解")
        || comment.contains("非正解")
        || comment.contains("不正解")
        || comment.contains("失败")
        || comment.contains("错误")
        || has_ascii_word(&upper, "WRONG")
        || has_ascii_word(&upper, "INCORRECT")
        || cnode.properties.contains_key("BM");
    if is_failed {
        let refutation = cnode
            .children
            .first()
            .and_then(|&rid| tree.node(rid).primary_move());
        let note = if comment.is_empty() {
            "可惜，这不是正解。".into()
        } else {
            comment.to_string()
        };
        return Some((
            child_id,
            DojoVerdict::Failed {
                refutation,
                note_zh: note,
            },
        ));
    }
    let ko_negated = comment.contains("避劫")
        || comment.contains("无劫")
        || upper.contains("AVOID KO")
        || upper.contains("NO KO");
    let is_ko = comment.contains("【劫】")
        || (!ko_negated
            && (comment.contains("打劫")
                || comment.contains("劫争")
                || has_ascii_word(&upper, "KO")));
    if is_ko {
        let reply = cnode
            .children
            .first()
            .and_then(|&rid| tree.node(rid).primary_move());
        let note = if comment.is_empty() {
            "形成劫争。".into()
        } else {
            comment.to_string()
        };
        return Some((
            child_id,
            DojoVerdict::Ko {
                reply,
                note_zh: note,
            },
        ));
    }
    let is_solved = comment.contains("【正解】")
        || comment.contains("正解")
        || has_ascii_word(&upper, "RIGHT")
        || has_ascii_word(&upper, "CORRECT")
        || cnode.properties.contains_key("TE");
    if is_solved {
        let note = if comment.is_empty() {
            "正解！".into()
        } else {
            comment.to_string()
        };
        return Some((child_id, DojoVerdict::Solved { note_zh: note }));
    }
    let reply = cnode
        .children
        .first()
        .and_then(|&rid| tree.node(rid).primary_move());
    // An uncommented leaf node with no failure/ko marker terminates as Solved
    // instead of stranding the solver on `Continue { reply: None }`.
    if reply.is_none() && comment.is_empty() {
        return Some((
            child_id,
            DojoVerdict::Solved {
                note_zh: "正解！".into(),
            },
        ));
    }
    let note = if comment.is_empty() {
        "继续应对。".into()
    } else {
        comment.to_string()
    };
    Some((
        child_id,
        DojoVerdict::Continue {
            reply,
            note_zh: note,
        },
    ))
}

/// Second judge pass (KataGo ROI dynamic refutation): uses Black-perspective
/// score/winrate deltas (`solver.sign() * (before - after)`) and optional ROI
/// ownership mean shift.
pub fn judge_from_analysis(
    roi: Option<RegionOfInterest>,
    before: &AnalysisData,
    after: &AnalysisData,
    solver: Color,
    size: BoardSize,
) -> DojoVerdict {
    let refutation = after
        .candidate_moves(solver.opponent(), size)
        .first()
        .and_then(|c| Move::from_gtp(&c.info.move_gtp, solver.opponent()).ok());

    let (Some(b_score), Some(a_score), Some(b_wr), Some(a_wr)) = (
        before.score(),
        after.score(),
        before.winrate(),
        after.winrate(),
    ) else {
        return DojoVerdict::Failed {
            refutation,
            note_zh: "引擎分析数据不足，无法验证该手，请重试或等待分析完成。".into(),
        };
    };

    let score_loss = solver.sign() * (b_score - a_score);
    let wr_loss = solver.sign() * (b_wr - a_wr);
    let own_shift = roi_ownership_shift(roi, before, after, solver, size);

    if score_loss >= 4.0 || wr_loss >= 0.15 || own_shift <= -0.25 {
        DojoVerdict::Failed {
            refutation,
            note_zh: format!(
                "偏招受挫（约亏 {:.1} 目），请留意对方的最强反击。",
                score_loss.max(0.0)
            ),
        }
    } else if score_loss >= 1.5 || wr_loss >= 0.06 {
        DojoVerdict::Ko {
            reply: refutation,
            note_zh: format!(
                "略损或进入复杂变化（约差 {:.1} 目），请继续应手。",
                score_loss.max(0.0)
            ),
        }
    } else {
        DojoVerdict::Solved {
            note_zh: "经引擎动态校验，此手守住了最优结果！".into(),
        }
    }
}

/// Multi-step dynamic judge wrapper: on bare positions without a preset solution
/// tree, require at least `min_steps` sound solver moves when the opponent has
/// a strong reply inside the ROI.
pub fn judge_from_analysis_step(
    roi: Option<RegionOfInterest>,
    before: &AnalysisData,
    after: &AnalysisData,
    solver: Color,
    size: BoardSize,
    solver_moves_played: usize,
    min_steps: usize,
) -> DojoVerdict {
    let refutation = after
        .candidate_moves(solver.opponent(), size)
        .first()
        .and_then(|c| Move::from_gtp(&c.info.move_gtp, solver.opponent()).ok());
    let verdict = judge_from_analysis(roi, before, after, solver, size);
    if matches!(verdict, DojoVerdict::Solved { .. })
        && solver_moves_played < min_steps
        && let Some(reply) = refutation
        && let Some(rc) = reply.coords
        && roi.is_none_or(|r| r.contains(rc))
    {
        return DojoVerdict::Continue {
            reply: Some(reply),
            note_zh: format!(
                "方向正确（第 {solver_moves_played}/{min_steps} 手），请继续应对对方的抵抗（{}）。",
                reply.to_gtp()
            ),
        };
    }
    verdict
}

fn roi_ownership_shift(
    roi: Option<RegionOfInterest>,
    before: &AnalysisData,
    after: &AnalysisData,
    solver: Color,
    size: BoardSize,
) -> f64 {
    let (Some(roi), Some(b_own), Some(a_own)) = (roi, &before.ownership, &after.ownership) else {
        return 0.0;
    };
    let bg = var_to_grid(b_own, size);
    let ag = var_to_grid(a_own, size);
    let mut sum = 0.0;
    let mut cnt = 0usize;
    for y in roi.y_min..=roi.y_max {
        for x in roi.x_min..=roi.x_max {
            if let (Some(br), Some(ar)) = (bg.get(y as usize), ag.get(y as usize))
                && let (Some(&bv), Some(&av)) = (br.get(x as usize), ar.get(x as usize))
            {
                sum += solver.sign() * ((av - bv) as f64);
                cnt += 1;
            }
        }
    }
    if cnt == 0 {
        0.0
    } else {
        sum / cnt as f64
    }
}

fn has_ascii_word(haystack: &str, word: &str) -> bool {
    haystack
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| tok == word)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strategies::testkit;
    use kata_core::{AnalysisResponse, MoveInfo, RootInfo, parse_sgf};

    #[test]
    fn solution_tree_judge_handles_solved_failed_ko_and_continue() {
        let sgf = "(;GM[1]FF[4]SZ[9]PL[B](;B[bi]C[【正解】 好手])(;B[ai]C[【失败】 净活];W[bi])(;B[ci]C[【劫】 开劫];W[di])(;B[ei];W[fi]))";
        let tree = parse_sgf(sgf).unwrap();
        let root = tree.root;

        let (_, v1) = judge_from_solution_tree(&tree, root, Coord::new(1, 0)).unwrap();
        assert!(matches!(v1, DojoVerdict::Solved { .. }));

        let (_, v2) = judge_from_solution_tree(&tree, root, Coord::new(0, 0)).unwrap();
        assert!(matches!(v2, DojoVerdict::Failed { refutation: Some(_), .. }));

        let (_, v3) = judge_from_solution_tree(&tree, root, Coord::new(2, 0)).unwrap();
        assert!(matches!(v3, DojoVerdict::Ko { reply: Some(_), .. }));

        let (_, v4) = judge_from_solution_tree(&tree, root, Coord::new(4, 0)).unwrap();
        assert!(matches!(v4, DojoVerdict::Continue { reply: Some(_), .. }));

        assert!(judge_from_solution_tree(&tree, root, Coord::new(8, 8)).is_none());
    }

    #[test]
    fn analysis_judge_handles_solved_ko_and_failed_with_refutation() {
        let make = |score: f64, wr: f64, top_gtp: &str| {
            let mut g = testkit::game(9);
            let root = g.tree.root;
            let resp = AnalysisResponse {
                id: "j".into(),
                root_info: Some(RootInfo {
                    current_player: "B".into(),
                    score_lead: score,
                    winrate: wr,
                    visits: 100,
                    ..RootInfo::default()
                }),
                move_infos: vec![MoveInfo {
                    move_gtp: top_gtp.into(),
                    order: 0,
                    visits: 80,
                    winrate: wr,
                    score_lead: score,
                    ..MoveInfo::default()
                }],
                ..AnalysisResponse::default()
            };
            g.tree.set_analysis(root, &resp, None, false, None, false);
            g.tree.node(root).analysis.clone()
        };
        let size = BoardSize::square(9);
        let before = make(0.0, 0.50, "B1");
        assert!(matches!(
            judge_from_analysis(None, &before, &make(-0.2, 0.49, "A1"), Color::Black, size),
            DojoVerdict::Solved { .. }
        ));
        assert!(matches!(
            judge_from_analysis(None, &before, &make(-2.5, 0.42, "A1"), Color::Black, size),
            DojoVerdict::Ko { .. }
        ));
        match judge_from_analysis(None, &before, &make(-8.0, 0.25, "C2"), Color::Black, size) {
            DojoVerdict::Failed {
                refutation: Some(mv),
                ..
            } => {
                assert_eq!(mv.to_gtp(), "C2");
                assert_eq!(mv.player, Color::White);
            }
            other => panic!("expected Failed with C2 refutation, got {other:?}"),
        }
        let _ = testkit::game(9);
    }

    #[test]
    fn solution_tree_judge_avoids_false_positives() {
        let cases = [
            ("非正解", "failed"),
            ("此非正解", "failed"),
            ("不正解", "failed"),
            ("【失败】正解在别处", "failed"),
            ("Copyright 2026 kata_rs", "continue"),
            ("avoid ko here", "continue"),
            ("避劫，先手收官", "continue"),
            ("【正解】", "solved"),
            ("RIGHT! Best move", "solved"),
            ("【劫】 开劫", "ko"),
        ];
        for (comment, expected) in cases {
            let sgf = format!("(;GM[1]FF[4]SZ[9]PL[B](;B[bi]C[{comment}]))");
            let tree = parse_sgf(&sgf).unwrap();
            let (_, v) = judge_from_solution_tree(&tree, tree.root, Coord::new(1, 0)).unwrap();
            let got = match v {
                DojoVerdict::Solved { .. } => "solved",
                DojoVerdict::Failed { .. } => "failed",
                DojoVerdict::Ko { .. } => "ko",
                DojoVerdict::Continue { .. } => "continue",
            };
            assert_eq!(got, expected, "comment={comment:?} verdict={v:?}");
        }
    }

    #[test]
    fn analysis_judge_rejects_missing_analysis_and_supports_multistep() {
        let size = BoardSize::square(9);
        let empty = AnalysisData::default();
        assert!(matches!(
            judge_from_analysis(None, &empty, &empty, Color::Black, size),
            DojoVerdict::Failed { .. }
        ));

        let make = |score: f64, wr: f64, top_gtp: &str| {
            let mut g = testkit::game(9);
            let root = g.tree.root;
            let resp = AnalysisResponse {
                id: "ms".into(),
                root_info: Some(RootInfo {
                    current_player: "B".into(),
                    score_lead: score,
                    winrate: wr,
                    visits: 100,
                    ..RootInfo::default()
                }),
                move_infos: vec![MoveInfo {
                    move_gtp: top_gtp.into(),
                    order: 0,
                    visits: 80,
                    winrate: wr,
                    score_lead: score,
                    ..MoveInfo::default()
                }],
                ..AnalysisResponse::default()
            };
            g.tree.set_analysis(root, &resp, None, false, None, false);
            g.tree.node(root).analysis.clone()
        };
        let before = make(0.0, 0.50, "B1");
        let after = make(-0.1, 0.495, "C2");
        let roi = RegionOfInterest::normalized(0, 4, 0, 4, size);
        assert!(matches!(
            judge_from_analysis_step(roi, &before, &after, Color::Black, size, 1, 2),
            DojoVerdict::Continue { reply: Some(_), .. }
        ));
        assert!(matches!(
            judge_from_analysis_step(roi, &before, &after, Color::Black, size, 2, 2),
            DojoVerdict::Solved { .. }
        ));

        let bare_leaf = parse_sgf("(;GM[1]FF[4]SZ[9]PL[B](;B[bi]))").unwrap();
        let (_, leaf_v) = judge_from_solution_tree(&bare_leaf, bare_leaf.root, Coord::new(1, 0)).unwrap();
        assert!(matches!(leaf_v, DojoVerdict::Solved { .. }));
    }
}
