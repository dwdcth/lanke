//! Analysis orchestration: query builders for standard / extra / equalize /
//! sweep / alternative / ponder analyses, whole-game re-analysis, AI move
//! generation, and the `EngineEvent` application state machine. Split out of
//! `controller.rs` to keep files focused (child module of `controller`, so it
//! can reach the controller's private helpers).

use kata_ai::{AiMoveDecision, AiMovePlan};
use kata_core::{
    AppMode, Move, NodeId, PRIORITY_ALTERNATIVES, PRIORITY_DEFAULT, PRIORITY_EQUALIZE,
    PRIORITY_EXTRA_ANALYSIS, PRIORITY_GAME_ANALYSIS, PRIORITY_SWEEP,
};
use kata_engine::{EngineEvent, EngineStatus, QueryOptions};

use crate::controller::{
    AppController, EngineRecovery, PendingAiQuery, SetupPositionState, SoundEffect,
};

/// Outcome of one AI move attempt.
pub(crate) enum AiStep {
    /// A move was played; contains the new node.
    Played(NodeId),
    /// An engine query was sent; the run continues from `on_analysis_result`.
    Queried,
    /// The run stopped (error, illegal move, game over).
    Stopped,
}

impl AppController {
    // ------------------------------------------------------------------
    // Analysis request helpers
    // ------------------------------------------------------------------

    pub(crate) fn base_options(&self, fast: bool) -> QueryOptions {
        let mut opts = QueryOptions::standard();
        opts.analyze_fast = fast;
        if self
            .game
            .players
            .iter()
            .any(|p| p.is_ai() && matches!(p.subtype.as_str(), "ai:simple" | "ai:settle"))
        {
            opts.include_moves_ownership = Some(true);
        }
        opts
    }

    /// Request an analysis of `node`. Returns false (with a status message)
    /// when no engine is available.
    pub fn request_node_analysis(&mut self, node: NodeId, opts: QueryOptions) -> bool {
        if self.is_ogs_analysis_blocked() {
            self.set_status(self.ogs_lock_message());
            return false;
        }
        let has_sink = self.sink.is_some() || self.epoch_sink.is_some();
        if !self.ensure_engine() {
            if !has_sink || self.status_message.is_empty() {
                self.set_status_bi("引擎未启动，无法分析", "Engine stopped; cannot analyze");
            }
            return false;
        }
        let engine = self.engine.clone().expect("engine ensured");
        let requested_visits = opts.visits;
        let requested_fast = opts.analyze_fast;
        match engine.request_analysis(&self.game.tree, node, opts, None) {
            Ok(_) => {
                self.queries_remaining = self.queries_remaining.saturating_add(1);
                // Track the highest requested visit count so `Extra` (A)
                // cumulatively adds visits: 500 -> 1000 -> 1500 (P0-9).
                // M5-27: `visits=None` resolves exactly like the engine does
                // (engine.py:476-479): fast analyses use `fast_visits` when
                // set, everything else `max_visits`.
                let requested = match requested_visits {
                    Some(v) => v,
                    None => {
                        if requested_fast && self.config.engine.fast_visits > 0 {
                            self.config.engine.fast_visits
                        } else {
                            self.config.engine.max_visits
                        }
                    }
                };
                let tree_node = self.game.tree.node_mut(node);
                tree_node.analysis_visits_requested =
                    requested.max(tree_node.analysis_visits_requested);
                true
            }
            Err(e) => {
                self.set_status_bi(
                    format!("分析请求失败: {e}"),
                    format!("Analysis request failed: {e}"),
                );
                false
            }
        }
    }

    /// Standard "analyze this position" query for one node.
    pub fn analyze_node(&mut self, node: NodeId, fast: bool, priority: i32) -> bool {
        let mut opts = self.base_options(fast);
        opts.priority = priority;
        opts.region_of_interest = self.game.region_of_interest;
        self.request_node_analysis(node, opts)
    }

    /// Analyze the current position (used after navigation / mode switches).
    pub fn analyze_current(&mut self, fast: bool) -> bool {
        let node = self.game.current;
        self.analyze_node(node, fast, PRIORITY_DEFAULT)
    }

    /// Analyze every node in the tree (used on SGF load and re-analyze).
    pub fn analyze_all_nodes(&mut self, fast: bool, even_if_present: bool) {
        let nodes = self.game.tree.nodes_in_tree();
        for node in nodes {
            if !even_if_present && self.game.tree.node(node).analysis.exists() {
                continue;
            }
            self.analyze_node(node, fast, PRIORITY_GAME_ANALYSIS);
        }
    }

    pub(crate) fn request_ponder(&mut self) -> bool {
        if self.is_ogs_analysis_blocked() {
            self.pondering = false;
            self.set_status(self.ogs_lock_message());
            return false;
        }
        let node = self.game.current;
        let mut opts = self.base_options(false);
        opts.ponder = true;
        opts.priority = PRIORITY_EXTRA_ANALYSIS;
        opts.time_limit = false;
        opts.region_of_interest = self.game.region_of_interest;
        self.request_node_analysis(node, opts)
    }

    /// Re-analyze the current node with more visits ("Extra analysis").
    pub(crate) fn analyze_extra_visits(&mut self) {
        let node = self.game.current;
        let visits =
            self.game.tree.node(node).analysis_visits_requested + self.config.engine.max_visits;
        let mut opts = self.base_options(false);
        opts.visits = Some(visits);
        opts.priority = PRIORITY_EXTRA_ANALYSIS;
        opts.time_limit = false;
        opts.region_of_interest = self.game.region_of_interest;
        let visits_str = visits.to_string();
        if self.request_node_analysis(node, opts) {
            self.set_status_bi(
                format!("追加分析: {visits_str} 计算量"),
                format!("Extra analysis: {visits_str} visits"),
            );
        }
    }

