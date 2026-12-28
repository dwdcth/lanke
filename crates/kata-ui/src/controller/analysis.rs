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

use crate::controller::{AppController, EngineRecovery, PendingAiQuery, SoundEffect};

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

    fn base_options(&self, fast: bool) -> QueryOptions {
        let mut opts = QueryOptions::standard();
        opts.analyze_fast = fast;
        opts
    }

    /// Request an analysis of `node`. Returns false (with a status message)
    /// when no engine is available.
    pub fn request_node_analysis(&mut self, node: NodeId, opts: QueryOptions) -> bool {
        if !self.ensure_engine() {
            self.set_status("引擎未启动，无法分析");
            return false;
        }
        let engine = self.engine.clone().expect("engine ensured");
        let requested_visits = opts.visits;
        match engine.request_analysis(&self.game.tree, node, opts, None) {
            Ok(_) => {
                self.queries_remaining = self.queries_remaining.saturating_add(1);
                // Track the highest requested visit count so `Extra` (A)
                // cumulatively adds visits: 500 -> 1000 -> 1500 (P0-9).
                let requested = requested_visits.unwrap_or(self.config.engine.max_visits);
                let tree_node = self.game.tree.node_mut(node);
                tree_node.analysis_visits_requested =
                    requested.max(tree_node.analysis_visits_requested);
                true
            }
            Err(e) => {
                self.set_status(format!("分析请求失败: {e}"));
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
            self.set_status(format!("追加分析: {visits_str} 计算量"));
        }
    }

    /// "Equalize": bring every analyzed candidate of the current node up to
    /// the same visit count by re-querying each move individually.
    pub(crate) fn analyze_equalize(&mut self) {
        let node = self.game.current;
        let analysis = &self.game.tree.node(node).analysis;
        if !analysis.is_complete() {
            self.set_status("请先等待当前分析完成");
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
        self.set_status(format!("均衡分析: {visits} 计算量"));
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
        self.set_status(format!("扫描分析: {visits} 计算量"));
    }

    /// "Find alternatives": re-analyze the position while avoiding known moves.
    pub(crate) fn analyze_alternatives(&mut self) {
        let node = self.game.current;
        let mut opts = self.base_options(false);
        opts.priority = PRIORITY_ALTERNATIVES;
        opts.time_limit = false;
        opts.find_alternatives = true;
        self.request_node_analysis(node, opts);
        self.set_status("寻找替代着法");
    }

    pub(crate) fn stop_all_analysis(&mut self) {
        self.pondering = false;
        self.selfplaying = false;
        self.clear_pending_ai();
        if let Some(engine) = &self.engine {
            engine.stop_pondering();
            // Bulk-cancel every outstanding query, whole-game queues too.
            engine.terminate_all();
        }
        self.set_status("已停止分析");
    }

    pub(crate) fn reset_current_analysis(&mut self) {
        let node = self.game.current;
        if let Some(engine) = &self.engine {
            engine.terminate_node_queries(node);
        }
        self.game.tree.node_mut(node).analysis.clear();
        self.analyze_node(node, false, PRIORITY_DEFAULT);
        self.set_status("已重置当前分析");
    }

    /// Re-analyze the whole game (optionally only mistakes / a move range).
    pub(crate) fn reanalyze_game(
        &mut self,
        visits: u32,
        mistakes_only: bool,
        move_range: Option<(usize, usize)>,
    ) {
        let nodes = self.game.tree.nodes_in_tree();
        let threshold = self.mistake_threshold();
        for node in nodes {
            let tree_node = self.game.tree.node(node);
            let depth = tree_node.depth;
            if let Some((start, end)) = &move_range
                && !(depth >= *start && depth <= *end)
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
            opts.priority = PRIORITY_GAME_ANALYSIS;
            opts.time_limit = false;
            opts.report_every = None;
            self.request_node_analysis(node, opts);
        }
        match move_range {
            Some((a, b)) => self.set_status(format!("区间分析 {a}-{b}: {visits} 计算量")),
            None => self.set_status(format!("整局分析: {visits} 计算量")),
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
        let strategy_key = info.strategy_key().to_string();
        let settings = self.config.ai.settings_for(&strategy_key);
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
            self.set_status(format!("AI 策略 {label} 需要人类模型，但引擎未配置"));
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
                self.set_status("AI 思考中…");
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
                    self.set_status("引擎未启动，无法生成 AI 着法");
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
                        self.set_status(format!("AI 分析请求失败: {e}"));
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
                self.set_status("AI 思考中…");
                AiStep::Queried
            }
            Err(e) => {
                self.pending_ai_node = None;
                self.selfplaying = false;
                self.set_status(format!("AI 策略错误: {e}"));
                AiStep::Stopped
            }
        }
    }

    /// Play a chosen AI decision on the board. Returns the new child node.
    fn play_ai_decision(&mut self, node: NodeId, decision: AiMoveDecision) -> AiStep {
        self.clear_pending_ai();
        if self.status_message == "AI 思考中…" {
            self.status_message.clear();
        }
        let before_prisoners = self.game.board.prisoners_black + self.game.board.prisoners_white;
        let is_pass = decision.mv.is_pass();
        let child = if self.game.current == node {
            match self.game.play(decision.mv, false) {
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
                    self.set_status(format!("AI 落子非法: {e}"));
                    None
                }
            }
        } else {
            Some(self.game.tree.play_child(node, decision.mv))
        };
        let Some(child) = child else {
            self.selfplaying = false;
            return AiStep::Stopped;
        };
        self.game.tree.node_mut(child).ai_thoughts = decision.thoughts;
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
            self.set_status("自弈已结束");
        } else {
            self.ai_move_once(node);
        }
    }

    /// In Play mode, hand the turn to the AI when it is its move.
    pub fn maybe_trigger_ai_turn(&mut self) {
        if self.mode != AppMode::Play
            || self.pending_ai_query.is_some()
            || self.pending_ai_node.is_some()
            || self.selfplaying
            || self.game.end_result().is_some()
            || !self.game.tree.ordered_children(self.game.current).is_empty()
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
        match event {
            EngineEvent::AnalysisResult {
                node_id,
                generation,
                response,
                partial,
                refine_move,
                find_alternatives,
                region_of_interest,
                ai_request_id,
                ..
            } => self.on_analysis_result(
                node_id,
                generation,
                *response,
                partial,
                refine_move,
                region_of_interest,
                ai_request_id,
                find_alternatives,
            ),
            EngineEvent::QueryError {
                message,
                ai_request_id,
                ..
            } => {
                if let Some(id) = ai_request_id
                    && self
                        .pending_ai_query
                        .as_ref()
                        .is_some_and(|q| q.request_id == id)
                {
                    self.pending_ai_query = None;
                }
                self.pending_ai_node = None;
                self.set_status(format!("分析错误: {message}"));
            }
            EngineEvent::StatusChanged { status, .. } => {
                self.engine_status = status;
            }
            EngineEvent::EngineError {
                message,
                code,
                engine_type,
                allow_recovery,
            } => {
                self.pondering = false;
                self.clear_pending_ai();
                self.engine_status = EngineStatus::Error(message.clone());
                if allow_recovery && self.config.engine.allow_recovery {
                    self.engine_recovery = Some(EngineRecovery {
                        message,
                        code,
                        engine_type,
                        allow_recovery: true,
                    });
                } else {
                    self.set_status(format!("引擎错误: {message}"));
                }
            }
            EngineEvent::StderrLine(_) => {}
            EngineEvent::QueriesRemaining(n) => {
                self.queries_remaining = n;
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
        // Discard results from a previous game / terminated generation.
        if let Some(engine) = &self.engine
            && generation != engine.generation()
        {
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
            self.game.tree.set_analysis(
                node_id,
                &response,
                refine_move,
                additional_moves,
                region_of_interest,
                partial,
            );
            if !partial {
                self.update_visit_rate(node_id);
            }
        }
        self.refresh_engine_counters();

        // Complete a pending AI move query from the standalone analysis.
        if pending_ai
            && !partial
            && let Some(pending) = self.pending_ai_query.clone()
        {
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
                    self.set_status(format!("AI 选择着法失败: {e}"));
                }
            }
        }

        // Teaching auto-undo once the (complete) analysis of the played move
        // is in — only for a taught player's leaf move in a running game, and
        // the AI opponent waits for the verdict (P0-6).
        let mut teaching_undid = false;
        if !partial
            && !pending_ai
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
                self.set_status(format!("教学模式: 收回 {label}（失误过大）"));
                teaching_undid = true;
            }
        }
        // Resume deferred AI turn once standard analysis completes.
        if !partial && !pending_ai && !teaching_undid {
            if self.pending_ai_node == Some(node_id) {
                self.pending_ai_node = None;
                if node_id == self.game.current && self.game.end_result().is_none() {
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
                let smoothed = self.visits_per_second.map_or(rate, |prev| 0.7 * prev + 0.3 * rate);
                self.visits_per_second = Some(smoothed);
            }
        }
    }
}

/// Build a standalone [`kata_core::AnalysisData`] straight from a response,
/// WITHOUT touching any node's stored analysis (P0-6: AI selection reads
/// this transient view).
fn standalone_analysis(response: &kata_core::AnalysisResponse) -> kata_core::AnalysisData {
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
