//! Coach (讲棋) controller state: offline geometric facts & verdict + optional
//! streaming LLM job dispatch (ZERO `cpui`).

use kata_ai::{
    COACH_PROMPT_VERSION, CoachMoveFacts, ExplainPromptContext, PickPromptContext, VerdictGrade,
    best_point_note, build_explain_prompt, build_pick_prompt, clean_coach_text,
    clean_coach_text_live, coach_system_prompt, compute_move_facts, coord_ok, hand_verdict,
    pick_prefill, verdict_lead,
};
use kata_core::{CoachBackend, CoachConfig, Color, Move, NodeId};
use kata_engine::{CoachRequest, redact_secrets};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::controller::AppController;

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
    /// Cancel any in-flight coach stream safely.
    pub(crate) fn cancel_coach(&mut self) {
        if let Some(cancel) = self.coach.cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        self.coach.running = false;
        self.coach.pending_job = None;
        self.coach.active_node = None;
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
        if self.coach.saved_game_gen != self.game.game_gen {
            self.coach.saved_entries.clear();
            self.coach.saved_game_gen = self.game.game_gen;
        }
        let node_id = self.game.current;
        let node = self.game.tree.node(node_id);
        let Some(mv) = node.primary_move() else {
            self.coach.title = "当前为根局面".into();
            self.coach.facts = None;
            self.coach.verdict = None;
            self.coach.verdict_text = "请先落子或推进至某一手再讲解。".into();
            self.coach.display_text.clear();
            self.coach.last_error = None;
            return;
        };
        let Some(coord) = mv.coords else {
            self.coach.title = format!("第 {} 手 · 停一手", node.depth);
            self.coach.facts = None;
            self.coach.verdict = None;
            self.coach.verdict_text = "本手为停一手（虚着），无局部接触事实。".into();
            self.coach.display_text.clear();
            self.coach.last_error = None;
            return;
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
            return;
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
            return;
        }

        let cancel = Arc::new(AtomicBool::new(false));
        self.coach.next_job_epoch = self.coach.next_job_epoch.wrapping_add(1);
        let job_epoch = self.coach.next_job_epoch;
        let mut req = CoachRequest::new(system_prompt, user_prompt);
        req.prefill = lead.clone();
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
            prefill: Some(lead.to_string()),
        });
        self.set_status("正在生成讲棋解说…");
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
        let mut req = CoachRequest::new(
            coach_system_prompt(&self.config.coach.prompt_lang),
            build_pick_prompt(&facts, &ctx),
        );
        req.prefill = prefill.clone();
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
            prefill: Some(prefill),
        });
        self.set_status("正在讲解推荐落点…");
    }

    /// Consume one streaming chunk emitted from the background coach worker.
    /// Drops stale chunks whose `(game_gen, node_id)` no longer match.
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
                self.coach.saved_entries.insert(node_id, assembled);
            }
            self.set_status("讲棋解说完成");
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