    /// "Equalize": bring every analyzed candidate of the current node up to
    /// the same visit count by re-querying each move individually.
    pub(crate) fn analyze_equalize(&mut self) {
        let node = self.game.current;
        let analysis = &self.game.tree.node(node).analysis;
        if !analysis.is_complete() {
            self.set_status_bi(
                "请先等待当前分析完成",
                "Wait for current analysis to finish first",
            );
            return;
        }
        let visits = analysis
            .moves
            .values()
            .map(|m| m.visits)
            .max()
            .unwrap_or(self.config.engine.fast_visits as u64);
        let targets: Vec<(String, u64)> = analysis
            .moves
            .values()
            .map(|m| (m.move_gtp.clone(), m.visits))
            .collect();
        for (gtp, current_visits) in targets {
            if current_visits >= visits {
                continue;
            }
            if let Ok(mv) = Move::from_gtp(&gtp, self.game.next_player()) {
                let mut opts = self.base_options(false);
                opts.visits = Some(visits as u32);
                opts.priority = PRIORITY_EQUALIZE;
                opts.time_limit = false;
                opts.next_move = Some(mv);
                self.request_node_analysis(node, opts);
            }
        }
        self.set_status_bi(
            format!("均衡分析: {visits} 计算量"),
            format!("Equalizing analysis: {visits} visits"),
        );
    }

    /// "Sweep": quickly analyze every plausible move from the current node.
    pub(crate) fn analyze_sweep(&mut self) {
        let node = self.game.current;
        let next = self.game.next_player();
        let size = self.game.tree.board_size;
        let occupied: Vec<kata_core::Coord> = self
            .game
            .board
            .stones()
            .into_iter()
            .filter_map(|m| m.coords)
            .collect();
        let policy = self.game.tree.node(node).analysis.policy.clone();
        let policy_grid = policy.as_ref().map(|p| kata_core::var_to_grid(p, size));
        let mut candidates: Vec<(f32, Move)> = Vec::new();
        for y in 0..size.y {
            for x in 0..size.x {
                let coord = kata_core::Coord::new(x, y);
                if occupied.contains(&coord) {
                    continue;
                }
                let prob = match policy_grid.as_ref() {
                    // With policy data only consider positive-policy points.
                    Some(grid) => {
                        let p = grid[y as usize][x as usize];
                        if p < 0.0 {
                            continue;
                        }
                        p
                    }
                    // Without policy data sweep every open intersection.
                    None => 0.0,
                };
                candidates.push((prob, Move::play(next, x, y)));
            }
        }
        candidates.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let visits = self.config.engine.fast_visits;
        for (_, mv) in candidates {
            let mut opts = self.base_options(false);
            opts.visits = Some(visits);
            opts.priority = PRIORITY_SWEEP;
            opts.time_limit = false;
            opts.next_move = Some(mv);
            self.request_node_analysis(node, opts);
        }
        self.set_status_bi(
            format!("扫描分析: {visits} 计算量"),
            format!("Sweep analysis: {visits} visits"),
        );
    }

    /// "Find alternatives": re-analyze the position while avoiding known moves.
    pub(crate) fn analyze_alternatives(&mut self) {
        let node = self.game.current;
        let mut opts = self.base_options(false);
        opts.priority = PRIORITY_ALTERNATIVES;
        opts.time_limit = false;
        opts.find_alternatives = true;
        self.request_node_analysis(node, opts);
        self.set_status_bi("寻找替代着法", "Searching alternative moves");
    }

    pub(crate) fn stop_all_analysis(&mut self) {
        self.pondering = false;
        self.selfplaying = false;
        self.coach.waiting_for_review_before_batch = false;
        self.clear_pending_ai();
        // A stopped engine cannot feed the setup-position self-play driver.
        self.setup_position = None;
        if let Some(engine) = &self.engine {
            engine.stop_pondering();
            // Bulk-cancel every outstanding query, whole-game queues too.
            engine.terminate_all();
        }
        self.set_status_bi("已停止分析", "Analysis stopped");
    }

    pub(crate) fn reset_current_analysis(&mut self) {
        let node = self.game.current;
        if let Some(engine) = &self.engine {
            engine.terminate_node_queries(node);
        }
        self.game.tree.node_mut(node).analysis.clear();
        self.analyze_node(node, false, PRIORITY_DEFAULT);
        self.set_status_bi("已重置当前分析", "Current analysis reset");
    }

