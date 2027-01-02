//! Tsumego/Tesuji/Endgame Dojo controller (ZERO `cpui`).
//!
//! Supports both the sheet solver and full main-board solving (`board_mode`),
//! plus asynchronous off-tree KataGo ROI dynamic refutation querying
//! `dojo.active_tree` directly without ever touching `self.game`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use kata_ai::{DojoVerdict, judge_from_analysis_step, judge_from_solution_tree};
use kata_core::{
    AnalysisData, AnalysisResponse, BoardState, Color, Coord, DojoLibrary, DojoProblem, GameTree,
    Move, NodeId, PRIORITY_EXTRA_ANALYSIS, ReviewRating, Ruleset, extract_mistake_problem,
    parse_sgf,
};
use kata_engine::{QueryId, QueryOptions};

use crate::controller::AppController;
use crate::controller::analysis::standalone_analysis;

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
pub enum DojoQueryKind {
    Before {
        parent_node: NodeId,
        after_node: NodeId,
        solver: Color,
        played: Coord,
    },
    After {
        parent_node: NodeId,
        after_node: NodeId,
        solver: Color,
        played: Coord,
    },
}

#[derive(Debug, Clone)]
pub struct DojoPendingQuery {
    pub problem_epoch: u64,
    pub engine_epoch: u64,
    pub kind: DojoQueryKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DojoHintBranchKind {
    Solved,
    Continue,
    Ko,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DojoHintBranch {
    pub coord: Coord,
    pub gtp: String,
    pub kind: DojoHintBranchKind,
    pub note: String,
    pub is_played: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DojoHintMode {
    TryMoves,
    Solved,
    KoTerminal,
    FailedLeaf,
    NoPresetTree,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DojoHintView {
    pub mode: DojoHintMode,
    pub playable_moves: Vec<(Coord, String)>,
    pub reference_branches: Vec<DojoHintBranch>,
}

fn clean_hint_note(raw: &str) -> String {
    let mut s = raw.trim();
    for tag in ["【正解】", "【失败】", "【劫】"] {
        if let Some(rest) = s.strip_prefix(tag) {
            s = rest.trim();
        }
    }
    s.to_string()
}

#[derive(Debug)]
pub struct DojoControllerState {
    pub dir_override: Option<PathBuf>,
    pub problems: Vec<DojoProblem>,
    pub due_count: usize,
    pub active_problem: Option<DojoProblem>,
    pub active_tree: Option<GameTree>,
    pub solution_node_count: usize,
    pub active_node: NodeId,
    pub active_board: Option<BoardState>,
    pub board_mode: bool,
    pub last_move_coord: Option<Coord>,
    pub judging: bool,
    pub problem_epoch: u64,
    pub pending_queries: HashMap<QueryId, DojoPendingQuery>,
    pub before_analyses: HashMap<NodeId, AnalysisData>,
    pub after_analyses: HashMap<NodeId, AnalysisData>,
    pub last_verdict: Option<DojoVerdict>,
    pub last_error: Option<String>,
    pub rated_this_attempt: bool,
    // --- Phase 5 `fjall`-backed DB Dojo browser state ---
    pub use_db_source: bool,
    pub db_packs: Vec<kata_db::DojoPackMeta>,
    pub db_selected_pack: Option<u32>,
    pub db_topic_filter: Option<kata_core::DojoTopic>,
    pub db_page: usize,
    pub db_total_matching: usize,
    pub db_total_all: usize,
    pub db_page_items: Vec<kata_db::StoredDojoProblem>,
    pub active_db_dojo_id: Option<u64>,
    pub active_db_ai_judge_only: bool,
    /// Persistent cross-filter/cross-page selections (stable IDs, never row index).
    pub selected_dojo_ids: std::collections::BTreeSet<String>,
    pub selected_db_dojo_ids: std::collections::BTreeSet<u64>,
}

impl Default for DojoControllerState {
    fn default() -> Self {
        Self {
            dir_override: None,
            problems: Vec::new(),
            due_count: 0,
            active_problem: None,
            active_tree: None,
            solution_node_count: 0,
            active_node: NodeId(0),
            active_board: None,
            board_mode: false,
            last_move_coord: None,
            judging: false,
            problem_epoch: 0,
            pending_queries: HashMap::new(),
            before_analyses: HashMap::new(),
            after_analyses: HashMap::new(),
            last_verdict: None,
            last_error: None,
            rated_this_attempt: false,
            use_db_source: false,
            db_packs: Vec::new(),
            db_selected_pack: None,
            db_topic_filter: None,
            db_page: 0,
            db_total_matching: 0,
            db_total_all: 0,
            db_page_items: Vec::new(),
            active_db_dojo_id: None,
            active_db_ai_judge_only: false,
            selected_dojo_ids: std::collections::BTreeSet::new(),
            selected_db_dojo_ids: std::collections::BTreeSet::new(),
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
        DojoLibrary::new(kata_engine::local::lanke_data_dir().join("dojo"))
    }

    pub(crate) fn refresh_dojo(&mut self) {
        let lib = self.dojo_library();
        if let Err(e) = lib.ensure_builtin_starters() {
            self.dojo.last_error = Some(e.to_string());
            return;
        }
        if let Err(e) = lib.ensure_extended_starters() {
            self.dojo.last_error = Some(e.to_string());
            return;
        }
        if let Err(e) = lib.ensure_classroom_lessons() {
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
                self.set_status_bi(
                    format!("读取死活道场失败: {e}"),
                    format!("Failed to load dojo library: {e}"),
                );
            }
        }
        if self.dojo.use_db_source {
            self.refresh_dojo_db();
        } else if let Ok(db) = self.records_db()
            && let Ok(total_all) = db.count_dojo_problems(None, None)
        {
            self.dojo.db_total_all = total_all;
        }
    }

    pub(crate) fn refresh_dojo_db(&mut self) {
        const PAGE_SIZE: usize = 50;
        if self.records.db.is_none()
            && (self.records.db_opening || self.maybe_start_async_db_open())
        {
            return;
        }
        let Ok(db) = self.records_db() else {
            return;
        };
        if let Ok(packs) = db.list_dojo_packs() {
            self.dojo.db_packs = packs;
        }
        let total_all = db.count_dojo_problems(None, None).unwrap_or(0);
        self.dojo.db_total_all = total_all;
        let topic = self.dojo.db_topic_filter;
        let pack_id = self.dojo.db_selected_pack;
        let total = if topic.is_none() && pack_id.is_none() {
            total_all
        } else {
            db.count_dojo_problems(topic, pack_id).unwrap_or(0)
        };
        let max_page = total.saturating_sub(1) / PAGE_SIZE;
        if self.dojo.db_page > max_page {
            self.dojo.db_page = max_page;
        }
        self.dojo.db_total_matching = total;
        match db.list_dojo_problems(topic, pack_id, self.dojo.db_page * PAGE_SIZE, PAGE_SIZE) {
            Ok(items) => self.dojo.db_page_items = items,
            Err(e) => self.dojo.last_error = Some(e.to_string()),
        }
    }

    pub(crate) fn set_dojo_use_db(&mut self, use_db: bool) {
        self.dojo.use_db_source = use_db;
        if use_db {
            self.refresh_dojo_db();
        }
    }

    pub(crate) fn set_dojo_db_filter(
        &mut self,
        pack_id: Option<u32>,
        topic: Option<kata_core::DojoTopic>,
        page: usize,
    ) {
        self.dojo.db_selected_pack = pack_id;
        self.dojo.db_topic_filter = topic;
        self.dojo.db_page = page;
        self.refresh_dojo_db();
    }

    pub(crate) fn import_paths_to_db_dojo(&mut self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        let db = match self.records_db() {
            Ok(d) => d,
            Err(e) => {
                self.dojo.last_error = Some(e);
                return;
            }
        };
        if self.records.db_async_import {
            self.records.db_import_epoch = self.records.db_import_epoch.wrapping_add(1);
            let epoch = self.records.db_import_epoch;
            self.records.db_importing = true;
            self.dojo.last_error = None;
            self.records.pending_db_import_job = Some(crate::controller::PendingDbImportJob {
                epoch,
                db,
                kind: crate::controller::DbImportJobKind::DojoPaths(paths.to_vec()),
            });
            self.set_status_bi("正在后台导入题库…", "Importing dojo pack in background…");
            return;
        }
        let mut total = kata_db::ImportReport::default();
        for p in paths {
            let pack = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("imported_dojo");
            match kata_db::import_dojo_pack(&db, p, pack) {
                Ok(r) => total.merge(r),
                Err(e) => {
                    total.skipped_broken += 1;
                    if total.errors.len() < 32 {
                        total.errors.push(format!("{}: {e}", p.display()));
                    }
                }
            }
        }
        let _ = db.persist();
        self.on_db_import_finished(self.records.db_import_epoch, Some(total), false, true, None);
    }

    pub(crate) fn start_due_db_dojo_review(&mut self) {
        let Ok(db) = self.records_db() else {
            return;
        };
        let now = now_unix_ms();
        let due = db
            .list_due_dojo_problems(now, self.dojo.db_topic_filter, self.dojo.db_selected_pack, 5)
            .unwrap_or_default();
        if let Some(first) = due.first() {
            self.open_db_dojo_problem(first.dojo_id);
            self.set_dojo_board_mode(true);
        } else {
            self.set_status_bi(
                "当前筛选暂无待复习题目",
                "No due problems matching current filter",
            );
        }
    }

    fn activate_loaded_dojo_problem(
        &mut self,
        problem: DojoProblem,
        db_dojo_id: Option<u64>,
        ai_judge_only: bool,
    ) {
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
        self.dojo.problem_epoch = self.dojo.problem_epoch.wrapping_add(1);
        if self.dojo.pending_queries.len() > 64 {
            let cur_epoch = self.dojo.problem_epoch;
            self.dojo
                .pending_queries
                .retain(|_, p| p.problem_epoch == cur_epoch);
        }
        self.dojo.before_analyses.clear();
        self.dojo.after_analyses.clear();
        self.dojo.judging = false;
        self.dojo.last_move_coord = None;
        self.dojo.solution_node_count = tree.nodes.len();
        self.dojo.active_tree = Some(tree);
        self.dojo.active_node = root;
        self.dojo.active_board = Some(board);
        self.dojo.last_verdict = None;
        self.dojo.last_error = setup_err;
        self.dojo.rated_this_attempt = false;
        self.dojo.active_db_dojo_id = db_dojo_id;
        self.dojo.active_db_ai_judge_only = ai_judge_only;
        self.dojo.active_problem = Some(problem);
        self.bump_board();
    }

    pub(crate) fn open_db_dojo_problem(&mut self, dojo_id: u64) {
        let Ok(db) = self.records_db() else {
            return;
        };
        match db.get_dojo_problem(dojo_id) {
            Ok(Some(item)) => {
                self.activate_loaded_dojo_problem(
                    item.problem,
                    Some(item.dojo_id),
                    item.ai_judge_only,
                );
            }
            Ok(None) => {
                let lang = self.config.general.parsed_lang();
                self.dojo.last_error = Some(crate::i18n::tr_bi(
                    lang,
                    &format!("未找到题目 #{dojo_id}"),
                    &format!("Problem #{dojo_id} not found"),
                ));
            }
            Err(e) => {
                self.dojo.last_error = Some(e.to_string());
            }
        }
    }

    pub(crate) fn import_dojo_sgf(
        &mut self,
        paths: &[PathBuf],
        topic: kata_core::DojoTopic,
    ) {
        if paths.is_empty() {
            return;
        }
        let lib = self.dojo_library();
        let mut total = 0usize;
        let mut first_id: Option<String> = None;
        let mut last_err: Option<String> = None;
        for path in paths {
            match lib.import_sgf_collection(path, topic) {
                Ok(items) => {
                    if first_id.is_none() {
                        first_id = items.first().map(|p| p.id.clone());
                    }
                    total += items.len();
                }
                Err(e) => {
                    last_err = Some(e.to_string());
                }
            }
        }
        self.refresh_dojo();
        if let Some(id) = first_id {
            self.open_dojo_problem(&id);
        }
        if let Some(err) = last_err {
            self.dojo.last_error = Some(err.clone());
            if total > 0 {
                self.set_status_bi(
                    format!("已导入 {total} 道题（部分失败：{err}）"),
                    format!("Imported {total} problem(s) (partial error: {err})"),
                );
            } else {
                self.set_status_bi(
                    format!("导入题集失败：{err}"),
                    format!("Failed to import problem pack: {err}"),
                );
            }
        } else {
            self.dojo.last_error = None;
            self.set_status_bi(
                format!("已导入 {total} 道道场题目"),
                format!("Imported {total} dojo problem(s)"),
            );
        }
    }

    pub(crate) fn set_dojo_dir(&mut self, dir: PathBuf) {
        self.config.dojo.dir = dir.to_string_lossy().into_owned();
        if self.dojo.dir_override.is_some() {
            self.dojo.dir_override = Some(dir.clone());
        }
        self.persist_config();
        self.refresh_dojo();
        self.set_status_bi(
            format!("已切换道场题库目录：{}", dir.display()),
            format!("Switched dojo directory to: {}", dir.display()),
        );
    }

    pub(crate) fn load_builtin_classic_pack(&mut self, pack_id: &str) {
        let Some(pack) = kata_core::BUILTIN_CLASSIC_PACKS
            .iter()
            .find(|p| p.id == pack_id)
        else {
            let lang = self.config.general.parsed_lang();
            self.dojo.last_error = Some(crate::i18n::tr_bi(
                lang,
                &format!("未知内置古谱: {pack_id}"),
                &format!("Unknown built-in classic pack: {pack_id}"),
            ));
            return;
        };
        let lib = self.dojo_library();
        match lib.load_builtin_classic_pack(pack_id) {
            Ok(added) => {
                self.dojo.last_error = None;
                self.refresh_dojo();
                let first_id = format!("{}-001", pack.id);
                if self.dojo.problems.iter().any(|p| p.id == first_id) {
                    self.open_dojo_problem(&first_id);
                }
                if added > 0 {
                    self.set_status_bi(
                        format!(
                            "已离线加载古谱《{}》：新增 {added} 题（支持 KataGo 局部 ROI 动态判题）",
                            pack.short_name
                        ),
                        format!(
                            "Loaded classic pack {} (+{added} problems, KataGo ROI judging)",
                            pack.short_name
                        ),
                    );
                } else {
                    self.set_status_bi(
                        format!("古谱《{}》已在题库中，无需重复加载", pack.short_name),
                        format!("Classic pack {} is already loaded", pack.short_name),
                    );
                }
            }
            Err(e) => {
                self.dojo.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("加载古谱失败：{e}"),
                    format!("Failed to load classic pack: {e}"),
                );
            }
        }
    }

    pub(crate) fn start_due_dojo_review(&mut self) {
        if self.dojo.problems.is_empty() {
            self.refresh_dojo();
        }
        let now = now_unix_ms();
        let target_id = self
            .dojo
            .problems
            .iter()
            .find(|p| p.srs.is_due(now))
            .or_else(|| self.dojo.problems.first())
            .map(|p| p.id.clone());
        if let Some(id) = target_id {
            self.open_dojo_problem(&id);
            self.set_dojo_board_mode(true);
        }
    }

    pub(crate) fn master_and_next_dojo_problem(&mut self) {
        let Some(cur_prob) = self.dojo.active_problem.clone() else {
            return;
        };
        self.rate_dojo_problem(ReviewRating::Good);
        if let Some(cur_did) = self.dojo.active_db_dojo_id {
            if let Some(pos) = self
                .dojo
                .db_page_items
                .iter()
                .position(|item| item.dojo_id == cur_did)
            {
                if pos + 1 < self.dojo.db_page_items.len() {
                    let next_did = self.dojo.db_page_items[pos + 1].dojo_id;
                    self.open_db_dojo_problem(next_did);
                    self.set_dojo_board_mode(true);
                    return;
                }
                let next_page = self.dojo.db_page + 1;
                let total_pages = self.dojo.db_total_matching.div_ceil(50);
                if next_page < total_pages {
                    self.dojo.db_page = next_page;
                    self.refresh_dojo_db();
                    if let Some(first) = self.dojo.db_page_items.first().map(|i| i.dojo_id) {
                        self.open_db_dojo_problem(first);
                        self.set_dojo_board_mode(true);
                        return;
                    }
                }
            }
            self.start_due_db_dojo_review();
            return;
        }
        let now = now_unix_ms();
        let next_id = if cur_prob.topic == kata_core::DojoTopic::Classroom {
            let mut lessons: Vec<&DojoProblem> = self
                .dojo
                .problems
                .iter()
                .filter(|p| p.topic == kata_core::DojoTopic::Classroom)
                .collect();
            lessons.sort_by(|a, b| a.id.cmp(&b.id));
            lessons
                .iter()
                .position(|p| p.id == cur_prob.id)
                .map(|i| lessons[(i + 1) % lessons.len()].id.clone())
        } else {
            self.dojo
                .problems
                .iter()
                .find(|p| p.id != cur_prob.id && p.srs.is_due(now))
                .or_else(|| self.dojo.problems.iter().find(|p| p.id != cur_prob.id))
                .map(|p| p.id.clone())
        };
        if let Some(id) = next_id {
            self.open_dojo_problem(&id);
            self.set_dojo_board_mode(true);
        }
    }

    pub(crate) fn extract_all_mistakes_to_dojo(&mut self) {
        let path = self.game.tree.nodes_from_root(self.game.current);
        let mut candidates: Vec<(NodeId, f64)> = path
            .into_iter()
            .skip(1)
            .filter_map(|nid| {
                let loss = self.game.tree.points_lost(nid)?;
                (loss >= 2.0).then_some((nid, loss))
            })
            .collect();
        if candidates.is_empty() {
            self.set_status_bi(
                "当前棋局暂无 ≥2.0 目的已分析恶手（请先全盘分析）",
                "No analyzed mistakes >= 2.0 pts found (run full review first)",
            );
            return;
        }
        candidates.sort_by(|a, b| b.1.total_cmp(&a.1));
        let lib = self.dojo_library();
        let mut saved = 0usize;
        let mut first_id: Option<String> = None;
        for (idx, (nid, _loss)) in candidates.into_iter().take(5).enumerate() {
            if let Ok(mut prob) = extract_mistake_problem(&self.game, nid, false, 4, None) {
                prob.id = format!("{}_{}", prob.id, idx + 1);
                if lib.save(&prob).is_ok() {
                    if first_id.is_none() {
                        first_id = Some(prob.id.clone());
                    }
                    saved += 1;
                }
            }
        }
        self.refresh_dojo();
        if let Some(id) = first_id {
            self.open_dojo_problem(&id);
        }
        self.set_status_bi(
            format!("已从本局收集 {saved} 道恶手实战题入道场"),
            format!("Collected {saved} mistake problem(s) into Dojo"),
        );
    }

    pub(crate) fn set_dojo_board_mode(&mut self, enabled: bool) {
        let was_board_mode = self.dojo.board_mode;
        if enabled {
            if self.dojo.active_problem.is_none() {
                if self.dojo.problems.is_empty() {
                    self.refresh_dojo();
                }
                if let Some(first_id) = self.dojo.problems.first().map(|p| p.id.clone()) {
                    self.open_dojo_problem(&first_id);
                }
            }
            if self.dojo.active_problem.is_none() {
                self.set_status_bi("死活道场暂无可用题目", "No Dojo problems available");
                self.push_toast_bi(
                    Some("mode-notice"),
                    crate::controller::ToastTone::Warning,
                    "死活道场暂无可用题目",
                    "No Dojo problems available",
                    None,
                    None,
                    Some(4),
                );
                return;
            }
            self.exit_all_isolated_modes();
            self.suspend_main_game_background();
            self.dojo.board_mode = true;
            self.set_status_bi(
                "已进入主棋盘做题模式（点击棋盘直接落子判题）",
                "Entered main-board Dojo solving mode (click board to play)",
            );
            self.push_toast_bi(
                Some("mode-notice"),
                crate::controller::ToastTone::Info,
                "已进入主棋盘做题模式",
                "Entered Dojo board mode",
                Some("点击棋盘直接作答，退出后自动恢复原对局"),
                Some("Click board to solve; exiting restores your main game"),
                Some(4),
            );
        } else {
            self.dojo.board_mode = false;
            self.set_status_bi("已退出主棋盘做题模式", "Exited Dojo solving mode");
            if was_board_mode {
                self.push_toast_bi(
                    Some("mode-notice"),
                    crate::controller::ToastTone::Success,
                    "已退出道场做题，原对局已恢复",
                    "Exited Dojo mode; original game restored",
                    None,
                    None,
                    Some(4),
                );
            }
            self.maybe_trigger_ai_turn();
        }
        self.bump_board();
    }

    pub(crate) fn open_dojo_problem(&mut self, id: &str) {
        let lib = self.dojo_library();
        let problem = match lib.load(id) {
            Ok(p) => p,
            Err(e) => {
                self.dojo.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("打开题目失败: {e}"),
                    format!("Failed to open problem: {e}"),
                );
                return;
            }
        };
        self.activate_loaded_dojo_problem(problem, None, false);
    }

    pub(crate) fn reset_dojo_problem(&mut self) {
        if let Some(did) = self.dojo.active_db_dojo_id {
            self.open_db_dojo_problem(did);
        } else if let Some(id) = self.dojo.active_problem.as_ref().map(|p| p.id.clone()) {
            self.open_dojo_problem(&id);
        }
    }

    pub(crate) fn extract_current_mistake_to_dojo(&mut self) {
        let lib = self.dojo_library();
        match extract_mistake_problem(&self.game, self.game.current, false, 4, None) {
            Ok(problem) => {
                if let Err(e) = lib.save(&problem) {
                    self.dojo.last_error = Some(e.to_string());
                    self.set_status_bi(
                        format!("保存错题失败: {e}"),
                        format!("Failed to save mistake problem: {e}"),
                    );
                    return;
                }
                let title = problem.title.clone();
                let id = problem.id.clone();
                self.refresh_dojo();
                self.open_dojo_problem(&id);
                self.set_status_bi(
                    format!("已转为道场错题：{title}"),
                    format!("Added mistake to Dojo: {title}"),
                );
            }
            Err(e) => {
                self.dojo.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("抽取错题失败: {e}"),
                    format!("Failed to extract mistake: {e}"),
                );
            }
        }
    }

    pub(crate) fn play_dojo_move(&mut self, coord: Coord) {
        let Some(tree_ref) = self.dojo.active_tree.as_ref() else {
            return;
        };
        let cur = self.dojo.active_node;
        if let Some((next_node, verdict)) = judge_from_solution_tree(tree_ref, cur, coord) {
            let color = if cur == tree_ref.root {
                self.dojo
                    .active_problem
                    .as_ref()
                    .map_or_else(|| tree_ref.next_player(cur), |p| p.first_player)
            } else {
                tree_ref.next_player(cur)
            };
            let reply_child = tree_ref.node(next_node).children.first().copied();
            if let Some(board) = &mut self.dojo.active_board {
                if let Err(e) =
                    board.play_move(Move::play(color, coord.x, coord.y), &Ruleset::Chinese, true)
                {
                    self.dojo.last_error = Some(e.to_string());
                    self.dojo.last_verdict = Some(DojoVerdict::Failed {
                        refutation: None,
                        note_zh: format!("非法落子：{e}"),
                    });
                    self.bump_board();
                    return;
                }
                self.dojo.last_move_coord = Some(coord);
                if let DojoVerdict::Continue { reply: Some(r), .. }
                | DojoVerdict::Ko { reply: Some(r), .. } = &verdict
                {
                    if let Err(e) = board.play_move(*r, &Ruleset::Chinese, true) {
                        self.dojo.last_error = Some(e.to_string());
                    } else {
                        self.dojo.last_move_coord = r.coords;
                    }
                    self.dojo.active_node = reply_child.unwrap_or(next_node);
                } else {
                    self.dojo.active_node = next_node;
                }
            }
            self.dojo.last_verdict = Some(verdict);
            self.bump_board();
            return;
        }
        // Off-tree move: append onto `active_tree` and NEVER read `self.game`.
        let solver = if cur == tree_ref.root {
            self.dojo
                .active_problem
                .as_ref()
                .map_or_else(|| tree_ref.next_player(cur), |p| p.first_player)
        } else {
            tree_ref.next_player(cur)
        };
        let mv = Move::play(solver, coord.x, coord.y);
        if let Some(board) = &mut self.dojo.active_board
            && let Err(e) = board.play_move(mv, &Ruleset::Chinese, true)
        {
            self.dojo.last_error = Some(e.to_string());
            self.dojo.last_verdict = Some(DojoVerdict::Failed {
                refutation: None,
                note_zh: format!("非法落子：{e}"),
            });
            self.bump_board();
            return;
        }
        self.dojo.last_move_coord = Some(coord);
        self.dojo.last_error = None;

        let after_node = if let Some(tree) = self.dojo.active_tree.as_mut() {
            tree.play_child(cur, mv)
        } else {
            return;
        };

        // Dynamic async KataGo ROI refutation when engine is available and not OGS locked.
        if !self.is_ogs_analysis_blocked()
            && let Some(engine) = self.engine.clone()
            && let Some(tree) = self.dojo.active_tree.as_ref()
        {
            let mut opts = QueryOptions::standard();
            opts.visits = Some(self.config.dojo.default_judge_visits.max(100));
            opts.priority = PRIORITY_EXTRA_ANALYSIS;
            opts.region_of_interest = self.dojo.active_problem.as_ref().and_then(|p| {
                let (x1, x2, y1, y2) = p.roi?;
                kata_core::RegionOfInterest::normalized(x1, x2, y1, y2, p.board_size)
            });
            let epoch = self.dojo.problem_epoch;
            let engine_epoch = self.engine_instance_epoch;
            let mut dispatched = false;
            if !self.dojo.before_analyses.contains_key(&cur)
                && let Ok(qid) = engine.request_analysis(tree, cur, opts.clone(), None)
            {
                self.dojo.pending_queries.insert(
                    qid,
                    DojoPendingQuery {
                        problem_epoch: epoch,
                        engine_epoch,
                        kind: DojoQueryKind::Before {
                            parent_node: cur,
                            after_node,
                            solver,
                            played: coord,
                        },
                    },
                );
                dispatched = true;
            }
            if let Ok(qid) = engine.request_analysis(tree, after_node, opts, None) {
                self.dojo.pending_queries.insert(
                    qid,
                    DojoPendingQuery {
                        problem_epoch: epoch,
                        engine_epoch,
                        kind: DojoQueryKind::After {
                            parent_node: cur,
                            after_node,
                            solver,
                            played: coord,
                        },
                    },
                );
                dispatched = true;
            }
            if dispatched {
                self.dojo.judging = true;
                self.dojo.last_verdict = None;
                self.set_status_bi(
                    "正在调用 KataGo 局部 ROI 动态判题…",
                    "Querying KataGo ROI for dynamic judging…",
                );
                self.bump_board();
                return;
            }
        }

        self.dojo.last_verdict = Some(DojoVerdict::Failed {
            refutation: None,
            note_zh: "超出预设正解分支，请点击重做或换一手再试。".into(),
        });
        self.bump_board();
    }

    /// Intercept a Dojo ROI analysis event BEFORE main-game `on_analysis_result`
    /// so `self.game` is never polluted. Returns `true` when consumed.
    pub(crate) fn on_dojo_analysis_result(
        &mut self,
        query_id: &QueryId,
        response: &AnalysisResponse,
        partial: bool,
    ) -> bool {
        if !self.dojo.pending_queries.contains_key(query_id) {
            return false;
        }
        if partial {
            return true;
        }
        let Some(pending) = self.dojo.pending_queries.remove(query_id) else {
            return true;
        };
        if pending.problem_epoch != self.dojo.problem_epoch
            || pending.engine_epoch != self.engine_instance_epoch
        {
            return true;
        }
        let data = standalone_analysis(response);
        let (parent_node, after_node, solver) = match pending.kind {
            DojoQueryKind::Before {
                parent_node,
                after_node,
                solver,
                ..
            } => {
                self.dojo.before_analyses.insert(parent_node, data);
                (parent_node, after_node, solver)
            }
            DojoQueryKind::After {
                parent_node,
                after_node,
                solver,
                ..
            } => {
                self.dojo.after_analyses.insert(after_node, data);
                (parent_node, after_node, solver)
            }
        };
        let (Some(before), Some(after)) = (
            self.dojo.before_analyses.get(&parent_node).cloned(),
            self.dojo.after_analyses.remove(&after_node),
        ) else {
            return true;
        };
        let Some(prob) = self.dojo.active_problem.as_ref() else {
            self.dojo.judging = false;
            return true;
        };
        let roi = prob.roi.and_then(|(x1, x2, y1, y2)| {
            kata_core::RegionOfInterest::normalized(x1, x2, y1, y2, prob.board_size)
        });
        let solver_moves_played = self
            .dojo
            .active_tree
            .as_ref()
            .map(|t| {
                t.nodes_from_root(after_node)
                    .into_iter()
                    .filter(|&nid| {
                        t.node(nid)
                            .primary_move()
                            .is_some_and(|m| m.player == prob.first_player)
                    })
                    .count()
            })
            .unwrap_or(1);
        let mut verdict = judge_from_analysis_step(
            roi,
            &before,
            &after,
            solver,
            prob.board_size,
            solver_moves_played,
            2,
        );
        // P1-3: Keep `active_board` synchronized with `active_node` (parent) on Failed/Ko
        // verdicts so retries never play on top of ghost wrong+refutation stones.
        // On Continue, play the opponent's strongest resistance onto the board so the
        // solver can immediately respond.
        let (is_rollback, refutation_mv, continue_reply) = match &verdict {
            DojoVerdict::Failed { refutation, .. } => (true, *refutation, None),
            DojoVerdict::Ko { reply, .. } => (true, *reply, None),
            DojoVerdict::Continue { reply, .. } => (false, None, *reply),
            _ => (false, None, None),
        };
        if let Some(reply_mv) = continue_reply
            && let (Some(board), Some(tree)) =
                (self.dojo.active_board.as_mut(), self.dojo.active_tree.as_mut())
            && board.play_move(reply_mv, &Ruleset::Chinese, true).is_ok()
        {
            let reply_node = tree.play_child(after_node, reply_mv);
            self.dojo.active_node = reply_node;
            self.dojo.last_move_coord = reply_mv.coords;
        }
        if is_rollback {
            if let Some(mv) = refutation_mv {
                let gtp = mv.to_gtp();
                match &mut verdict {
                    DojoVerdict::Failed { note_zh, .. } | DojoVerdict::Ko { note_zh, .. }
                        if !note_zh.contains(&gtp) =>
                    {
                        note_zh.push_str(&format!("（参考反击：{gtp}）"));
                    }
                    _ => {}
                }
            }
            if let Some(tree) = &self.dojo.active_tree {
                let mut rebuilt = BoardState::new(prob.board_size);
                for mv in &prob.setup_stones {
                    if mv.coords.is_some() {
                        let _ = rebuilt.play_move(*mv, &Ruleset::Chinese, true);
                    }
                }
                for nid in tree.nodes_from_root(parent_node) {
                    if let Some(mv) = tree.node(nid).primary_move()
                        && mv.coords.is_some()
                    {
                        let _ = rebuilt.play_move(mv, &Ruleset::Chinese, true);
                    }
                }
                self.dojo.active_board = Some(rebuilt);
                self.dojo.active_node = parent_node;
                self.dojo.last_move_coord = tree
                    .node(parent_node)
                    .primary_move()
                    .and_then(|m| m.coords);
            }
        }
        self.dojo.judging = false;
        self.dojo.last_verdict = Some(verdict);
        self.set_status_bi(
            "KataGo 局部动态判题完成",
            "KataGo ROI dynamic judging complete",
        );
        self.bump_board();
        true
    }

    pub fn dojo_preset_children(&self, parent: NodeId) -> Vec<(NodeId, Coord, String)> {
        let Some(tree) = &self.dojo.active_tree else {
            return Vec::new();
        };
        if parent.0 >= tree.nodes.len() {
            return Vec::new();
        }
        let preset_limit = if self.dojo.solution_node_count == 0 {
            tree.nodes.len()
        } else {
            self.dojo.solution_node_count.min(tree.nodes.len())
        };
        tree.node(parent)
            .children
            .iter()
            .copied()
            .filter(|cid| cid.0 < preset_limit)
            .filter_map(|cid| {
                let mv = tree.node(cid).primary_move()?;
                Some((cid, mv.coords?, mv.to_gtp()))
            })
            .collect()
    }

    pub fn dojo_hint_view(&self) -> Option<DojoHintView> {
        let tree = self.dojo.active_tree.as_ref()?;
        let cur = self.dojo.active_node;
        let root = tree.root;
        let preset_limit = if self.dojo.solution_node_count == 0 {
            tree.nodes.len()
        } else {
            self.dojo.solution_node_count.min(tree.nodes.len())
        };
        let cur_preset = self.dojo_preset_children(cur);
        let played_path = tree.nodes_from_root(cur);
        let collect_refs = |parent: NodeId| -> Vec<DojoHintBranch> {
            self.dojo_preset_children(parent)
                .into_iter()
                .map(|(cid, coord, gtp)| {
                    let (kind, note) = match judge_from_solution_tree(tree, parent, coord) {
                        Some((_, DojoVerdict::Solved { note_zh })) => {
                            (DojoHintBranchKind::Solved, clean_hint_note(&note_zh))
                        }
                        Some((_, DojoVerdict::Continue { note_zh, .. })) => {
                            (DojoHintBranchKind::Continue, clean_hint_note(&note_zh))
                        }
                        Some((_, DojoVerdict::Ko { note_zh, .. })) => {
                            (DojoHintBranchKind::Ko, clean_hint_note(&note_zh))
                        }
                        Some((_, DojoVerdict::Failed { note_zh, .. })) => {
                            (DojoHintBranchKind::Failed, clean_hint_note(&note_zh))
                        }
                        None => (DojoHintBranchKind::Continue, String::new()),
                    };
                    let is_played = cid == cur || played_path.contains(&cid);
                    DojoHintBranch {
                        coord,
                        gtp,
                        kind,
                        note,
                        is_played,
                    }
                })
                .collect()
        };

        let cur_is_failed_node = cur != root
            && cur.0 < preset_limit
            && tree.node(cur).parent.is_some_and(|parent| {
                tree.node(cur)
                    .primary_move()
                    .and_then(|m| m.coords)
                    .is_some_and(|coord| {
                        matches!(
                            judge_from_solution_tree(tree, parent, coord),
                            Some((_, DojoVerdict::Failed { .. }))
                        )
                    })
            });

        if matches!(self.dojo.last_verdict, Some(DojoVerdict::Solved { .. })) {
            let ref_parent = if cur != root {
                tree.node(cur).parent.unwrap_or(root)
            } else {
                root
            };
            let mut reference_branches = collect_refs(ref_parent);
            if reference_branches.is_empty() && ref_parent != root {
                reference_branches = collect_refs(root);
            }
            Some(DojoHintView {
                mode: DojoHintMode::Solved,
                playable_moves: Vec::new(),
                reference_branches,
            })
        } else if cur_is_failed_node {
            let ref_parent = tree.node(cur).parent.unwrap_or(root);
            Some(DojoHintView {
                mode: DojoHintMode::FailedLeaf,
                playable_moves: Vec::new(),
                reference_branches: collect_refs(ref_parent),
            })
        } else if matches!(self.dojo.last_verdict, Some(DojoVerdict::Ko { .. }))
            && cur_preset.is_empty()
        {
            let ref_parent = if cur != root {
                tree.node(cur).parent.unwrap_or(root)
            } else {
                root
            };
            Some(DojoHintView {
                mode: DojoHintMode::KoTerminal,
                playable_moves: Vec::new(),
                reference_branches: collect_refs(ref_parent),
            })
        } else if !cur_preset.is_empty() {
            Some(DojoHintView {
                mode: DojoHintMode::TryMoves,
                playable_moves: cur_preset.into_iter().map(|(_, c, g)| (c, g)).collect(),
                reference_branches: Vec::new(),
            })
        } else {
            Some(DojoHintView {
                mode: DojoHintMode::NoPresetTree,
                playable_moves: Vec::new(),
                reference_branches: Vec::new(),
            })
        }
    }

    pub(crate) fn rate_dojo_problem(&mut self, rating: ReviewRating) {
        if self.dojo.rated_this_attempt {
            return;
        }
        let Some(mut prob) = self.dojo.active_problem.clone() else {
            return;
        };
        prob.srs.review(rating, now_unix_ms());
        if let Some(did) = self.dojo.active_db_dojo_id {
            let Ok(db) = self.records_db() else {
                return;
            };
            if let Err(e) = db.update_dojo_srs(did, prob.srs.clone()) {
                self.dojo.last_error = Some(e.to_string());
                return;
            }
            self.dojo.active_problem = Some(prob);
            self.dojo.rated_this_attempt = true;
            self.refresh_dojo_db();
        } else {
            let lib = self.dojo_library();
            if let Err(e) = lib.save(&prob) {
                self.dojo.last_error = Some(e.to_string());
                return;
            }
            self.dojo.active_problem = Some(prob);
            self.dojo.rated_this_attempt = true;
            self.refresh_dojo();
        }
        self.set_status_bi(
            format!("已记录复习评分：{}", rating.label_zh()),
            format!("Recorded SRS rating: {}", rating.label_en()),
        );
    }

    pub(crate) fn select_all_filtered_db_dojo(&mut self) {
        let Ok(db) = self.records_db() else { return };
        match db.list_matching_dojo_ids(self.dojo.db_selected_pack, self.dojo.db_topic_filter, 10_000) {
            Ok(ids) => {
                let added = ids.len();
                for id in ids {
                    self.dojo.selected_db_dojo_ids.insert(id);
                }
                let total = self.dojo.selected_db_dojo_ids.len();
                self.set_status_bi(
                    format!("已加入筛选题目 {added} 题（当前累计已选 {total} 题）"),
                    format!("Added {added} filtered problem(s) ({total} selected total)"),
                );
            }
            Err(e) => {
                self.dojo.last_error = Some(e.to_string());
                self.set_status(e.to_string());
            }
        }
    }

    pub(crate) fn batch_export_local_dojo(
        &mut self,
        ids: &[String],
        path: &std::path::Path,
        as_zip: bool,
    ) {
        if ids.is_empty() {
            return;
        }
        let lib = self.dojo_library();
        let mut items = Vec::with_capacity(ids.len());
        for id in ids {
            let prob_opt = self
                .dojo
                .problems
                .iter()
                .find(|p| &p.id == id)
                .cloned()
                .or_else(|| lib.load(id).ok());
            if let Some(p) = prob_opt {
                let name = format!("{}_{}_{}.sgf", p.id, p.rank_label, p.title);
                items.push((name, p.to_sgf().into_bytes()));
            }
        }
        let res = if as_zip {
            kata_db::export_sgf_bundle_zip(&items, path)
        } else {
            kata_db::export_sgf_bundle_dir(&items, path)
        };
        match res {
            Ok(n) => self.set_status_bi(
                format!("已批量导出 {n} 道道场题目：{}", path.display()),
                format!("Exported {n} dojo problem(s): {}", path.display()),
            ),
            Err(e) => {
                self.dojo.last_error = Some(e.to_string());
                self.set_status_bi(format!("批量导出失败: {e}"), format!("Batch export failed: {e}"));
            }
        }
    }

    pub(crate) fn batch_export_db_dojo(
        &mut self,
        ids: &[u64],
        path: &std::path::Path,
        as_zip: bool,
    ) {
        if ids.is_empty() {
            return;
        }
        let Ok(db) = self.records_db() else { return };
        let res = if as_zip {
            kata_db::export_dojo_problems_zip(&db, ids, path)
        } else {
            kata_db::export_dojo_problems_dir(&db, ids, path)
        };
        match res {
            Ok(n) => self.set_status_bi(
                format!("已批量导出 {n} 道题库题目：{}", path.display()),
                format!("Exported {n} DB dojo problem(s): {}", path.display()),
            ),
            Err(e) => {
                self.dojo.last_error = Some(e.to_string());
                self.set_status_bi(format!("批量导出失败: {e}"), format!("Batch export failed: {e}"));
            }
        }
    }
}

#[cfg(test)]
mod batch_export_tests {
    use super::*;
    use crate::actions::UserAction;

