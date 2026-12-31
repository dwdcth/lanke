//! Edit mode controller state and board mutation helpers (ZERO `cpui`).

use kata_core::{
    BoardState, BoardTransform, Color, Coord, DojoTopic, GameMetadataUpdate, GameTree, Move,
    NodeId, SgfAnnotation, build_dojo_problem_from_edit,
    types::{PlayerInfo, RegionOfInterest},
};

use crate::actions::{EditTool, MoveNumberMode, UserAction};
use crate::controller::AppController;

pub const EDIT_HISTORY_CAP: usize = 50;

#[derive(Debug, Clone)]
pub struct EditSnapshot {
    pub tree: GameTree,
    pub current: NodeId,
    pub board: BoardState,
    pub players: [PlayerInfo; 2],
    pub region_of_interest: Option<RegionOfInterest>,
    pub manual_color: Color,
    pub next_label: String,
}

#[derive(Debug, Clone)]
pub struct EditControllerState {
    pub active: bool,
    pub tool: EditTool,
    pub manual_color: Color,
    pub next_label: String,
    pub show_sgf_preview: bool,
    pub active_tab: usize,
    pub undo_stack: Vec<EditSnapshot>,
    pub redo_stack: Vec<EditSnapshot>,
    pub history_rev: u64,
    pub export_move_numbers: bool,
    pub export_coords: bool,
    pub export_marks: bool,
    pub export_crop_roi: bool,
}

impl Default for EditControllerState {
    fn default() -> Self {
        Self {
            active: false,
            tool: EditTool::BlackStone,
            manual_color: Color::Black,
            next_label: "A".to_string(),
            show_sgf_preview: false,
            active_tab: 0,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            history_rev: 0,
            export_move_numbers: true,
            export_coords: true,
            export_marks: true,
            export_crop_roi: true,
        }
    }
}

impl EditControllerState {
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn clear_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }
}

/// Auto-increment SGF label tokens: `A..Z` cyclic, `a..z` cyclic, positive
/// integers `1..=999`, otherwise returned unchanged.
pub fn increment_edit_label(cur: &str) -> String {
    let trimmed = cur.trim();
    if trimmed.len() == 1 {
        let b = trimmed.as_bytes()[0];
        if b.is_ascii_uppercase() {
            let next = if b == b'Z' { b'A' } else { b + 1 };
            return (next as char).to_string();
        }
        if b.is_ascii_lowercase() {
            let next = if b == b'z' { b'a' } else { b + 1 };
            return (next as char).to_string();
        }
    }
    if let Ok(n) = trimmed.parse::<u32>()
        && (1..=999).contains(&n)
    {
        return if n == 999 {
            "1".to_string()
        } else {
            (n + 1).to_string()
        };
    }
    trimmed.to_string()
}

impl AppController {
    pub(crate) fn capture_edit_snapshot(&self) -> EditSnapshot {
        EditSnapshot {
            tree: self.game.tree.clone(),
            current: self.game.current,
            board: self.game.board.clone(),
            players: self.game.players.clone(),
            region_of_interest: self.game.region_of_interest,
            manual_color: self.edit.manual_color,
            next_label: self.edit.next_label.clone(),
        }
    }

    pub(crate) fn push_edit_snapshot(&mut self, snap: EditSnapshot) {
        self.edit.redo_stack.clear();
        if self.edit.undo_stack.len() >= EDIT_HISTORY_CAP {
            let drop = self.edit.undo_stack.len() + 1 - EDIT_HISTORY_CAP;
            self.edit.undo_stack.drain(0..drop);
        }
        self.edit.undo_stack.push(snap);
        self.edit.history_rev = self.edit.history_rev.wrapping_add(1);
    }

    pub(crate) fn push_edit_undo_snapshot(&mut self) {
        let snap = self.capture_edit_snapshot();
        self.push_edit_snapshot(snap);
    }

    fn edit_mutation_locked(&mut self) -> bool {
        if self.is_ogs_analysis_blocked() {
            self.set_status(self.ogs_lock_message());
            return true;
        }
        if self.contribute.gui_locked() {
            self.set_status_bi("贡献模式已锁定", "Locked while contributing");
            return true;
        }
        if self.assessment.board_exam_active {
            self.set_status_bi(
                "当前处于水平测评作答模式，请先完成或退出测评",
                "In assessment exam mode; finish or exit exam first",
            );
            return true;
        }
        false
    }