    /// Re-analyze the whole game (optionally only mistakes / a move range).
    /// M7-09: priority is the literal `-1_000_000` (game.py:637) and the move
    /// range filter uses `depth - 1` — the popup's move numbers count the
    /// played move, so move n lives at depth n+1 (game.py:631,
    /// `node.depth - 1 not in range(a, b + 1)`, inclusive bounds).
    pub(crate) fn reanalyze_game(
        &mut self,
        visits: u32,
        mistakes_only: bool,
        move_range: Option<(usize, usize)>,
    ) {
        if self.is_ogs_analysis_blocked() {
            self.set_status(self.ogs_lock_message());
            return;
        }
        // Upstream swaps a reversed range (game.py:616-617).
        let move_range = move_range.map(|(a, b)| if b < a { (b, a) } else { (a, b) });
        let nodes = self.game.tree.nodes_in_tree();
        let threshold = self.mistake_threshold();
        for node in nodes {
            let tree_node = self.game.tree.node(node);
            let depth = tree_node.depth;
            if let Some((start, end)) = &move_range
                // Signed: the root (depth 0) counts as move -1 and is never
                // inside a popup range.
                && !((depth as isize - 1) >= *start as isize && (depth as isize - 1) <= *end as isize)
            {
                continue;
            }
            let mut max_loss = tree_node
                .primary_move()
                .and_then(|_| self.game.tree.points_lost(node))
                .unwrap_or(0.0);
            for &child in &tree_node.children {
                if let Some(loss) = self.game.tree.points_lost(child) {
                    max_loss = max_loss.max(loss);
                }
            }
            if mistakes_only && max_loss <= threshold {
                continue;
            }
            let mut opts = self.base_options(false);
            opts.visits = Some(visits);
            opts.priority = -1_000_000; // PRIORITY literal (game.py:637)
            opts.time_limit = false;
            opts.report_every = None;
            if self.request_node_analysis(node, opts) {
                self.force_overwrite_nodes.insert(node);
            }
        }
        match move_range {
            Some((a, b)) => self.set_status_bi(
                format!("区间分析 {a}-{b}: {visits} 计算量"),
                format!("Analyzing moves {a}-{b}: {visits} visits"),
            ),
            None => self.set_status_bi(
                format!("整局分析: {visits} 计算量"),
                format!("Analyzing full game: {visits} visits"),
            ),
        }
    }

    pub(crate) fn mistake_threshold(&self) -> f64 {
        self.config
            .trainer
            .eval_thresholds
            .iter()
            .rev()
            .nth(3)
            .copied()
            .unwrap_or(1.5)
    }

    // ------------------------------------------------------------------
    // AI move generation
    // ------------------------------------------------------------------

    /// Safety bound for one selfplay run (4x the board area in moves).
    fn selfplay_cap(&self) -> usize {
        (self.game.tree.board_size.x as usize * self.game.tree.board_size.y as usize) * 4
    }

    /// One AI move attempt: plan, play a ready decision, or send the query.
    fn ai_move_once(&mut self, node: NodeId) -> AiStep {
        let next = self.game.next_player();
        let info = self.game.player_info(next).clone();
        let mut strategy_key = info.strategy_key().to_string();
        // M6-22: custom configs may refer to a removed strategy — fall back
        // to `ai:default` and keep playing (upstream `generate_ai_move`,
        // ai.py:1731-1735).
        if self.ai_registry.get(&strategy_key).is_none() {
            let unknown = strategy_key;
            strategy_key = "ai:default".to_string();
            self.set_status_bi(
                format!("未知 AI 策略 {unknown}，回退 ai:default"),
                format!("Unknown AI strategy {unknown}; falling back to ai:default"),
            );
        }
        let mut settings = self.config.ai.settings_for(&strategy_key);
        if strategy_key == "ai:p:rank"
            && let Some(kyu) = self.rating.campaign_ai_kyu_override
            && let Some(obj) = settings.as_object_mut()
        {
            obj.insert("kyu_rank".into(), serde_json::json!(kyu));
        }
        if strategy_key == "ai:human"
            && let Some(profile) = &self.rating.campaign_human_profile_override
            && let Some(obj) = settings.as_object_mut()
        {
            obj.insert("human_sl_profile".into(), serde_json::json!(profile));
        }
        // P0-6 preflight: a human-model strategy without a configured model
        // fails cleanly instead of deep inside the engine.
        let uses_human_model = self
            .ai_registry
            .list_metadata()
            .iter()
            .any(|m| m.key == strategy_key && m.uses_human_model);
        if uses_human_model
            && self
                .engine
                .as_ref()
                .is_some_and(|e| e.capabilities().human_model_configured == Some(false))
        {
            let label = kata_core::tr(self.config.general.parsed_lang(), &strategy_key);
            self.set_status_bi(
                format!("AI 策略 {label} 需要人类模型，但引擎未配置"),
                format!("AI strategy {label} requires a human model"),
            );
            self.clear_pending_ai();
            self.selfplaying = false;
            return AiStep::Stopped;
        }
        // Wait for complete standard analysis when a non-extra-query strategy
        // already has partial results in flight (do not block Ready mock
        // strategies whose nodes have no analysis at all).
        let needs_extra_query = self
            .ai_registry
            .get(&strategy_key)
            .is_some_and(|s| s.metadata().needs_extra_query);
        if !needs_extra_query {
            let analysis = &self.game.tree.node(node).analysis;
            if analysis.exists() && !analysis.is_complete() {
                self.pending_ai_node = Some(node);
                self.set_status_bi("AI 思考中…", "AI thinking…");
                return AiStep::Queried;
            }
        }
        let mut rng = rand::thread_rng();
        match self
            .ai_registry
            .plan_move(&strategy_key, &self.game, node, &settings, &mut rng)
        {
            Ok(AiMovePlan::Ready(decision)) => {
                self.pending_ai_node = None;
                self.play_ai_decision(node, decision)
            }
            Ok(AiMovePlan::NeedQuery { opts, .. }) => {
                self.pending_ai_node = None;
                if !self.ensure_engine() {
                    self.set_status_bi(
                        "引擎未启动，无法生成 AI 着法",
                        "Engine stopped; cannot generate AI move",
                    );
                    self.selfplaying = false;
                    return AiStep::Stopped;
                }
                let request_id = self.next_ai_request_id();
                let engine = self.engine.clone().expect("engine ensured");
                match engine.request_analysis(&self.game.tree, node, opts, Some(request_id)) {
                    Ok(_) => {
                        self.pending_ai_query = Some(PendingAiQuery {
                            request_id,
                            node,
                            player_color: next,
                            strategy_key,
                        });
                        AiStep::Queried
                    }
                    Err(e) => {
                        self.set_status_bi(
                            format!("AI 分析请求失败: {e}"),
                            format!("AI query failed: {e}"),
                        );
                        AiStep::Stopped
                    }
                }
            }
            Err(kata_ai::AiError::AnalysisMissing) => {
                // Non-extra-query strategies (including `ai:default`) depend on
                // KataGo's async analysis of `node`: queue it if needed and
                // resume automatically once `on_analysis_result` completes.
                let already_requested = self.game.tree.node(node).analysis_visits_requested > 0
                    && self.queries_remaining > 0;
                if !already_requested && !self.analyze_node(node, false, PRIORITY_DEFAULT) {
                    self.pending_ai_node = None;
                    self.selfplaying = false;
                    return AiStep::Stopped;
                }
                self.pending_ai_node = Some(node);
                self.set_status_bi("AI 思考中…", "AI thinking…");
                AiStep::Queried
            }
            Err(e) => {
                self.pending_ai_node = None;
                self.selfplaying = false;
                self.set_status_bi(
                    format!("AI 策略错误: {e}"),
                    format!("AI strategy error: {e}"),
                );
                AiStep::Stopped
            }
        }
    }

