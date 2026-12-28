//! Coach (讲棋) controller state: offline geometric facts & verdict + optional
//! streaming LLM job dispatch (ZERO `cpui`).

use kata_ai::{
    BatchAskAction, BatchAskContext, COACH_PROMPT_VERSION, CoachEntry, CoachMoveFacts,
    CoachRecordFile, ExplainPromptContext, PickPromptContext, RestartReason, VerdictGrade,
    batch_ask_plan, best_point_note, build_explain_prompt, build_pick_prompt, clean_coach_text,
    clean_coach_text_live, coach_system_prompt, compute_move_facts, coord_ok, hand_verdict,
    pick_prefill, verdict_lead,
};
use kata_core::{CoachApiMode, CoachBackend, CoachConfig, Color, Move, NodeId, mainline_sig};
use kata_engine::{CoachRequest, redact_secrets};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::controller::AppController;

const BATCH_FLUSH_INTERVAL: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchAskModalKind {
    Review,
    Coach,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchAskDialogPrompt {
    NeedReviewFirst {
        missing_nodes: usize,
    },
    CoachResume {
        completed: usize,
        total: usize,
        restart_reason: Option<RestartReason>,
    },
}

#[derive(Debug, Clone)]
pub struct BatchCoachState {
    pub active: bool,
    pub game_gen: u64,
    pub mainline_nodes: Vec<NodeId>,
    pub next_idx: usize,
    pub completed: usize,
    pub total: usize,
    pub record_file: CoachRecordFile,
    pub since_last_flush: usize,
    pub current_grade: VerdictGrade,
}

/// One streaming chunk delivered from the background coach worker.
#[derive(Debug, Clone)]
pub struct CoachChunkUpdate {
    pub game_gen: u64,
    pub job_epoch: u64,
    pub node_id: NodeId,
    pub delta: String,
    pub done: bool,
    pub error: Option<String>,
    pub expected_coord: Option<String>,
    pub prefill: Option<String>,
}

/// Background streaming job handed from the headless controller to `KataApp`.
#[derive(Debug, Clone)]
pub struct PendingCoachJob {
    pub config: CoachConfig,
    pub request: CoachRequest,
    pub game_gen: u64,
    pub job_epoch: u64,
    pub node_id: NodeId,
    pub cancel: Arc<AtomicBool>,
    pub expected_coord: Option<String>,
    pub prefill: Option<String>,
}

#[derive(Debug, Default)]
pub struct CoachControllerState {
    pub running: bool,
    pub cancel: Option<Arc<AtomicBool>>,
    pub active_game_gen: u64,
    pub next_job_epoch: u64,
    pub active_job_epoch: u64,
    pub active_node: Option<NodeId>,
    pub title: String,
    pub facts: Option<CoachMoveFacts>,
    pub verdict: Option<VerdictGrade>,
    pub verdict_text: String,
    pub raw_stream: String,
    pub display_text: String,
    pub last_error: Option<String>,
    /// Per-node finalized explanations kept for the active game generation.
    pub saved_entries: BTreeMap<NodeId, String>,
    pub saved_game_gen: u64,
    /// Queued LLM streaming job consumed by `KataApp::poll_coach_jobs`.
    pub pending_job: Option<PendingCoachJob>,
    /// Full-game batch coach state & checkpoint sidecar accumulator.
    pub batch: Option<BatchCoachState>,
    pub ask_prompt: Option<BatchAskDialogPrompt>,
    pub open_ask_modal: Option<BatchAskModalKind>,
    pub waiting_for_review_before_batch: bool,
    /// One-shot probe/start request for OpenAI `/models` or local `llama-server`.
    pub probe_requested: Option<CoachConfig>,
    pub probe_running: bool,
    pub probe_status: Option<String>,
    pub discovered_models: Vec<String>,
    /// One-shot trigger for hardware/engine compatibility diagnostics.
    pub compat_requested: bool,
    pub compat_running: bool,
    pub compat_lines: Vec<String>,
    /// One-shot trigger for manual GitHub release check.
    pub update_requested: bool,
    pub update_running: bool,
    pub update_status: Option<String>,
}

impl AppController {
    /// Cancel only the currently running single-node stream (leaves `batch` intact).
    pub(crate) fn cancel_single_coach_stream(&mut self) {
        if let Some(cancel) = self.coach.cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.coach.running = false;
        self.coach.pending_job = None;
        self.coach.active_node = None;
    }

    /// Cancel any in-flight coach stream AND stop any running batch coach session.
    pub(crate) fn cancel_coach(&mut self) {
        self.cancel_single_coach_stream();
        self.coach.waiting_for_review_before_batch = false;
        self.coach.ask_prompt = None;
        self.coach.open_ask_modal = None;
        if let Some(mut batch) = self.coach.batch.take()
            && batch.since_last_flush > 0
        {
            self.write_coach_sidecar(&batch.record_file);
            batch.since_last_flush = 0;
        }
    }

    /// Explicitly stop full-game batch coaching, flushing partial `.coach.json`.
    pub(crate) fn stop_batch_coach(&mut self) {
        self.cancel_single_coach_stream();
        self.coach.waiting_for_review_before_batch = false;
        if let Some(mut batch) = self.coach.batch.take() {
            batch.active = false;
            if batch.since_last_flush > 0 {
                self.write_coach_sidecar(&batch.record_file);
                batch.since_last_flush = 0;
            }
            self.set_status(format!(
                "已停止全盘讲解（已完成 {}/{} 手，断点已保存）",
                batch.completed, batch.total
            ));
        }
    }

    pub(crate) fn collect_mainline_move_nodes(&self) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut cur = self.game.tree.root;
        // P2-4: match `kata_core::mainline_sig` (`children[0]`) even when teaching undo branches exist.
        while let Some(&next) = self.game.tree.node(cur).children.first() {
            out.push(next);
            cur = next;
        }
        out
    }

    fn read_active_coach_sidecar(&self) -> Option<CoachRecordFile> {
        let active = self.records.active_name.as_deref()?;
        let val = self.records_library().read_coach(active).ok().flatten()?;
        serde_json::from_value(val).ok()
    }

    fn write_coach_sidecar(&mut self, file: &CoachRecordFile) {
        let Some(active) = self.records.active_name.clone() else {
            return;
        };
        // P0-3: refuse to overwrite another record's sidecar if the tree no longer matches `file.sg`.
        if file.sg != mainline_sig(&self.game.tree) {
            return;
        }
        if let Ok(val) = serde_json::to_value(file)
            && let Err(e) = self.records_library().save_coach(&active, &val)
        {
            self.coach.last_error = Some(format!("保存 .coach.json 断点失败: {e}"));
        }
    }

    /// Entry point for full-game batch coaching: checks review presence &
    /// `.coach.json` fingerprint (`cv` + `sg`), opening dual Ask modals when needed.
    pub(crate) fn request_batch_coach(&mut self) {
        if self.is_ogs_analysis_blocked() {
            self.coach.ask_prompt = None;
            self.coach.open_ask_modal = None;
            self.coach.last_error = Some(crate::controller::OGS_LOCK_MESSAGE.into());
            self.set_status(crate::controller::OGS_LOCK_MESSAGE);
            return;
        }
        let mainline = self.collect_mainline_move_nodes();
        if mainline.is_empty() {
            self.set_status("当前棋谱尚无着法，无法全盘讲解");
            return;
        }
        let missing_nodes = mainline
            .iter()
            .filter(|&&nid| !self.game.tree.node(nid).analysis.exists())
            .count();
        let sig = mainline_sig(&self.game.tree);
        let coach_file = self.read_active_coach_sidecar();
        let completed_hint = coach_file
            .as_ref()
            .map_or(0, |f| f.entries.len().min(mainline.len()));
        let plan = batch_ask_plan(&BatchAskContext {
            review_present: missing_nodes == 0,
            coach_file,
            mainline_sig: sig,
            total_moves: mainline.len(),
        });
        match plan {
            BatchAskAction::NeedReviewFirst => {
                self.coach.ask_prompt = Some(BatchAskDialogPrompt::NeedReviewFirst {
                    missing_nodes,
                });
                self.coach.open_ask_modal = Some(BatchAskModalKind::Review);
            }
            BatchAskAction::Restart { reason, .. } => {
                self.coach.ask_prompt = Some(BatchAskDialogPrompt::CoachResume {
                    completed: completed_hint,
                    total: mainline.len(),
                    restart_reason: Some(reason),
                });
                self.coach.open_ask_modal = Some(BatchAskModalKind::Coach);
            }
            BatchAskAction::RunFrom { from } if from > 0 => {
                self.coach.ask_prompt = Some(BatchAskDialogPrompt::CoachResume {
                    completed: from,
                    total: mainline.len(),
                    restart_reason: None,
                });
                self.coach.open_ask_modal = Some(BatchAskModalKind::Coach);
            }
            BatchAskAction::RunFrom { .. } => {
                self.start_batch_coach(false);
            }
        }
    }

    /// Answer `DLG_BATCH_ASK_REVIEW`.
    pub(crate) fn confirm_batch_review_choice(&mut self, run_review_first: bool) {
        if self.is_ogs_analysis_blocked() {
            self.coach.ask_prompt = None;
            self.coach.open_ask_modal = None;
            self.coach.last_error = Some(crate::controller::OGS_LOCK_MESSAGE.into());
            self.set_status(crate::controller::OGS_LOCK_MESSAGE);
            return;
        }
        self.coach.ask_prompt = None;
        self.coach.open_ask_modal = None;
        if run_review_first {
            self.coach.waiting_for_review_before_batch = true;
            let visits = self.config.engine.fast_visits.max(50);
            self.reanalyze_game(visits, false, None);
            if self.queries_remaining == 0 {
                self.coach.waiting_for_review_before_batch = false;
                self.set_status("引擎未就绪，无法先执行整盘复盘");
            } else {
                self.set_status("正在先执行整盘复盘，完成后自动启动全盘讲解…");
            }
        } else {
            self.start_batch_coach(true);
        }
    }

    /// Start (or resume) sequential full-game batch coaching.
    pub(crate) fn start_batch_coach(&mut self, resume: bool) {
        if self.is_ogs_analysis_blocked() {
            self.coach.ask_prompt = None;
            self.coach.open_ask_modal = None;
            self.coach.last_error = Some(crate::controller::OGS_LOCK_MESSAGE.into());
            self.set_status(crate::controller::OGS_LOCK_MESSAGE);
            return;
        }
        self.cancel_single_coach_stream();
        self.coach.ask_prompt = None;
        self.coach.open_ask_modal = None;
        self.coach.waiting_for_review_before_batch = false;
        let mainline_nodes = self.collect_mainline_move_nodes();
        let total = mainline_nodes.len();
        if total == 0 {
            self.set_status("当前棋谱尚无着法，无法全盘讲解");
            return;
        }
        if self.coach.saved_game_gen != self.game.game_gen {
            self.coach.saved_entries.clear();
            self.coach.saved_game_gen = self.game.game_gen;
        }
        let sig = mainline_sig(&self.game.tree);
        let record_file = if resume
            && let Some(existing) = self.read_active_coach_sidecar()
            && existing.cv == COACH_PROMPT_VERSION
            && existing.sg == sig
        {
            existing
        } else {
            let fresh = CoachRecordFile::new(&sig);
            // P2-3: flush immediately on restart so stale sidecar cannot resurrect after crash.
            if !resume {
                self.write_coach_sidecar(&fresh);
            }
            fresh
        };
        let next_idx = (0..total)
            .find(|i| !record_file.entries.contains_key(i))
            .unwrap_or(total);
        let completed = (0..total)
            .filter(|i| record_file.entries.contains_key(i))
            .count();
        if next_idx >= total {
            self.coach.batch = Some(BatchCoachState {
                active: false,
                game_gen: self.game.game_gen,
                mainline_nodes,
                next_idx: total,
                completed: total,
                total,
                record_file,
                since_last_flush: 0,
                current_grade: VerdictGrade::Ok,
            });
            self.set_status(format!("全盘讲解已全部完成（{total}/{total} 手）"));
            return;
        }
        self.coach.batch = Some(BatchCoachState {
            active: true,
            game_gen: self.game.game_gen,
            mainline_nodes,
            next_idx,
            completed,
            total,
            record_file,
            since_last_flush: 0,
            current_grade: VerdictGrade::Ok,
        });
        self.drive_batch_coach_step();
    }

    fn build_node_offline_summary(&self, node_id: NodeId) -> (String, VerdictGrade, String) {
        let node = self.game.tree.node(node_id);
        let Some(mv) = node.primary_move() else {
            return ("根节点".into(), VerdictGrade::Ok, "根节点无讲解".into());
        };
        let Some(coord) = mv.coords else {
            return (
                format!("第 {} 手 · 停一手", node.depth),
                VerdictGrade::Ok,
                "本手为停一手（虚着），无局部接触事实。".into(),
            );
        };
        let board_size = self.game.tree.board_size;
        let mut board_before = kata_core::BoardState::new(board_size);
        if let Some(parent) = node.parent
            && board_before.rebuild_from_path(&self.game.tree, parent).is_err()
        {
            return (
                format!("第 {} 手", node.depth),
                VerdictGrade::Ok,
                "无法重建落子前棋盘".into(),
            );
        }
        let facts = compute_move_facts(&board_before, board_size, coord, mv.player);
        let points_lost = self.game.tree.points_lost(node_id);
        let winrate_drop = self.winrate_drop_at(node_id, mv.player);
        let has_eval = points_lost.is_some() || winrate_drop.is_some();
        let grade = if has_eval {
            hand_verdict(points_lost.unwrap_or(0.0), winrate_drop.unwrap_or(0.0))
        } else {
            VerdictGrade::Ok
        };
        let lead = verdict_lead(grade, node.depth);
        let text = format!(
            "[{}] {} · {} ({}) · {} · {}",
            grade.label_zh(),
            lead,
            facts.position_kind.label_zh(),
            facts.gtp,
            facts.touch_facts.describe_zh(),
            facts.corner_facts.describe_zh()
        );
        (format!("第 {} 手 · {}", node.depth, facts.gtp), grade, text)
    }

    fn drive_batch_coach_step(&mut self) {
        if self.config.coach.backend == CoachBackend::Disabled {
            loop {
                let (nid, idx, total) = match self.coach.batch.as_ref() {
                    Some(b) if b.active && b.next_idx < b.total => {
                        let nid = b.mainline_nodes[b.next_idx];
                        if b.game_gen != self.game.game_gen || nid.0 >= self.game.tree.nodes.len() {
                            break;
                        }
                        (nid, b.next_idx, b.total)
                    }
                    _ => break,
                };
                let (title, grade, summary) = self.build_node_offline_summary(nid);
                self.coach.saved_entries.insert(nid, summary.clone());
                self.coach.title = title;
                self.coach.verdict = Some(grade);
                self.coach.display_text = summary.clone();
                let mut flush_file: Option<CoachRecordFile> = None;
                let mut finished = false;
                let mut done_count = 0usize;
                if let Some(b) = self.coach.batch.as_mut() {
                    b.record_file.entries.insert(
                        idx,
                        CoachEntry {
                            text: summary,
                            grade,
                        },
                    );
                    b.completed = (0..b.total)
                        .filter(|i| b.record_file.entries.contains_key(i))
                        .count();
                    done_count = b.completed;
                    b.since_last_flush += 1;
                    let next = (idx + 1..b.total).find(|i| !b.record_file.entries.contains_key(i));
                    match next {
                        Some(n) => {
                            b.next_idx = n;
                            if b.since_last_flush >= BATCH_FLUSH_INTERVAL {
                                flush_file = Some(b.record_file.clone());
                                b.since_last_flush = 0;
                            }
                        }
                        None => {
                            b.next_idx = b.total;
                            b.active = false;
                            flush_file = Some(b.record_file.clone());
                            b.since_last_flush = 0;
                            finished = true;
                        }
                    }
                }
                if let Some(f) = flush_file {
                    self.write_coach_sidecar(&f);
                }
                if finished {
                    let msg = if self.records.active_name.is_some() {
                        format!(
                            "全盘离线讲解已完成（{done_count}/{total} 手，已写入 .coach.json）"
                        )
                    } else {
                        format!(
                            "全盘离线讲解已完成（{done_count}/{total} 手，未保存至棋谱库故未写 .coach.json）"
                        )
                    };
                    self.set_status(msg);
                    break;
                }
            }
            return;
        }

        // LLM backend enabled: dispatch next missing mainline node sequentially.
        loop {
            let Some((idx, nid)) = self
                .coach
                .batch
                .as_ref()
                .filter(|b| b.active)
                .and_then(|b| (b.next_idx < b.total).then_some((b.next_idx, b.mainline_nodes[b.next_idx])))
            else {
                let mut flush_file = None;
                let mut summary = None;
                if let Some(b) = self.coach.batch.as_mut() {
                    b.active = false;
                    if b.since_last_flush > 0 {
                        flush_file = Some(b.record_file.clone());
                        b.since_last_flush = 0;
                    }
                    summary = Some(format!("全盘讲解已完成（{}/{} 手）", b.completed, b.total));
                }
                if let Some(f) = flush_file {
                    self.write_coach_sidecar(&f);
                }
                if let Some(s) = summary {
                    self.set_status(s);
                }
                return;
            };
            // P1-1: abort safely if game_gen changed or tree shrank (e.g. exiting Draft).
            if self
                .coach
                .batch
                .as_ref()
                .is_some_and(|b| {
                    b.active
                        && (b.game_gen != self.game.game_gen
                            || b.next_idx >= b.total
                            || b.mainline_nodes[b.next_idx].0 >= self.game.tree.nodes.len())
                })
            {
                let mut flush_file = None;
                if let Some(b) = self.coach.batch.as_mut() {
                    b.active = false;
                    if b.since_last_flush > 0 {
                        flush_file = Some(b.record_file.clone());
                        b.since_last_flush = 0;
                    }
                }
                if let Some(f) = flush_file {
                    self.write_coach_sidecar(&f);
                }
                self.set_status("棋局已变更，全盘讲解已停止");
                return;
            }
            if self.game.tree.node(nid).primary_move().and_then(|m| m.coords).is_none() {
                let mut flush_file = None;
                if let Some(b) = self.coach.batch.as_mut() {
                    b.record_file.entries.insert(
                        idx,
                        CoachEntry {
                            text: "停一手（虚着）".into(),
                            grade: VerdictGrade::Ok,
                        },
                    );
                    b.completed = (0..b.total)
                        .filter(|i| b.record_file.entries.contains_key(i))
                        .count();
                    b.since_last_flush += 1;
                    b.next_idx = (idx + 1..b.total)
                        .find(|i| !b.record_file.entries.contains_key(i))
                        .unwrap_or(b.total);
                    if b.since_last_flush >= BATCH_FLUSH_INTERVAL {
                        flush_file = Some(b.record_file.clone());
                        b.since_last_flush = 0;
                    }
                }
                if let Some(f) = flush_file {
                    self.write_coach_sidecar(&f);
                }
                continue;
            }
            if let Some(grade) = self.explain_move_node(nid) {
                if let Some(b) = self.coach.batch.as_mut() {
                    b.current_grade = grade;
                }
                if let Some(b) = self.coach.batch.as_ref() {
                    self.set_status(format!(
                        "正在全盘讲解（{}/{} 手）…",
                        b.completed + 1,
                        b.total
                    ));
                }
                return;
            }
            // Move failed to build facts; record placeholder and continue.
            if let Some(b) = self.coach.batch.as_mut() {
                b.record_file.entries.insert(
                    idx,
                    CoachEntry {
                        text: "跳过（无法构建局部事实）".into(),
                        grade: VerdictGrade::Ok,
                    },
                );
                b.next_idx = idx + 1;
            }
        }
    }

    /// Compute verified geometric facts + verdict offline immediately, and
    /// queue a streaming LLM explanation when `config.coach.backend` is enabled.
    pub(crate) fn explain_current_move(&mut self) {
        self.cancel_coach();
        if self.is_ogs_analysis_blocked() {
            self.coach.last_error = Some(crate::controller::OGS_LOCK_MESSAGE.into());
            self.set_status(crate::controller::OGS_LOCK_MESSAGE);
            return;
        }
        let node_id = self.game.current;
        self.explain_move_node(node_id);
    }

    fn explain_move_node(&mut self, node_id: NodeId) -> Option<VerdictGrade> {
        self.cancel_single_coach_stream();
        if self.coach.saved_game_gen != self.game.game_gen {
            self.coach.saved_entries.clear();
            self.coach.saved_game_gen = self.game.game_gen;
        }
        let node = self.game.tree.node(node_id);
        let Some(mv) = node.primary_move() else {
            self.coach.title = "当前为根局面".into();
            self.coach.facts = None;
            self.coach.verdict = None;
            self.coach.verdict_text = "请先落子或推进至某一手再讲解。".into();
            self.coach.display_text.clear();
            self.coach.last_error = None;
            return None;
        };
        let Some(coord) = mv.coords else {
            self.coach.title = format!("第 {} 手 · 停一手", node.depth);
            self.coach.facts = None;
            self.coach.verdict = None;
            self.coach.verdict_text = "本手为停一手（虚着），无局部接触事实。".into();
            self.coach.display_text.clear();
            self.coach.last_error = None;
            return None;
        };
        // Build verified geometric facts from the board *before* this move
        // (matching touch_facts' `empty_corner` invariant).
        let board_size = self.game.tree.board_size;
        let mut board_before = kata_core::BoardState::new(board_size);
        if let Some(parent) = node.parent
            && let Err(e) = board_before.rebuild_from_path(&self.game.tree, parent)
        {
            self.coach.title = format!("第 {} 手", node.depth);
            self.coach.facts = None;
            self.coach.verdict = None;
            self.coach.verdict_text.clear();
            self.coach.display_text.clear();
            self.coach.last_error = Some(format!("重建落子前棋盘失败: {e}"));
            return None;
        }
        let facts = compute_move_facts(&board_before, board_size, coord, mv.player);
        let points_lost = self.game.tree.points_lost(node_id);
        let winrate_drop = self.winrate_drop_at(node_id, mv.player);
        let best_move = self.best_move_gtp_from_parent(node_id);
        let has_eval = points_lost.is_some() || winrate_drop.is_some();
        let grade = if has_eval {
            hand_verdict(points_lost.unwrap_or(0.0), winrate_drop.unwrap_or(0.0))
        } else {
            VerdictGrade::Ok
        };
        let lead = verdict_lead(grade, node.depth);
        let best_note = best_move
            .as_deref()
            .filter(|_| {
                matches!(
                    grade,
                    VerdictGrade::Inaccuracy | VerdictGrade::Mistake | VerdictGrade::Blunder
                )
            })
            .map(|b| format!(" {}", best_point_note(b, points_lost.unwrap_or(0.0))));
        let verdict_text = if has_eval {
            let pl_str = points_lost
                .map(|p| format!("（失目 {:.1}）", p.max(0.0)))
                .unwrap_or_default();
            format!(
                "[{}]{pl_str} {lead}{}",
                grade.label_zh(),
                best_note.unwrap_or_default()
            )
        } else {
            "当前手尚无引擎评估，以下为离线几何事实包（请先运行分析）。".into()
        };

        let ctx = ExplainPromptContext {
            move_number: node.depth,
            player_color: Some(mv.player),
            points_lost,
            winrate_drop,
            best_move: best_move.clone(),
            external_note: (!node.note.trim().is_empty()).then(|| node.note.clone()),
        };
        let user_prompt = build_explain_prompt(&facts, grade, &ctx);
        let system_prompt = coach_system_prompt(&self.config.coach.prompt_lang);

        let gtp = crate::board_geometry::gtp_label(coord);
        self.coach.title = format!(
            "第 {} 手 · {} {gtp}",
            node.depth,
            if mv.player == Color::Black { "黑" } else { "白" },
        );
        self.coach.facts = Some(facts);
        self.coach.verdict = Some(grade);
        self.coach.verdict_text = verdict_text;
        self.coach.last_error = None;
        self.coach.raw_stream.clear();

        if let Some(cached) = self.coach.saved_entries.get(&node_id).cloned() {
            self.coach.display_text = cached;
        } else {
            self.coach.display_text.clear();
        }

        if self.config.coach.backend == CoachBackend::Disabled {
            self.set_status(format!(
                "已生成第 {} 手离线几何事实包（v{COACH_PROMPT_VERSION}，未启用 LLM 后端）",
                node.depth
            ));
            return Some(grade);
        }

        let cancel = Arc::new(AtomicBool::new(false));
        self.coach.next_job_epoch = self.coach.next_job_epoch.wrapping_add(1);
        let job_epoch = self.coach.next_job_epoch;
        let uses_prefill = match self.config.coach.backend {
            CoachBackend::LocalLlama => true,
            CoachBackend::OpenAiCompat => {
                self.config.coach.api_endpoint_mode == CoachApiMode::Completions
                    || self.config.coach.api_assistant_prefill
            }
            CoachBackend::Disabled => false,
        };
        let mut req = CoachRequest::new(system_prompt, user_prompt);
        req.prefill = if uses_prefill {
            lead.clone()
        } else {
            String::new()
        };
        req.temperature = self.config.coach.temperature;
        req.max_tokens = self.config.coach.max_tokens;
        req.cache_prompt = true;
        self.coach.running = true;
        self.coach.cancel = Some(Arc::clone(&cancel));
        self.coach.active_game_gen = self.game.game_gen;
        self.coach.active_job_epoch = job_epoch;
        self.coach.active_node = Some(node_id);
        self.coach.pending_job = Some(PendingCoachJob {
            config: self.config.coach.clone(),
            request: req,
            game_gen: self.game.game_gen,
            job_epoch,
            node_id,
            cancel,
            expected_coord: Some(gtp),
            prefill: uses_prefill.then(|| lead.to_string()),
        });
        self.set_status("正在生成讲棋解说…");
        Some(grade)
    }

    /// Explain the top candidate recommendation offline (and stream if enabled).
    pub(crate) fn explain_top_picks(&mut self) {
        self.cancel_coach();
        if self.is_ogs_analysis_blocked() {
            self.coach.last_error = Some(crate::controller::OGS_LOCK_MESSAGE.into());
            self.set_status(crate::controller::OGS_LOCK_MESSAGE);
            return;
        }
        let node_id = self.game.current;
        let candidates = self.game.tree.candidate_moves(node_id);
        let Some(top) = candidates.first() else {
            self.coach.title = "推荐落点讲解".into();
            self.coach.facts = None;
            self.coach.verdict = None;
            self.coach.verdict_text = "当前局面尚无引擎候选着点，请先运行分析。".into();
            self.coach.display_text.clear();
            return;
        };
        let next = self.game.next_player();
        let board_size = self.game.tree.board_size;
        let Some(coord) = Move::from_gtp(&top.info.move_gtp, next)
            .ok()
            .and_then(|m| m.coords)
        else {
            self.coach.title = "推荐停一手".into();
            self.coach.facts = None;
            self.coach.verdict = None;
            self.coach.verdict_text = "引擎首选为停一手（虚着）。".into();
            self.coach.display_text.clear();
            return;
        };
        let facts = compute_move_facts(&self.game.board, board_size, coord, next);
        let top_gtp = crate::board_geometry::gtp_label(coord);
        let depth = self.game.tree.node(node_id).depth;
        let prefill = pick_prefill(next, &top_gtp);
        let summary = candidates
            .iter()
            .take(4)
            .map(|c| {
                format!(
                    "{} (目差 {:+.1}, 探索 {})",
                    c.info.move_gtp, c.info.score_lead, c.info.visits
                )
            })
            .collect::<Vec<_>>()
            .join(" · ");
        self.coach.title = format!(
            "推荐落点 · {} {top_gtp}",
            if next == Color::Black { "黑" } else { "白" }
        );
        self.coach.facts = Some(facts.clone());
        self.coach.verdict = None;
        self.coach.verdict_text = format!("前 4 推荐着点：{summary}");
        self.coach.raw_stream.clear();
        self.coach.display_text.clear();
        self.coach.last_error = None;

        if self.config.coach.backend == CoachBackend::Disabled {
            self.set_status("已生成推荐落点离线几何事实包（未启用 LLM 后端）");
            return;
        }

        let ctx = PickPromptContext {
            move_number: depth + 1,
            player_color: Some(next),
        };
        let uses_prefill = match self.config.coach.backend {
            CoachBackend::LocalLlama => true,
            CoachBackend::OpenAiCompat => {
                self.config.coach.api_endpoint_mode == CoachApiMode::Completions
                    || self.config.coach.api_assistant_prefill
            }
            CoachBackend::Disabled => false,
        };
        let mut req = CoachRequest::new(
            coach_system_prompt(&self.config.coach.prompt_lang),
            build_pick_prompt(&facts, &ctx),
        );
        req.prefill = if uses_prefill {
            prefill.clone()
        } else {
            String::new()
        };
        req.temperature = self.config.coach.temperature;
        req.max_tokens = self.config.coach.max_tokens;
        req.cache_prompt = true;
        let cancel = Arc::new(AtomicBool::new(false));
        self.coach.next_job_epoch = self.coach.next_job_epoch.wrapping_add(1);
        let job_epoch = self.coach.next_job_epoch;
        self.coach.running = true;
        self.coach.cancel = Some(Arc::clone(&cancel));
        self.coach.active_game_gen = self.game.game_gen;
        self.coach.active_job_epoch = job_epoch;
        self.coach.active_node = Some(node_id);
        self.coach.pending_job = Some(PendingCoachJob {
            config: self.config.coach.clone(),
            request: req,
            game_gen: self.game.game_gen,
            job_epoch,
            node_id,
            cancel,
            expected_coord: Some(top_gtp),
            prefill: uses_prefill.then_some(prefill),
        });
        self.set_status("正在讲解推荐落点…");
    }

    /// Consume one streaming chunk emitted from the background coach worker.
    /// Drops stale chunks whose `(game_gen, job_epoch, node_id)` no longer match.
    pub fn on_coach_chunk(&mut self, update: CoachChunkUpdate) {
        let CoachChunkUpdate {
            game_gen,
            job_epoch,
            node_id,
            delta,
            done,
            error,
            expected_coord,
            prefill,
        } = update;
        if !self.coach.running
            || self.coach.active_game_gen != game_gen
            || self.coach.active_job_epoch != job_epoch
            || self.coach.active_node != Some(node_id)
        {
            return;
        }
        if let Some(err) = error {
            self.coach.running = false;
            self.coach.cancel = None;
            let safe = redact_secrets(&err);
            self.coach.last_error = Some(safe.clone());
            let mut flush_file = None;
            if let Some(b) = self.coach.batch.as_mut()
                && b.active
                && b.game_gen == game_gen
            {
                b.active = false;
                if b.since_last_flush > 0 {
                    flush_file = Some(b.record_file.clone());
                    b.since_last_flush = 0;
                }
            }
            if let Some(f) = flush_file {
                self.write_coach_sidecar(&f);
            }
            self.set_status(format!("讲棋失败: {safe}"));
            return;
        }
        if !delta.is_empty() {
            self.coach.raw_stream.push_str(&delta);
            let live = clean_coach_text_live(&self.coach.raw_stream);
            self.coach.display_text = match prefill.as_deref() {
                Some(prefix) if !prefix.is_empty() && !live.starts_with(prefix) => {
                    format!("{prefix}{live}")
                }
                _ => live,
            };
        }
        if done {
            self.coach.running = false;
            self.coach.cancel = None;
            let raw_final = self.coach.raw_stream.clone();
            let coord_valid = expected_coord
                .as_deref()
                .map(|c| coord_ok(&raw_final, c))
                .unwrap_or(true);
            let cleaned = clean_coach_text(&raw_final);
            let assembled = if let Some(prefix) = prefill {
                if cleaned.is_empty() {
                    prefix
                } else if cleaned.starts_with(&prefix) {
                    cleaned
                } else {
                    format!("{prefix}{cleaned}")
                }
            } else {
                cleaned
            };
            self.coach.display_text = assembled.clone();
            if !coord_valid {
                self.coach.last_error = Some("提示：生成文本与目标坐标不完全一致，请结合几何事实核对。".into());
            }
            if !assembled.trim().is_empty() {
                self.coach.saved_entries.insert(node_id, assembled.clone());
            }
            // Advance full-game batch queue sequentially if active.
            let mut flush_file = None;
            let mut continue_batch = false;
            let mut finished_msg = None;
            if let Some(b) = self.coach.batch.as_mut()
                && b.active
                && b.game_gen == game_gen
                && b.next_idx < b.total
                && b.mainline_nodes[b.next_idx] == node_id
            {
                let idx = b.next_idx;
                let grade = b.current_grade;
                // P2-2: never mark empty LLM response as completed (so resume retries it).
                if !assembled.trim().is_empty() {
                    b.record_file.entries.insert(
                        idx,
                        CoachEntry {
                            text: assembled,
                            grade,
                        },
                    );
                }
                b.completed = (0..b.total)
                    .filter(|i| b.record_file.entries.contains_key(i))
                    .count();
                b.since_last_flush += 1;
                match (idx + 1..b.total).find(|i| !b.record_file.entries.contains_key(i)) {
                    Some(next) => {
                        b.next_idx = next;
                        continue_batch = true;
                        if b.since_last_flush >= BATCH_FLUSH_INTERVAL {
                            flush_file = Some(b.record_file.clone());
                            b.since_last_flush = 0;
                        }
                    }
                    None => {
                        b.next_idx = b.total;
                        b.active = false;
                        flush_file = Some(b.record_file.clone());
                        b.since_last_flush = 0;
                        finished_msg = Some(format!(
                            "全盘讲解已完成（{}/{} 手，已写入 .coach.json）",
                            b.completed, b.total
                        ));
                    }
                }
            }
            if let Some(f) = flush_file {
                self.write_coach_sidecar(&f);
            }
            if continue_batch {
                self.drive_batch_coach_step();
            } else if let Some(msg) = finished_msg {
                self.set_status(msg);
            } else {
                self.set_status("讲棋解说完成");
            }
        }
    }

    fn winrate_drop_at(&self, node_id: NodeId, mover: Color) -> Option<f64> {
        let parent = self.game.tree.node(node_id).parent?;
        let p_wr = self.game.tree.node(parent).analysis.winrate()?;
        let c_wr = self.game.tree.node(node_id).analysis.winrate()?;
        let drop = match mover {
            Color::Black => p_wr - c_wr,
            Color::White => c_wr - p_wr,
        };
        Some(drop.max(0.0))
    }

    fn best_move_gtp_from_parent(&self, node_id: NodeId) -> Option<String> {
        let parent = self.game.tree.node(node_id).parent?;
        self.game
            .tree
            .candidate_moves(parent)
            .first()
            .map(|c| c.info.move_gtp.clone())
    }
}