    pub(crate) fn set_edit_mode(&mut self, active: bool) {
        let was_active = self.edit.active;
        if active {
            if self.edit_mutation_locked() {
                return;
            }
            self.exit_all_isolated_modes();
            self.suspend_main_game_background();
            self.clear_pending_ai();
            self.edit.active = true;
            self.set_status_bi(
                "已进入棋谱编辑模式（手动摆棋，Space 切换黑白，Ctrl+Z/Y 撤销重做，左键拖曳连摆）",
                "Entered Edit Mode (Manual setup, Space toggles B/W, Ctrl+Z/Y undo/redo, drag to paint)",
            );
            self.push_toast_bi(
                Some("mode-notice"),
                crate::controller::ToastTone::Info,
                "已进入棋谱编辑模式",
                "Entered Edit Mode",
                Some("Space 切换黑白，Ctrl+Z/Y 撤销重做，左键拖曳连摆"),
                Some("Space toggles B/W, Ctrl+Z/Y undo/redo, drag to paint"),
                Some(4),
            );
        } else {
            self.edit.active = false;
            self.after_board_change();
            if self.mode == kata_core::AppMode::Play {
                self.maybe_trigger_ai_turn();
            }
            self.set_status_bi("已退出棋谱编辑模式", "Exited Edit Mode");
            if was_active {
                self.push_toast_bi(
                    Some("mode-notice"),
                    crate::controller::ToastTone::Info,
                    "已退出棋谱编辑模式",
                    "Exited Edit Mode",
                    None,
                    None,
                    Some(3),
                );
            }
        }
        self.bump_board();
    }

    pub(crate) fn edit_begin_stroke(&mut self) {
        if !self.edit.active || self.edit_mutation_locked() {
            return;
        }
        self.push_edit_undo_snapshot();
    }

    pub(crate) fn edit_undo(&mut self) {
        if self.edit_mutation_locked() {
            return;
        }
        let Some(prev) = self.edit.undo_stack.pop() else {
            self.set_status_bi("没有可撤销的编辑操作", "Nothing to undo");
            return;
        };
        let cur = self.capture_edit_snapshot();
        self.edit.redo_stack.push(cur);
        self.edit.manual_color = prev.manual_color;
        self.edit.next_label = prev.next_label;
        self.game.restore_edit_snapshot(
            prev.tree,
            prev.current,
            prev.board,
            prev.players,
            prev.region_of_interest,
        );
        self.edit.history_rev = self.edit.history_rev.wrapping_add(1);
        if let Some(engine) = &self.engine {
            engine.on_new_game();
        }
        self.clear_progressive_hint();
        self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
        self.bump_board();
        self.set_status_bi("已撤销上一步编辑", "Undid last edit");
    }

    pub(crate) fn edit_redo(&mut self) {
        if self.edit_mutation_locked() {
            return;
        }
        let Some(next) = self.edit.redo_stack.pop() else {
            self.set_status_bi("没有可重做的编辑操作", "Nothing to redo");
            return;
        };
        let cur = self.capture_edit_snapshot();
        self.edit.undo_stack.push(cur);
        self.edit.manual_color = next.manual_color;
        self.edit.next_label = next.next_label;
        self.game.restore_edit_snapshot(
            next.tree,
            next.current,
            next.board,
            next.players,
            next.region_of_interest,
        );
        self.edit.history_rev = self.edit.history_rev.wrapping_add(1);
        if let Some(engine) = &self.engine {
            engine.on_new_game();
        }
        self.clear_progressive_hint();
        self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
        self.bump_board();
        self.set_status_bi("已重做编辑操作", "Redid edit");
    }

