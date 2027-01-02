//! Coach (讲棋) controller state: offline geometric facts & verdict + optional
//! streaming LLM job dispatch (ZERO `cpui`).

use kata_ai::{
    BatchAskAction, BatchAskContext, COACH_PROMPT_VERSION, CoachCandidateLine, CoachEntry,
    CoachMoveFacts, CoachRecordFile, DojoCoachContext, DraftCoachContext, ExplainPromptContext,
    GameSummaryCoachContext, JosekiBranchBrief, JosekiCoachContext, PickPromptContext,
    RecentMoveItem, RestartReason, VerdictGrade, batch_ask_plan, best_point_note, board_region,
    build_dojo_prompt_for, build_draft_prompt_for, build_explain_prompt_for,
    build_game_summary_prompt_for, build_joseki_prompt_for, build_pick_prompt_for,
    clean_coach_text, clean_coach_text_live, clean_general_coach_text, coach_system_prompt_for,
    collect_grounded_coords_dojo, collect_grounded_coords_draft, collect_grounded_coords_explain,
    collect_grounded_coords_joseki, collect_grounded_coords_pick, compute_move_facts, coord_ok,
    find_ungrounded_coords, hand_verdict, pick_prefill, resolve_prompt_profile, verdict_lead,
};
use kata_core::{
    CoachApiMode, CoachBackend, CoachConfig, CoachPromptProfile, Color, Move, NodeId, mainline_sig,
};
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

/// What surface initiated the current Coach commentary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CoachContextKind {
    #[default]
    Move,
    Picks,
    Dojo,
    Joseki,
    GameSummary,
    Draft,
    AssessmentDiagnosis,
}

#[derive(Debug, Default)]
pub struct CoachControllerState {
    pub running: bool,
    pub cancel: Option<Arc<AtomicBool>>,
    pub active_game_gen: u64,
    pub next_job_epoch: u64,
    pub active_job_epoch: u64,
    pub active_node: Option<NodeId>,
    pub active_profile: CoachPromptProfile,
    pub active_grounded_coords: Vec<String>,
    pub context_kind: CoachContextKind,
    /// When true, finalized LLM output is cached under `saved_entries[node_id]`.
    /// Non-move contexts (Dojo / Joseki / GameSummary / Draft) set this false.
    pub save_to_node: bool,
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
    pub probe_is_error: bool,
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
            self.set_status_bi(
                format!(
                    "已停止全盘讲解（已完成 {}/{} 手，断点已保存）",
                    batch.completed, batch.total
                ),
                format!(
                    "Batch coach stopped ({}/{} moves completed, checkpoint saved)",
                    batch.completed, batch.total
                ),
            );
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

    pub(crate) fn read_active_coach_sidecar(&self) -> Option<CoachRecordFile> {
        if let Some((gid, _)) = self.records.active_db_game
            && let Some(db) = self.records.db.as_ref()
            && let Ok(Some(bytes)) = db.get_game_coach_json(gid)
            && let Ok(file) = serde_json::from_slice::<CoachRecordFile>(&bytes)
            && file.sg == mainline_sig(&self.game.tree)
        {
            return Some(file);
        }
        let active = self.records.active_name.as_deref()?;
        let val = self.records_library().read_coach(active).ok().flatten()?;
        serde_json::from_value(val).ok()
    }

    fn write_coach_sidecar_inner(
        &mut self,
        file: &CoachRecordFile,
        durable_and_refresh: bool,
    ) -> bool {
        // P0-3: refuse to overwrite another record's sidecar if the tree no longer matches `file.sg`.
        if file.sg != mainline_sig(&self.game.tree) {
            return false;
        }
        if let Some((gid, _)) = self.records.active_db_game {
            let Ok(db) = self.records_db() else {
                return false;
            };
            return match serde_json::to_vec(file) {
                Ok(bytes) => match db.put_game_coach_json(gid, &bytes) {
                    Ok(true) => {
                        if durable_and_refresh {
                            if let Err(e) = db.persist() {
                                let lang = self.config.general.parsed_lang();
                                self.coach.last_error = Some(crate::i18n::tr_bi(
                                    lang,
                                    &format!("持久化棋库讲解缓存失败: {e}"),
                                    &format!("Failed to persist DB coach cache: {e}"),
                                ));
                                return false;
                            }
                            self.refresh_db();
                        }
                        true
                    }
                    Ok(false) => false,
                    Err(e) => {
                        let lang = self.config.general.parsed_lang();
                        self.coach.last_error = Some(crate::i18n::tr_bi(
                            lang,
                            &format!("保存棋库讲解缓存失败: {e}"),
                            &format!("Failed to save DB coach cache: {e}"),
                        ));
                        false
                    }
                },
                Err(e) => {
                    let lang = self.config.general.parsed_lang();
                    self.coach.last_error = Some(crate::i18n::tr_bi(
                        lang,
                        &format!("序列化讲解缓存失败: {e}"),
                        &format!("Failed to serialize coach cache: {e}"),
                    ));
                    false
                }
            };
        }
        let Some(active) = self.records.active_name.clone() else {
            return false;
        };
        if let Ok(val) = serde_json::to_value(file) {
            if let Err(e) = self.records_library().save_coach(&active, &val) {
                let lang = self.config.general.parsed_lang();
                self.coach.last_error = Some(crate::i18n::tr_bi(
                    lang,
                    &format!("保存 .coach.json 断点失败: {e}"),
                    &format!("Failed to save .coach.json checkpoint: {e}"),
                ));
                return false;
            }
            return true;
        }
        false
    }

