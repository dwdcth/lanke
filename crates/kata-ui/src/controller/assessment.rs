//! Go Strength Assessment controller state machine (Modes A, B, and C).
//! ZERO `cpui` imports — 100% unit-testable headlessly.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use kata_ai::{DojoVerdict, compute_skill_radar, generate_game_report, judge_from_solution_tree};
use kata_core::{
    AdaptiveCatEngine, AppMode, AssessmentDimension, AssessmentItemResult, AssessmentRecord,
    BoardSize, BoardState, ChoiceQuestion, Color, Coord, DojoProblem, DojoTopic, Game,
    GameCheckupSample, Move, NodeId, PRIORITY_GAME_ANALYSIS, PlacementSession, PlayerType, Ruleset,
    SkillRadarPoint, aggregate_batch_checkup, builtin_choice_questions,
    builtin_extended_dojo_problems, builtin_starter_problems, format_go_rank_zh,
    kyu_to_glicko_rating, offline_assessment_diagnosis, parse_rank_label_to_kyu, parse_sgf,
    score_choice_point_loss,
};
use kata_db::{GameAiEval, GameResultCode, L2EvalConfig, collect_mainline_nodes};
use kata_engine::{EngineStatus, QueryId, QueryOptions};

use crate::controller::{AppController, apply_player_info};

const MAX_IN_FLIGHT: usize = 4;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn game_result_score_for(result: GameResultCode, color: Color) -> Option<f64> {
    let b_score = match result {
        GameResultCode::BlackResign
        | GameResultCode::BlackTime
        | GameResultCode::BlackForfeit
        | GameResultCode::BlackPoints(_) => Some(1.0),
        GameResultCode::WhiteResign
        | GameResultCode::WhiteTime
        | GameResultCode::WhiteForfeit
        | GameResultCode::WhitePoints(_) => Some(0.0),
        GameResultCode::Jigo => Some(0.5),
        GameResultCode::Unknown | GameResultCode::Void => None,
    }?;
    Some(match color {
        Color::Black => b_score,
        Color::White => 1.0 - b_score,
    })
}

fn dojo_topic_to_dim(topic: DojoTopic) -> AssessmentDimension {
    match topic {
        DojoTopic::Endgame => AssessmentDimension::Endgame,
        DojoTopic::Tesuji => AssessmentDimension::Fighting,
        _ => AssessmentDimension::Tactics,
    }
}

fn checkup_sample_from_eval(
    game_id: u64,
    player_color: Color,
    opponent_kyu: Option<f64>,
    result_score: Option<f64>,
    eval: &GameAiEval,
    timestamp_ms: u64,
) -> Option<GameCheckupSample> {
    let want_even = player_color == Color::Black;
    let mut all_losses = Vec::new();
    let mut op_losses = Vec::new();
    let mut mid_losses = Vec::new();
    let mut end_losses = Vec::new();
    let mut top1_hits = 0usize;
    let mut blunders = 0usize;
    let total_turns = eval.turns.len();
    for (idx, t) in eval.turns.iter().enumerate() {
        let is_player_turn = if idx % 2 == 0 { want_even } else { !want_even };
        if !is_player_turn || !t.point_loss.is_finite() {
            continue;
        }
        // Focus on competitive positions (avoid garbage time skew).
        let wr = if want_even {
            t.black_winrate
        } else {
            1.0 - t.black_winrate
        };
        if !(0.05..=0.95).contains(&wr) && idx > 30 {
            continue;
        }
        let pl = (t.point_loss as f64).max(0.0);
        all_losses.push(pl);
        if t.played_order == 0 {
            top1_hits += 1;
        }
        if pl >= 6.0 {
            blunders += 1;
        }
        if idx < 45 {
            op_losses.push(pl);
        } else if total_turns > 100 && idx > total_turns.saturating_sub(45) {
            end_losses.push(pl);
        } else {
            mid_losses.push(pl);
        }
    }
    if all_losses.is_empty() {
        return None;
    }
    let mean = |v: &[f64]| (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64);
    let overall_acpl = mean(&all_losses)?;
    let opening_acpl = mean(&op_losses);
    let midgame_acpl = mean(&mid_losses);
    let endgame_acpl = mean(&end_losses);
    let top1_rate = top1_hits as f64 / all_losses.len() as f64;
    let blunders_per_100 = blunders as f64 * 100.0 / all_losses.len() as f64;
    let acpl_to_score = |a: f64| (100.0 - a * 11.5).clamp(15.0, 98.0);
    let opening = opening_acpl.map(acpl_to_score).unwrap_or_else(|| acpl_to_score(overall_acpl));
    let fighting = midgame_acpl.map(acpl_to_score).unwrap_or_else(|| acpl_to_score(overall_acpl));
    let endgame = endgame_acpl.map(acpl_to_score).unwrap_or_else(|| acpl_to_score(overall_acpl));
    let whole_board = (opening * 0.45 + fighting * 0.35 + endgame * 0.20).clamp(15.0, 98.0);
    let stability = (100.0 - blunders_per_100 * 6.5).clamp(15.0, 98.0);
    let est_rating = kyu_to_glicko_rating(kata_core::acpl_to_kyu(overall_acpl));
    let radar = SkillRadarPoint {
        timestamp_ms,
        opening,
        fighting,
        whole_board,
        endgame,
        stability,
        estimated_rank_label: format_go_rank_zh(est_rating),
    };
    Some(GameCheckupSample {
        game_id,
        player_color,
        opponent_kyu,
        result_score,
        opening_acpl,
        midgame_acpl,
        endgame_acpl,
        overall_acpl,
        top1_rate,
        blunders_per_100,
        radar,
    })
}

/// Active item on the board during Mode A adaptive exam.
#[derive(Debug, Clone)]
pub enum AssessmentBoardItem {
    Dojo {
        dojo_id: Option<u64>,
        problem: DojoProblem,
        kyu: f64,
        tree: kata_core::GameTree,
        cur_node: NodeId,
        board: BoardState,
        tries: u8,
        solved: bool,
        failed: bool,
        feedback: String,
    },
    Choice {
        question: ChoiceQuestion,
        board: BoardState,
        answered: bool,
        last_coord: Option<Coord>,
        point_loss: Option<f64>,
        feedback: String,
        waiting_engine: bool,
    },
}

impl AssessmentBoardItem {
    pub fn title(&self, zh: bool) -> String {
        match self {
            Self::Dojo { problem, .. } => problem.title.clone(),
            Self::Choice { question, .. } => {
                if zh {
                    question.title_zh.clone()
                } else {
                    question.title_en.clone()
                }
            }
        }
    }

    pub fn is_finished(&self) -> bool {
        match self {
            Self::Dojo { solved, failed, .. } => *solved || *failed,
            Self::Choice { answered, .. } => *answered,
        }
    }

    pub fn feedback(&self) -> &str {
        match self {
            Self::Dojo { feedback, .. } | Self::Choice { feedback, .. } => feedback.as_str(),
        }
    }

    pub fn difficulty_kyu(&self) -> f64 {
        match self {
            Self::Dojo { kyu, .. } => *kyu,
            Self::Choice { question, .. } => question.difficulty_kyu,
        }
    }

    pub fn is_choice(&self) -> bool {
        matches!(self, Self::Choice { .. })
    }
}

type CheckupQueueEntry = (u64, Color, Option<f64>, Option<f64>);

struct CheckupCurrentJob {
    game_id: u64,
    edition_id: u16,
    player_color: Color,
    opponent_kyu: Option<f64>,
    result_score: Option<f64>,
    tree: kata_core::GameTree,
    mainline: Vec<NodeId>,
    next_node_idx: usize,
}

impl std::fmt::Debug for CheckupCurrentJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CheckupCurrentJob")
            .field("game_id", &self.game_id)
            .field("next_node_idx", &self.next_node_idx)
            .finish()
    }
}