    #[test]
    fn dojo_persistent_selection_across_topics_and_db_packs_exports_valid_sgf() {
        let root = std::env::temp_dir().join(format!(
            "lanke-dojo-batch-exp-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.dojo.dir_override = Some(root.join("dojo_local"));
        ctrl.records.dir_override = Some(root.join("records_db"));
        ctrl.dispatch(UserAction::RefreshDojo);
        assert!(ctrl.dojo.problems.len() >= 2);

        // Select problem 0, then problem 1 — both survive in persistent ID set.
        let id0 = ctrl.dojo.problems[0].id.clone();
        let id1 = ctrl.dojo.problems[1].id.clone();
        ctrl.dispatch(UserAction::SelectDojoProblemIds {
            ids: vec![id0],
            selected: true,
        });
        ctrl.dispatch(UserAction::SelectDojoProblemIds {
            ids: vec![id1],
            selected: true,
        });
        assert_eq!(ctrl.dojo.selected_dojo_ids.len(), 2);

        let local_out = root.join("local_dojo_sgf");
        ctrl.dispatch(UserAction::BatchExportLocalDojo {
            ids: ctrl.dojo.selected_dojo_ids.iter().cloned().collect(),
            path: local_out.clone(),
            as_zip: false,
        });
        let entries: Vec<_> = std::fs::read_dir(&local_out)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(entries.len(), 2);
        for p in &entries {
            let s = std::fs::read_to_string(p).unwrap();
            assert!(kata_core::parse_sgf(&s).is_ok(), "invalid exported dojo SGF: {s}");
        }

        // DB Dojo cross-topic persistent selection.
        let db = ctrl.records_db().unwrap();
        let pk = db.create_or_get_dojo_pack("Pk", false).unwrap();
        db.ingest_dojo_problem(
            pk,
            kata_core::DojoProblem {
                id: "db1".into(),
                title: "LD1".into(),
                topic: kata_core::DojoTopic::LifeDeath,
                rank_label: "5k".into(),
                board_size: kata_core::BoardSize::square(9),
                first_player: kata_core::Color::Black,
                komi: 0.0,
                roi: None,
                setup_stones: vec![kata_core::Move::play(kata_core::Color::Black, 2, 2)],
                solution_tree_sgf: "(;GM[1]SZ[9];B[cd])".into(),
                source_note: String::new(),
                source_game_gen: None,
                lesson_brief: None,
                srs: kata_core::SrsCard::default(),
            },
            false,
        )
        .unwrap();
        db.ingest_dojo_problem(
            pk,
            kata_core::DojoProblem {
                id: "db2".into(),
                title: "TS1".into(),
                topic: kata_core::DojoTopic::Tesuji,
                rank_label: "3k".into(),
                board_size: kata_core::BoardSize::square(9),
                first_player: kata_core::Color::Black,
                komi: 0.0,
                roi: None,
                setup_stones: vec![kata_core::Move::play(kata_core::Color::Black, 3, 3)],
                solution_tree_sgf: String::new(),
                source_note: "bare".into(),
                source_game_gen: None,
                lesson_brief: None,
                srs: kata_core::SrsCard::default(),
            },
            true,
        )
        .unwrap();
        drop(db);

        ctrl.dojo.db_selected_pack = Some(pk);
        ctrl.dojo.db_topic_filter = Some(kata_core::DojoTopic::LifeDeath);
        ctrl.dispatch(UserAction::SelectAllFilteredDbDojo);
        assert_eq!(ctrl.dojo.selected_db_dojo_ids.len(), 1);

        ctrl.dojo.db_topic_filter = Some(kata_core::DojoTopic::Tesuji);
        ctrl.dispatch(UserAction::SelectAllFilteredDbDojo);
        assert_eq!(ctrl.dojo.selected_db_dojo_ids.len(), 2);

        let db_out = root.join("db_dojo_sgf");
        ctrl.dispatch(UserAction::BatchExportDbDojo {
            ids: ctrl.dojo.selected_db_dojo_ids.iter().copied().collect(),
            path: db_out.clone(),
            as_zip: false,
        });
        assert_eq!(std::fs::read_dir(&db_out).unwrap().count(), 2);

        let _ = std::fs::remove_dir_all(&root);
    }
}
