//! 3-tier progressive teaching hints (三层分阶提示, ZEN_GO_INTEGRATION.md §2.3):
//!
//! 1. [`HintTier::Direction`]: 5×5 focus box + pure region/direction description
//!    in traditional Chinese terms — **strictly zero GTP coordinates leaked**!
//! 2. [`HintTier::Candidates`]: top 3 candidate intersections with tier labels
//!    (no exact winrates exposed so the student evaluates the choices).
//! 3. [`HintTier::Reveal`]: full best move, score lead, principal variation, and
//!    explanation summary.

use serde::{Deserialize, Serialize};

use kata_core::{BoardSize, Coord, Game, Move, NodeId};

use crate::error::AiError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HintTier {
    Direction,
    Candidates,
    Reveal,
}

impl HintTier {
    pub fn level(self) -> u8 {
        match self {
            HintTier::Direction => 1,
            HintTier::Candidates => 2,
            HintTier::Reveal => 3,
        }
    }

    pub fn from_level(level: u8) -> Option<Self> {
        match level {
            1 => Some(HintTier::Direction),
            2 => Some(HintTier::Candidates),
            3 => Some(HintTier::Reveal),
            _ => None,
        }
    }
}

/// Inclusive 5×5 (or edge-clamped) focus rectangle on the board (`(0,0)` = A1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusBox {
    pub x_min: u8,
    pub x_max: u8,
    pub y_min: u8,
    pub y_max: u8,
}