/// Low-priority single-engine batch checkup queue (zero `tokio`, zero second engine).
#[derive(Debug, Default)]
pub struct AssessmentScanState {
    pub active: bool,
    pub epoch: u64,
    pub engine_epoch: u64,
    pub visits: u32,
    pub total_games: usize,
    pub completed_games: usize,
    pub failed_games: usize,
    pub queue: VecDeque<CheckupQueueEntry>,
    pub samples: Vec<GameCheckupSample>,
    current_job: Option<CheckupCurrentJob>,
    /// `QueryId -> (epoch, engine_epoch, game_id, node_id)`
    pub pending_queries: HashMap<QueryId, (u64, u64, u64, NodeId)>,
    pub dead_queries: HashSet<QueryId>,
    pub last_progress_at: Option<Instant>,
    pub last_error: Option<String>,
}

#[derive(Debug, Default)]
pub struct AssessmentControllerState {
    // --- Mode A: Adaptive CAT Board Exam ---
    pub board_exam_active: bool,
    pub cat: Option<AdaptiveCatEngine>,
    pub current_item: Option<AssessmentBoardItem>,
    pub item_started_at: Option<Instant>,
    pub wrong_dojo_problems: Vec<DojoProblem>,
    pub saved_game_snapshot: Option<(Game, AppMode)>,
    /// `(QueryId, exam_epoch, engine_epoch, played_coord)`
    pub pending_choice_query: Option<(QueryId, u64, u64, Coord)>,
    pub exam_epoch: u64,
    pub dojo_used_db_ids: HashSet<u64>,
    pub dojo_used_builtin_ids: HashSet<String>,
    pub dojo_topic_cursor: usize,
    // --- Mode B: Batch Real-Game L2 Checkup ---
    pub scan: AssessmentScanState,
    pub selected_checkup_ids: Vec<u64>,
    pub checkup_player_hint: String,
    pub checkup_visits: u32,
    // --- Mode C: Dynamic Ladder Placement Match ---
    pub placement: Option<PlacementSession>,
    pub placement_active: bool,
    // --- Shared Report & Coach Diagnosis ---
    pub latest_report: Option<AssessmentRecord>,
    pub coach_diag_running: bool,
    pub coach_diag_text: String,
    pub last_error: Option<String>,
    pub open_report_requested: bool,
    pub wrong_imported_to_dojo: bool,
}

impl AppController {
    // ------------------------------------------------------------------
    // Mode A: Adaptive CAT Exam
    // ------------------------------------------------------------------

    pub(crate) fn start_adaptive_assessment(&mut self, start_kyu: f64, question_count: usize) {
        if self.is_ogs_analysis_blocked() {
            self.set_status(self.ogs_lock_message());
            return;
        }
        self.suspend_main_game_background();
        self.stop_db_l2_backfill();
        self.stop_assessment_scan();

        let was_exam = self.assessment.board_exam_active;
        if !was_exam {
            self.exit_all_isolated_modes();
            if self.assessment.saved_game_snapshot.is_none() {
                self.assessment.saved_game_snapshot = Some((self.game.clone(), self.mode));
            }
        } else {
            self.edit.active = false;
            self.dojo.board_mode = false;
            self.joseki.drill = None;
            self.joseki.explore_mode = false;
            if self.guess.active {
                self.stop_guess_mode();
            }
        }
        self.assessment.exam_epoch = self.assessment.exam_epoch.wrapping_add(1);
        self.assessment.pending_choice_query = None;
        self.assessment.cat = Some(AdaptiveCatEngine::new(start_kyu, question_count));
        self.assessment.wrong_dojo_problems.clear();
        self.assessment.wrong_imported_to_dojo = false;
        self.assessment.dojo_used_db_ids.clear();
        self.assessment.dojo_used_builtin_ids.clear();
        self.assessment.dojo_topic_cursor = 0;
        self.assessment.last_error = None;
        self.assessment.board_exam_active = true;
        self.assessment.placement_active = false;
        self.assessment.placement = None;
        self.rating.campaign_ai_kyu_override = None;

        self.load_next_assessment_item();
        let count = question_count.clamp(4, 24);
        self.set_status_bi(
            format!("已开始自适应围棋水平测评（共 {count} 题）"),
            format!("Started adaptive Go strength exam ({count} items)"),
        );
        self.push_toast_bi(
            Some("mode-notice"),
            crate::controller::ToastTone::Info,
            format!("已开始自适应水平测评（共 {count} 题）"),
            format!("Adaptive Go exam started ({count} items)"),
            Some("原对局已自动暂存，完成或退出测评后恢复"),
            Some("Current game is safely saved and restored after the exam"),
            Some(5),
        );
    }

    pub(crate) fn exit_assessment_exam(&mut self, keep_report: bool) {
        if let Some((qid, _, _, _)) = self.assessment.pending_choice_query.take()
            && let Some(engine) = &self.engine
        {
            engine.terminate_query(&qid);
        }
        self.assessment.board_exam_active = false;
        self.assessment.current_item = None;
        self.assessment.cat = None;
        self.assessment.item_started_at = None;
        if let Some((saved_game, saved_mode)) = self.assessment.saved_game_snapshot.take() {
            self.game = saved_game;
            self.mode = saved_mode;
            self.bump_board();
            self.push_toast_bi(
                Some("mode-notice"),
                crate::controller::ToastTone::Success,
                "已退出水平测评，原对局已恢复",
                "Exited assessment exam; original game restored",
                None,
                None,
                Some(4),
            );
        }
        if keep_report && self.assessment.latest_report.is_some() {
            self.assessment.open_report_requested = true;
        }
    }

    fn load_dojo_into_exam_board(&mut self, prob: &DojoProblem) -> (kata_core::GameTree, BoardState) {
        let mut game = Game::new(prob.board_size, prob.komi, Ruleset::Chinese, 0);
        game.region_of_interest = prob.roi.and_then(|(x1, x2, y1, y2)| {
            kata_core::RegionOfInterest::normalized(x1, x2, y1, y2, prob.board_size)
        });
        let root = game.tree.root;
        game.tree.node_mut(root).placements = prob.setup_stones.clone();
        game.tree.node_mut(root).set_property(
            "PL",
            if prob.first_player == Color::Black { "B" } else { "W" },
        );
        let _ = game.board.rebuild_from_path(&game.tree, root);
        let board = game.board.clone();
        game.current = root;
        self.game = game;
        self.mode = AppMode::Analyze;
        let tree = parse_sgf(&prob.solution_tree_sgf)
            .unwrap_or_else(|_| kata_core::GameTree::new(prob.board_size, prob.komi, Ruleset::Chinese));
        self.bump_board();
        (tree, board)
    }

    fn load_choice_into_exam_board(&mut self, q: &ChoiceQuestion) -> BoardState {
        let tree = parse_sgf(&q.sgf)
            .unwrap_or_else(|_| kata_core::GameTree::new(BoardSize::square(19), 7.5, Ruleset::Chinese));
        let mut leaf = tree.root;
        while let Some(&next) = tree.node(leaf).children.first() {
            leaf = next;
        }
        let mut game = Game::new(tree.board_size, tree.komi, Ruleset::Chinese, 0);
        game.tree = tree;
        game.current = leaf;
        let _ = game.board.rebuild_from_path(&game.tree, leaf);
        let board = game.board.clone();
        self.game = game;
        self.mode = AppMode::Analyze;
        self.bump_board();
        board
    }