    pub(crate) fn edit_apply_at(&mut self, coord: Coord, right_click: bool) {
        if !self.edit.active || !self.game.tree.board_size.contains(coord) {
            return;
        }
        if self.edit_mutation_locked() {
            return;
        }
        let snap = self.capture_edit_snapshot();
        let mut board_mutated = false;
        let mut changed = false;
        if right_click {
            if let Err(e) = self.game.edit_clear_coord(coord) {
                self.set_status_bi(
                    format!("无法擦除当前手落子点，请先删除这一手（{e}）"),
                    format!("Cannot erase current move; delete the move first ({e})"),
                );
                return;
            }
            board_mutated = true;
            changed = true;
        } else {
            match self.edit.tool {
                EditTool::AutoMove => {
                    if self.game.board.at(coord).is_none() {
                        let next = self.game.next_player();
                        if let Err(e) = self.game.play(Move::play(next, coord.x, coord.y), true) {
                            self.set_status_bi(
                                format!("无法落子: {e}"),
                                format!("Cannot place move: {e}"),
                            );
                            return;
                        }
                        board_mutated = true;
                        changed = true;
                    }
                }
                EditTool::BlackStone => {
                    if let Err(e) = self.game.edit_toggle_placement(coord, Color::Black) {
                        self.set_status_bi(
                            format!("无法在当前手落子点摆子，请先删除这一手（{e}）"),
                            format!("Cannot place setup stone on current move; delete the move first ({e})"),
                        );
                        return;
                    }
                    board_mutated = true;
                    changed = true;
                }
                EditTool::WhiteStone => {
                    if let Err(e) = self.game.edit_toggle_placement(coord, Color::White) {
                        self.set_status_bi(
                            format!("无法在当前手落子点摆子，请先删除这一手（{e}）"),
                            format!("Cannot place setup stone on current move; delete the move first ({e})"),
                        );
                        return;
                    }
                    board_mutated = true;
                    changed = true;
                }
                EditTool::Triangle => {
                    self.game.edit_toggle_mark(coord, "TR", None);
                    changed = true;
                }
                EditTool::Circle => {
                    self.game.edit_toggle_mark(coord, "CR", None);
                    changed = true;
                }
                EditTool::Square => {
                    self.game.edit_toggle_mark(coord, "SQ", None);
                    changed = true;
                }
                EditTool::Cross => {
                    self.game.edit_toggle_mark(coord, "MA", None);
                    changed = true;
                }
                EditTool::Label => {
                    let lbl = self.edit.next_label.clone();
                    if self.game.edit_toggle_mark(coord, "LB", Some(&lbl)) {
                        self.edit.next_label = increment_edit_label(&lbl);
                    }
                    changed = true;
                }
                EditTool::Eraser => {
                    if let Err(e) = self.game.edit_clear_coord(coord) {
                        self.set_status_bi(
                            format!("无法擦除当前手落子点，请先删除这一手（{e}）"),
                            format!("Cannot erase current move; delete the move first ({e})"),
                        );
                        return;
                    }
                    board_mutated = true;
                    changed = true;
                }
            }
        }
        if changed {
            self.push_edit_snapshot(snap);
        }
        if board_mutated && let Some(engine) = &self.engine {
            // P2-2: invalidate in-flight pre-edit analyses deterministically.
            engine.on_new_game();
        }
        self.clear_progressive_hint();
        self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
        self.bump_board();
    }

    pub(crate) fn edit_toggle_manual_color(&mut self) {
        match self.edit.tool {
            EditTool::BlackStone => {
                self.edit.manual_color = Color::White;
                self.edit.tool = EditTool::WhiteStone;
            }
            EditTool::WhiteStone => {
                self.edit.manual_color = Color::Black;
                self.edit.tool = EditTool::BlackStone;
            }
            _ => {
                self.edit.tool = match self.edit.manual_color {
                    Color::Black => EditTool::BlackStone,
                    Color::White => EditTool::WhiteStone,
                };
            }
        }
        match self.edit.tool {
            EditTool::BlackStone => self.set_status_bi("摆棋：黑子", "Manual setup: Black"),
            EditTool::WhiteStone => self.set_status_bi("摆棋：白子", "Manual setup: White"),
            _ => {}
        }
        self.bump_board();
    }

    pub(crate) fn edit_paint_stone(&mut self, coord: Coord, color: Option<Color>) {
        if !self.edit.active || !self.game.tree.board_size.contains(coord) {
            return;
        }
        if self.edit_mutation_locked() {
            return;
        }
        match color {
            Some(c) => {
                if self.game.board.at(coord) == Some(c) {
                    return;
                }
                if let Err(e) = self.game.edit_toggle_placement(coord, c) {
                    self.set_status_bi(
                        format!("无法在当前手落子点摆子，请先删除这一手（{e}）"),
                        format!("Cannot place setup stone on current move; delete the move first ({e})"),
                    );
                    return;
                }
            }
            None => {
                if self.game.board.at(coord).is_none() {
                    return;
                }
                if let Err(e) = self.game.edit_clear_coord(coord) {
                    self.set_status_bi(
                        format!("无法擦除当前手落子点，请先删除这一手（{e}）"),
                        format!("Cannot erase current move; delete the move first ({e})"),
                    );
                    return;
                }
            }
        }
        if let Some(engine) = &self.engine {
            engine.on_new_game();
        }
        self.clear_progressive_hint();
        self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
        self.bump_board();
    }

