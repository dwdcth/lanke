//! Isolated Draft (试下推演) mode and undoable branch deletion (ZERO `cpui`).

use kata_core::NodeId;

use crate::controller::AppController;

impl AppController {
    /// Toggle isolated Draft snapshot mode: entering snapshots the current game
    /// tree/board/node so exploratory variations never pollute the real record
    /// or run down the play clocks; exiting restores the snapshot cleanly and
    /// bumps `game_gen` so stale async coach/analysis results are discarded.
    pub(crate) fn toggle_draft_mode(&mut self) {
        self.suspend_main_game_background();
        self.cancel_coach();
        // Terminate in-flight queries so late draft-node results cannot race
        // against a shrunk tree snapshot on exit (or pollute draft entry).
        if let Some(engine) = &self.engine {
            engine.terminate_all();
        }
        self.queries_remaining = 0;
        self.force_overwrite_nodes.clear();
        self.joseki.drill = None;
        self.joseki.drill_entered_draft = false;
        self.joseki.drill_hint_coord = None;
        self.joseki.explore_mode = false;
        self.joseki.explore_entered_draft = false;
        self.joseki.explore_title.clear();
        self.edit.active = false;
        if self.game.is_in_draft() {
            match self.game.exit_draft() {
                Ok(()) => {
                    self.after_board_change();
                    self.set_status_bi(
                        "已退出试下推演，已恢复原局面",
                        "Exited draft mode; restored original position",
                    );
                    self.push_toast_bi(
                        Some("mode-notice"),
                        crate::controller::ToastTone::Success,
                        "已退出试下推演，原局面已恢复",
                        "Exited Draft Mode; original position restored",
                        None,
                        None,
                        Some(4),
                    );
                    self.bump_board();
                }
                Err(e) => self.set_status_bi(
                    format!("退出试下推演失败: {e}"),
                    format!("Failed to exit draft mode: {e}"),
                ),
            }
        } else {
            self.exit_all_isolated_modes();
            match self.game.enter_draft() {
                Ok(()) => {
                    self.after_board_change();
                    self.set_status_bi(
                        "已进入试下推演（退出后自动复原，不污染棋谱）",
                        "Entered isolated draft mode (exiting restores original game)",
                    );
                    self.push_toast_bi(
                        Some("mode-notice"),
                        crate::controller::ToastTone::Info,
                        "已进入试下推演",
                        "Entered Draft Mode",
                        Some("推演变化隔离在临时盘，退出后自动恢复原棋谱"),
                        Some("Variations stay isolated; exiting restores your original game"),
                        Some(4),
                    );
                    self.bump_board();
                }
                Err(e) => self.set_status_bi(
                    format!("进入试下推演失败: {e}"),
                    format!("Failed to enter draft mode: {e}"),
                ),
            }
        }
    }

    /// Delete a branch while keeping a `BranchTrash` token for single-step undo.
    pub(crate) fn delete_branch_undoable(&mut self, id: NodeId) {
        if let Some(trash) = self.game.delete_branch_undoable(id) {
            self.last_deleted_branch = Some(trash);
            self.clear_pending_ai();
            self.stop_pv_animation();
            self.teaching_loss_grid = None;
            self.setup_position = None;
            self.after_board_change();
            self.set_status_bi("已删除分支（可撤销恢复）", "Branch deleted (undoable)");
            self.bump_board();
        }
    }

    /// Restore the most recently deleted branch if `tree_gen` still matches.
    pub(crate) fn undo_delete_branch(&mut self) {
        let Some(trash) = self.last_deleted_branch.take() else {
            self.set_status_bi("没有可恢复的已删分支", "No deleted branch to restore");
            return;
        };
        match self.game.restore_branch(trash) {
            Ok(restored) => {
                let _ = self.game.set_current_node(restored);
                self.teaching_loss_grid = None;
                self.setup_position = None;
                self.after_board_change();
                self.set_status_bi("已恢复删除的分支", "Restored deleted branch");
                self.bump_board();
            }
            Err(e) => {
                // Cross-game mismatch or invalid node: discard token safely.
                self.set_status_bi(
                    format!("无法恢复分支: {e}"),
                    format!("Cannot restore branch: {e}"),
                );
            }
        }
    }

    /// Jump to the previous or next blunder turning point (`find_turning_points`).
    pub(crate) fn jump_blunder(&mut self, next: bool) {
        let annotated = kata_ai::annotate_game(
            &self.game.tree,
            &kata_ai::AnnotationThresholds::default(),
        );
        let turns = kata_ai::find_turning_points(&annotated);
        if turns.is_empty() {
            self.set_status_bi(
                "未发现明显恶手转折点",
                "No major blunder turning points found",
            );
            return;
        }
        let cur_depth = self.game.tree.node(self.game.current).depth;
        let target = if next {
            turns
                .iter()
                .copied()
                .find(|&nid| self.game.tree.node(nid).depth > cur_depth)
        } else {
            turns
                .iter()
                .rev()
                .copied()
                .find(|&nid| self.game.tree.node(nid).depth < cur_depth)
        };
        if let Some(nid) = target {
            if self.game.set_current_node(nid).is_ok() {
                self.stop_auto_replay();
                self.clear_pending_ai();
                self.stop_pv_animation();
                self.teaching_loss_grid = None;
                self.setup_position = None;
                self.after_board_change();
                self.bump_board();
            }
        } else {
            self.set_status_bi(
                if next { "后面已无恶手转折点" } else { "前面已无恶手转折点" },
                if next { "No later blunder turning points" } else { "No earlier blunder turning points" },
            );
        }
    }
}