    fn pick_next_dojo_problem(&mut self, target_kyu: f64) -> Option<(Option<u64>, f64, DojoProblem)> {
        const TOPICS: [DojoTopic; 3] = [
            DojoTopic::LifeDeath,
            DojoTopic::Tesuji,
            DojoTopic::Endgame,
        ];
        let want_topic = TOPICS[self.assessment.dojo_topic_cursor % TOPICS.len()];
        self.assessment.dojo_topic_cursor = self.assessment.dojo_topic_cursor.wrapping_add(1);

        if let Ok(db) = self.records_db() {
            if let Ok(hits) = db.sample_calibrated_dojo_problems(
                target_kyu,
                Some(want_topic),
                &self.assessment.dojo_used_db_ids,
                1,
            ) && let Some((did, kyu, stored)) = hits.into_iter().next()
            {
                self.assessment.dojo_used_db_ids.insert(did);
                return Some((Some(did), kyu, stored.problem));
            }
            if let Ok(hits) = db.sample_calibrated_dojo_problems(
                target_kyu,
                None,
                &self.assessment.dojo_used_db_ids,
                1,
            ) && let Some((did, kyu, stored)) = hits.into_iter().next()
            {
                self.assessment.dojo_used_db_ids.insert(did);
                return Some((Some(did), kyu, stored.problem));
            }
        }

        // Offline built-in fallback.
        let mut pool = builtin_starter_problems();
        pool.extend(builtin_extended_dojo_problems());
        pool.retain(|p| {
            !p.solution_tree_sgf.trim().is_empty()
                && !self.assessment.dojo_used_builtin_ids.contains(&p.id)
        });
        if pool.is_empty() {
            return None;
        }
        pool.sort_by(|a, b| {
            let ka = parse_rank_label_to_kyu(&a.rank_label).unwrap_or(10.0);
            let kb = parse_rank_label_to_kyu(&b.rank_label).unwrap_or(10.0);
            (ka - target_kyu)
                .abs()
                .total_cmp(&(kb - target_kyu).abs())
        });
        let chosen = pool.remove(0);
        let kyu = parse_rank_label_to_kyu(&chosen.rank_label).unwrap_or(target_kyu);
        self.assessment.dojo_used_builtin_ids.insert(chosen.id.clone());
        Some((None, kyu, chosen))
    }

    fn pick_next_choice_question(&self, target_kyu: f64) -> Option<ChoiceQuestion> {
        let used = self.assessment.cat.as_ref()?.used_ids.clone();
        let mut qs: Vec<ChoiceQuestion> = builtin_choice_questions()
            .into_iter()
            .filter(|q| !used.contains(&q.id))
            .collect();
        if qs.is_empty() {
            return None;
        }
        qs.sort_by(|a, b| {
            (a.difficulty_kyu - target_kyu)
                .abs()
                .total_cmp(&(b.difficulty_kyu - target_kyu).abs())
        });
        qs.into_iter().next()
    }

    fn load_next_assessment_item(&mut self) {
        let Some((target_kyu, want_choice)) = self
            .assessment
            .cat
            .as_ref()
            .filter(|c| !c.is_complete())
            .map(|c| (c.next_target_kyu(), c.next_is_choice()))
        else {
            self.finish_adaptive_assessment();
            return;
        };
        if want_choice && let Some(q) = self.pick_next_choice_question(target_kyu) {
            let board = self.load_choice_into_exam_board(&q);
            self.assessment.current_item = Some(AssessmentBoardItem::Choice {
                question: q,
                board,
                answered: false,
                last_coord: None,
                point_loss: None,
                feedback: String::new(),
                waiting_engine: false,
            });
            self.assessment.item_started_at = Some(Instant::now());
            return;
        }
        if let Some((dojo_id, kyu, prob)) = self.pick_next_dojo_problem(target_kyu) {
            let (tree, board) = self.load_dojo_into_exam_board(&prob);
            let cur_node = tree.root;
            self.assessment.current_item = Some(AssessmentBoardItem::Dojo {
                dojo_id,
                problem: prob,
                kyu,
                tree,
                cur_node,
                board,
                tries: 0,
                solved: false,
                failed: false,
                feedback: String::new(),
            });
            self.assessment.item_started_at = Some(Instant::now());
            return;
        }
        // If no dojo items remain, fall back to a choice question before finalizing.
        if let Some(q) = self.pick_next_choice_question(target_kyu) {
            let board = self.load_choice_into_exam_board(&q);
            self.assessment.current_item = Some(AssessmentBoardItem::Choice {
                question: q,
                board,
                answered: false,
                last_coord: None,
                point_loss: None,
                feedback: String::new(),
                waiting_engine: false,
            });
            self.assessment.item_started_at = Some(Instant::now());
        } else {
            self.finish_adaptive_assessment();
        }
    }

