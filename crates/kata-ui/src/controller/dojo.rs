//! Tsumego/Tesuji/Endgame Dojo controller (ZERO `cpui`).

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use kata_ai::{DojoVerdict, judge_from_solution_tree};
use kata_core::{
    BoardState, Coord, DojoLibrary, DojoProblem, GameTree, Move, NodeId, ReviewRating, Ruleset,
    extract_mistake_problem, parse_sgf,
};

use crate::controller::AppController;

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug)]
pub struct DojoControllerState {
    pub dir_override: Option<PathBuf>,
    pub problems: Vec<DojoProblem>,
    pub due_count: usize,
    pub active_problem: Option<DojoProblem>,
    pub active_tree: Option<GameTree>,
    pub active_node: NodeId,
    pub active_board: Option<BoardState>,
    pub last_verdict: Option<DojoVerdict>,
    pub last_error: Option<String>,
}

impl Default for DojoControllerState {
    fn default() -> Self {
        Self {
            dir_override: None,
            problems: Vec::new(),
            due_count: 0,
            active_problem: None,
            active_tree: None,
            active_node: NodeId(0),
            active_board: None,
            last_verdict: None,
            last_error: None,
        }
    }
}

impl AppController {
    pub fn dojo_library(&self) -> DojoLibrary {
        if let Some(dir) = &self.dojo.dir_override {
            return DojoLibrary::new(dir.clone());
        }
        let configured = self.config.dojo.dir.trim();
        if !configured.is_empty() {
            return DojoLibrary::new(PathBuf::from(configured));
        }
        DojoLibrary::new(kata_engine::local::katrain_data_dir().join("dojo"))
    }

    pub(crate) fn refresh_dojo(&mut self) {
        let lib = self.dojo_library();
        if let Err(e) = lib.ensure_builtin_starters() {
            self.dojo.last_error = Some(e.to_string());
            return;
        }
        match lib.list() {
            Ok(problems) => {
                let now = now_unix_ms();
                self.dojo.due_count = problems.iter().filter(|p| p.srs.is_due(now)).count();
                self.dojo.problems = problems;
                self.dojo.last_error = None;
            }
            Err(e) => {
                self.dojo.last_error = Some(e.to_string());
                self.set_status(format!("读取死活道场失败: {e}"));
            }
        }
    }

    pub(crate) fn open_dojo_problem(&mut self, id: &str) {
        let lib = self.dojo_library();
        let problem = match lib.load(id) {
            Ok(p) => p,
            Err(e) => {
                self.dojo.last_error = Some(e.to_string());
                self.set_status(format!("打开题目失败: {e}"));
                return;
            }
        };
        let tree = match parse_sgf(&problem.solution_tree_sgf) {
            Ok(t) => t,
            Err(e) => {
                self.dojo.last_error = Some(e.to_string());
                return;
            }
        };
        let mut board = BoardState::new(problem.board_size);
        let mut setup_err: Option<String> = None;
        for mv in &problem.setup_stones {
            if mv.coords.is_some()
                && let Err(e) = board.play_move(*mv, &Ruleset::Chinese, true)
            {
                setup_err = Some(e.to_string());
            }
        }
        let root = tree.root;
        self.dojo.active_tree = Some(tree);
        self.dojo.active_node = root;
        self.dojo.active_board = Some(board);
        self.dojo.last_verdict = None;
        self.dojo.last_error = setup_err;
        self.dojo.active_problem = Some(problem);
    }

    pub(crate) fn reset_dojo_problem(&mut self) {
        if let Some(id) = self.dojo.active_problem.as_ref().map(|p| p.id.clone()) {
            self.open_dojo_problem(&id);
        }
    }

    pub(crate) fn extract_current_mistake_to_dojo(&mut self) {
        let lib = self.dojo_library();
        match extract_mistake_problem(&self.game, self.game.current, false, 4, None) {
            Ok(problem) => {
                if let Err(e) = lib.save(&problem) {
                    self.dojo.last_error = Some(e.to_string());
                    self.set_status(format!("保存错题失败: {e}"));
                    return;
                }
                let title = problem.title.clone();
                let id = problem.id.clone();
                self.refresh_dojo();
                self.open_dojo_problem(&id);
                self.set_status(format!("已转为道场错题：{title}"));
            }
            Err(e) => {
                self.dojo.last_error = Some(e.to_string());
                self.set_status(format!("抽取错题失败: {e}"));
            }
        }
    }

    pub(crate) fn play_dojo_move(&mut self, coord: Coord) {
        let Some(tree) = self.dojo.active_tree.as_ref() else {
            return;
        };
        let cur = self.dojo.active_node;
        if let Some((next_node, verdict)) = judge_from_solution_tree(tree, cur, coord) {
            let color = tree.next_player(cur);
            if let Some(board) = &mut self.dojo.active_board {
                if let Err(e) = board.play_move(Move::play(color, coord.x, coord.y), &Ruleset::Chinese, true) {
                    self.dojo.last_error = Some(e.to_string());
                    self.dojo.last_verdict = Some(DojoVerdict::Failed {
                        refutation: None,
                        note_zh: format!("非法落子：{e}"),
                    });
                    return;
                }
                if let DojoVerdict::Continue { reply: Some(r), .. }
                | DojoVerdict::Ko { reply: Some(r), .. } = &verdict
                {
                    if let Err(e) = board.play_move(*r, &Ruleset::Chinese, true) {
                        self.dojo.last_error = Some(e.to_string());
                    }
                    if let Some(&reply_child) = tree.node(next_node).children.first() {
                        self.dojo.active_node = reply_child;
                    } else {
                        self.dojo.active_node = next_node;
                    }
                } else {
                    self.dojo.active_node = next_node;
                }
            }
            self.dojo.last_verdict = Some(verdict);
            return;
        }
        // Off-tree move: NEVER read unrelated main-game analysis (`self.game`).
        // Play the student's stone onto `active_board` for visual feedback and
        // fail cleanly until asynchronous Dojo-tree KataGo judging is wired.
        let color = if cur == tree.root {
            self.dojo
                .active_problem
                .as_ref()
                .map_or_else(|| tree.next_player(cur), |p| p.first_player)
        } else {
            tree.next_player(cur)
        };
        if let Some(board) = &mut self.dojo.active_board
            && let Err(e) = board.play_move(Move::play(color, coord.x, coord.y), &Ruleset::Chinese, true)
        {
            self.dojo.last_error = Some(e.to_string());
            self.dojo.last_verdict = Some(DojoVerdict::Failed {
                refutation: None,
                note_zh: format!("非法落子：{e}"),
            });
            return;
        }
        self.dojo.last_error = None;
        self.dojo.last_verdict = Some(DojoVerdict::Failed {
            refutation: None,
            note_zh: "超出预设正解分支，请点击重做或换一手再试。".into(),
        });
    }

    pub(crate) fn rate_dojo_problem(&mut self, rating: ReviewRating) {
        let Some(mut prob) = self.dojo.active_problem.clone() else {
            return;
        };
        prob.srs.review(rating, now_unix_ms());
        let lib = self.dojo_library();
        if let Err(e) = lib.save(&prob) {
            self.dojo.last_error = Some(e.to_string());
            return;
        }
        self.dojo.active_problem = Some(prob);
        self.refresh_dojo();
        self.set_status(format!("已记录复习评分：{}", rating.label_zh()));
    }
}