impl FocusBox {
    pub fn around(coord: Coord, size: BoardSize) -> Self {
        let max_x = size.x.saturating_sub(1);
        let max_y = size.y.saturating_sub(1);
        Self {
            x_min: coord.x.saturating_sub(2),
            x_max: coord.x.saturating_add(2).min(max_x),
            y_min: coord.y.saturating_sub(2),
            y_max: coord.y.saturating_add(2).min(max_y),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HintCandidate {
    pub coord: Option<Coord>,
    pub gtp: String,
    pub tier_label_zh: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ProgressiveHint {
    Direction {
        focus_box: FocusBox,
        area_label_zh: String,
        direction_zh: String,
    },
    Candidates {
        options: Vec<HintCandidate>,
    },
    Reveal {
        best_coord: Option<Coord>,
        best_gtp: String,
        pv: Vec<String>,
        score_lead: f64,
        summary_zh: String,
    },
}

/// Compute a tier-appropriate hint from existing node analysis.
pub fn compute_progressive_hint(
    game: &Game,
    node_id: NodeId,
    tier: HintTier,
) -> Result<ProgressiveHint, AiError> {
    if node_id.0 >= game.tree.nodes.len() {
        return Err(AiError::InvalidSettings("node_id out of bounds".into()));
    }
    let candidates = game.tree.candidate_moves(node_id);
    let Some(best) = candidates.first() else {
        return Err(AiError::AnalysisMissing);
    };
    let size = game.tree.board_size;
    let next = game.tree.next_player(node_id);
    let best_coord = Move::from_gtp(&best.info.move_gtp, next)
        .ok()
        .and_then(|m| m.coords);

    match tier {
        HintTier::Direction => {
            let (focus_box, area_label_zh, direction_zh) = match best_coord {
                Some(coord) => {
                    let bx = FocusBox::around(coord, size);
                    let (area, kind_phrase) = describe_region_no_coord(size, coord);
                    let msg = format!("建议优先关注{area}一带的{kind_phrase}，先判断局部厚薄与急所。");
                    (bx, area.to_string(), msg)
                }
                None => (
                    FocusBox {
                        x_min: 0,
                        x_max: size.x.saturating_sub(1),
                        y_min: 0,
                        y_max: size.y.saturating_sub(1),
                    },
                    "全局".into(),
                    "当前局面已近收官，不妨思考全局价值与停一手的时机。".into(),
                ),
            };
            Ok(ProgressiveHint::Direction {
                focus_box,
                area_label_zh,
                direction_zh,
            })
        }
        HintTier::Candidates => {
            const LABELS: [&str; 3] = ["首选档", "次选档", "参考档"];
            let options = candidates
                .iter()
                .take(3)
                .enumerate()
                .map(|(i, c)| {
                    let coord = Move::from_gtp(&c.info.move_gtp, next)
                        .ok()
                        .and_then(|m| m.coords);
                    HintCandidate {
                        coord,
                        gtp: c.info.move_gtp.clone(),
                        tier_label_zh: LABELS[i].to_string(),
                    }
                })
                .collect();
            Ok(ProgressiveHint::Candidates { options })
        }
        HintTier::Reveal => {
            let pv: Vec<String> = best.info.pv.iter().take(8).cloned().collect();
            let pv_text = if pv.is_empty() {
                best.info.move_gtp.clone()
            } else {
                pv.join(" ")
            };
            let summary_zh = format!(
                "最佳着点 {}，目差 {:+.1}，参考变化图：{pv_text}",
                best.info.move_gtp, best.info.score_lead
            );
            Ok(ProgressiveHint::Reveal {
                best_coord,
                best_gtp: best.info.move_gtp.clone(),
                pv,
                score_lead: best.info.score_lead,
                summary_zh,
            })
        }
    }
}

/// Pure region phrasing — NEVER contains letters/digits that could leak a GTP coord.
fn describe_region_no_coord(size: BoardSize, coord: Coord) -> (&'static str, &'static str) {
    let w = size.x as i32;
    let h = size.y as i32;
    let x = coord.x as i32;
    let y = coord.y as i32;
    let near_corner_x = 5.min(w / 2);
    let near_corner_y = 5.min(h / 2);
    let left = x < near_corner_x;
    let right = x >= w - near_corner_x;
    let bottom = y < near_corner_y;
    let top = y >= h - near_corner_y;

    let area = match (left, right, bottom, top) {
        (true, _, true, _) => "左下角",
        (true, _, _, true) => "左上角",
        (_, true, true, _) => "右下角",
        (_, true, _, true) => "右上角",
        (true, _, false, false) => "左边",
        (_, true, false, false) => "右边",
        (false, false, true, _) => "下边",
        (false, false, _, true) => "上边",
        _ => "中腹",
    };
    let kind_phrase = match (left || right, bottom || top) {
        (true, true) => "角部急所与厚薄要点",
        (true, false) | (false, true) => "边路要点与大场方向",
        (false, false) => "中腹要冲与全局连接",
    };
    (area, kind_phrase)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strategies::testkit;
    use kata_core::Color;

    fn has_gtp_coord_leak(text: &str) -> bool {
        // Any ASCII letter or digit in Tier 1 hint text could leak a GTP coordinate.
        text.chars().any(|c| c.is_ascii_alphanumeric())
    }

    #[test]
    fn tier1_focus_box_clamps_and_never_leaks_coordinates() {
        let size = BoardSize::square(19);
        for (x, y) in [
            (0, 0),
            (3, 3),
            (18, 18),
            (2, 16),
            (16, 2),
            (9, 1),
            (1, 9),
            (9, 9),
        ] {
            let mut game = testkit::game(19);
            let mv = Move::play(Color::Black, x, y);
            let gtp = mv.to_gtp();
            let root = game.tree.root;
            testkit::set_analysis(
                &mut game,
                root,
                testkit::root_info(0.0, 0.5, 100),
                vec![testkit::move_info(&gtp, 0, 0.0, 0.5, 80, 0.4, None)],
            );
            let hint = compute_progressive_hint(&game, game.tree.root, HintTier::Direction)
                .expect("tier 1 hint");
            match hint {
                ProgressiveHint::Direction {
                    focus_box,
                    area_label_zh,
                    direction_zh,
                } => {
                    assert!(focus_box.x_max < size.x && focus_box.y_max < size.y);
                    assert!(focus_box.x_min <= x && x <= focus_box.x_max);
                    assert!(focus_box.y_min <= y && y <= focus_box.y_max);
                    assert!(!has_gtp_coord_leak(&area_label_zh), "{area_label_zh}");
                    assert!(!has_gtp_coord_leak(&direction_zh), "{direction_zh}");
                    assert!(!direction_zh.contains(&gtp));
                }
                _ => panic!("expected Direction"),
            }
        }
    }

    #[test]
    fn tier2_and_tier3_hints_return_candidates_and_pv() {
        let mut game = testkit::game(19);
        let root = game.tree.root;
        let mut best_info = testkit::move_info("Q16", 0, 1.2, 0.55, 100, 0.35, None);
        best_info.pv = vec!["Q16".into(), "D4".into()];
        testkit::set_analysis(
            &mut game,
            root,
            testkit::root_info(1.2, 0.55, 200),
            vec![
                best_info,
                testkit::move_info("D4", 1, 1.0, 0.54, 60, 0.25, None),
                testkit::move_info("R4", 2, 0.8, 0.52, 30, 0.20, None),
                testkit::move_info("C16", 3, 0.4, 0.50, 10, 0.10, None),
            ],
        );
        match compute_progressive_hint(&game, game.tree.root, HintTier::Candidates).unwrap() {
            ProgressiveHint::Candidates { options } => {
                assert_eq!(options.len(), 3);
                assert_eq!(options[0].gtp, "Q16");
                assert_eq!(options[0].tier_label_zh, "首选档");
            }
            _ => panic!("expected Candidates"),
        }
        match compute_progressive_hint(&game, game.tree.root, HintTier::Reveal).unwrap() {
            ProgressiveHint::Reveal {
                best_gtp, pv, summary_zh, ..
            } => {
                assert_eq!(best_gtp, "Q16");
                assert_eq!(pv, vec!["Q16", "D4"]);
                assert!(summary_zh.contains("变化图"));
            }
            _ => panic!("expected Reveal"),
        }
    }
}