    pub(crate) fn submit_assessment_move(&mut self, coord: Coord) {
        if !self.assessment.board_exam_active {
            return;
        }
        let elapsed = self
            .assessment
            .item_started_at
            .map(|t| t.elapsed().as_secs_f32())
            .unwrap_or(0.0);

        let mut record_res: Option<AssessmentItemResult> = None;
        let lang = self.config.general.parsed_lang();
        let mut wrong_to_push: Option<DojoProblem> = None;
        let mut query_choice_coord: Option<Coord> = None;

        match self.assessment.current_item.as_mut() {
            Some(AssessmentBoardItem::Dojo {
                problem,
                kyu,
                tree,
                cur_node,
                board,
                tries,
                solved,
                failed,
                feedback,
                ..
            }) => {
                if *solved || *failed {
                    return;
                }
                if coord.x >= problem.board_size.x
                    || coord.y >= problem.board_size.y
                    || board.at(coord).is_some()
                {
                    return;
                }
                match judge_from_solution_tree(tree, *cur_node, coord) {
                    Some((child, DojoVerdict::Solved { note_zh })) => {
                        let _ = self.game.play(Move::play(self.game.next_player(), coord.x, coord.y), false);
                        *cur_node = child;
                        *board = self.game.board.clone();
                        *solved = true;
                        let score = if *tries == 0 { 1.0 } else { 0.35 };
                        *feedback = crate::i18n::tr_bi(
                            lang,
                            &format!("正解！{note_zh}"),
                            &format!("Solved! {note_zh}"),
                        );
                        record_res = Some(AssessmentItemResult {
                            item_id: problem.id.clone(),
                            is_choice: false,
                            dimension: dojo_topic_to_dim(problem.topic),
                            difficulty_kyu: *kyu,
                            score,
                            point_loss: Some(if *tries == 0 { 0.0 } else { 2.5 }),
                            elapsed_secs: elapsed,
                        });
                    }
                    Some((child, DojoVerdict::Ko { note_zh, .. })) => {
                        let _ = self.game.play(Move::play(self.game.next_player(), coord.x, coord.y), false);
                        *cur_node = child;
                        *board = self.game.board.clone();
                        *solved = true;
                        let score = if *tries == 0 { 0.8 } else { 0.35 };
                        *feedback = crate::i18n::tr_bi(
                            lang,
                            &format!("劫争正解！{note_zh}"),
                            &format!("Ko solved! {note_zh}"),
                        );
                        record_res = Some(AssessmentItemResult {
                            item_id: problem.id.clone(),
                            is_choice: false,
                            dimension: dojo_topic_to_dim(problem.topic),
                            difficulty_kyu: *kyu,
                            score,
                            point_loss: Some(0.8),
                            elapsed_secs: elapsed,
                        });
                    }
                    Some((child, DojoVerdict::Continue { reply, note_zh })) => {
                        let _ = self.game.play(Move::play(self.game.next_player(), coord.x, coord.y), false);
                        *cur_node = child;
                        if let Some(rmv) = reply
                            && let Some(rc) = rmv.coords
                        {
                            let _ = self.game.play(Move::play(rmv.player, rc.x, rc.y), false);
                            if let Some(&rchild) = tree.node(child).children.first() {
                                *cur_node = rchild;
                            }
                        }
                        *board = self.game.board.clone();
                        *feedback = if note_zh.is_empty() {
                            crate::i18n::tr_ui(lang, "assess:fb_good_continue")
                        } else {
                            note_zh
                        };
                    }
                    Some((_, DojoVerdict::Failed { .. })) | None => {
                        *tries = tries.saturating_add(1);
                        if *tries >= 2 {
                            *failed = true;
                            *feedback = crate::i18n::tr_ui(lang, "assess:fb_wrong_recorded");
                            wrong_to_push = Some(problem.clone());
                            record_res = Some(AssessmentItemResult {
                                item_id: problem.id.clone(),
                                is_choice: false,
                                dimension: dojo_topic_to_dim(problem.topic),
                                difficulty_kyu: *kyu,
                                score: 0.0,
                                point_loss: Some(6.0),
                                elapsed_secs: elapsed,
                            });
                        } else {
                            *feedback = crate::i18n::tr_ui(lang, "assess:fb_try_again");
                        }
                    }
                }
            }
            Some(AssessmentBoardItem::Choice {
                question,
                board,
                answered,
                last_coord,
                point_loss,
                feedback,
                waiting_engine,
            }) => {
                if *answered || *waiting_engine {
                    return;
                }
                if coord.x >= self.game.tree.board_size.x
                    || coord.y >= self.game.tree.board_size.y
                    || board.at(coord).is_some()
                {
                    return;
                }
                *last_coord = Some(coord);
                if let Some(cand) = question.candidates.iter().find(|c| c.coord == coord) {
                    let score = score_choice_point_loss(cand.point_loss);
                    let best = question.candidates.first();
                    let best_gtp = best
                        .map(|b| crate::board_geometry::gtp_label(b.coord))
                        .unwrap_or_default();
                    let _ = self.game.play(
                        Move::play(question.to_play, coord.x, coord.y),
                        false,
                    );
                    *board = self.game.board.clone();
                    *answered = true;
                    *point_loss = Some(cand.point_loss);
                    *feedback = format!(
                        "{}\n{}\n{}",
                        kata_core::i18n::tr_format(
                            lang,
                            "assess:fb_choice_score",
                            &[
                                (
                                    "loss",
                                    kata_core::i18n::FmtArg::Text(format!("{:.1}", cand.point_loss)),
                                ),
                                (
                                    "score",
                                    kata_core::i18n::FmtArg::Text(format!("{:.0}", score * 100.0)),
                                ),
                                ("best", kata_core::i18n::FmtArg::Text(best_gtp)),
                            ],
                        ),
                        cand.note_zh,
                        question.explain_zh,
                    );
                    record_res = Some(AssessmentItemResult {
                        item_id: question.id.clone(),
                        is_choice: true,
                        dimension: question.dimension,
                        difficulty_kyu: question.difficulty_kyu,
                        score,
                        point_loss: Some(cand.point_loss),
                        elapsed_secs: elapsed,
                    });
                } else if self.engine.is_some() && self.engine_status == EngineStatus::Ready {
                    *waiting_engine = true;
                    *feedback = crate::i18n::tr_ui(lang, "assess:fb_evaluating");
                    query_choice_coord = Some(coord);
                } else {
                    // Offline distance fallback so Mode A never hangs without KataGo.
                    let best = question.candidates.first();
                    let dist = best
                        .map(|b| {
                            (i32::from(coord.x) - i32::from(b.coord.x)).abs()
                                + (i32::from(coord.y) - i32::from(b.coord.y)).abs()
                        })
                        .unwrap_or(9);
                    let est_loss = if dist <= 2 { 4.0 } else { 7.0 };
                    let score = score_choice_point_loss(est_loss);
                    let best_gtp = best
                        .map(|b| crate::board_geometry::gtp_label(b.coord))
                        .unwrap_or_default();
                    let _ = self.game.play(
                        Move::play(question.to_play, coord.x, coord.y),
                        false,
                    );
                    *board = self.game.board.clone();
                    *answered = true;
                    *point_loss = Some(est_loss);
                    *feedback = format!(
                        "{}\n{}",
                        kata_core::i18n::tr_format(
                            lang,
                            "assess:fb_offline_est",
                            &[
                                ("loss", kata_core::i18n::FmtArg::Text(format!("{est_loss:.1}"))),
                                ("best", kata_core::i18n::FmtArg::Text(best_gtp)),
                            ],
                        ),
                        question.explain_zh,
                    );
                    record_res = Some(AssessmentItemResult {
                        item_id: question.id.clone(),
                        is_choice: true,
                        dimension: question.dimension,
                        difficulty_kyu: question.difficulty_kyu,
                        score,
                        point_loss: Some(est_loss),
                        elapsed_secs: elapsed,
                    });
                }
            }
            None => {}
        }

        if let Some(p) = wrong_to_push {
            self.assessment.wrong_dojo_problems.push(p);
        }
        if let Some(res) = record_res
            && let Some(cat) = self.assessment.cat.as_mut()
        {
            cat.record_result(res);
        }
        if let Some(coord) = query_choice_coord
            && let Some(engine) = self.engine.clone()
        {
            let mut opts = QueryOptions::standard();
            opts.visits = Some(40);
            opts.analyze_fast = true;
            opts.priority = PRIORITY_GAME_ANALYSIS;
            match engine.request_analysis(&self.game.tree, self.game.current, opts, None) {
                Ok(qid) => {
                    self.assessment.pending_choice_query = Some((
                        qid,
                        self.assessment.exam_epoch,
                        self.engine_instance_epoch,
                        coord,
                    ));
                }
                Err(_) => {
                    // Graceful offline fallback on engine send failure.
                    let prefix = crate::i18n::tr_ui(lang, "assess:fb_engine_unavail");
                    self.finalize_choice_with_loss(coord, 5.5, elapsed, &prefix);
                }
            }
        }
        self.bump_board();
    }

    fn finalize_choice_with_loss(&mut self, coord: Coord, loss: f64, elapsed: f32, prefix: &str) {
        let lang = self.config.general.parsed_lang();
        let mut record_res = None;
        if let Some(AssessmentBoardItem::Choice {
            question,
            board,
            answered,
            point_loss,
            feedback,
            waiting_engine,
            ..
        }) = self.assessment.current_item.as_mut()
        {
            let score = score_choice_point_loss(loss);
            let best_gtp = question
                .candidates
                .first()
                .map(|b| crate::board_geometry::gtp_label(b.coord))
                .unwrap_or_default();
            let _ = self.game.play(Move::play(question.to_play, coord.x, coord.y), false);
            *board = self.game.board.clone();
            *answered = true;
            *waiting_engine = false;
            *point_loss = Some(loss);
            *feedback = format!(
                "{}\n{}",
                kata_core::i18n::tr_format(
                    lang,
                    "assess:fb_choice_prefixed",
                    &[
                        ("prefix", kata_core::i18n::FmtArg::Text(prefix.to_string())),
                        ("loss", kata_core::i18n::FmtArg::Text(format!("{loss:.1}"))),
                        (
                            "score",
                            kata_core::i18n::FmtArg::Text(format!("{:.0}", score * 100.0)),
                        ),
                        ("best", kata_core::i18n::FmtArg::Text(best_gtp)),
                    ],
                ),
                question.explain_zh,
            );
            record_res = Some(AssessmentItemResult {
                item_id: question.id.clone(),
                is_choice: true,
                dimension: question.dimension,
                difficulty_kyu: question.difficulty_kyu,
                score,
                point_loss: Some(loss),
                elapsed_secs: elapsed,
            });
        }
        if let Some(res) = record_res
            && let Some(cat) = self.assessment.cat.as_mut()
        {
            cat.record_result(res);
        }
        self.bump_board();
    }

