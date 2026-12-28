//! Joseki dictionary lookup, SGF pack import, and drill session controller (ZERO `cpui`).

use std::path::Path;

use kata_core::{Coord, DrillOutcome, JosekiDrillSession, JosekiIndex, JosekiMatch, Move};

use crate::controller::AppController;

#[derive(Debug)]
pub struct JosekiControllerState {
    pub index: JosekiIndex,
    pub matches: Vec<JosekiMatch>,
    pub drill: Option<JosekiDrillSession>,
    pub drill_entered_draft: bool,
    pub drill_feedback: String,
    pub last_error: Option<String>,
}

impl Default for JosekiControllerState {
    fn default() -> Self {
        Self {
            index: JosekiIndex::with_builtin_starter(),
            matches: Vec::new(),
            drill: None,
            drill_entered_draft: false,
            drill_feedback: String::new(),
            last_error: None,
        }
    }
}

impl AppController {
    pub(crate) fn refresh_joseki(&mut self) {
        let win = self.config.joseki.corner_window_size;
        self.joseki.matches = self.joseki.index.lookup_corners(&self.game.board, win);
    }

    pub(crate) fn load_joseki_sgf(&mut self, path: &Path) {
        match self.joseki.index.load_sgf_file(path) {
            Ok(added) => {
                self.joseki.last_error = None;
                self.refresh_joseki();
                self.set_status(format!("已导入定式库，新增 {added} 个定式索引项"));
            }
            Err(e) => {
                self.joseki.last_error = Some(e.to_string());
                self.set_status(format!("导入定式库失败: {e}"));
            }
        }
    }

    pub(crate) fn start_joseki_drill(&mut self, family: Option<String>) {
        let size = self.game.tree.board_size;
        let Some(session) =
            JosekiDrillSession::start(&self.joseki.index, family.as_deref(), size)
        else {
            self.joseki.last_error = Some("未找到可用于闯关的定式序列".into());
            return;
        };
        // Isolate the drill inside a Draft snapshot on a clean empty board so
        // drill moves never collide with or pollute the user's real game.
        if !self.game.is_in_draft() {
            if let Err(e) = self.game.enter_draft() {
                self.joseki.last_error = Some(format!("无法进入隔离演练模式: {e}"));
                return;
            }
            self.joseki.drill_entered_draft = true;
        }
        self.clear_pending_ai();
        self.animating_pv = None;
        self.teaching_loss_grid = None;
        self.setup_position = None;
        self.game.tree = kata_core::GameTree::new(size, 7.5, kata_core::Ruleset::Chinese);
        self.game.current = self.game.tree.root;
        self.game.board = kata_core::BoardState::new(size);
        self.game.invalidate_board_cache();

        let name = session.family.clone();
        let total = session.sequence.len();
        self.joseki.drill = Some(session);
        self.joseki.drill_feedback = format!("定式闯关开始：{name}（共 {total} 步，已隔离至空盘推演）");
        self.joseki.last_error = None;
        self.after_board_change();
        self.bump_board();
        self.set_status(self.joseki.drill_feedback.clone());
    }

    pub(crate) fn stop_joseki_drill(&mut self) {
        self.joseki.drill = None;
        self.joseki.drill_feedback.clear();
        if self.joseki.drill_entered_draft {
            self.joseki.drill_entered_draft = false;
            if let Some(engine) = &self.engine {
                engine.terminate_all();
            }
            self.queries_remaining = 0;
            self.force_overwrite_nodes.clear();
            let _ = self.game.exit_draft();
            self.after_board_change();
            self.bump_board();
            self.set_status("已退出定式闯关，原对局已恢复");
        }
    }

    pub(crate) fn play_joseki_branch(&mut self, coord: Coord) {
        if let Some(mut drill) = self.joseki.drill.take() {
            match drill.step(coord) {
                DrillOutcome::CorrectContinue { next_index, label } => {
                    self.joseki.drill_feedback = format!("第 {next_index} 步正确：{label}");
                    self.joseki.drill = Some(drill);
                    self.play_intersection(coord);
                }
                DrillOutcome::Completed {
                    moves_played,
                    mistakes,
                } => {
                    self.joseki.drill_feedback =
                        format!("闯关完成！共 {moves_played} 步，失误 {mistakes} 次。");
                    self.joseki.drill = Some(drill);
                    self.play_intersection(coord);
                }
                DrillOutcome::WrongMove { expected, hint } => {
                    let next = self.game.next_player();
                    let gtp = Move::play(next, expected.x, expected.y).to_gtp();
                    self.joseki.drill_feedback = format!("偏离定式：提示正着在 {gtp}（{hint}）");
                    self.joseki.drill = Some(drill);
                }
            }
            self.refresh_joseki();
            return;
        }
        self.play_intersection(coord);
        self.refresh_joseki();
    }
}