    /// Play a chosen AI decision on the board. Returns the new child node.
    /// M6-22: a decision computed for a node we have since navigated away
    /// from is DISCARDED — upstream returns `played_node = None` with
    /// "Discarding AI move: position changed" and never grafts a branch
    /// (ai.py:1746-1748).
    pub(crate) fn play_ai_decision(&mut self, node: NodeId, decision: AiMoveDecision) -> AiStep {
        self.clear_pending_ai();
        if self.status_message == "AI 思考中…" {
            self.status_message.clear();
        }
        if self.game.current != node {
            self.set_status_bi(
                format!("AI 着法已丢弃（局面已变化）: {}", decision.mv.to_gtp()),
                format!("Discarding AI move (position changed): {}", decision.mv.to_gtp()),
            );
            self.selfplaying = false;
            return AiStep::Stopped;
        }
        let before_prisoners = self.game.board.prisoners_black + self.game.board.prisoners_white;
        let is_pass = decision.mv.is_pass();
        let child = match self.game.play(decision.mv, false) {
            Ok(child) => {
                if !is_pass && !self.selfplaying {
                    let after_prisoners =
                        self.game.board.prisoners_black + self.game.board.prisoners_white;
                    self.push_sound(if after_prisoners > before_prisoners {
                        SoundEffect::Capture
                    } else {
                        SoundEffect::Stone
                    });
                }
                Some(child)
            }
            Err(e) => {
                self.set_status_bi(
                    format!("AI 落子非法: {e}"),
                    format!("Illegal AI move: {e}"),
                );
                None
            }
        };
        let Some(child) = child else {
            self.selfplaying = false;
            return AiStep::Stopped;
        };
        self.game.tree.node_mut(child).ai_thoughts = decision.thoughts;
        let ai_color = self
            .game
            .tree
            .node(child)
            .primary_move()
            .map(|m| m.player.as_str())
            .unwrap_or("?");
        self.engine_log.push(
            crate::controller::EngineLogCategory::Play,
            format!("AI {ai_color} -> {}", decision.mv.to_gtp()),
            None,
        );
        self.after_move_played(child);
        if self.game.end_result().is_some() {
            self.selfplaying = false;
            return AiStep::Stopped;
        }
        if !self.selfplaying {
            self.maybe_trigger_ai_turn();
        }
        AiStep::Played(child)
    }

    /// Ask the current player's AI strategy for a move at `node`.
    pub fn request_ai_move(&mut self, node: NodeId) {
        if self.is_ogs_analysis_blocked() {
            self.selfplaying = false;
            self.set_status(self.ogs_lock_message());
            return;
        }
        if self.selfplaying {
            // Drive Ready strategies iteratively (no recursion); a needed
            // engine query returns and continues from `on_analysis_result`.
            let cap = self.selfplay_cap();
            let mut node = node;
            for _ in 0..cap {
                match self.ai_move_once(node) {
                    AiStep::Played(child) => node = child,
                    AiStep::Queried => return,
                    AiStep::Stopped => break,
                }
            }
            self.selfplaying = false;
            self.set_status_bi("自弈已结束", "Self-play finished");
        } else {
            self.ai_move_once(node);
        }
    }

    /// In Play mode, hand the turn to the AI when it is its move.
    pub fn maybe_trigger_ai_turn(&mut self) {
        if self.is_ogs_analysis_blocked() {
            return;
        }
        if self.mode != AppMode::Play
            || self.pending_ai_query.is_some()
            || self.pending_ai_node.is_some()
            || self.selfplaying
            || self.joseki.drill.is_some()
            || self.joseki.explore_mode
            || self.dojo.board_mode
            || self.game.is_in_draft()
            || self.setup_position.is_some()
            || self.game.end_result().is_some()
            || !self
                .game
                .tree
                .ordered_children(self.game.current)
                .is_empty()
        {
            return;
        }
        let next = self.game.next_player();
        if self.game.player_info(next).is_ai() {
            self.request_ai_move(self.game.current);
        }
    }