    pub(crate) fn skip_assessment_item(&mut self) {
        if !self.assessment.board_exam_active {
            return;
        }
        if let Some((qid, _, _, _)) = self.assessment.pending_choice_query.take()
            && let Some(engine) = &self.engine
        {
            engine.terminate_query(&qid);
        }
        if let Some(item) = self.assessment.current_item.as_ref()
            && !item.is_finished()
        {
            let elapsed = self
                .assessment
                .item_started_at
                .map(|t| t.elapsed().as_secs_f32())
                .unwrap_or(0.0);
            let res = match item {
                AssessmentBoardItem::Dojo { problem, kyu, .. } => AssessmentItemResult {
                    item_id: problem.id.clone(),
                    is_choice: false,
                    dimension: dojo_topic_to_dim(problem.topic),
                    difficulty_kyu: *kyu,
                    score: 0.0,
                    point_loss: Some(6.0),
                    elapsed_secs: elapsed,
                },
                AssessmentBoardItem::Choice { question, .. } => AssessmentItemResult {
                    item_id: question.id.clone(),
                    is_choice: true,
                    dimension: question.dimension,
                    difficulty_kyu: question.difficulty_kyu,
                    score: 0.0,
                    point_loss: Some(6.0),
                    elapsed_secs: elapsed,
                },
            };
            if let Some(cat) = self.assessment.cat.as_mut() {
                cat.record_result(res);
            }
        }
        self.load_next_assessment_item();
    }

    pub(crate) fn next_assessment_item(&mut self) {
        if !self.assessment.board_exam_active {
            return;
        }
        self.load_next_assessment_item();
    }

    fn finish_adaptive_assessment(&mut self) {
        let Some(cat) = self.assessment.cat.take() else {
            self.exit_assessment_exam(false);
            return;
        };
        let rec = cat.finalize(now_ms());
        let zh = matches!(
            self.config.general.parsed_lang(),
            kata_core::Lang::ZhCn | kata_core::Lang::ZhTw
        );
        let offline_summary = offline_assessment_diagnosis(&rec, zh);
        let mut stored = rec;
        stored.coach_summary = Some(offline_summary.clone());
        self.assessment.coach_diag_text = offline_summary;
        self.assessment.latest_report = Some(stored.clone());
        self.rating.profile.record_assessment(stored);
        self.save_rating_profile();
        self.exit_assessment_exam(true);
        self.set_status_bi(
            "自适应测评完成，已生成水平报告",
            "Adaptive assessment complete; report generated",
        );
    }

    pub(crate) fn add_assessment_wrong_to_dojo(&mut self) {
        let wrongs = self.assessment.wrong_dojo_problems.clone();
        if wrongs.is_empty() {
            self.set_status_bi("本次测评没有需要加入的错题", "No wrong problems to import");
            return;
        }
        let mut added = 0usize;
        if let Ok(db) = self.records_db() {
            if let Ok(pid) = db.create_or_get_dojo_pack("测评错题本", false) {
                for p in &wrongs {
                    if let Ok(Some(_)) = db.ingest_dojo_problem(pid, p.clone(), false) {
                        added += 1;
                    }
                }
                let _ = db.persist();
            }
            if self.dojo.use_db_source {
                self.refresh_dojo_db();
            }
        } else {
            let lib = self.dojo_library();
            for mut p in wrongs {
                p.topic = DojoTopic::FromMistake;
                if lib.save(&p).is_ok() {
                    added += 1;
                }
            }
            self.refresh_dojo();
        }
        self.assessment.wrong_imported_to_dojo = true;
        self.set_status_bi(
            format!("已将 {added} 道测评错题加入「测评错题本」"),
            format!("Added {added} wrong problem(s) to Dojo"),
        );
    }

    pub(crate) fn sync_assessment_to_glicko(&mut self) {
        let Some(rec) = self.assessment.latest_report.clone() else {
            return;
        };
        self.rating.profile.apply_assessment_to_glicko(&rec);
        let rec_id = rec.id.clone();
        if let Some(r) = self.assessment.latest_report.as_mut() {
            r.synced_to_glicko = true;
        }
        if let Some(p) = self
            .rating
            .profile
            .assessments
            .iter_mut()
            .find(|a| a.id == rec_id)
        {
            p.synced_to_glicko = true;
        }
        self.save_rating_profile();
        let rank_zh = format_go_rank_zh(self.rating.profile.glicko.rating);
        self.set_status_bi(
            format!(
                "已同步测评结果到棋力档案（当前 {} · {:.0} ± {:.0}）",
                rank_zh, self.rating.profile.glicko.rating, self.rating.profile.glicko.rd
            ),
            "Synced assessment result into Glicko-2 profile",
        );
    }

    // ------------------------------------------------------------------
    // Mode B: Batch Real-Game L2 Checkup
    // ------------------------------------------------------------------

    pub(crate) fn toggle_assessment_checkup_game(&mut self, game_id: u64) {
        if let Some(pos) = self
            .assessment
            .selected_checkup_ids
            .iter()
            .position(|&id| id == game_id)
        {
            self.assessment.selected_checkup_ids.remove(pos);
        } else if self.assessment.selected_checkup_ids.len() < 10 {
            self.assessment.selected_checkup_ids.push(game_id);
        }
    }

    pub(crate) fn start_batch_game_checkup(
        &mut self,
        game_ids: Vec<u64>,
        player_name_hint: String,
        visits: u32,
    ) {
        if self.is_ogs_analysis_blocked() {
            self.set_status(self.ogs_lock_message());
            return;
        }
        let ids: Vec<u64> = game_ids.into_iter().take(10).collect();
        if ids.is_empty() {
            self.set_status_bi("请至少选择 1 局对局进行体检", "Select at least 1 game for checkup");
            return;
        }
        let Ok(db) = self.records_db() else {
            self.set_status_bi("无法打开棋谱库", "Failed to open game database");
            return;
        };
        self.stop_db_l2_backfill();
        self.stop_assessment_scan();

        let hint = player_name_hint.trim().to_lowercase();
        let mut instant_samples = Vec::new();
        let mut queue = VecDeque::new();
        let ts = now_ms();

        for gid in ids {
            let Ok(Some(meta)) = db.get_game_meta(gid) else {
                continue;
            };
            let player_color = if !hint.is_empty() && meta.pw_raw.to_lowercase().contains(&hint) {
                Color::White
            } else {
                Color::Black
            };
            let opp_raw = if player_color == Color::Black {
                &meta.wr_raw
            } else {
                &meta.br_raw
            };
            let opp_kyu = parse_rank_label_to_kyu(opp_raw);
            let res_score = game_result_score_for(meta.result, player_color);

            if let Ok(Some(eval)) = db.get_game_ai_eval(gid)
                && let Some(sample) =
                    checkup_sample_from_eval(gid, player_color, opp_kyu, res_score, &eval, ts)
            {
                instant_samples.push(sample);
            } else {
                queue.push_back((gid, player_color, opp_kyu, res_score));
            }
        }

        if queue.is_empty() {
            if let Some(rec) = aggregate_batch_checkup(&instant_samples, ts) {
                self.finalize_assessment_report(rec, "已完成棋谱体检（复用已有 AI 分析）", "Checkup done (reused cached L2 evals)");
            } else {
                self.set_status_bi("所选对局没有可用的 AI 评定数据", "Selected games have no usable eval data");
            }
            return;
        }

        self.engine_missing_prompt_suppressed = false;
        if !self.ensure_engine() {
            if !instant_samples.is_empty()
                && let Some(rec) = aggregate_batch_checkup(&instant_samples, ts)
            {
                self.finalize_assessment_report(
                    rec,
                    "引擎未启动，已基于缓存分析生成体检报告",
                    "Engine stopped; generated report from cached evals",
                );
            } else {
                self.set_status_bi(
                    "引擎未启动，无法扫描未分析棋谱",
                    "Engine stopped; cannot scan unanalyzed games",
                );
            }
            return;
        }

        let total = instant_samples.len() + queue.len();
        let next_epoch = self.assessment.scan.epoch.wrapping_add(1);
        self.assessment.scan = AssessmentScanState {
            active: true,
            epoch: next_epoch,
            engine_epoch: self.engine_instance_epoch,
            visits: visits.clamp(15, 200),
            total_games: total,
            completed_games: instant_samples.len(),
            failed_games: 0,
            queue,
            samples: instant_samples,
            current_job: None,
            pending_queries: HashMap::new(),
            dead_queries: HashSet::new(),
            last_progress_at: Some(Instant::now()),
            last_error: None,
        };
        self.set_status_bi(
            format!("开始实战棋谱体检：共 {total} 局"),
            format!("Started batch game checkup: {total} games"),
        );
        self.pump_assessment_scan();
    }

