//! Stage 2 replay core state & helpers:
//! - Auto-replay playback timer (with optional pause on comment / branch).
//! - Direct move-number jumping and double-click stone-move jumping.
//! - Guess-next-move ("猜棋打谱") mode with spoiler suppression & warm/cold feedback.
//! - Persistent per-node bookmarks via SGF custom property `KTBM[1]`.

use kata_core::{Color, Coord, NodeId};

use super::AppController;
use crate::actions::UserAction;

pub const SGF_BOOKMARK_PROP: &str = "KTBM";

#[derive(Debug, Clone, Default)]
pub struct GameCollectionState {
    pub sgf_games: Vec<String>,
    pub db_game_ids: Vec<(u64, u16)>,
    pub source_label: String,
    pub index: usize,
}

impl GameCollectionState {
    pub fn len(&self) -> usize {
        if !self.sgf_games.is_empty() {
            self.sgf_games.len()
        } else {
            self.db_game_ids.len()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn is_multi(&self) -> bool {
        self.len() > 1
    }

    pub fn clear(&mut self) {
        self.sgf_games.clear();
        self.db_game_ids.clear();
        self.source_label.clear();
        self.index = 0;
    }
}

#[derive(Debug, Clone)]
pub struct ReplayState {
    pub playing: bool,
    pub interval_secs: f64,
    pub timer: f64,
    pub pause_on_comment: bool,
    pub pause_on_branch: bool,
    /// Set on each auto-replay step and consumed by `app.rs` to play a stone click.
    pub stepped_sound: bool,
}

impl Default for ReplayState {
    fn default() -> Self {
        Self {
            playing: false,
            interval_secs: 1.0,
            timer: 0.0,
            pause_on_comment: false,
            pause_on_branch: false,
            stepped_sound: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GuessSide {
    #[default]
    Both,
    Black,
    White,
}

impl GuessSide {
    pub fn matches(self, color: Color) -> bool {
        match self {
            GuessSide::Both => true,
            GuessSide::Black => color == Color::Black,
            GuessSide::White => color == Color::White,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuessFeedbackKind {
    Exact,
    VeryWarm,
    Warm,
    Cool,
    Cold,
}

#[derive(Debug, Clone, Default)]
pub struct GuessState {
    pub active: bool,
    pub side: GuessSide,
    pub attempts: u32,
    pub hits: u32,
    pub streak: u32,
    pub last_guess: Option<(Coord, GuessFeedbackKind)>,
    pub show_hint_region: bool,
    pub hint_box: Option<kata_ai::FocusBox>,
    pub entry_node: Option<NodeId>,
    pub entry_depth: usize,
    pub rewound_from_end: bool,
    pub advanced: bool,
}

impl AppController {
    /// Stop auto-replay playback and reset the elapsed step timer.
    pub fn stop_auto_replay(&mut self) {
        self.replay.playing = false;
        self.replay.timer = 0.0;
    }

    /// Consume the one-shot stone click flag produced by auto-replay stepping.
    pub fn take_replay_stepped(&mut self) -> bool {
        std::mem::take(&mut self.replay.stepped_sound)
    }

    /// Advance auto-replay timers; called from `tick_timers(dt)`.
    pub(super) fn tick_auto_replay(&mut self, dt: f64) {
        if !self.replay.playing
            || self.ui_modal_open
            || self.in_isolated_board_mode()
            || self.guess.active
        {
            return;
        }
        let interval = self.replay.interval_secs.max(0.15);
        self.replay.timer += dt;
        while self.replay.timer >= interval {
            self.replay.timer -= interval;
            if self.game.tree.ordered_children(self.game.current).is_empty() {
                self.stop_auto_replay();
                self.set_status_bi("已播放至终局", "Reached end of line");
                break;
            }
            self.clear_pending_ai();
            self.stop_pv_animation();
            self.teaching_loss_grid = None;
            self.setup_position = None;
            self.game.redo(1);
            self.after_board_change();
            self.bump_board();
            self.replay.stepped_sound = true;

            let node = self.game.tree.node(self.game.current);
            let has_comment = !node.note.trim().is_empty()
                || node
                    .get_property("N")
                    .is_some_and(|s| !s.trim().is_empty());
            if self.replay.pause_on_comment && has_comment {
                self.stop_auto_replay();
                self.set_status_bi("遇到解说已自动暂停", "Paused at comment");
                break;
            }
            if self.replay.pause_on_branch && node.children.len() > 1 {
                self.stop_auto_replay();
                self.set_status_bi("遇到分支已自动暂停", "Paused at branch");
                break;
            }
        }
    }

    /// Toggle auto-replay on/off (rewinding to root if currently at the end of a game).
    pub fn toggle_auto_replay(&mut self) {
        if self.replay.playing {
            self.stop_auto_replay();
            self.set_status_bi("已暂停自动打谱", "Auto-replay paused");
            return;
        }
        if self.guess.active || self.in_isolated_board_mode() {
            return;
        }
        if self.game.tree.ordered_children(self.game.current).is_empty() {
            if self.game.current == self.game.tree.root {
                self.set_status_bi("当前棋谱暂无后续着法", "No moves to replay");
                return;
            }
            let root = self.game.tree.root;
            self.dispatch(UserAction::JumpToNode(root));
        }
        self.stop_pv_animation();
        self.replay.playing = true;
        self.replay.timer = 0.0;
        self.set_status_bi(
            format!("自动打谱中（{:.1}s/手）", self.replay.interval_secs),
            format!("Auto-replaying ({:.1}s/move)", self.replay.interval_secs),
        );
    }

    /// Jump to `target_depth` along the current line (root -> current -> mainline tail).
    pub fn jump_to_move_number(&mut self, target_depth: usize) {
        let mut path = self.game.tree.nodes_from_root(self.game.current);
        let mut tail = self.game.current;
        while let Some(&first) = self.game.tree.ordered_children(tail).first() {
            path.push(first);
            tail = first;
        }
        if path.is_empty() {
            return;
        }
        let target = path[target_depth.min(path.len() - 1)];
        if target != self.game.current {
            self.dispatch(UserAction::JumpToNode(target));
        }
    }

    /// Double-clicking an occupied stone jumps to the node that placed it; if that
    /// node IS the current node, undo 1 move so quick step-back remains intuitive.
    pub fn jump_to_stone_move(&mut self, coord: Coord) {
        let path = self.game.tree.nodes_from_root(self.game.current);
        let found = path.into_iter().rev().find(|&nid| {
            let node = self.game.tree.node(nid);
            node.primary_move().and_then(|m| m.coords) == Some(coord)
                || node.placements.iter().any(|p| p.coords == Some(coord))
        });
        match found {
            Some(nid) if nid == self.game.current => {
                self.dispatch(UserAction::Undo(1));
            }
            Some(nid) => {
                self.dispatch(UserAction::JumpToNode(nid));
                let depth = self.game.tree.node(nid).depth;
                self.set_status_bi(
                    if depth == 0 {
                        "已跳转至初始摆子局面".to_string()
                    } else {
                        format!("已跳转至第 {depth} 手")
                    },
                    if depth == 0 {
                        "Jumped to initial setup".to_string()
                    } else {
                        format!("Jumped to move {depth}")
                    },
                );
            }
            None => {
                self.dispatch(UserAction::Undo(1));
            }
        }
    }

    /// Enter guess-next-move ("猜棋打谱") mode for the requested side.
    pub fn start_guess_mode(&mut self, side: GuessSide) {
        self.exit_all_isolated_modes();
        if self.game.tree.ordered_children(self.game.tree.root).is_empty() {
            self.set_status_bi(
                "当前棋盘暂无可供猜棋的后续着法，请先打开棋谱或落子后再试",
                "No recorded moves to guess yet — open a game or play moves first",
            );
            self.push_toast_bi(
                Some("mode-notice"),
                crate::controller::ToastTone::Warning,
                "暂无可供猜棋的后续着法",
                "No moves to guess yet",
                Some("请先打开棋谱或在棋盘上落子后再开启猜棋"),
                Some("Open an SGF or play moves first"),
                Some(4),
            );
            return;
        }
        let entry_node = self.game.current;
        let entry_depth = self.game.tree.node(entry_node).depth;
        let mut rewound_from_end = false;
        if self.game.tree.ordered_children(self.game.current).is_empty()
            && self.game.current != self.game.tree.root
        {
            let _ = self.game.set_current_node(self.game.tree.root);
            self.after_board_change();
            rewound_from_end = true;
        }
        self.guess = GuessState {
            active: true,
            side,
            entry_node: Some(entry_node),
            entry_depth,
            rewound_from_end,
            advanced: false,
            ..Default::default()
        };
        self.advance_guess_to_target_side();
        self.tree_view_rev = self.tree_view_rev.wrapping_add(1);
        self.bump_board();
        if rewound_from_end {
            self.set_status_bi(
                format!(
                    "已从第 {entry_depth} 手回到开局猜棋（原 {entry_depth} 手棋谱完整保留；退出可恢复原局面）"
                ),
                format!(
                    "Guess Mode rewound from move {entry_depth} to start ({entry_depth} moves preserved; exit restores)"
                ),
            );
            let zh_desc =
                format!("原 {entry_depth} 手棋谱完整保留，退出猜棋可自动恢复原局面");
            let en_desc =
                format!("All {entry_depth} moves preserved; exit Guess Mode to restore");
            self.push_toast_bi(
                Some("mode-notice"),
                crate::controller::ToastTone::Info,
                format!("已从第 {entry_depth} 手回到开局猜棋"),
                format!("Rewound from move {entry_depth} to start"),
                Some(&zh_desc),
                Some(&en_desc),
                Some(6),
            );
        } else {
            self.set_status_bi(
                "猜棋模式已开启：请在棋盘上点击下一手",
                "Guess mode enabled: click where the next move goes",
            );
            self.push_toast_bi(
                Some("mode-notice"),
                crate::controller::ToastTone::Info,
                "猜棋模式已开启",
                "Guess Mode enabled",
                Some("请在棋盘上点击预测下一手，不会改动原棋谱"),
                Some("Click the board to guess the next move; game is preserved"),
                Some(4),
            );
        }
    }

    pub fn stop_guess_mode(&mut self) {
        if !self.guess.active {
            return;
        }
        let restore_target = (self.guess.rewound_from_end && !self.guess.advanced)
            .then_some((self.guess.entry_node, self.guess.entry_depth));
        self.guess.active = false;
        self.guess.last_guess = None;
        self.guess.show_hint_region = false;
        self.guess.hint_box = None;
        self.guess.entry_node = None;
        self.guess.entry_depth = 0;
        self.guess.rewound_from_end = false;
        self.guess.advanced = false;
        if let Some((Some(nid), depth)) = restore_target
            && nid.0 < self.game.tree.nodes.len()
            && nid != self.game.current
        {
            let _ = self.game.set_current_node(nid);
            self.after_board_change();
            self.set_status_bi(
                format!("已退出猜棋模式，已恢复至第 {depth} 手"),
                format!("Exited Guess Mode; restored move {depth}"),
            );
            self.push_toast_bi(
                Some("mode-notice"),
                crate::controller::ToastTone::Success,
                format!("已退出猜棋，已恢复至第 {depth} 手"),
                format!("Exited Guess Mode; restored move {depth}"),
                None,
                None,
                Some(4),
            );
        } else {
            let cur = self.game.tree.node(self.game.current).depth;
            let total = self.game.tree.line_end_depth(self.game.current);
            self.set_status_bi(
                format!("已退出猜棋模式（当前第 {cur}/{total} 手）"),
                format!("Exited Guess Mode (at move {cur}/{total})"),
            );
            self.push_toast_bi(
                Some("mode-notice"),
                crate::controller::ToastTone::Info,
                format!("已退出猜棋模式（第 {cur}/{total} 手）"),
                format!("Exited Guess Mode (move {cur}/{total})"),
                None,
                None,
                Some(4),
            );
        }
        self.tree_view_rev = self.tree_view_rev.wrapping_add(1);
        self.bump_board();
    }

    pub fn set_guess_side(&mut self, side: GuessSide) {
        self.guess.side = side;
        self.guess.last_guess = None;
        self.guess.show_hint_region = false;
        self.guess.hint_box = None;
        if self.guess.active {
            self.advance_guess_to_target_side();
            self.tree_view_rev = self.tree_view_rev.wrapping_add(1);
            self.bump_board();
        }
    }

    fn advance_guess_to_target_side(&mut self) {
        if self.guess.side == GuessSide::Both {
            return;
        }
        while let Some(&next_id) = self.game.tree.ordered_children(self.game.current).first() {
            let Some(mv) = self.game.tree.node(next_id).primary_move() else {
                break;
            };
            if self.guess.side.matches(mv.player) {
                break;
            }
            if self.game.set_current_node(next_id).is_err() {
                break;
            }
            self.after_board_change();
        }
    }

    /// Evaluate a player's guess click against the recorded child move(s).
    pub fn submit_guess_move(&mut self, coord: Coord) {
        if !self.guess.active {
            return;
        }
        let children = self.game.tree.ordered_children(self.game.current).to_vec();
        if children.is_empty() {
            self.set_status_bi("已到达棋谱终点", "Reached end of game");
            return;
        }
        if let Some(&matched) = children
            .iter()
            .find(|&&cid| self.game.tree.node(cid).primary_move().and_then(|m| m.coords) == Some(coord))
        {
            self.guess.attempts += 1;
            self.guess.hits += 1;
            self.guess.streak += 1;
            self.guess.advanced = true;
            self.guess.last_guess = None;
            self.guess.show_hint_region = false;
            self.guess.hint_box = None;
            let _ = self.game.set_current_node(matched);
            self.after_board_change();
            self.advance_guess_to_target_side();
            self.tree_view_rev = self.tree_view_rev.wrapping_add(1);
            self.bump_board();
            let streak = self.guess.streak;
            self.set_status_bi(
                format!("猜中！(连对 {streak} 手)"),
                format!("Correct! ({streak} streak)"),
            );
            return;
        }
        let target_coord = self
            .game
            .tree
            .node(children[0])
            .primary_move()
            .and_then(|m| m.coords);
        let Some(tc) = target_coord else {
            self.guess.advanced = true;
            self.guess.last_guess = None;
            self.guess.show_hint_region = false;
            self.guess.hint_box = None;
            let _ = self.game.set_current_node(children[0]);
            self.after_board_change();
            self.advance_guess_to_target_side();
            self.tree_view_rev = self.tree_view_rev.wrapping_add(1);
            self.bump_board();
            self.set_status_bi("下一手为停一手，已自动推进", "Next move is pass — advanced");
            return;
        };
        let dist = coord.x.abs_diff(tc.x).max(coord.y.abs_diff(tc.y));
        let (kind, zh, en) = match dist {
            1 => (
                GuessFeedbackKind::VeryWarm,
                "非常接近！（仅差 1 路）",
                "Very warm! (1 line away)",
            ),
            2..=3 => (GuessFeedbackKind::Warm, "比较接近", "Warm"),
            4..=5 => (GuessFeedbackKind::Cool, "距离较远", "Cool"),
            _ => (GuessFeedbackKind::Cold, "方向不对", "Cold"),
        };
        self.guess.attempts += 1;
        self.guess.streak = 0;
        self.guess.last_guess = Some((coord, kind));
        self.bump_board();
        self.set_status_bi(zh, en);
    }

    /// Highlight a 5x5 region around the mainline next move during Guess Mode.
    pub fn guess_hint_region(&mut self) {
        if !self.guess.active {
            return;
        }
        let Some(&next_id) = self.game.tree.ordered_children(self.game.current).first() else {
            self.set_status_bi("已到达棋谱终点", "Reached end of game");
            return;
        };
        let Some(coord) = self
            .game
            .tree
            .node(next_id)
            .primary_move()
            .and_then(|m| m.coords)
        else {
            self.set_status_bi("下一手为停一手", "Next move is pass");
            return;
        };
        self.guess.show_hint_region = true;
        self.guess.hint_box = Some(kata_ai::FocusBox::around(coord, self.game.tree.board_size));
        self.bump_board();
    }

    /// Reveal and step to the mainline next move during Guess Mode.
    pub fn guess_reveal_next(&mut self) {
        if !self.guess.active {
            return;
        }
        let Some(&next_id) = self.game.tree.ordered_children(self.game.current).first() else {
            self.set_status_bi("已到达棋谱终点", "Reached end of game");
            return;
        };
        self.guess.last_guess = None;
        self.guess.show_hint_region = false;
        self.guess.hint_box = None;
        self.guess.streak = 0;
        self.guess.advanced = true;
        let _ = self.game.set_current_node(next_id);
        self.after_board_change();
        self.advance_guess_to_target_side();
        self.tree_view_rev = self.tree_view_rev.wrapping_add(1);
        self.bump_board();
    }

    /// Whether `nid` carries the persistent SGF bookmark property `KTBM`.
    pub fn is_node_bookmarked(&self, nid: NodeId) -> bool {
        self.game
            .tree
            .node(nid)
            .get_property(SGF_BOOKMARK_PROP)
            .is_some_and(|v| !v.is_empty())
    }

    /// Toggle bookmark status on the current node (saved in SGF `KTBM[1]`).
    pub fn toggle_current_bookmark(&mut self) {
        let cur = self.game.current;
        let next = !self.is_node_bookmarked(cur);
        {
            let node = self.game.tree.node_mut(cur);
            if next {
                node.set_property(SGF_BOOKMARK_PROP, "1");
            } else {
                node.properties.remove(SGF_BOOKMARK_PROP);
            }
        }
        self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
        self.tree_view_rev = self.tree_view_rev.wrapping_add(1);
        self.bump_board();
        let depth = self.game.tree.node(cur).depth;
        if next {
            self.set_status_bi(
                format!("已添加第 {depth} 手书签"),
                format!("Bookmarked move {depth}"),
            );
        } else {
            self.set_status_bi(
                format!("已移除第 {depth} 手书签"),
                format!("Removed bookmark at move {depth}"),
            );
        }
    }

    /// All bookmarked nodes in DFS preorder: `(node_id, depth, short_label)`.
    pub fn bookmarked_nodes(&self) -> Vec<(NodeId, usize, String)> {
        let tree = &self.game.tree;
        let mut out = Vec::new();
        let mut stack = vec![tree.root];
        while let Some(nid) = stack.pop() {
            let node = tree.node(nid);
            if node
                .get_property(SGF_BOOKMARK_PROP)
                .is_some_and(|v| !v.is_empty())
            {
                let lang = self.config.general.parsed_lang();
                let label = node
                    .get_property("N")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        node.primary_move().map(|m| match m.coords {
                            Some(c) => crate::board_geometry::gtp_label(c),
                            None => crate::i18n::tr_key(lang, "pass-button-text"),
                        })
                    })
                    .unwrap_or_else(|| crate::i18n::tr_ui(lang, "moves:root"));
                out.push((nid, node.depth, label));
            }
            for &cid in tree.ordered_children(nid).iter().rev() {
                stack.push(cid);
            }
        }
        out
    }

    /// Jump forward (`delta >= 0`) or backward (`delta < 0`) across bookmarked nodes.
    pub fn jump_bookmark(&mut self, delta: i32) {
        let bookmarks = self.bookmarked_nodes();
        if bookmarks.is_empty() {
            self.set_status_bi("当前棋谱暂无书签", "No bookmarks in current game");
            return;
        }
        let tree = &self.game.tree;
        let mut preorder = Vec::with_capacity(tree.nodes.len());
        let mut stack = vec![tree.root];
        while let Some(nid) = stack.pop() {
            preorder.push(nid);
            for &cid in tree.ordered_children(nid).iter().rev() {
                stack.push(cid);
            }
        }
        let cur_pos = preorder
            .iter()
            .position(|&nid| nid == self.game.current)
            .unwrap_or(0);
        let positions: Vec<usize> = bookmarks
            .iter()
            .filter_map(|(nid, _, _)| preorder.iter().position(|&p| p == *nid))
            .collect();
        if positions.is_empty() {
            return;
        }
        let target_pos = if delta >= 0 {
            positions
                .iter()
                .copied()
                .find(|&p| p > cur_pos)
                .unwrap_or(positions[0])
        } else {
            positions
                .iter()
                .rev()
                .copied()
                .find(|&p| p < cur_pos)
                .unwrap_or(*positions.last().unwrap_or(&positions[0]))
        };
        let target = preorder[target_pos];
        self.dispatch(UserAction::JumpToNode(target));
        let depth = self.game.tree.node(target).depth;
        self.set_status_bi(
            format!("已跳转至第 {depth} 手书签"),
            format!("Jumped to bookmark at move {depth}"),
        );
    }

    /// Stage 3: switch visual training display mode (normal / one-color / blindfold).
    pub fn set_board_display_mode(&mut self, mode: crate::actions::BoardDisplayMode) {
        self.display_mode = mode;
        self.bump_board();
        let (zh, en) = match mode {
            crate::actions::BoardDisplayMode::Normal => ("棋盘显示：正常", "Display: Normal"),
            crate::actions::BoardDisplayMode::OneColorBlack => {
                ("一色棋：全黑（锻炼记忆）", "One-color Go: All Black")
            }
            crate::actions::BoardDisplayMode::OneColorWhite => {
                ("一色棋：全白（锻炼记忆）", "One-color Go: All White")
            }
            crate::actions::BoardDisplayMode::Blindfold(0) => {
                ("盲棋模式：全隐", "Blindfold: All hidden")
            }
            crate::actions::BoardDisplayMode::Blindfold(5) => {
                ("盲棋模式：仅显近 5 手", "Blindfold: Last 5 moves")
            }
            crate::actions::BoardDisplayMode::Blindfold(3) => {
                ("盲棋模式：仅显近 3 手", "Blindfold: Last 3 moves")
            }
            crate::actions::BoardDisplayMode::Blindfold(_) => {
                ("盲棋模式", "Blindfold mode")
            }
        };
        self.set_status_bi(zh, en);
    }

    /// Step backward/forward across the loaded multi-game SGF or active DB library page.
    pub fn switch_collection_game(&mut self, delta: i32) {
        let len = self.collection.len();
        if len <= 1 {
            return;
        }
        let next = (self.collection.index as isize + delta as isize).rem_euclid(len as isize) as usize;
        self.select_collection_game(next);
    }

    /// Jump directly to game `idx` in the active multi-game collection.
    pub fn select_collection_game(&mut self, idx: usize) {
        let len = self.collection.len();
        if len == 0 || idx >= len {
            return;
        }
        let prev_index = self.collection.index;
        self.collection.index = idx;
        if !self.collection.sgf_games.is_empty() {
            let sgf = self.collection.sgf_games[idx].clone();
            let ruleset = self.config.game.ruleset();
            let tree = match kata_core::parse_sgf_with_default_ruleset(&sgf, ruleset) {
                Ok(t) => t,
                Err(e) => {
                    self.collection.index = prev_index;
                    self.set_status_bi(
                        format!("无法解析第 {} 局: {e}", idx + 1),
                        format!("Failed to parse game {}: {e}", idx + 1),
                    );
                    return;
                }
            };
            let saved_col = self.collection.clone();
            let game = match kata_core::Game::from_tree(tree, None) {
                Ok(g) => g,
                Err(e) => {
                    self.collection.index = prev_index;
                    self.set_status_bi(
                        format!("加载第 {} 局失败: {e}", idx + 1),
                        format!("Failed to load game {}: {e}", idx + 1),
                    );
                    return;
                }
            };
            self.start_game(game, None, kata_core::AppMode::Analyze);
            self.collection = saved_col;
            self.records.active_name = None;
            self.records.active_db_game = None;
            self.records.active_editions.clear();
            self.records.last_l2_backfilled = None;
            self.records.db_edition_sig = None;
            self.records.active_translation = None;
            self.records.translation_view_mode = kata_db::TranslationViewMode::Original;
            self.cancel_game_translation();
            self.records.loaded_sig = None;
            let fast = self.config.general.load_fast_analysis;
            let rewind = self.config.general.load_sgf_rewind;
            self.after_sgf_load_impl_pub(fast, rewind);
            self.set_status_bi(
                format!("第 {}/{} 局 · {}", idx + 1, len, self.collection.source_label),
                format!("Game {}/{} · {}", idx + 1, len, self.collection.source_label),
            );
        } else if let Some(&(gid, ed_id)) = self.collection.db_game_ids.get(idx) {
            let saved_col = self.collection.clone();
            let rewind = self.config.general.load_sgf_rewind;
            if self.open_db_game_with_rewind(gid, ed_id, rewind) {
                self.collection = saved_col;
                self.set_status_bi(
                    format!("第 {}/{} 局", idx + 1, len),
                    format!("Game {}/{}", idx + 1, len),
                );
            } else {
                self.collection.index = prev_index;
            }
        }
    }
}