    // ------------------------------------------------------------------
    // Engine events
    // ------------------------------------------------------------------

    pub fn handle_engine_event(&mut self, event: EngineEvent) {
        if self.is_ogs_analysis_blocked() {
            return;
        }
        match event {
            EngineEvent::AnalysisResult {
                query_id,
                node_id,
                generation,
                response,
                partial,
                refine_move,
                find_alternatives,
                region_of_interest,
                ai_request_id,
                ..
            } => {
                if self.on_dojo_analysis_result(&query_id, &response, partial) {
                    return;
                }
                if self.on_joseki_health_result(&query_id, &response, partial) {
                    return;
                }
                if self.on_l2_backfill_result(&query_id, &response, partial) {
                    return;
                }
                if self.on_assessment_analysis_result(&query_id, &response, partial) {
                    return;
                }
                self.on_analysis_result(
                    node_id,
                    generation,
                    *response,
                    partial,
                    refine_move,
                    region_of_interest,
                    ai_request_id,
                    find_alternatives,
                );
            }
            EngineEvent::QueryError {
                query_id,
                message,
                ai_request_id,
                ..
            } => {
                if self.dojo.pending_queries.remove(&query_id).is_some() {
                    let cur_epoch = self.dojo.problem_epoch;
                    let cur_eng = self.engine_instance_epoch;
                    self.dojo.judging = self
                        .dojo
                        .pending_queries
                        .values()
                        .any(|p| p.problem_epoch == cur_epoch && p.engine_epoch == cur_eng);
                    self.dojo.last_error = Some(message);
                    self.bump_board();
                    return;
                }
                if self.joseki.pending_health_queries.remove(&query_id).is_some() {
                    let cur_gen = self.game.game_gen;
                    let cur_node = self.game.current;
                    let cur_eng = self.engine_instance_epoch;
                    self.joseki.health_checking = self
                        .joseki
                        .pending_health_queries
                        .values()
                        .any(|(_, _, g, n, e)| *g == cur_gen && *n == cur_node && *e == cur_eng);
                    self.joseki.last_error = Some(message);
                    self.bump_board();
                    return;
                }
                if self.on_l2_backfill_query_error(&query_id, &message) {
                    return;
                }
                if self.on_assessment_query_error(&query_id, &message) {
                    return;
                }
                if let Some(id) = ai_request_id
                    && self
                        .pending_ai_query
                        .as_ref()
                        .is_some_and(|q| q.request_id == id)
                {
                    self.pending_ai_query = None;
                }
                self.pending_ai_node = None;
                self.engine_log.push(
                    crate::controller::EngineLogCategory::Error,
                    format!("Query error ({query_id:?}): {message}"),
                    None,
                );
                self.set_status_bi(
                    format!("分析错误: {message}"),
                    format!("Analysis error: {message}"),
                );
            }
            EngineEvent::StatusChanged { status, .. } => {
                let cat = if matches!(status, EngineStatus::Error(_)) {
                    crate::controller::EngineLogCategory::Error
                } else {
                    crate::controller::EngineLogCategory::Info
                };
                self.engine_log
                    .push(cat, format!("Status -> {status:?}"), None);
                self.engine_status = status;
            }
            EngineEvent::EngineError {
                message,
                code,
                engine_type,
                allow_recovery,
            } => {
                self.engine_log.push(
                    crate::controller::EngineLogCategory::Error,
                    format!("Engine error ({engine_type}): {message}"),
                    code.clone(),
                );
                let bf_interrupted = self.records.l2_backfill.active.then_some((
                    self.records.l2_backfill.completed_games,
                    self.records.l2_backfill.total_games,
                ));
                self.pondering = false;
                self.coach.waiting_for_review_before_batch = false;
                self.stop_db_l2_backfill();
                self.stop_assessment_scan();
                self.clear_pending_ai();
                self.engine_status = EngineStatus::Error(message.clone());
                if engine_type.trim().eq_ignore_ascii_case("local")
                    && !self.eigen_fallback_attempted
                    && kata_engine::is_opencl_failure(&message, code.as_deref())
                    && let Some((_, portable_val)) =
                        kata_engine::local::find_eigen_fallback_for_config(
                            &self.config.engine.katago,
                        )
                {
                    self.eigen_fallback_attempted = true;
                    self.teardown_engine();
                    self.config.engine.katago = portable_val;
                    self.persist_config();
                    self.set_status_bi(
                        "检测到 OpenCL 不可用，已自动切换为内置 Eigen AVX2 CPU 引擎",
                        "OpenCL unavailable — switched to bundled Eigen AVX2 CPU engine",
                    );
                    if self.ensure_engine() {
                        self.analyze_current(true);
                    }
                    return;
                }
                if allow_recovery && self.config.engine.allow_recovery {
                    let kind = if engine_type.trim().eq_ignore_ascii_case("remote") {
                        crate::controller::EngineRecoveryKind::RemoteDisconnected
                    } else {
                        crate::controller::EngineRecoveryKind::Crashed
                    };
                    self.engine_recovery = Some(EngineRecovery {
                        kind,
                        message,
                        code,
                        engine_type,
                        allow_recovery: true,
                    });
                } else if let Some((done, total)) = bf_interrupted {
                    self.set_status_bi(
                        format!("引擎错误导致 AI 补算中断（已完成 {done}/{total} 局）：{message}"),
                        format!("AI backfill interrupted by engine error ({done}/{total}): {message}"),
                    );
                } else {
                    self.set_status_bi(
                        format!("引擎错误: {message}"),
                        format!("Engine error: {message}"),
                    );
                }
            }
            EngineEvent::StderrLine(line) => {
                let lower = line.to_ascii_lowercase();
                if lower.contains("error") || lower.contains("warn") || lower.contains("fail") {
                    self.engine_log.push(
                        crate::controller::EngineLogCategory::Warning,
                        line,
                        None,
                    );
                } else if self.engine_log.show_raw {
                    self.engine_log.push(
                        crate::controller::EngineLogCategory::Raw,
                        "stderr",
                        Some(line),
                    );
                }
            }
            EngineEvent::QueriesRemaining(n) => {
                self.on_l2_backfill_queue_count(n);
                self.on_assessment_queue_count(n);
                let bf_pending = self.records.l2_backfill.pending_queries.len()
                    + self.assessment.scan.pending_queries.len();
                self.queries_remaining = n.saturating_sub(bf_pending);
            }
            EngineEvent::RemoteWarning(message) => {
                self.engine_log.push(
                    crate::controller::EngineLogCategory::Warning,
                    format!("Remote warning: {message}"),
                    None,
                );
                // Remote engines report transient trouble (rate limits etc.)
                // without dying — surface it in the status line only.
                self.set_status_bi(
                    format!("远程引擎警告: {message}"),
                    format!("Remote engine warning: {message}"),
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn on_analysis_result(
        &mut self,
        node_id: NodeId,
        generation: u64,
        response: kata_core::AnalysisResponse,
        partial: bool,
        refine_move: Option<Move>,
        region_of_interest: Option<kata_core::RegionOfInterest>,
        ai_request_id: Option<u64>,
        find_alternatives: bool,
    ) {
        // Kernel OGS hard lock: drop any late in-flight analysis even after teardown_engine().
        if self.is_ogs_analysis_blocked() {
            return;
        }
        // Discard results from a previous game / terminated generation, and veto
        // post-teardown results even after `self.engine` becomes `None`.
        match &self.engine {
            Some(engine) if generation != engine.generation() => return,
            None if self.engine_instance_epoch > 0 => return,
            _ => {}
        }
        // Bounds guard: `exit_draft` / tree replacements can shrink `nodes`
        // while an older query is still in flight.
        if node_id.0 >= self.game.tree.nodes.len() {
            return;
        }
        // A pending-AI query result feeds ONLY the strategy selection: it must
        // never overwrite `node.analysis` (P0-6).
        let pending_ai = ai_request_id.is_some_and(|id| {
            self.pending_ai_query
                .as_ref()
                .is_some_and(|q| q.request_id == id && q.node == node_id)
        });
        if !pending_ai {
            let additional_moves = find_alternatives;
            // Never let a lower-visit non-refine/ROI/alternatives result
            // clobber a higher-visit node analysis, EXCEPT when an explicit
            // `reanalyze_game` request queued this node.
            let incoming_visits = response.root_info.as_ref().map_or(0, |r| r.visits);
            let existing_visits = self.game.tree.node(node_id).analysis.root_visits();
            let forced = !partial && self.force_overwrite_nodes.remove(&node_id);
            let skip_stale_low_visits = !forced
                && !additional_moves
                && refine_move.is_none()
                && region_of_interest.is_none()
                && existing_visits > incoming_visits;
            if !skip_stale_low_visits {
                self.game.tree.set_analysis(
                    node_id,
                    &response,
                    refine_move,
                    additional_moves,
                    region_of_interest,
                    partial,
                );
                if !partial {
                    self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
                }
            }
            if !partial {
                self.update_visit_rate(node_id);
                let best = response
                    .move_infos
                    .first()
                    .map(|m| m.move_gtp.as_str())
                    .unwrap_or("-");
                let score = response
                    .root_info
                    .as_ref()
                    .map(|r| r.score_lead)
                    .unwrap_or(0.0);
                let detail = self.engine_log.show_raw.then(|| {
                    serde_json::to_string(&response).unwrap_or_default()
                });
                self.engine_log.push(
                    crate::controller::EngineLogCategory::Analysis,
                    format!(
                        "node={} visits={incoming_visits} score={score:+.1} best={best}",
                        node_id.0
                    ),
                    detail,
                );
            }
            // M7-04: once the "find alternatives" result is merged, refine
            // every known candidate that is still below `fast_visits` so the
            // display does not look half-done (the refine loop of
            // game.py:676-684 applied to the post-merge candidate set; the
            // refine answers carry `refine_move` so they never re-trigger).
            if find_alternatives && !partial {
                let fast_visits = self.config.engine.fast_visits;
                let candidates = self.game.tree.candidate_moves(node_id);
                let next = self.game.tree.next_player(node_id);
                for cand in &candidates {
                    if cand.info.visits >= fast_visits as u64 {
                        continue;
                    }
                    if let Ok(mv) = Move::from_gtp(&cand.info.move_gtp, next) {
                        let mut opts = self.base_options(false);
                        opts.next_move = Some(mv);
                        opts.visits = Some(fast_visits);
                        opts.priority = PRIORITY_EQUALIZE;
                        opts.time_limit = false;
                        self.request_node_analysis(node_id, opts);
                    }
                }
            }
        }
        self.refresh_engine_counters();
        if !partial
            && !pending_ai
            && self.queries_remaining == 0
            && self.records.active_db_game.is_some()
        {
            self.try_backfill_active_db_l2_eval();
        }

        // Complete a pending AI move query from the standalone analysis.
        if pending_ai
            && !partial
            && let Some(pending) = self.pending_ai_query.clone()
        {
            if self.dojo.board_mode
                || self.joseki.drill.is_some()
                || self.joseki.explore_mode
            {
                self.pending_ai_query = None;
                self.selfplaying = false;
                return;
            }
            let settings = self.config.ai.settings_for(&pending.strategy_key);
            let mut rng = rand::thread_rng();
            let analysis = standalone_analysis(&response);
            match self.ai_registry.select_from_analysis(
                &pending.strategy_key,
                &self.game,
                node_id,
                &analysis,
                &settings,
                &mut rng,
            ) {
                Ok(decision) => {
                    if let AiStep::Played(child) = self.play_ai_decision(node_id, decision)
                        && self.selfplaying
                    {
                        // Async selfplay continuation.
                        self.request_ai_move(child);
                    }
                    self.bump_board();
                    return;
                }
                Err(e) => {
                    self.pending_ai_query = None;
                    self.set_status_bi(
                        format!("AI 选择着法失败: {e}"),
                        format!("AI move selection failed: {e}"),
                    );
                }
            }
        }

        // Teaching auto-undo once the (complete) analysis of the played move
        // is in — only for a taught player's leaf move in a running game, and
        // the AI opponent waits for the verdict (P0-6).
        let mut teaching_undid = false;
        if !partial
            && !pending_ai
            && !self.in_isolated_board_mode()
            && self.mode == AppMode::Play
            && node_id == self.game.current
            && let Some(mv) = self.game.tree.node(node_id).primary_move()
            && self.game.player_info(mv.player).is_being_taught()
            && self.game.tree.ordered_children(node_id).is_empty()
            && self.game.end_result().is_none()
        {
            let trainer = self.config.trainer.clone();
            if let Some(true) = self.game.analyze_undo(node_id, &trainer) {
                let label = mv.to_gtp();
                self.pending_ai_node = None;
                self.set_status_bi(
                    format!("教学模式: 收回 {label}（失误过大）"),
                    format!("Teaching mode: undid {label} (mistake too large)"),
                );
                teaching_undid = true;
                // Z12: immediately attach a Tier-1 5x5 focus-box hint (no coord leak).
                if let Some(parent) = self.game.tree.node(node_id).parent {
                    self.attach_teaching_undo_hint(parent);
                }
                self.refresh_joseki();
                // M6-19/M8-19: keep the red-tint loss grid for the board —
                // the per-point ownership change of the undone move relative
                // to its parent, signed so "loss for the mover" is positive
                // and clamped at 0 (badukpan.py:618-631).
                if let Some(parent) = self.game.tree.node(node_id).parent {
                    let child_own = self.game.tree.node(node_id).analysis.ownership.clone();
                    let parent_own = self.game.tree.node(parent).analysis.ownership.clone();
                    if let (Some(child_own), Some(parent_own)) = (child_own, parent_own)
                        && child_own.len() == parent_own.len()
                    {
                        let sign = if mv.player == kata_core::Color::Black {
                            -1.0f32
                        } else {
                            1.0
                        };
                        self.teaching_loss_grid = Some(
                            child_own
                                .iter()
                                .zip(parent_own.iter())
                                .map(|(&c, &p)| (sign * (c - p)).max(0.0))
                                .collect(),
                        );
                    }
                }
            }
        }
        // M2-19/M7-14: setup-position self-play driver — when the complete
        // analysis of the node being advanced arrives, pick and play the next
        // setup move (upstream `analyze_and_play`, game.py:713-780). A move
        // the teaching verdict just UNDID must not be advanced from: the
        // position it was computed for no longer exists.
        if !partial
            && !pending_ai
            && !teaching_undid
            && self
                .setup_position
                .as_ref()
                .is_some_and(|s| s.current == node_id)
        {
            if self.in_isolated_board_mode() {
                self.setup_position = None;
            } else {
                self.advance_setup_position(node_id);
            }
            return;
        }
        // Resume deferred AI turn once standard analysis completes.
        if !partial && !pending_ai && !teaching_undid {
            if self.pending_ai_node == Some(node_id) {
                self.pending_ai_node = None;
                if !self.dojo.board_mode
                    && self.joseki.drill.is_none()
                    && !self.joseki.explore_mode
                    && node_id == self.game.current
                    && self.game.end_result().is_none()
                {
                    self.request_ai_move(node_id);
                }
            } else if self.mode == AppMode::Play
                && node_id == self.game.current
                && self.game.tree.ordered_children(node_id).is_empty()
                && self.game.end_result().is_none()
            {
                self.maybe_trigger_ai_turn();
            }
        }

        if node_id == self.game.current {
            self.bump_board();
            if self.pondering && self.queries_remaining == 0 {
                self.request_ponder();
            }
        }
        if !partial
            && self.queries_remaining == 0
            && self.coach.waiting_for_review_before_batch
        {
            self.coach.waiting_for_review_before_batch = false;
            self.start_batch_coach(true);
        }
    }

    /// One setup-position step (upstream `analyze_and_play`, game.py:713-780).
    fn advance_setup_position(&mut self, node: NodeId) {
        let Some(setup) = self.setup_position.clone() else {
            return;
        };
        let depth = self.game.tree.node(node).depth;
        let candidates = self.game.tree.candidate_moves(node);
        // Termination: target depth reached, or the leading candidate is a
        // pass / there are no candidates at all (game.py:727-730).
        if depth >= setup.until_move || candidates.first().is_none_or(|c| c.info.move_gtp == "pass")
        {
            let _ = self.game.set_current_node(node);
            self.setup_position = None;
            self.set_status_bi(
                format!("摆局完成：共 {depth} 手"),
                format!("Setup position finished ({depth} moves)"),
            );
            self.bump_board();
            return;
        }
        let node_score = self
            .game
            .tree
            .node(node)
            .analysis
            .score()
            .unwrap_or(setup.anchor_score);
        let mut rng = rand::thread_rng();
        let pick = kata_ai::selfplay_setup_pick_move(
            setup.anchor_depth,
            setup.anchor_score,
            depth,
            node_score,
            &candidates,
            setup.until_move,
            setup.target_b_advantage,
            &mut rng,
        );
        let Some(pick) = pick else {
            self.setup_position = None;
            self.set_status_bi(
                "摆局失败：无候选着法",
                "Setup position failed: no candidates",
            );
            return;
        };
        let next = self.game.tree.next_player(node);
        let Ok(mv) = Move::from_gtp(&pick.move_gtp, next) else {
            self.setup_position = None;
            self.set_status_bi(
                format!("摆局失败：非法着法 {}", pick.move_gtp),
                format!("Setup position failed: illegal move {}", pick.move_gtp),
            );
            return;
        };
        if mv.is_pass() {
            let _ = self.game.set_current_node(node);
            self.setup_position = None;
            self.set_status_bi(
                "摆局完成（AI 选择虚着）",
                "Setup position finished (AI passed)",
            );
            self.bump_board();
            return;
        }
        // The two-line upstream ai_thoughts (game.py:721,733-735,748-750).
        let (target_score, stddev, max_loss) = setup_targets(&setup, depth);
        let thoughts = if (node_score - target_score).abs() < 3.0 * stddev {
            format!(
                "Move generated by AI self-play\nSelecting moves aiming at score {:.1} +/- {:.2} with < {} points lost\n",
                target_score, stddev, max_loss
            )
        } else {
            format!(
                "Move generated by AI self-play\nMove played to close difference between score {:.1} and target score {:.1} quickly.",
                node_score, target_score
            )
        };
        // Upstream builds the child node directly and follows it with
        // `set_current_node` (game.py:752-760) — no standard after-move
        // analysis, only the next setup query.
        let child = self.game.tree.play_child(node, mv);
        self.game.tree.node_mut(child).ai_thoughts = thoughts;
        if self.game.set_current_node(child).is_err() {
            self.setup_position = None;
            self.set_status_bi(
                "摆局失败：无法推进局面",
                "Setup position failed: cannot advance node",
            );
            return;
        }
        if let Some(s) = &mut self.setup_position {
            s.current = child;
        }
        self.set_status_bi(
            format!("由AI自我对弈产生对局：{}/{}手完成。", depth + 1, setup.until_move),
            format!("AI setup self-play: {}/{} moves done", depth + 1, setup.until_move),
        );
        self.setup_position_query(child);
        self.after_board_change();
        self.bump_board();
    }

    fn refresh_engine_counters(&mut self) {
        if let Some(engine) = &self.engine {
            self.queries_remaining = engine.queries_remaining();
        } else {
            self.queries_remaining = self.queries_remaining.saturating_sub(1);
        }
    }

    /// Rolling visits-per-second estimate for the status bar: compare the
    /// current node's root visits against the previous snapshot.
    pub fn update_visit_rate(&mut self, node_id: kata_core::NodeId) {
        let visits = self.game.tree.node(node_id).analysis.root_visits();
        let now = std::time::Instant::now();
        if let Some((last_visits, last_time)) = self.last_visits_snapshot.replace((visits, now)) {
            let dt = now.duration_since(last_time).as_secs_f64();
            if dt > 0.05 {
                let rate = visits.saturating_sub(last_visits) as f64 / dt;
                let smoothed = self
                    .visits_per_second
                    .map_or(rate, |prev| 0.7 * prev + 0.3 * rate);
                self.visits_per_second = Some(smoothed);
            }
        }
    }
}

/// Target score ramp / sampling spread for the setup-position thoughts text
/// (upstream game.py:731-733: `target_score`, `max_loss = 5`,
/// `stddev = min(3, 0.5 + (until_move - node.depth) * 0.15)`).
fn setup_targets(setup: &SetupPositionState, node_depth: usize) -> (f64, f64, f64) {
    let denom = setup.until_move.saturating_sub(setup.anchor_depth).max(1) as f64;
    let target_score = setup.anchor_score
        + (node_depth as f64 - setup.anchor_depth as f64 + 1.0)
            * (setup.target_b_advantage - setup.anchor_score)
            / denom;
    let stddev = 3.0_f64.min(0.5 + setup.until_move.saturating_sub(node_depth) as f64 * 0.15);
    (target_score, stddev, 5.0)
}

/// Build a standalone [`kata_core::AnalysisData`] straight from a response,
/// WITHOUT touching any node's stored analysis (P0-6: AI selection reads
/// this transient view).
pub(crate) fn standalone_analysis(response: &kata_core::AnalysisResponse) -> kata_core::AnalysisData {
    let mut data = kata_core::AnalysisData {
        root: response.root_info.clone(),
        ownership: response.ownership.clone(),
        policy: response.policy.clone(),
        human_policy: response.human_policy.clone(),
        completed: true,
        ..kata_core::AnalysisData::default()
    };
    for info in &response.move_infos {
        data.moves.insert(info.move_gtp.clone(), info.clone());
    }
    data
}