    pub(crate) fn stop_assessment_scan(&mut self) {
        if !self.assessment.scan.active && self.assessment.scan.pending_queries.is_empty() {
            return;
        }
        let stale: Vec<QueryId> = self.assessment.scan.pending_queries.keys().cloned().collect();
        if let Some(engine) = &self.engine {
            for qid in &stale {
                engine.terminate_query(qid);
            }
        }
        self.assessment.scan.pending_queries.clear();
        for qid in stale {
            self.assessment.scan.dead_queries.insert(qid);
        }
        self.assessment.scan.active = false;
        self.assessment.scan.epoch = self.assessment.scan.epoch.wrapping_add(1);
        self.assessment.scan.queue.clear();
        self.assessment.scan.current_job = None;
        self.assessment.scan.last_progress_at = None;
    }

    fn fail_current_scan_job(&mut self, msg: Option<String>) {
        if let Some(m) = msg {
            self.assessment.scan.last_error = Some(m);
        }
        let stale: Vec<QueryId> = self.assessment.scan.pending_queries.keys().cloned().collect();
        if let Some(engine) = &self.engine {
            for qid in &stale {
                engine.terminate_query(qid);
            }
        }
        self.assessment.scan.pending_queries.clear();
        for qid in stale {
            self.assessment.scan.dead_queries.insert(qid);
        }
        self.assessment.scan.failed_games += 1;
        self.assessment.scan.current_job = None;
        self.assessment.scan.last_progress_at = Some(Instant::now());
    }

    pub(crate) fn pump_assessment_scan(&mut self) {
        if !self.assessment.scan.active || self.is_ogs_analysis_blocked() {
            return;
        }
        let Some(engine) = self.engine.clone() else {
            self.stop_assessment_scan();
            return;
        };
        let Ok(db) = self.records_db() else {
            self.stop_assessment_scan();
            return;
        };

        loop {
            if !self.assessment.scan.active {
                return;
            }
            if self.assessment.scan.current_job.is_none() {
                let Some((gid, player_color, opp_kyu, res_score)) =
                    self.assessment.scan.queue.pop_front()
                else {
                    if self.assessment.scan.pending_queries.is_empty() {
                        let samples = std::mem::take(&mut self.assessment.scan.samples);
                        self.assessment.scan.active = false;
                        self.assessment.scan.last_progress_at = None;
                        if let Some(rec) = aggregate_batch_checkup(&samples, now_ms()) {
                            self.finalize_assessment_report(
                                rec,
                                "实战棋谱体检完成，已生成报告",
                                "Batch game checkup complete",
                            );
                        } else {
                            self.set_status_bi(
                                "棋谱体检未能采集到有效样本",
                                "Checkup finished with no usable samples",
                            );
                        }
                    }
                    return;
                };
                let loaded = db.get_game_meta(gid).ok().flatten().and_then(|meta| {
                    let ed_id = meta.default_edition_id;
                    let ed = db.get_game_edition(gid, ed_id).ok().flatten()?;
                    let sgf = String::from_utf8_lossy(&ed.utf8_sgf);
                    let tree = parse_sgf(&sgf).ok()?;
                    let mainline = collect_mainline_nodes(&tree);
                    (mainline.len() >= 2).then_some((ed_id, tree, mainline))
                });
                match loaded {
                    Some((ed_id, tree, mainline)) => {
                        self.assessment.scan.current_job = Some(CheckupCurrentJob {
                            game_id: gid,
                            edition_id: ed_id,
                            player_color,
                            opponent_kyu: opp_kyu,
                            result_score: res_score,
                            tree,
                            mainline,
                            next_node_idx: 0,
                        });
                    }
                    None => {
                        self.assessment.scan.failed_games += 1;
                        continue;
                    }
                }
            }

            while self.assessment.scan.pending_queries.len() < MAX_IN_FLIGHT {
                let Some(job) = self.assessment.scan.current_job.as_mut() else {
                    break;
                };
                if job.next_node_idx >= job.mainline.len() {
                    break;
                }
                let idx = job.next_node_idx;
                let nid = job.mainline[idx];
                let gid = job.game_id;
                let mut opts = QueryOptions::standard();
                opts.priority = PRIORITY_GAME_ANALYSIS - 110;
                opts.visits = Some(self.assessment.scan.visits);
                opts.analyze_fast = true;
                opts.time_limit = false;
                match engine.request_analysis(&job.tree, nid, opts, None) {
                    Ok(qid) => {
                        self.assessment.scan.pending_queries.insert(
                            qid,
                            (
                                self.assessment.scan.epoch,
                                self.assessment.scan.engine_epoch,
                                gid,
                                nid,
                            ),
                        );
                        job.next_node_idx = idx + 1;
                        self.assessment.scan.last_progress_at = Some(Instant::now());
                    }
                    Err(e) => {
                        self.fail_current_scan_job(Some(e.to_string()));
                        break;
                    }
                }
            }

            let done_job = self
                .assessment
                .scan
                .current_job
                .as_ref()
                .is_some_and(|j| j.next_node_idx >= j.mainline.len())
                && self.assessment.scan.pending_queries.is_empty();
            if done_job && let Some(job) = self.assessment.scan.current_job.take() {
                let cfg = L2EvalConfig::default();
                if let Some((eval, b_patch, w_patch)) =
                    kata_db::extract_l2_from_analyzed_tree(&job.tree, job.edition_id, &cfg)
                {
                    let _ = db.put_game_ai_eval_and_backfill(job.game_id, &eval, b_patch, w_patch);
                    if let Some(sample) = checkup_sample_from_eval(
                        job.game_id,
                        job.player_color,
                        job.opponent_kyu,
                        job.result_score,
                        &eval,
                        now_ms(),
                    ) {
                        self.assessment.scan.samples.push(sample);
                        self.assessment.scan.completed_games += 1;
                    } else {
                        self.assessment.scan.failed_games += 1;
                    }
                } else {
                    self.assessment.scan.failed_games += 1;
                }
                self.assessment.scan.last_progress_at = Some(Instant::now());
                continue;
            }
            return;
        }
    }

    pub(crate) fn on_assessment_analysis_result(
        &mut self,
        qid: &QueryId,
        resp: &kata_core::AnalysisResponse,
        partial: bool,
    ) -> bool {
        // Intercept Mode A choice query first.
        if let Some((ref pq, epoch, eng_epoch, coord)) = self.assessment.pending_choice_query
            && pq == qid
        {
            if partial {
                return true;
            }
            self.assessment.pending_choice_query = None;
            if epoch != self.assessment.exam_epoch || eng_epoch != self.engine_instance_epoch {
                return true;
            }
            let elapsed = self
                .assessment
                .item_started_at
                .map(|t| t.elapsed().as_secs_f32())
                .unwrap_or(0.0);
            let played_gtp = crate::board_geometry::gtp_label(coord);
            let best_score = resp
                .move_infos
                .first()
                .map(|m| m.score_lead)
                .or_else(|| resp.root_info.as_ref().map(|r| r.score_lead))
                .unwrap_or(0.0);
            let loss = resp
                .move_infos
                .iter()
                .find(|m| m.move_gtp.eq_ignore_ascii_case(&played_gtp))
                .map(|m| (best_score - m.score_lead).abs())
                .unwrap_or(5.5);
            self.finalize_choice_with_loss(coord, loss, elapsed, "KataGo 实时评定");
            return true;
        }

        if self.assessment.scan.dead_queries.remove(qid) {
            return true;
        }
        let Some(&(epoch, eng_epoch, gid, nid)) = self.assessment.scan.pending_queries.get(qid)
        else {
            return false;
        };
        if epoch != self.assessment.scan.epoch || eng_epoch != self.engine_instance_epoch {
            self.assessment.scan.pending_queries.remove(qid);
            return true;
        }
        if partial {
            return true;
        }
        self.assessment.scan.pending_queries.remove(qid);
        if let Some(job) = self.assessment.scan.current_job.as_mut()
            && job.game_id == gid
            && nid.0 < job.tree.nodes.len()
        {
            job.tree
                .set_analysis(nid, resp, None, false, None, false);
        }
        self.assessment.scan.last_progress_at = Some(Instant::now());
        self.pump_assessment_scan();
        true
    }