    pub(crate) fn edit_clear_board(&mut self) {
        if self.edit_mutation_locked() {
            return;
        }
        let prev_snap = self.capture_edit_snapshot();
        let mut prev_undo = self.edit.undo_stack.clone();
        prev_undo.push(prev_snap);
        if prev_undo.len() > EDIT_HISTORY_CAP {
            let drop = prev_undo.len() - EDIT_HISTORY_CAP;
            prev_undo.drain(0..drop);
        }
        let size = self.game.tree.board_size;
        let komi = self.game.tree.komi;
        let ruleset = self.game.tree.ruleset.clone();
        let mode = self.mode;
        let b_info = self.game.player_info(Color::Black).clone();
        let w_info = self.game.player_info(Color::White).clone();
        let mut game = kata_core::Game::new(size, komi, ruleset, 0);
        crate::controller::apply_player_info(
            &mut game,
            Color::Black,
            b_info.player_type,
            &b_info.subtype,
        );
        crate::controller::apply_player_info(
            &mut game,
            Color::White,
            w_info.player_type,
            &w_info.subtype,
        );
        self.start_game(game, None, mode);
        self.records.active_name = None;
        self.records.loaded_sig = None;
        self.edit.active = true;
        self.edit.tool = EditTool::BlackStone;
        self.edit.manual_color = Color::Black;
        self.edit.undo_stack = prev_undo;
        self.edit.redo_stack.clear();
        self.edit.history_rev = self.edit.history_rev.wrapping_add(1);
        self.set_status_bi(
            "已清空棋盘，可继续手动摆棋（Ctrl+Z 可撤销清空）",
            "Board cleared; continue manual setup (Ctrl+Z undoes)",
        );
        self.bump_board();
    }

    pub(crate) fn edit_set_node_name(&mut self, name: String) {
        self.game.edit_set_node_name(&name);
        self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
        self.bump_board();
    }

    pub(crate) fn edit_toggle_annotation(&mut self, ann: SgfAnnotation) {
        if self.edit_mutation_locked() {
            return;
        }
        self.push_edit_undo_snapshot();
        self.game.edit_toggle_annotation(ann);
        self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
        self.bump_board();
    }

    pub(crate) fn edit_toggle_move_number_reset(&mut self) {
        if self.edit_mutation_locked() {
            return;
        }
        self.push_edit_undo_snapshot();
        let enabled = self.game.edit_toggle_move_number_reset();
        if enabled {
            self.set_move_number_mode(true, MoveNumberMode::All);
            self.set_status_bi(
                "已从当前手重置手数编号 (MN[1])",
                "Reset move numbering from current node (MN[1])",
            );
        } else {
            self.set_status_bi("已取消当前手起手编号", "Cleared MN reset on current node");
        }
        self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
        self.bump_board();
    }

    pub(crate) fn set_move_number_mode(&mut self, show: bool, mode: MoveNumberMode) {
        self.show_move_numbers = show;
        self.move_number_mode = mode;
        self.config.trainer.show_move_numbers = show;
        self.config.ui_state.move_number_mode = match mode {
            MoveNumberMode::Last(1) => "last1".to_string(),
            MoveNumberMode::Last(5) => "last5".to_string(),
            MoveNumberMode::Last(10) => "last10".to_string(),
            MoveNumberMode::FromBranch => "branch".to_string(),
            _ => "all".to_string(),
        };
        self.persist_config();
        self.bump_board();
    }

    pub(crate) fn edit_transform_board(&mut self, transform: BoardTransform) {
        if self.edit_mutation_locked() {
            return;
        }
        let snap = self.capture_edit_snapshot();
        let skipped = match self.game.edit_transform_with_report(transform) {
            Ok(n) => n,
            Err(e) => {
                self.set_status_bi(
                    format!("盘面变换失败: {e}"),
                    format!("Board transform failed: {e}"),
                );
                return;
            }
        };
        self.push_edit_snapshot(snap);
        if let Some(engine) = &self.engine {
            engine.on_new_game();
        }
        self.clear_progressive_hint();
        self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
        self.bump_board();
        let (zh, en) = match transform {
            BoardTransform::FlipHorizontal => ("已完成水平镜像", "Flipped board horizontally"),
            BoardTransform::FlipVertical => ("已完成垂直镜像", "Flipped board vertically"),
            BoardTransform::RotateCw90 => ("已顺时针旋转 90°", "Rotated board 90° clockwise"),
            BoardTransform::SwapColors => ("已互换全局黑白", "Swapped Black and White"),
        };
        if skipped > 0 {
            self.set_status_bi(
                format!("{zh}（{skipped} 条畸形 AR/LN 未变换）"),
                format!("{en} ({skipped} malformed AR/LN skipped)"),
            );
        } else {
            self.set_status_bi(zh, en);
        }
    }