    pub(crate) fn write_coach_checkpoint(&mut self, file: &CoachRecordFile) {
        let _ = self.write_coach_sidecar_inner(file, false);
    }

    pub(crate) fn write_coach_sidecar(&mut self, file: &CoachRecordFile) -> bool {
        self.write_coach_sidecar_inner(file, true)
    }

    /// Entry point for full-game batch coaching: checks review presence &
    /// `.coach.json` fingerprint (`cv` + `sg`), opening dual Ask modals when needed.
    pub(crate) fn request_batch_coach(&mut self) {
        if self.is_ogs_analysis_blocked() {
            self.coach.ask_prompt = None;
            self.coach.open_ask_modal = None;
            self.coach.last_error = Some(crate::controller::OGS_LOCK_MESSAGE.into());
            self.set_status(self.ogs_lock_message());
            return;
        }
        let mainline = self.collect_mainline_move_nodes();
        if mainline.is_empty() {
            self.set_status_bi(
                "当前棋谱尚无着法，无法全盘讲解",
                "No moves in current record for batch coaching",
            );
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
            self.set_status(self.ogs_lock_message());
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
                self.set_status_bi(
                    "引擎未就绪，无法先执行整盘复盘",
                    "Engine not ready for full review before batch coach",
                );
            } else {
                self.set_status_bi(
                    "正在先执行整盘复盘，完成后自动启动全盘讲解…",
                    "Running full review first; batch coaching will start automatically…",
                );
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
            self.set_status(self.ogs_lock_message());
            return;
        }
        self.cancel_single_coach_stream();
        self.coach.ask_prompt = None;
        self.coach.open_ask_modal = None;
        self.coach.waiting_for_review_before_batch = false;
        let mainline_nodes = self.collect_mainline_move_nodes();
        let total = mainline_nodes.len();
        if total == 0 {
            self.set_status_bi(
                "当前棋谱尚无着法，无法全盘讲解",
                "No moves in current record for batch coaching",
            );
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
            self.set_status_bi(
                format!("全盘讲解已全部完成（{total}/{total} 手）"),
                format!("Batch coaching complete ({total}/{total} moves)"),
            );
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
                let saved_ok = if let Some(f) = flush_file {
                    if finished {
                        self.write_coach_sidecar(&f)
                    } else {
                        self.write_coach_checkpoint(&f);
                        false
                    }
                } else {
                    false
                };
                if finished {
                    if self.records.active_db_game.is_some() && saved_ok {
                        self.set_status_bi(
                            format!("全盘离线讲解已完成（{done_count}/{total} 手，已写入棋库缓存）"),
                            format!("Offline batch coach done ({done_count}/{total} moves, saved to DB cache)"),
                        );
                    } else if self.records.active_name.is_some() && saved_ok {
                        self.set_status_bi(
                            format!("全盘离线讲解已完成（{done_count}/{total} 手，已写入 .coach.json）"),
                            format!("Offline batch coach done ({done_count}/{total} moves, saved to .coach.json)"),
                        );
                    } else {
                        self.set_status_bi(
                            format!("全盘离线讲解已完成（{done_count}/{total} 手，未保存至棋谱库故未写缓存）"),
                            format!("Offline batch coach done ({done_count}/{total} moves, not persisted)"),
                        );
                    }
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
                    let lang = self.config.general.parsed_lang();
                    summary = Some(crate::i18n::tr_bi(
                        lang,
                        &format!("全盘讲解已完成（{}/{} 手）", b.completed, b.total),
                        &format!("Full-game coaching complete ({}/{} moves)", b.completed, b.total),
                    ));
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
                self.set_status_bi(
                    "棋局已变更，全盘讲解已停止",
                    "Game changed; batch coaching stopped",
                );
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
                    self.write_coach_checkpoint(&f);
                }
                continue;
            }
            if let Some(grade) = self.explain_move_node(nid) {
                if let Some(b) = self.coach.batch.as_mut() {
                    b.current_grade = grade;
                }
                if let Some(b) = self.coach.batch.as_ref() {
                    self.set_status_bi(
                        format!(
                            "正在全盘讲解（{}/{} 手）…",
                            b.completed + 1,
                            b.total
                        ),
                        format!(
                            "Batch coaching ({}/{} moves)…",
                            b.completed + 1,
                            b.total
                        ),
                    );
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
            self.set_status(self.ogs_lock_message());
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
            let lang = self.config.general.parsed_lang();
            self.coach.last_error = Some(crate::i18n::tr_bi(
                lang,
                &format!("重建落子前棋盘失败: {e}"),
                &format!("Failed to rebuild pre-move board: {e}"),
            ));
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

        let parent_node = node.parent;
        let winrate_before_black = parent_node.and_then(|p| self.game.tree.node(p).analysis.winrate());
        let winrate_after_black = self.game.tree.node(node_id).analysis.winrate();
        let score_lead_before_black = parent_node.and_then(|p| self.game.tree.node(p).analysis.score());
        let score_lead_after_black = self.game.tree.node(node_id).analysis.score();
        let recent_moves = parent_node
            .map(|p| self.collect_recent_moves(p, 6))
            .unwrap_or_default();
        let top_candidates = parent_node
            .map(|p| self.collect_top_candidates(p, 3, 6))
            .unwrap_or_default();
        let actual_variation = self.collect_actual_variation(node_id, 6);
        let profile = resolve_prompt_profile(&self.config.coach);
        let audience = self.config.coach.audience_level;
        let ctx = ExplainPromptContext {
            move_number: node.depth,
            player_color: Some(mv.player),
            points_lost,
            winrate_drop,
            best_move: best_move.clone(),
            external_note: (!node.note.trim().is_empty()).then(|| node.note.clone()),
            board_size: Some(board_size),
            komi: Some(self.game.tree.komi),
            rules: Some(self.game.tree.ruleset.as_canonical_str()),
            winrate_before_black,
            winrate_after_black,
            score_lead_before_black,
            score_lead_after_black,
            recent_moves,
            top_candidates,
            actual_variation,
            audience,
        };
        let user_prompt = build_explain_prompt_for(
            &facts,
            grade,
            &ctx,
            profile,
            &self.config.coach.prompt_lang,
        );
        let system_prompt =
            coach_system_prompt_for(&self.config.coach.prompt_lang, profile, audience);
        let grounded_coords = collect_grounded_coords_explain(&facts, &ctx);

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
        self.coach.active_profile = profile;
        self.coach.active_grounded_coords = grounded_coords;
        self.coach.context_kind = CoachContextKind::Move;
        self.coach.save_to_node = true;

        if let Some(cached) = self.coach.saved_entries.get(&node_id).cloned() {
            self.coach.display_text = cached;
        } else {
            self.coach.display_text.clear();
        }

        if self.config.coach.backend == CoachBackend::Disabled {
            self.set_status_bi(
                format!(
                    "已生成第 {} 手离线几何事实包（v{COACH_PROMPT_VERSION}，未启用 LLM 后端）",
                    node.depth
                ),
                format!(
                    "Generated offline fact pack for move {} (v{COACH_PROMPT_VERSION})",
                    node.depth
                ),
            );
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
        self.set_status_bi("正在生成讲棋解说…", "Generating coach commentary…");
        Some(grade)
    }

    /// Explain the top candidate recommendation offline (and stream if enabled).
    pub(crate) fn explain_top_picks(&mut self) {
        self.cancel_coach();
        if self.is_ogs_analysis_blocked() {
            self.coach.last_error = Some(crate::controller::OGS_LOCK_MESSAGE.into());
            self.set_status(self.ogs_lock_message());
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
        self.coach.context_kind = CoachContextKind::Picks;
        self.coach.save_to_node = false;

        if self.config.coach.backend == CoachBackend::Disabled {
            self.set_status_bi(
                "已生成推荐落点离线几何事实包（未启用 LLM 后端）",
                "Generated offline top-picks fact pack (LLM backend disabled)",
            );
            return;
        }

        let profile = resolve_prompt_profile(&self.config.coach);
        let audience = self.config.coach.audience_level;
        let ctx = PickPromptContext {
            move_number: depth + 1,
            player_color: Some(next),
            board_size: Some(board_size),
            komi: Some(self.game.tree.komi),
            rules: Some(self.game.tree.ruleset.as_canonical_str()),
            winrate_black: self.game.tree.node(node_id).analysis.winrate(),
            score_lead_black: self.game.tree.node(node_id).analysis.score(),
            recent_moves: self.collect_recent_moves(node_id, 6),
            top_candidates: self.collect_top_candidates(node_id, 4, 6),
            audience,
        };
        self.coach.active_profile = profile;
        self.coach.active_grounded_coords = collect_grounded_coords_pick(&facts, &ctx);
        let uses_prefill = match self.config.coach.backend {
            CoachBackend::LocalLlama => true,
            CoachBackend::OpenAiCompat => {
                self.config.coach.api_endpoint_mode == CoachApiMode::Completions
                    || self.config.coach.api_assistant_prefill
            }
            CoachBackend::Disabled => false,
        };
        let mut req = CoachRequest::new(
            coach_system_prompt_for(&self.config.coach.prompt_lang, profile, audience),
            build_pick_prompt_for(&facts, &ctx, profile, &self.config.coach.prompt_lang),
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
        self.set_status_bi("正在讲解推荐落点…", "Explaining top candidate moves…");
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
            if self.coach.context_kind == CoachContextKind::AssessmentDiagnosis {
                self.assessment.coach_diag_running = false;
            }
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
            self.set_status_bi(
                format!("讲棋失败: {safe}"),
                format!("Coach failed: {safe}"),
            );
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
            if self.coach.context_kind == CoachContextKind::AssessmentDiagnosis
                && !self.coach.display_text.is_empty()
            {
                self.assessment.coach_diag_text = self.coach.display_text.clone();
            }
        }
        if done {
            self.coach.running = false;
            self.coach.cancel = None;
            let raw_final = self.coach.raw_stream.clone();
            let assembled = if self.coach.active_profile == CoachPromptProfile::GeneralLlm {
                let ungrounded =
                    find_ungrounded_coords(&raw_final, &self.coach.active_grounded_coords);
                if !ungrounded.is_empty() {
                    let shown = ungrounded
                        .iter()
                        .take(4)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("、");
                    self.coach.last_error = Some(format!(
                        "提示：生成文本包含数据中未出现的坐标（{shown}），请结合几何事实与棋盘核对。"
                    ));
                }
                let cleaned = clean_general_coach_text(&raw_final);
                if let Some(prefix) = prefill {
                    if cleaned.is_empty() {
                        prefix
                    } else if cleaned.starts_with(&prefix) {
                        cleaned
                    } else {
                        format!("{prefix}{cleaned}")
                    }
                } else {
                    cleaned
                }
            } else {
                let coord_valid = expected_coord
                    .as_deref()
                    .map(|c| coord_ok(&raw_final, c))
                    .unwrap_or(true);
                let cleaned = clean_coach_text(&raw_final);
                if !coord_valid {
                    let lang = self.config.general.parsed_lang();
                    self.coach.last_error = Some(crate::i18n::tr_bi(
                        lang,
                        "提示：生成文本与目标坐标不完全一致，请结合几何事实核对。",
                        "Note: generated text may not match the target coordinate; verify against board facts.",
                    ));
                }
                if let Some(prefix) = prefill {
                    if cleaned.is_empty() {
                        prefix
                    } else if cleaned.starts_with(&prefix) {
                        cleaned
                    } else {
                        format!("{prefix}{cleaned}")
                    }
                } else {
                    cleaned
                }
            };
            self.coach.display_text = assembled.clone();
            if self.coach.context_kind == CoachContextKind::AssessmentDiagnosis {
                self.assessment.coach_diag_running = false;
                if !assembled.trim().is_empty() {
                    self.assessment.coach_diag_text = assembled.clone();
                    let rec_id = self
                        .assessment
                        .latest_report
                        .as_ref()
                        .map(|r| r.id.clone());
                    if let Some(r) = self.assessment.latest_report.as_mut() {
                        r.coach_summary = Some(assembled.clone());
                    }
                    if let Some(id) = rec_id
                        && let Some(p) = self
                            .rating
                            .profile
                            .assessments
                            .iter_mut()
                            .find(|a| a.id == id)
                    {
                        p.coach_summary = Some(assembled.clone());
                    }
                    self.save_rating_profile();
                }
            }
            if self.coach.save_to_node && !assembled.trim().is_empty() {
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
                        finished_msg = Some(if self.records.active_db_game.is_some() {
                            format!(
                                "全盘讲解已完成（{}/{} 手，已写入棋库缓存）",
                                b.completed, b.total
                            )
                        } else {
                            format!(
                                "全盘讲解已完成（{}/{} 手，已写入 .coach.json）",
                                b.completed, b.total
                            )
                        });
                    }
                }
            }
            let saved_ok = if let Some(f) = flush_file {
                if finished_msg.is_some() {
                    self.write_coach_sidecar(&f)
                } else {
                    self.write_coach_checkpoint(&f);
                    false
                }
            } else {
                false
            };
            if continue_batch {
                self.drive_batch_coach_step();
            } else if let Some((zh, en)) = finished_msg.map(|_| {
                let (c, tot) = self
                    .coach
                    .batch
                    .as_ref()
                    .map_or((0, 0), |b| (b.completed, b.total));
                if self.records.active_db_game.is_some() && saved_ok {
                    (
                        format!("全盘讲解已完成（{c}/{tot} 手，已写入棋库缓存）"),
                        format!("Batch coach done ({c}/{tot} moves, saved to DB cache)"),
                    )
                } else if self.records.active_name.is_some() && saved_ok {
                    (
                        format!("全盘讲解已完成（{c}/{tot} 手，已写入 .coach.json）"),
                        format!("Batch coach done ({c}/{tot} moves, saved to .coach.json)"),
                    )
                } else {
                    (
                        format!("全盘讲解已完成（{c}/{tot} 手，未保存缓存）"),
                        format!("Batch coach done ({c}/{tot} moves, not persisted)"),
                    )
                }
            }) {
                self.set_status_bi(zh, en);
            } else {
                self.set_status_bi("讲棋解说完成", "Coach commentary finished");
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

    fn collect_recent_moves(&self, node_id: NodeId, limit: usize) -> Vec<RecentMoveItem> {
        let board_size = self.game.tree.board_size;
        let mut out = Vec::new();
        let mut cur = node_id;
        while out.len() < limit {
            let node = self.game.tree.node(cur);
            if let Some(mv) = node.primary_move() {
                let (move_gtp, region_zh, region_en) = if let Some(coord) = mv.coords {
                    let reg = board_region(board_size, coord);
                    (
                        crate::board_geometry::gtp_label(coord),
                        reg.label_zh().to_string(),
                        reg.label_en().to_string(),
                    )
                } else {
                    ("pass".to_string(), "停一手".to_string(), "pass".to_string())
                };
                out.push(RecentMoveItem {
                    move_number: node.depth,
                    color: mv.player,
                    move_gtp,
                    region_zh,
                    region_en,
                });
            }
            let Some(parent) = node.parent else {
                break;
            };
            cur = parent;
        }
        out.reverse();
        out
    }

    fn collect_top_candidates(
        &self,
        node_id: NodeId,
        max_n: usize,
        max_pv: usize,
    ) -> Vec<CoachCandidateLine> {
        self.game
            .tree
            .candidate_moves(node_id)
            .into_iter()
            .take(max_n)
            .map(|c| CoachCandidateLine {
                move_gtp: c.info.move_gtp.clone(),
                winrate_black: Some(c.info.winrate),
                score_lead_black: Some(c.info.score_lead),
                points_lost: c.points_lost.max(0.0),
                visits: c.info.visits,
                variation: c.info.pv.into_iter().take(max_pv).collect(),
            })
            .collect()
    }

    fn collect_actual_variation(&self, node_id: NodeId, max_pv: usize) -> Vec<String> {
        self.game
            .tree
            .candidate_moves(node_id)
            .into_iter()
            .next()
            .map(|c| c.info.pv.into_iter().take(max_pv).collect())
            .unwrap_or_default()
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_contextual_coach_job(
        &mut self,
        kind: CoachContextKind,
        title: String,
        verdict_text: String,
        facts: Option<CoachMoveFacts>,
        system_prompt: String,
        user_prompt: String,
        grounded_coords: Vec<String>,
        offline_status: &str,
        streaming_status: &str,
    ) {
        self.cancel_coach();
        if self.is_ogs_analysis_blocked() {
            self.coach.last_error = Some(crate::controller::OGS_LOCK_MESSAGE.into());
            self.set_status(self.ogs_lock_message());
            return;
        }
        let node_id = self.game.current;
        let profile = resolve_prompt_profile(&self.config.coach);
        self.coach.title = title;
        self.coach.facts = facts;
        self.coach.verdict = None;
        self.coach.verdict_text = verdict_text;
        self.coach.raw_stream.clear();
        self.coach.display_text.clear();
        self.coach.last_error = None;
        self.coach.active_profile = profile;
        self.coach.active_grounded_coords = grounded_coords;
        self.coach.context_kind = kind;
        self.coach.save_to_node = false;

        if self.config.coach.backend == CoachBackend::Disabled {
            self.set_status(offline_status);
            return;
        }

        let mut req = CoachRequest::new(system_prompt, user_prompt);
        req.prefill = String::new();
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
            expected_coord: None,
            prefill: None,
        });
        self.set_status(streaming_status);
    }

    /// Explain the active Dojo / Tsumego / Classroom problem.
    pub(crate) fn explain_dojo_problem(&mut self) {
        let Some(prob) = self.dojo.active_problem.clone() else {
            self.coach.title = "死活道场讲解".into();
            self.coach.facts = None;
            self.coach.verdict = None;
            self.coach.verdict_text = "当前未打开死活题或课堂练习。".into();
            self.coach.display_text.clear();
            self.coach.context_kind = CoachContextKind::Dojo;
            self.coach.save_to_node = false;
            return;
        };
        let mut black_stones = Vec::new();
        let mut white_stones = Vec::new();
        if let Some(board) = &self.dojo.active_board {
            for y in 0..prob.board_size.y {
                for x in 0..prob.board_size.x {
                    let c = kata_core::Coord::new(x, y);
                    match board.at(c) {
                        Some(Color::Black) => black_stones.push(crate::board_geometry::gtp_label(c)),
                        Some(Color::White) => white_stones.push(crate::board_geometry::gtp_label(c)),
                        None => {}
                    }
                }
            }
        }
        let mut played_moves = Vec::new();
        let mut correct_first_move = None;
        if let Some(tree) = &self.dojo.active_tree {
            for nid in tree.nodes_from_root(self.dojo.active_node) {
                if let Some(mv) = tree.node(nid).primary_move() {
                    played_moves.push(mv.to_gtp());
                }
            }
            if matches!(
                self.dojo.last_verdict,
                Some(kata_ai::DojoVerdict::Solved { .. } | kata_ai::DojoVerdict::Failed { .. })
            ) {
                let preset_limit = if self.dojo.solution_node_count == 0 {
                    tree.nodes.len()
                } else {
                    self.dojo.solution_node_count.min(tree.nodes.len())
                };
                let preset_children: Vec<(kata_core::NodeId, kata_core::Coord, String)> = tree
                    .node(tree.root)
                    .children
                    .iter()
                    .copied()
                    .filter(|cid| cid.0 < preset_limit)
                    .filter_map(|cid| {
                        let mv = tree.node(cid).primary_move()?;
                        Some((cid, mv.coords?, mv.to_gtp()))
                    })
                    .collect();
                correct_first_move = preset_children
                    .iter()
                    .find_map(|(_, coord, gtp)| {
                        matches!(
                            kata_ai::judge_from_solution_tree(tree, tree.root, *coord),
                            Some((_, kata_ai::DojoVerdict::Solved { .. }))
                        )
                        .then(|| gtp.clone())
                    })
                    .or_else(|| {
                        preset_children.iter().find_map(|(_, coord, gtp)| {
                            matches!(
                                kata_ai::judge_from_solution_tree(tree, tree.root, *coord),
                                Some((_, kata_ai::DojoVerdict::Ko { .. }))
                            )
                            .then(|| gtp.clone())
                        })
                    });
            }
        }
        let last_verdict = self.dojo.last_verdict.as_ref().map(|v| match v {
            kata_ai::DojoVerdict::Solved { note_zh } => format!("已解出：{note_zh}"),
            kata_ai::DojoVerdict::Continue { note_zh, .. } => format!("继续：{note_zh}"),
            kata_ai::DojoVerdict::Ko { note_zh, .. } => format!("劫争：{note_zh}"),
            kata_ai::DojoVerdict::Failed { note_zh, .. } => format!("未解出：{note_zh}"),
        });
        // P1-7: compute `last_move_facts` on the BEFORE-move board (matching single-move coach).
        let last_move_facts = match (self.dojo.active_tree.as_ref(), self.dojo.last_move_coord) {
            (Some(tree), Some(coord)) => {
                let mut before_board = kata_core::BoardState::new(prob.board_size);
                for mv in &prob.setup_stones {
                    if mv.coords.is_some() {
                        let _ = before_board.play_move(*mv, &kata_core::Ruleset::Chinese, true);
                    }
                }
                let active_node = self.dojo.active_node;
                if active_node != tree.root
                    && let Some(parent) = tree.node(active_node).parent
                {
                    for nid in tree.nodes_from_root(parent) {
                        if let Some(mv) = tree.node(nid).primary_move()
                            && mv.coords.is_some()
                        {
                            let _ = before_board.play_move(mv, &kata_core::Ruleset::Chinese, true);
                        }
                    }
                }
                let color = tree
                    .node(active_node)
                    .primary_move()
                    .filter(|m| m.coords == Some(coord))
                    .map(|m| m.player)
                    .unwrap_or(prob.first_player);
                Some(compute_move_facts(&before_board, prob.board_size, coord, color))
            }
            _ => None,
        };
        let profile = resolve_prompt_profile(&self.config.coach);
        let audience = self.config.coach.audience_level;
        let ctx = DojoCoachContext {
            problem_title: prob.title.clone(),
            topic_zh: prob.topic.label_zh().to_string(),
            rank_label: prob.rank_label.clone(),
            board_size: Some(prob.board_size),
            first_player: Some(prob.first_player),
            lesson_brief: prob.lesson_brief.clone(),
            black_stones,
            white_stones,
            played_moves,
            last_verdict: last_verdict.clone(),
            correct_first_move,
            last_move_facts: last_move_facts.clone(),
            audience,
        };
        let title = format!("道场 · {}", prob.title);
        let verdict_text = last_verdict.unwrap_or_else(|| {
            format!(
                "{} · {} · {}×{} · {}先",
                prob.topic.label_zh(),
                prob.rank_label,
                prob.board_size.x,
                prob.board_size.y,
                if prob.first_player == Color::Black { "黑" } else { "白" }
            )
        });
        let grounded = collect_grounded_coords_dojo(&ctx);
        let sys = coach_system_prompt_for(
            &self.config.coach.prompt_lang,
            CoachPromptProfile::GeneralLlm,
            audience,
        );
        let usr = build_dojo_prompt_for(&ctx, profile, &self.config.coach.prompt_lang);
        self.dispatch_contextual_coach_job(
            CoachContextKind::Dojo,
            title,
            verdict_text,
            last_move_facts,
            sys,
            usr,
            grounded,
            "已生成死活题要点摘要（未启用 LLM 后端）",
            "正在生成死活题讲解…",
        );
    }

    /// Explain the active Joseki drill, exploration pattern, or top corner match.
    pub(crate) fn explain_joseki_context(&mut self) {
        let size = self.game.tree.board_size;
        let mut family = String::new();
        let mut title = String::new();
        let mut quadrant_zh = "角部".to_string();
        let mut branches = Vec::new();
        if let Some(drill) = &self.joseki.drill {
            family = drill.family.clone();
            title = format!("{} 演练", drill.family);
        } else if self.joseki.explore_mode {
            title = self.joseki.explore_title.clone();
        }
        if let Some(first_match) = self.joseki.matches.first() {
            if family.is_empty() {
                family = first_match.family.clone();
            }
            if title.is_empty() {
                title = first_match.family.clone();
            }
            quadrant_zh = first_match.quadrant.label_zh().to_string();
            for b in first_match.branches.iter().take(6) {
                let gtp = b
                    .board_coord
                    .map(crate::board_geometry::gtp_label)
                    .unwrap_or_default();
                if gtp.is_empty() {
                    continue;
                }
                let ai_delta = b
                    .board_coord
                    .and_then(|c| self.joseki.live_deltas.get(&c).copied());
                branches.push(JosekiBranchBrief {
                    gtp,
                    category_zh: b.category.label_zh().to_string(),
                    label: b.label.clone(),
                    ai_delta,
                });
            }
        }
        if title.is_empty() {
            self.coach.title = "定式讲解".into();
            self.coach.facts = None;
            self.coach.verdict = None;
            self.coach.verdict_text = "当前角部未匹配到定式，请先落子或从定式大全打开棋形。".into();
            self.coach.display_text.clear();
            self.coach.context_kind = CoachContextKind::Joseki;
            self.coach.save_to_node = false;
            return;
        }
        let recent_moves: Vec<String> = self
            .collect_recent_moves(self.game.current, 6)
            .into_iter()
            .map(|m| m.move_gtp)
            .collect();
        let drill_feedback = (!self.joseki.drill_feedback.trim().is_empty())
            .then(|| self.joseki.drill_feedback.clone());
        let profile = resolve_prompt_profile(&self.config.coach);
        let audience = self.config.coach.audience_level;
        let ctx = JosekiCoachContext {
            family: family.clone(),
            title: title.clone(),
            quadrant_zh: quadrant_zh.clone(),
            board_size: Some(size),
            recent_moves,
            branches: branches.clone(),
            drill_feedback,
            audience,
        };
        let summary = if branches.is_empty() {
            format!("{quadrant_zh} · {title}")
        } else {
            let list = branches
                .iter()
                .take(4)
                .map(|b| format!("{}（{}）", b.gtp, b.category_zh))
                .collect::<Vec<_>>()
                .join(" · ");
            format!("{quadrant_zh} · 可选分支：{list}")
        };
        let grounded = collect_grounded_coords_joseki(&ctx);
        let sys = coach_system_prompt_for(
            &self.config.coach.prompt_lang,
            CoachPromptProfile::GeneralLlm,
            audience,
        );
        let usr = build_joseki_prompt_for(&ctx, profile, &self.config.coach.prompt_lang);
        self.dispatch_contextual_coach_job(
            CoachContextKind::Joseki,
            format!("定式 · {title}"),
            summary,
            None,
            sys,
            usr,
            grounded,
            "已生成定式分支摘要（未启用 LLM 后端）",
            "正在生成定式讲解…",
        );
    }

    /// Explain an overall full-game summary from report, radar, and turning points.
    pub(crate) fn explain_game_summary(&mut self) {
        let lang = self.config.general.parsed_lang();
        let report =
            kata_ai::generate_game_report(&self.game, &self.config.trainer.eval_thresholds, None);
        let anns = kata_ai::annotate_game(
            &self.game.tree,
            &kata_ai::AnnotationThresholds::default(),
        );
        let radar_b = kata_ai::compute_skill_radar(&report, Color::Black, &anns);
        let radar_w = kata_ai::compute_skill_radar(&report, Color::White, &anns);
        let mut worst: Vec<&kata_ai::AnnotatedMove> = anns
            .iter()
            .filter(|a| a.points_lost.is_some_and(|p| p >= 2.0))
            .collect();
        worst.sort_by(|a, b| {
            b.points_lost
                .unwrap_or(0.0)
                .total_cmp(&a.points_lost.unwrap_or(0.0))
        });
        let top_mistakes: Vec<String> = worst
            .into_iter()
            .take(5)
            .map(|a| {
                let mv_gtp = self
                    .game
                    .tree
                    .node(a.node_id)
                    .primary_move()
                    .map(|m| m.to_gtp())
                    .unwrap_or_else(|| "?".into());
                format!(
                    "第 {} 手 {} {}（{}，亏 {:.1} 目）",
                    a.depth,
                    if a.player == Color::Black { "黑" } else { "白" },
                    mv_gtp,
                    a.annotation.label_zh(),
                    a.points_lost.unwrap_or(0.0)
                )
            })
            .collect();
        let black_info = self.game.player_info(Color::Black);
        let white_info = self.game.player_info(Color::White);
        let black_name = if black_info.name.is_empty() {
            "黑方".into()
        } else {
            black_info.name.clone()
        };
        let white_name = if white_info.name.is_empty() {
            "白方".into()
        } else {
            white_info.name.clone()
        };
        let glicko_rank_zh = kata_core::format_go_rank_zh(self.rating.profile.glicko.rating);
        let result_label = self
            .game
            .end_result()
            .map(|r| crate::i18n::format_end_result(lang, &r))
            .unwrap_or_else(|| "进行中".into());
        let move_count = self.collect_mainline_move_nodes().len();
        let profile = resolve_prompt_profile(&self.config.coach);
        let audience = self.config.coach.audience_level;
        let ctx = GameSummaryCoachContext {
            black_name,
            white_name,
            ruleset_label: self.game.tree.ruleset.as_canonical_str().to_string(),
            move_count,
            result_label: result_label.clone(),
            black_accuracy: report.black.accuracy,
            white_accuracy: report.white.accuracy,
            black_est_rank: report
                .black
                .estimated_rank
                .map(|r| kata_ai::format_rank_label(r, lang)),
            white_est_rank: report
                .white
                .estimated_rank
                .map(|r| kata_ai::format_rank_label(r, lang)),
            black_radar: [
                radar_b.opening,
                radar_b.fighting,
                radar_b.whole_board,
                radar_b.endgame,
                radar_b.stability,
            ],
            white_radar: [
                radar_w.opening,
                radar_w.fighting,
                radar_w.whole_board,
                radar_w.endgame,
                radar_w.stability,
            ],
            glicko_rank_zh,
            top_mistakes: top_mistakes.clone(),
            audience,
        };
        let summary = format!(
            "共 {move_count} 手 · 结果：{result_label} · 关键失误 {} 处",
            top_mistakes.len()
        );
        let sys = coach_system_prompt_for(
            &self.config.coach.prompt_lang,
            CoachPromptProfile::GeneralLlm,
            audience,
        );
        let usr = build_game_summary_prompt_for(&ctx, profile, &self.config.coach.prompt_lang);
        self.dispatch_contextual_coach_job(
            CoachContextKind::GameSummary,
            "整局 AI 复盘总结".into(),
            summary,
            None,
            sys,
            usr,
            Vec::new(),
            "已生成整局统计摘要（未启用 LLM 后端）",
            "正在生成整局复盘总结…",
        );
    }

    /// Explain the active Draft variation compared against the actual move and AI best.
    pub(crate) fn explain_draft_comparison(&mut self) {
        let Some(cmp) = crate::view_model::DraftComparisonView::build(self) else {
            self.coach.title = "试下对比讲解".into();
            self.coach.facts = None;
            self.coach.verdict = None;
            self.coach.verdict_text = "当前未处于试下推演模式。".into();
            self.coach.display_text.clear();
            self.coach.context_kind = CoachContextKind::Draft;
            self.coach.save_to_node = false;
            return;
        };
        let mut draft_moves = Vec::new();
        for nid in self.game.tree.nodes_from_root(self.game.current) {
            let node = self.game.tree.node(nid);
            if node.depth > cmp.origin_depth
                && let Some(mv) = node.primary_move()
            {
                draft_moves.push(mv.to_gtp());
            }
        }
        let profile = resolve_prompt_profile(&self.config.coach);
        let audience = self.config.coach.audience_level;
        let ctx = DraftCoachContext {
            origin_depth: cmp.origin_depth,
            current_depth: cmp.current_depth,
            actual_move_gtp: cmp.actual_move_gtp.clone(),
            draft_moves,
            actual_score_lead: cmp.actual_score_lead,
            draft_score_lead: cmp.draft_score_lead,
            delta_vs_actual: cmp.delta_vs_actual,
            ai_best_gtp: cmp.ai_best_gtp.clone(),
            delta_vs_ai: cmp.delta_vs_ai,
            audience,
        };
        let fmt_opt = |v: Option<f64>| v.map(|x| format!("{x:+.1}")).unwrap_or_else(|| "-".into());
        let summary = format!(
            "第 {} 手 → #{} · 实战 {} · 试下 {}（差值 {}）",
            cmp.origin_depth,
            cmp.current_depth,
            fmt_opt(cmp.actual_score_lead),
            fmt_opt(cmp.draft_score_lead),
            fmt_opt(cmp.delta_vs_actual)
        );
        let grounded = collect_grounded_coords_draft(&ctx);
        let sys = coach_system_prompt_for(
            &self.config.coach.prompt_lang,
            CoachPromptProfile::GeneralLlm,
            audience,
        );
        let usr = build_draft_prompt_for(&ctx, profile, &self.config.coach.prompt_lang);
        self.dispatch_contextual_coach_job(
            CoachContextKind::Draft,
            "试下推演对比讲解".into(),
            summary,
            None,
            sys,
            usr,
            grounded,
            "已生成试下对比摘要（未启用 LLM 后端）",
            "正在生成试下对比讲解…",
        );
    }

    /// Context-aware smart explain shortcut: picks the right coach flow for the active mode.
    pub(crate) fn explain_context_smart(&mut self) {
        if self.dojo.board_mode && self.dojo.active_problem.is_some() {
            self.explain_dojo_problem();
        } else if self.joseki.explore_mode || self.joseki.drill.is_some() {
            self.explain_joseki_context();
        } else if self.game.is_in_draft() {
            self.explain_draft_comparison();
        } else if self.game.current != self.game.tree.root {
            self.explain_current_move();
        } else {
            self.explain_top_picks();
        }
    }

    /// Generate an AI Coach diagnostic letter for `self.assessment.latest_report`
    /// (always sets an immediate offline baseline summary when LLM is disabled).
    pub(crate) fn request_assessment_coach_diagnosis(&mut self) {
        let Some(rec) = self.assessment.latest_report.clone() else {
            return;
        };
        let is_zh = matches!(
            self.config.general.parsed_lang(),
            kata_core::Lang::ZhCn | kata_core::Lang::ZhTw
        );
        let offline = kata_core::offline_assessment_diagnosis(&rec, is_zh);
        self.assessment.coach_diag_text = offline.clone();
        if let Some(r) = self.assessment.latest_report.as_mut() {
            r.coach_summary = Some(offline.clone());
        }
        if let Some(p) = self
            .rating
            .profile
            .assessments
            .iter_mut()
            .find(|a| a.id == rec.id)
        {
            p.coach_summary = Some(offline.clone());
        }
        self.save_rating_profile();

        if self.config.coach.backend == CoachBackend::Disabled {
            self.assessment.coach_diag_running = false;
            self.set_status_bi(
                "已生成离线测评诊断报告（未启用 LLM 后端）",
                "Generated offline assessment diagnosis (LLM disabled)",
            );
            return;
        }
        if self.is_ogs_analysis_blocked() {
            self.set_status(self.ogs_lock_message());
            return;
        }
        let audience = self.config.coach.audience_level;
        let sys = coach_system_prompt_for(
            &self.config.coach.prompt_lang,
            CoachPromptProfile::GeneralLlm,
            audience,
        );
        let weak_list: Vec<&str> = rec
            .weaknesses
            .iter()
            .map(|d| if is_zh { d.label_zh() } else { d.label_en() })
            .collect();
        let usr = if is_zh {
            format!(
                "请以专业围棋教练口吻，根据以下测评数据为棋手撰写一段 150-260 字的诊断书与针对性训练建议（避免空话，不要编造未出现的坐标）：\n\
                - 测评方式：{}\n\
                - 预估段级位：{}（区间 {}，{}，样本 {}）\n\
                - 五维能力：布局 {:.0}、战斗 {:.0}、大局 {:.0}、官子 {:.0}、稳定 {:.0}\n\
                - 平均目损：{}\n\
                - 首选吻合度：{}\n\
                - 百手大恶手：{}\n\
                - 重点短板：{}\n",
                rec.mode.label_zh(),
                rec.estimated_rank_zh,
                rec.band_zh,
                rec.confidence.label_zh(),
                rec.sample_count,
                rec.radar.opening,
                rec.radar.fighting,
                rec.radar.whole_board,
                rec.radar.endgame,
                rec.radar.stability,
                rec.avg_acpl.map(|v| format!("{v:.2} 目")).unwrap_or_else(|| "无".into()),
                rec.top1_rate.map(|v| format!("{:.1}%", v * 100.0)).unwrap_or_else(|| "无".into()),
                rec.blunders_per_100.map(|v| format!("{v:.1} 次")).unwrap_or_else(|| "无".into()),
                if weak_list.is_empty() { "较均衡".into() } else { weak_list.join("、") },
            )
        } else {
            format!(
                "As a Go coach, write a concise 120-200 word strength diagnosis and training plan strictly grounded in:\n\
                - Mode: {}\n\
                - Rank: {} (range {}, {}, {} samples)\n\
                - 5-axis radar: Opening {:.0}, Fighting {:.0}, Whole-board {:.0}, Endgame {:.0}, Stability {:.0}\n\
                - Avg loss: {}\n\
                - Top-1 match: {}\n\
                - Blunders/100: {}\n\
                - Focus areas: {}\n",
                rec.mode.label_en(),
                rec.estimated_rank_en,
                rec.band_en,
                rec.confidence.label_en(),
                rec.sample_count,
                rec.radar.opening,
                rec.radar.fighting,
                rec.radar.whole_board,
                rec.radar.endgame,
                rec.radar.stability,
                rec.avg_acpl.map(|v| format!("{v:.2}")).unwrap_or_else(|| "N/A".into()),
                rec.top1_rate.map(|v| format!("{:.1}%", v * 100.0)).unwrap_or_else(|| "N/A".into()),
                rec.blunders_per_100.map(|v| format!("{v:.1}")).unwrap_or_else(|| "N/A".into()),
                if weak_list.is_empty() { "balanced".into() } else { weak_list.join(", ") },
            )
        };
        self.assessment.coach_diag_running = true;
        self.dispatch_contextual_coach_job(
            CoachContextKind::AssessmentDiagnosis,
            "围棋水平测评诊断".into(),
            offline,
            None,
            sys,
            usr,
            Vec::new(),
            "已生成离线测评诊断报告（未启用 LLM 后端）",
            "正在生成 AI 教练水平诊断书…",
        );
    }
}