    pub(crate) fn on_assessment_query_error(&mut self, qid: &QueryId, msg: &str) -> bool {
        if let Some((ref pq, _, _, coord)) = self.assessment.pending_choice_query
            && pq == qid
        {
            self.assessment.pending_choice_query = None;
            let elapsed = self
                .assessment
                .item_started_at
                .map(|t| t.elapsed().as_secs_f32())
                .unwrap_or(0.0);
            self.finalize_choice_with_loss(coord, 5.5, elapsed, "引擎报错，按离线估值计分");
            return true;
        }
        if self.assessment.scan.pending_queries.remove(qid).is_some() {
            self.fail_current_scan_job(Some(msg.to_string()));
            self.pump_assessment_scan();
            return true;
        }
        false
    }

    pub(crate) fn on_assessment_queue_count(&mut self, engine_remaining: usize) {
        if engine_remaining == 0
            && self.assessment.scan.active
            && !self.assessment.scan.pending_queries.is_empty()
        {
            self.fail_current_scan_job(Some("engine queue cleared during checkup scan".into()));
            self.pump_assessment_scan();
        }
    }

    pub fn poll_assessment_watchdog(&mut self) {
        const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
        if !self.assessment.scan.active || self.assessment.scan.pending_queries.is_empty() {
            return;
        }
        if self
            .assessment
            .scan
            .last_progress_at
            .is_some_and(|t| t.elapsed() >= TIMEOUT)
        {
            self.fail_current_scan_job(Some("checkup scan query timed out".into()));
            self.pump_assessment_scan();
        }
    }

    // ------------------------------------------------------------------
    // Mode C: Dynamic Ladder Placement Match
    // ------------------------------------------------------------------

    pub(crate) fn start_placement_match(
        &mut self,
        start_kyu: f64,
        board_size: u8,
        total_games: u8,
    ) {
        if self.is_ogs_analysis_blocked() {
            self.set_status(self.ogs_lock_message());
            return;
        }
        if !self.assessment.placement_active {
            self.exit_all_isolated_modes();
            self.assessment.saved_game_snapshot = Some((self.game.clone(), self.mode));
        }
        let session = PlacementSession::new(start_kyu, board_size, total_games);
        self.assessment.placement = Some(session);
        self.assessment.placement_active = true;
        self.launch_placement_round();
    }

    fn launch_placement_round(&mut self) {
        let Some(s) = self.assessment.placement.as_ref() else {
            return;
        };
        let bs = s.board_size;
        let round = s.current_round + 1;
        let total = s.total_games;
        let ai_kyu = s.current_ai_kyu;
        let human_color = s.human_color_for_round();
        let ai_color = human_color.opponent();

        let mut game = Game::new(BoardSize::square(bs), 7.5, Ruleset::Chinese, 0);
        apply_player_info(&mut game, human_color, PlayerType::Human, "game:normal");
        apply_player_info(&mut game, ai_color, PlayerType::Ai, "ai:p:rank");
        game.player_info_mut(human_color).name = self.config.rating.player_name.clone();
        let ai_label = format_go_rank_zh(kyu_to_glicko_rating(ai_kyu));
        game.player_info_mut(ai_color).name = format!("定级 AI ({ai_label})");
        let pb_name = game.player_info(Color::Black).name.clone();
        let pw_name = game.player_info(Color::White).name.clone();
        let root = game.tree.root;
        game.tree.node_mut(root).set_property("PB", pb_name);
        game.tree.node_mut(root).set_property("PW", pw_name);
        self.start_game(game, None, AppMode::Play);
        self.rating.campaign_ai_kyu_override = Some(ai_kyu);
        self.set_status_bi(
            format!("阶梯定级赛 第 {round}/{total} 盘 · 对手 {ai_label}"),
            format!("Placement match {round}/{total} vs {ai_label}"),
        );
    }

    pub(crate) fn finish_placement_round(&mut self, human_score_opt: Option<f64>) {
        if !self.assessment.placement_active {
            return;
        }
        let Some(human_color) = self
            .assessment
            .placement
            .as_ref()
            .map(|s| s.human_color_for_round())
        else {
            return;
        };
        let score = human_score_opt
            .or_else(|| {
                let r = self.game.end_result()?;
                game_result_score_for(GameResultCode::parse_sgf(&r), human_color)
            })
            .unwrap_or(0.5);
        // Extract optional in-game ACPL & 5-axis radar if analyzed nodes exist.
        let report =
            generate_game_report(&self.game, &self.config.trainer.eval_thresholds, None);
        let side = if human_color == Color::Black {
            &report.black
        } else {
            &report.white
        };
        let (acpl, radar) = if side.num_moves >= 5 && side.mean_point_loss.is_finite() {
            let avg_loss = side.mean_point_loss.max(0.0);
            let anns = kata_ai::annotate_game(&self.game.tree, &kata_ai::AnnotationThresholds::default());
            let r = compute_skill_radar(&report, human_color, &anns);
            (
                Some(avg_loss),
                Some(SkillRadarPoint {
                    timestamp_ms: now_ms(),
                    opening: r.opening,
                    fighting: r.fighting,
                    whole_board: r.whole_board,
                    endgame: r.endgame,
                    stability: r.stability,
                    estimated_rank_label: r.estimated_rank_label,
                }),
            )
        } else {
            (None, None)
        };

        let completed = if let Some(s) = self.assessment.placement.as_mut() {
            s.record_round(score, acpl, radar);
            s.completed
        } else {
            true
        };

        if completed {
            self.rating.campaign_ai_kyu_override = None;
            self.assessment.placement_active = false;
            self.assessment.saved_game_snapshot = None;
            if let Some(session) = self.assessment.placement.take() {
                let rec = session.finalize(now_ms());
                self.finalize_assessment_report(
                    rec,
                    "阶梯定级赛完成，已生成综合水平报告",
                    "Placement match complete; report generated",
                );
            }
        } else {
            self.launch_placement_round();
        }
    }

    pub(crate) fn cancel_placement_match(&mut self) {
        self.rating.campaign_ai_kyu_override = None;
        self.assessment.placement_active = false;
        self.assessment.placement = None;
        let restored = if let Some((saved_game, saved_mode)) =
            self.assessment.saved_game_snapshot.take()
        {
            self.game = saved_game;
            self.mode = saved_mode;
            self.bump_board();
            true
        } else {
            false
        };
        self.set_status_bi("已结束阶梯定级赛", "Placement match ended");
        if restored {
            self.push_toast_bi(
                Some("mode-notice"),
                crate::controller::ToastTone::Success,
                "已结束阶梯定级赛，原对局已恢复",
                "Placement match ended; original game restored",
                None,
                None,
                Some(4),
            );
        } else {
            self.push_toast_bi(
                Some("mode-notice"),
                crate::controller::ToastTone::Info,
                "已结束阶梯定级赛",
                "Placement match ended",
                None,
                None,
                Some(4),
            );
        }
    }