    pub(crate) fn edit_truncate_to_setup(&mut self) {
        if self.edit_mutation_locked() {
            return;
        }
        if self.game.current == self.game.tree.root {
            self.set_status_bi(
                "已在根节点，无需截断",
                "Already at root node; nothing to truncate",
            );
            return;
        }
        let snap = self.capture_edit_snapshot();
        if let Err(e) = self.game.edit_truncate_to_setup() {
            self.set_status_bi(
                format!("截断失败: {e}"),
                format!("Truncate failed: {e}"),
            );
            return;
        }
        self.push_edit_snapshot(snap);
        if let Some(engine) = &self.engine {
            engine.on_new_game();
        }
        self.clear_progressive_hint();
        self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
        self.bump_board();
        self.set_status_bi(
            "已将当前局面截断为初始摆子（保留后续分支，Ctrl+Z 可撤销）",
            "Truncated history into setup stones (branches kept; Ctrl+Z undoes)",
        );
    }

    pub(crate) fn jump_note(&mut self, delta: i32) {
        let preorder = self.game.tree.preorder_nodes();
        let has_content = |nid: NodeId| {
            let n = self.game.tree.node(nid);
            !n.note.trim().is_empty()
                || n.get_property("N").is_some_and(|s| !s.trim().is_empty())
        };
        let noted: Vec<usize> = preorder
            .iter()
            .enumerate()
            .filter(|(_, nid)| has_content(**nid))
            .map(|(idx, _)| idx)
            .collect();
        if noted.is_empty() {
            self.set_status_bi(
                "当前棋谱暂无笔记或节点标题",
                "No notes or titles in the current game",
            );
            return;
        }
        let cur_pos = preorder
            .iter()
            .position(|&nid| nid == self.game.current)
            .unwrap_or(0);
        let target_idx = if delta >= 0 {
            noted
                .iter()
                .copied()
                .find(|&p| p > cur_pos)
                .unwrap_or(noted[0])
        } else {
            noted
                .iter()
                .rev()
                .copied()
                .find(|&p| p < cur_pos)
                .unwrap_or(*noted.last().unwrap_or(&noted[0]))
        };
        let target = preorder[target_idx];
        self.dispatch(UserAction::JumpToNode(target));
        let depth = self.game.tree.node(target).depth;
        self.set_status_bi(
            if depth == 0 {
                "已跳转至根节点笔记".to_string()
            } else {
                format!("已跳转至第 {depth} 手笔记")
            },
            if depth == 0 {
                "Jumped to root note".to_string()
            } else {
                format!("Jumped to note at move {depth}")
            },
        );
    }

    pub(crate) fn save_edited_to_dojo(
        &mut self,
        title: String,
        topic: DojoTopic,
        rank_label: String,
        open_after: bool,
    ) {
        let lib = self.dojo_library();
        match build_dojo_problem_from_edit(&self.game, title, topic, rank_label) {
            Ok(problem) => {
                if let Err(e) = lib.save(&problem) {
                    self.dojo.last_error = Some(e.to_string());
                    self.set_status_bi(
                        format!("保存道场题目失败: {e}"),
                        format!("Failed to save Dojo problem: {e}"),
                    );
                    return;
                }
                let id = problem.id.clone();
                let saved_title = problem.title.clone();
                self.refresh_dojo();
                if open_after {
                    self.edit.active = false;
                    self.open_dojo_problem(&id);
                }
                self.set_status_bi(
                    format!("已收进死活道场：{saved_title}"),
                    format!("Saved to Dojo: {saved_title}"),
                );
            }
            Err(e) => {
                self.dojo.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("收进道场失败: {e}"),
                    format!("Failed to save to Dojo: {e}"),
                );
            }
        }
    }

    pub(crate) fn update_game_metadata(&mut self, meta: GameMetadataUpdate) {
        let komi_changed = self.game.update_metadata(&meta);
        self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
        if komi_changed {
            // P1-3: bump engine generation to discard stale old-komi queries, then re-analyze tree.
            if let Some(engine) = &self.engine {
                engine.on_new_game();
            }
            if self.engine.is_some() && !self.is_ogs_analysis_blocked() {
                self.analyze_all_nodes(false, true);
            }
            self.set_status_bi(
                "对局信息已更新（贴目变化，已清空旧分析并重新排队）",
                "Game info updated (komi changed; cleared old analysis and requeued)",
            );
        } else {
            self.set_status_bi("对局信息已更新", "Game info updated");
        }
        self.bump_board();
    }
}
