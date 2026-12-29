//! 3-tier progressive hint controller state (ZERO `cpui`).

use kata_ai::{FocusBox, HintCandidate, HintTier, ProgressiveHint, compute_progressive_hint};
use kata_core::NodeId;

use crate::controller::AppController;

#[derive(Debug, Default)]
pub struct HintControllerState {
    /// 0 = hidden, 1 = Direction (5×5 box, zero coords), 2 = Candidates (top 3), 3 = Reveal.
    pub tier: u8,
    pub node_id: Option<NodeId>,
    pub focus_box: Option<FocusBox>,
    pub area_label_zh: String,
    pub candidates: Vec<HintCandidate>,
    pub message_zh: String,
    pub last_error: Option<String>,
}

impl AppController {
    pub(crate) fn clear_progressive_hint(&mut self) {
        if self.hint.tier != 0 || self.hint.focus_box.is_some() || !self.hint.candidates.is_empty()
        {
            self.hint = HintControllerState::default();
            self.bump_board();
        } else {
            self.hint.last_error = None;
            self.hint.message_zh.clear();
        }
    }

    /// Cycle hint tier `0 -> 1 -> 2 -> 3 -> 0` for the current node.
    pub(crate) fn request_progressive_hint(&mut self) {
        if self.is_ogs_analysis_blocked() {
            self.hint.last_error = Some(crate::controller::OGS_LOCK_MESSAGE.into());
            self.set_status(self.ogs_lock_message());
            return;
        }
        let cur = self.game.current;
        let next_tier = if self.hint.node_id == Some(cur) {
            (self.hint.tier + 1) % 4
        } else {
            1
        };
        if next_tier == 0 {
            self.clear_progressive_hint();
            self.set_status_bi("已清除分阶提示", "Progressive hint cleared");
            return;
        }
        let Some(tier) = HintTier::from_level(next_tier) else {
            return;
        };
        self.apply_hint_tier(cur, tier);
    }

    /// Z12: when teaching mode auto-undoes a blunder, immediately attach a
    /// Tier-1 5×5 focus-box hint (zero coordinate leak) on the parent node
    /// so the student can rethink the right area.
    pub(crate) fn attach_teaching_undo_hint(&mut self, parent_node: NodeId) {
        if self.is_ogs_analysis_blocked() {
            return;
        }
        if self.game.tree.candidate_moves(parent_node).is_empty() {
            return;
        }
        self.apply_hint_tier(parent_node, HintTier::Direction);
    }

    fn apply_hint_tier(&mut self, node_id: NodeId, tier: HintTier) {
        match compute_progressive_hint(&self.game, node_id, tier) {
            Ok(ProgressiveHint::Direction {
                focus_box,
                area_label_zh,
                direction_zh,
            }) => {
                self.hint = HintControllerState {
                    tier: 1,
                    node_id: Some(node_id),
                    focus_box: Some(focus_box),
                    area_label_zh,
                    candidates: Vec::new(),
                    message_zh: direction_zh.clone(),
                    last_error: None,
                };
                self.set_status_bi(
                    format!("分阶提示 1/3：{direction_zh}"),
                    format!("Hint 1/3: {direction_zh}"),
                );
                self.bump_board();
            }
            Ok(ProgressiveHint::Candidates { options }) => {
                self.hint = HintControllerState {
                    tier: 2,
                    node_id: Some(node_id),
                    focus_box: None,
                    area_label_zh: String::new(),
                    candidates: options,
                    message_zh: "分阶提示 2/3：已标出前 3 档候选着点，请自行权衡选择。".into(),
                    last_error: None,
                };
                self.set_status_bi(
                    "分阶提示 2/3：已标出候选着点",
                    "Hint 2/3: Candidate points highlighted",
                );
                self.bump_board();
            }
            Ok(ProgressiveHint::Reveal {
                best_coord,
                best_gtp,
                summary_zh,
                ..
            }) => {
                let candidates = best_coord
                    .map(|coord| {
                        vec![HintCandidate {
                            coord: Some(coord),
                            gtp: best_gtp,
                            tier_label_zh: "最佳着".into(),
                        }]
                    })
                    .unwrap_or_default();
                self.hint = HintControllerState {
                    tier: 3,
                    node_id: Some(node_id),
                    focus_box: None,
                    area_label_zh: String::new(),
                    candidates,
                    message_zh: summary_zh.clone(),
                    last_error: None,
                };
                self.set_status_bi(
                    format!("分阶提示 3/3：{summary_zh}"),
                    format!("Hint 3/3: {summary_zh}"),
                );
                self.bump_board();
            }
            Err(e) => {
                self.hint.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("获取提示失败: {e}"),
                    format!("Failed to compute hint: {e}"),
                );
            }
        }
    }
}