    fn finalize_assessment_report(&mut self, mut rec: AssessmentRecord, zh: &str, en: &str) {
        let is_zh = matches!(
            self.config.general.parsed_lang(),
            kata_core::Lang::ZhCn | kata_core::Lang::ZhTw
        );
        let offline_summary = offline_assessment_diagnosis(&rec, is_zh);
        rec.coach_summary = Some(offline_summary.clone());
        self.assessment.coach_diag_text = offline_summary;
        self.assessment.latest_report = Some(rec.clone());
        self.assessment.open_report_requested = true;
        self.rating.profile.record_assessment(rec);
        self.save_rating_profile();
        self.set_status_bi(zh, en);
    }

    pub(crate) fn select_assessment_report(&mut self, id: &str) {
        if let Some(rec) = self
            .rating
            .profile
            .assessments
            .iter()
            .find(|a| a.id == id)
            .cloned()
        {
            let is_zh = matches!(
                self.config.general.parsed_lang(),
                kata_core::Lang::ZhCn | kata_core::Lang::ZhTw
            );
            self.assessment.coach_diag_text = rec
                .coach_summary
                .clone()
                .unwrap_or_else(|| offline_assessment_diagnosis(&rec, is_zh));
            self.assessment.latest_report = Some(rec);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::UserAction;
    use std::sync::{Arc, Mutex};

    #[test]
    fn mode_a_exam_scoring_wrong_to_dojo_sync_and_restore() {
        let mut ctrl = AppController::new(kata_core::Config::default());
        let orig_note = "original-game-marker".to_string();
        ctrl.game.tree.node_mut(ctrl.game.tree.root).note = orig_note.clone();

        ctrl.dispatch(UserAction::StartAdaptiveAssessment {
            start_kyu: 10.0,
            question_count: 6,
        });
        assert!(ctrl.assessment.board_exam_active);
        assert!(ctrl.assessment.current_item.is_some());

        // Freeze clock during board exam.
        assert!(!ctrl.is_play_clock_running());

        // Walk all 6 items (submitting valid moves / skips).
        for _ in 0..6 {
            if let Some(AssessmentBoardItem::Choice { question, .. }) =
                ctrl.assessment.current_item.clone()
            {
                let best = question.candidates[0].coord;
                ctrl.dispatch(UserAction::SubmitAssessmentMove(best));
                assert!(ctrl.assessment.current_item.as_ref().unwrap().is_finished());
                ctrl.dispatch(UserAction::NextAssessmentItem);
            } else {
                // Wrong / skip records wrong item flow cleanly.
                ctrl.dispatch(UserAction::SkipAssessmentItem);
            }
        }
        assert!(!ctrl.assessment.board_exam_active);
        assert!(ctrl.assessment.open_report_requested);
        let rep = ctrl.assessment.latest_report.clone().expect("report created");
        assert_eq!(rep.sample_count, 6);
        assert_eq!(ctrl.rating.profile.assessments.len(), 1);
        // Original board was restored cleanly.
        assert_eq!(ctrl.game.tree.node(ctrl.game.tree.root).note, orig_note);

        // Syncing updates Glicko-2 rating directly (<3 games played).
        ctrl.dispatch(UserAction::SyncAssessmentToGlicko);
        assert!(ctrl.assessment.latest_report.as_ref().unwrap().synced_to_glicko);
        assert!((ctrl.rating.profile.glicko.rating - rep.rating).abs() < 1e-6);

        // Offline coach diagnosis works with backend disabled.
        ctrl.dispatch(UserAction::RequestAssessmentCoachDiagnosis);
        assert!(!ctrl.assessment.coach_diag_text.is_empty());
    }

    #[test]
    fn mode_b_batch_checkup_with_mock_engine() {
        let dir = std::env::temp_dir().join(format!("lanke-assess-mb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.records.dir_override = Some(dir.clone());
        let db = ctrl.records_db().unwrap();
        let sgf = "(;GM[1]FF[4]SZ[19]PB[Me]PW[Opp]WR[3d]RE[B+R];B[pd];W[dd];B[pp];W[dp];B[fc];W[cf])";
        let t = parse_sgf(sgf).unwrap();
        let kata_db::IngestOutcome::Inserted(gid) = db
            .ingest_game(
                kata_db::PreparedGame::from_tree(
                    &t,
                    sgf.as_bytes(),
                    sgf.into(),
                    kata_db::GameSource::ImportFile,
                    "m1.sgf".into(),
                ),
                None,
            )
            .unwrap()
        else {
            panic!("expected insert");
        };

        let events = Arc::new(Mutex::new(Vec::new()));
        let mock = crate::controller::tests::TestEngine::new(
            Arc::new(move |ev| events.lock().unwrap().push(ev)),
            Arc::new(|_| None),
        );
        ctrl.engine = Some(mock);
        ctrl.engine_status = EngineStatus::Ready;
        ctrl.game.tree.node_mut(ctrl.game.tree.root).note = "untouched".into();

        ctrl.dispatch(UserAction::StartBatchGameCheckup {
            game_ids: vec![gid],
            player_name_hint: "Me".into(),
            visits: 20,
        });
        assert!(ctrl.assessment.scan.active);

        let mut answered = 0;
        while ctrl.assessment.scan.active && answered < 32 {
            let pending: Vec<_> = ctrl.assessment.scan.pending_queries.keys().cloned().collect();
            for qid in pending {
                let resp = kata_core::AnalysisResponse {
                    id: qid.0.clone(),
                    root_info: Some(kata_core::RootInfo {
                        current_player: "B".into(),
                        winrate: 0.54,
                        score_lead: 1.2,
                        score_stdev: 11.0,
                        visits: 20,
                        ..kata_core::RootInfo::default()
                    }),
                    move_infos: Vec::new(),
                    ..kata_core::AnalysisResponse::default()
                };
                assert!(ctrl.on_assessment_analysis_result(&qid, &resp, false));
                answered += 1;
            }
        }
        assert!(!ctrl.assessment.scan.active);
        let rep = ctrl.assessment.latest_report.as_ref().expect("checkup report");
        assert_eq!(rep.mode, kata_core::AssessmentMode::BatchGamesCheckup);
        assert_eq!(ctrl.game.tree.node(ctrl.game.tree.root).note, "untouched");
        assert!(ctrl.game.tree.node(ctrl.game.tree.root).analysis.root.is_none());

        drop(ctrl);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mode_c_placement_dynamic_rank_and_history() {
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.dispatch(UserAction::StartPlacementMatch {
            start_kyu: 6.0,
            board_size: 9,
            total_games: 2,
        });
        assert!(ctrl.assessment.placement_active);
        let kyu1 = ctrl.assessment.placement.as_ref().unwrap().current_ai_kyu;
        assert_eq!(ctrl.rating.campaign_ai_kyu_override, Some(kyu1));

        ctrl.dispatch(UserAction::FinishPlacementRound(Some(1.0)));
        assert!(ctrl.assessment.placement_active);
        let kyu2 = ctrl.assessment.placement.as_ref().unwrap().current_ai_kyu;
        assert!(kyu2 < kyu1, "winning must strengthen AI opponent");

        ctrl.dispatch(UserAction::FinishPlacementRound(Some(0.0)));
        assert!(!ctrl.assessment.placement_active);
        assert!(ctrl.rating.campaign_ai_kyu_override.is_none());
        let rep = ctrl.assessment.latest_report.as_ref().expect("placement report");
        assert_eq!(rep.mode, kata_core::AssessmentMode::PlacementMatch);
        assert_eq!(rep.sample_count, 2);
        assert_eq!(ctrl.rating.profile.assessments.len(), 1);
    }
}
