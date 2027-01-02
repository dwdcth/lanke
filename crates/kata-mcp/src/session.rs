//! Game session manager, board ASCII renderer, atomic SGF sync, and
//! engine integration (real KataGo or board-aware offline `HeuristicMockEngine`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use kata_ai::{AiMovePlan, AiRegistry, format_rank_label};
use kata_core::types::GTP_COLS;
use kata_core::{
    AnalysisData, AnalysisResponse, BoardSize, BranchTrash, Color, Config, Coord, DojoLibrary,
    DojoProblem, EngineConfig, Game, GameTree, JosekiIndex, Lang, Move, MoveInfo, NodeId,
    PlayerProfile, PlayerType, RecordLibrary, RootInfo, Ruleset, SgfSaveOptions, format_visits,
    parse_sgf, serialize_sgf,
};
use kata_engine::{
    AnalysisEngine, EngineError, EngineEvent, EngineStatus, ProtocolCapabilities, QueryId,
    QueryOptions, create_engine,
};
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde_json::Value;

use crate::error::McpError;

/// Default timeout when waiting for a single synchronous KataGo query in MCP.
pub const DEFAULT_ANALYSIS_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Debug, Clone)]
pub enum EngineMode {
    /// Spawn KataGo (local / remote / custom) from `EngineConfig`.
    Configured(Box<EngineConfig>),
    /// Use the built-in board-aware offline mock engine (legal moves + synthetic
    /// policy/ownership/candidates so all 17 AI strategies work without a GPU).
    Mock,
    /// Pure Go rules + SGF + tree navigation without an analysis engine.
    None,
}

#[derive(Debug, Clone)]
pub struct CreateGameSpec {
    pub game_id: Option<String>,
    pub size: BoardSize,
    pub komi: f64,
    pub handicap: u8,
    pub ruleset: Ruleset,
    pub black_ai: Option<String>,
    pub white_ai: Option<String>,
}

#[derive(Debug, Clone)]
pub struct McpConfig {
    pub config: Config,
    pub engine_mode: EngineMode,
    pub analysis_timeout: Duration,
    /// Optional path atomically rewritten with the active game's SGF after every
    /// mutation so a live desktop viewer can follow an external AI's game.
    pub sync_sgf_path: Option<PathBuf>,
    /// Optional RNG seed for deterministic AI move selection in tests.
    pub rng_seed: Option<u64>,
    /// Optional root directory of the local record library (`records_*` tools).
    /// Resolution order when `None`: `config.records.dir` (if non-empty), then
    /// `~/.lanke/records`.
    pub records_root: Option<PathBuf>,
    /// Optional root directory for the Tsumego/Tesuji Dojo library (`dojo_*` tools).
    pub dojo_root: Option<PathBuf>,
    /// Optional path to the local `PlayerProfile` JSON file (`player_skill_radar`).
    pub profile_path: Option<PathBuf>,
}

impl Default for McpConfig {
    fn default() -> Self {
        Self {
            config: Config::default(),
            engine_mode: EngineMode::None,
            analysis_timeout: DEFAULT_ANALYSIS_TIMEOUT,
            sync_sgf_path: None,
            rng_seed: None,
            records_root: None,
            dojo_root: None,
            profile_path: None,
        }
    }
}

/// Active Dojo problem solving state tracked inside [`McpGameSession`].
#[derive(Debug, Clone)]
pub struct ActiveDojoSession {
    pub problem: DojoProblem,
    pub solution_tree: Option<GameTree>,
    pub solution_node: NodeId,
    pub game_id: String,
    pub solver_moves_played: usize,
}

pub struct McpGameSession {
    pub config: Config,
    pub games: BTreeMap<String, Game>,
    pub active_game_id: String,
    pub ai_registry: AiRegistry,
    /// Local record library backing the `records_*` tools and the
    /// `kata://records/index` resource. `RecordLibrary::new` performs zero IO.
    pub records: RecordLibrary,
    /// D4-symmetric joseki dictionary (seeded with the builtin CC0 starter tree).
    pub joseki: JosekiIndex,
    /// Local Dojo problem repository (`dojo_*` tools & `kata://dojo/queue`).
    pub dojo: DojoLibrary,
    /// Local player rating & 5-axis skill profile (`player_skill_radar` / `kata://profile/rating`).
    pub profile: PlayerProfile,
    pub profile_path: Option<PathBuf>,
    /// Most recent undoable branch deletion of the active slot (single undo
    /// slot for `branch_action`'s `undo_delete_branch`).
    pub last_trash: Option<BranchTrash>,
    /// Game slot owning `last_trash` (prevents wrong-game undo from dropping it).
    pub last_trash_game_id: Option<String>,
    /// Active Dojo problem loaded via `dojo_load_problem`.
    pub active_dojo: Option<ActiveDojoSession>,
    engine: Option<Arc<dyn AnalysisEngine>>,
    events_rx: Option<mpsc::Receiver<EngineEvent>>,
    analysis_timeout: Duration,
    sync_sgf_path: Option<PathBuf>,
    rng: StdRng,
    next_ai_req: u64,
}

impl McpGameSession {
    pub fn new(mcp_cfg: McpConfig) -> Result<Self, McpError> {
        let (engine, events_rx) = match &mcp_cfg.engine_mode {
            EngineMode::None => (None, None),
            EngineMode::Mock => {
                let (tx, rx) = mpsc::channel();
                let eng = Arc::new(HeuristicMockEngine::new(Arc::new(move |ev| {
                    let _ = tx.send(ev);
                })));
                (Some(eng as Arc<dyn AnalysisEngine>), Some(rx))
            }
            EngineMode::Configured(eng_cfg) => {
                let (tx, rx) = mpsc::channel();
                let eng = create_engine(
                    eng_cfg,
                    Arc::new(move |ev| {
                        let _ = tx.send(ev);
                    }),
                )?;
                (Some(eng), Some(rx))
            }
        };

        let mut config = mcp_cfg.config;
        config.migrate();
        let default_game = Game::new(
            config.game.board_size(),
            config.game.komi,
            config.game.ruleset(),
            config.game.handicap,
        );
        let mut games = BTreeMap::new();
        games.insert("default".to_string(), default_game);

        let rng = match mcp_cfg.rng_seed {
            Some(seed) => StdRng::seed_from_u64(seed),
            None => StdRng::from_entropy(),
        };

        // Record library root: explicit override > configured dir > user home.
        let records_root = mcp_cfg
            .records_root
            .or_else(|| {
                let dir = config.records.dir.trim();
                (!dir.is_empty()).then(|| PathBuf::from(dir))
            })
            .or_else(|| dirs::home_dir().map(|h| h.join(".lanke").join("records")))
            .unwrap_or_else(|| PathBuf::from(".lanke/records"));

        let dojo_root = mcp_cfg
            .dojo_root
            .or_else(|| {
                let dir = config.dojo.dir.trim();
                (!dir.is_empty()).then(|| PathBuf::from(dir))
            })
            .or_else(|| dirs::home_dir().map(|h| h.join(".lanke").join("dojo")))
            .unwrap_or_else(|| PathBuf::from(".lanke/dojo"));

        let profile_path = mcp_cfg.profile_path.or_else(|| {
            let p = config.rating.rating_file.trim();
            (!p.is_empty()).then(|| PathBuf::from(p))
        });
        let profile = profile_path
            .as_deref()
            .and_then(|p| PlayerProfile::load_from(p).ok())
            .unwrap_or_else(|| PlayerProfile {
                player_name: config.rating.player_name.clone(),
                ..PlayerProfile::default()
            });

        Ok(Self {
            config,
            games,
            active_game_id: "default".to_string(),
            ai_registry: AiRegistry::with_builtin_strategies(),
            records: RecordLibrary::new(records_root),
            joseki: JosekiIndex::with_builtin_starter(),
            dojo: DojoLibrary::new(dojo_root),
            profile,
            profile_path,
            last_trash: None,
            last_trash_game_id: None,
            active_dojo: None,
            engine,
            events_rx,
            analysis_timeout: mcp_cfg.analysis_timeout,
            sync_sgf_path: mcp_cfg.sync_sgf_path,
            rng,
            next_ai_req: 1,
        })
    }

    /// Attach a custom `AnalysisEngine` + event channel (useful for tests).
    pub fn attach_engine(
        &mut self,
        engine: Arc<dyn AnalysisEngine>,
        events_rx: mpsc::Receiver<EngineEvent>,
    ) {
        self.engine = Some(engine);
        self.events_rx = Some(events_rx);
    }

    pub fn has_engine(&self) -> bool {
        self.engine.is_some()
    }

    /// Tell the attached engine (if any) a brand-new game was loaded — the
    /// external mirror of the internal call inside `load_sgf_into`.
    pub fn notify_engine_new_game(&self) {
        if let Some(eng) = &self.engine {
            eng.on_new_game();
        }
    }

    pub fn engine_status(&self) -> Option<EngineStatus> {
        self.engine.as_ref().map(|e| e.status())
    }

    pub fn engine_capabilities(&self) -> Option<ProtocolCapabilities> {
        self.engine.as_ref().map(|e| e.capabilities())
    }

    pub fn resolve_game_id<'a>(&'a self, requested: Option<&'a str>) -> &'a str {
        requested
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.active_game_id)
    }

    pub fn game(&self, game_id: Option<&str>) -> Result<&Game, McpError> {
        let id = self.resolve_game_id(game_id);
        self.games
            .get(id)
            .ok_or_else(|| McpError::InvalidParams(format!("unknown game_id: {id}")))
    }

    pub fn game_mut(&mut self, game_id: Option<&str>) -> Result<&mut Game, McpError> {
        let id = self.resolve_game_id(game_id).to_string();
        self.games
            .get_mut(&id)
            .ok_or_else(|| McpError::InvalidParams(format!("unknown game_id: {id}")))
    }

    pub fn create_game(&mut self, spec: CreateGameSpec) -> Result<String, McpError> {
        let id = spec
            .game_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "default".to_string());
        let mut game = Game::new(spec.size, spec.komi, spec.ruleset, spec.handicap);
        if let Some(strat) = spec.black_ai.filter(|s| !s.trim().is_empty()) {
            self.validate_strategy(&strat)?;
            let p = game.player_info_mut(Color::Black);
            p.player_type = PlayerType::Ai;
            p.subtype = strat.clone();
            p.calculated_rank = self
                .ai_registry
                .estimate_rank(&strat, &self.config.ai.settings_for(&strat));
        }
        if let Some(strat) = spec.white_ai.filter(|s| !s.trim().is_empty()) {
            self.validate_strategy(&strat)?;
            let p = game.player_info_mut(Color::White);
            p.player_type = PlayerType::Ai;
            p.subtype = strat.clone();
            p.calculated_rank = self
                .ai_registry
                .estimate_rank(&strat, &self.config.ai.settings_for(&strat));
        }
        if let Some(eng) = &self.engine {
            eng.on_new_game();
        }
        self.games.insert(id.clone(), game);
        self.active_game_id = id.clone();
        self.sync_active_sgf()?;
        Ok(id)
    }

    pub fn load_sgf_into(
        &mut self,
        game_id: Option<String>,
        sgf_text: &str,
        rewind: bool,
    ) -> Result<String, McpError> {
        let mut tree = parse_sgf(sgf_text)?;
        let ids = tree.nodes_in_tree();
        for nid in ids {
            let _ = tree.load_sgf_analysis(nid);
        }
        let mut game = Game::from_tree(tree, None)?;
        if !rewind {
            let mut cur = game.tree.root;
            while let Some(&next) = game.tree.ordered_children(cur).first() {
                cur = next;
            }
            game.set_current_node(cur)?;
        }
        let id = game_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.active_game_id.clone());
        if let Some(eng) = &self.engine {
            eng.on_new_game();
        }
        self.games.insert(id.clone(), game);
        self.active_game_id = id.clone();
        self.sync_active_sgf()?;
        Ok(id)
    }

    pub fn validate_strategy(&self, key: &str) -> Result<(), McpError> {
        if self.ai_registry.get(key).is_none() {
            return Err(McpError::InvalidParams(format!(
                "unknown AI strategy `{key}`; call `list_ai_strategies` for valid keys"
            )));
        }
        Ok(())
    }

    /// Atomically sync the active game to `--sync-sgf` if configured.
    pub fn sync_active_sgf(&self) -> Result<(), McpError> {
        let Some(path) = &self.sync_sgf_path else {
            return Ok(());
        };
        let Some(game) = self.games.get(&self.active_game_id) else {
            return Ok(());
        };
        let opts = SgfSaveOptions {
            save_analysis: self.config.trainer.save_analysis,
            save_marks: self.config.trainer.save_marks,
            eval_thresholds: self.config.trainer.eval_thresholds.clone(),
            ..SgfSaveOptions::default()
        };
        let sgf = serialize_sgf(&game.tree, &opts);
        atomic_write_text(path, &sgf)
    }

    /// Run a blocking KataGo analysis query on `node_id` and return the final
    /// `AnalysisResponse`. If `commit_to_tree` is true, merges into the node.
    pub fn run_analysis_blocking(
        &mut self,
        game_id: Option<&str>,
        node_id: NodeId,
        opts: QueryOptions,
        commit_to_tree: bool,
        ai_request_id: Option<u64>,
    ) -> Result<AnalysisResponse, McpError> {
        let engine = self
            .engine
            .as_ref()
            .ok_or_else(|| {
                McpError::NoEngine(
                    "no KataGo engine configured; start lanke-mcp with --katago/--model, --remote-url, or --mock".into(),
                )
            })?
            .clone();

        // Drain stale queued events before dispatching this synchronous query.
        if let Some(rx) = &self.events_rx {
            while rx.try_recv().is_ok() {}
        }

        let gid = self.resolve_game_id(game_id).to_string();
        let find_alternatives = opts.find_alternatives;
        let roi = opts.region_of_interest;
        let refine_move = opts.next_move;

        let qid = {
            let game = self
                .games
                .get(&gid)
                .ok_or_else(|| McpError::InvalidParams(format!("unknown game_id: {gid}")))?;
            engine.request_analysis(&game.tree, node_id, opts, ai_request_id)?
        };

        let rx = self
            .events_rx
            .as_ref()
            .ok_or_else(|| McpError::NoEngine("engine event channel missing".into()))?;
        let deadline = Instant::now() + self.analysis_timeout;
        let final_resp = loop {
            let now = Instant::now();
            if now >= deadline {
                engine.terminate_query(&qid);
                return Err(McpError::EngineTimeout);
            }
            let wait = (deadline - now).min(Duration::from_millis(250));
            match rx.recv_timeout(wait) {
                Ok(EngineEvent::AnalysisResult {
                    query_id,
                    response,
                    partial,
                    ..
                }) if query_id == qid => {
                    if !partial {
                        break *response;
                    }
                }
                Ok(EngineEvent::QueryError {
                    query_id, message, ..
                }) if query_id == qid => {
                    return Err(McpError::Engine(EngineError::Protocol(message)));
                }
                Ok(EngineEvent::EngineError { message, .. }) => {
                    return Err(McpError::Engine(EngineError::Transport(message)));
                }
                Ok(EngineEvent::QueriesRemaining(0)) if engine.is_idle() => {
                    return Err(McpError::Engine(EngineError::Protocol(
                        "engine returned no results for this position (e.g. AE clear-stone node)"
                            .into(),
                    )));
                }
                Ok(_) => continue,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(McpError::Engine(EngineError::NotRunning));
                }
            }
        };

        if commit_to_tree && let Some(game) = self.games.get_mut(&gid) {
            game.tree.set_analysis(
                node_id,
                &final_resp,
                refine_move,
                find_alternatives,
                roi,
                false,
            );
        }
        Ok(final_resp)
    }

    /// Run a LanKe AI strategy on the current node of `game_id` and return
    /// `(Move, thoughts, estimated_rank)`. If `play_move` is true, plays it.
    pub fn choose_ai_move(
        &mut self,
        game_id: Option<&str>,
        strategy_key: &str,
        settings_override: Option<Value>,
        visits: Option<u32>,
        play_move: bool,
    ) -> Result<(Move, String, Option<f64>), McpError> {
        self.validate_strategy(strategy_key)?;
        let gid = self.resolve_game_id(game_id).to_string();
        let node_id = self.game(Some(&gid))?.current;

        let mut merged_settings = self.config.ai.settings_for(strategy_key);
        if let Some(Value::Object(extra)) = settings_override {
            if let Value::Object(base) = &mut merged_settings {
                for (k, v) in extra {
                    base.insert(k, v);
                }
            } else {
                merged_settings = Value::Object(extra);
            }
        }
        let est_rank = self
            .ai_registry
            .estimate_rank(strategy_key, &merged_settings);

        // Preflight human model if strategy requires it.
        if let Some(strat) = self.ai_registry.get(strategy_key)
            && strat.metadata().uses_human_model
            && self
                .engine_capabilities()
                .and_then(|c| c.human_model_configured)
                == Some(false)
        {
            return Err(McpError::Ai(kata_ai::AiError::HumanPolicyUnavailable));
        }

        // Ensure base analysis exists for non-extra-query strategies.
        let needs_base = {
            let game = self.game(Some(&gid))?;
            let meta = self
                .ai_registry
                .get(strategy_key)
                .map(|s| s.metadata())
                .ok_or_else(|| McpError::InvalidParams(strategy_key.to_string()))?;
            !meta.needs_extra_query && !game.tree.node(node_id).analysis.is_complete()
        };
        if needs_base {
            let mut opts = QueryOptions::standard();
            opts.visits = visits;
            opts.report_every = None;
            self.run_analysis_blocking(Some(&gid), node_id, opts, true, None)?;
        }

        let plan = {
            let game = self
                .games
                .get(&gid)
                .ok_or_else(|| McpError::InvalidParams(format!("unknown game_id: {gid}")))?;
            self.ai_registry.plan_move(
                strategy_key,
                game,
                node_id,
                &merged_settings,
                &mut self.rng,
            )?
        };

        let decision = match plan {
            AiMovePlan::Ready(d) => d,
            AiMovePlan::NeedQuery { mut opts, .. } => {
                if let Some(v) = visits
                    && opts.visits.is_none()
                {
                    opts.visits = Some(v);
                }
                opts.report_every = None;
                let ai_req_id = self.next_ai_req;
                self.next_ai_req += 1;
                // Do NOT overwrite node's regular analysis with PDA/antiMirror/1-visit AI query.
                let resp =
                    self.run_analysis_blocking(Some(&gid), node_id, opts, false, Some(ai_req_id))?;
                let standalone = analysis_data_from_response(&resp);
                let game = self
                    .games
                    .get(&gid)
                    .ok_or_else(|| McpError::InvalidParams(format!("unknown game_id: {gid}")))?;
                self.ai_registry.select_from_analysis(
                    strategy_key,
                    game,
                    node_id,
                    &standalone,
                    &merged_settings,
                    &mut self.rng,
                )?
            }
        };

        if play_move {
            let game = self.game_mut(Some(&gid))?;
            let child = game.play(decision.mv, false)?;
            game.tree.node_mut(child).ai_thoughts = decision.thoughts.clone();
            self.sync_active_sgf()?;
        }

        Ok((decision.mv, decision.thoughts, est_rank))
    }

    pub fn board_json(&self, game_id: Option<&str>) -> Result<Value, McpError> {
        let gid = self.resolve_game_id(game_id);
        let game = self.game(Some(gid))?;
        let node = game.tree.node(game.current);
        let size = game.tree.board_size;
        let next = game.next_player();
        let last_move = node.primary_move().map(|m| {
            serde_json::json!({
                "player": m.player.as_str(),
                "move": m.to_gtp(),
            })
        });
        let stones: Vec<Value> = game
            .board
            .stones()
            .into_iter()
            .map(|m| {
                serde_json::json!({
                    "player": m.player.as_str(),
                    "coord": m.to_gtp(),
                })
            })
            .collect();
        let analysis = if node.analysis.exists() {
            let cands: Vec<Value> = game
                .tree
                .candidate_moves(game.current)
                .into_iter()
                .take(8)
                .map(|c| {
                    serde_json::json!({
                        "move": c.info.move_gtp,
                        "visits": c.info.visits,
                        "winrate_black": c.info.winrate,
                        "score_lead_black": c.info.score_lead,
                        "points_lost": c.points_lost,
                        "prior": c.info.prior,
                        "pv": c.info.pv,
                    })
                })
                .collect();
            serde_json::json!({
                "completed": node.analysis.completed,
                "visits": node.analysis.root_visits(),
                "winrate_black": node.analysis.winrate(),
                "score_lead_black": node.analysis.score(),
                "top_moves": cands,
            })
        } else {
            Value::Null
        };
        let children: Vec<Value> = game
            .tree
            .ordered_children(game.current)
            .into_iter()
            .map(|cid| {
                let cn = game.tree.node(cid);
                serde_json::json!({
                    "node_id": cid.0,
                    "move": cn.primary_move().map(|m| format!("{} {}", m.player.as_str(), m.to_gtp())),
                    "depth": cn.depth,
                })
            })
            .collect();

        Ok(serde_json::json!({
            "game_id": gid,
            "node_id": game.current.0,
            "board_size": { "x": size.x, "y": size.y },
            "komi": game.tree.komi,
            "ruleset": game.tree.ruleset.as_canonical_str(),
            "move_number": node.depth,
            "next_player": next.as_str(),
            "last_move": last_move,
            "prisoners": {
                "B": game.board.prisoners_black,
                "W": game.board.prisoners_white,
            },
            "stone_count": stones.len(),
            "stones": stones,
            "end_result": game.end_result(),
            "note": node.note,
            "children": children,
            "analysis": analysis,
            "engine_attached": self.has_engine(),
        }))
    }
}

impl Drop for McpGameSession {
    fn drop(&mut self) {
        if let Some(eng) = &self.engine {
            eng.shutdown();
        }
    }
}

/// Build an isolated `AnalysisData` from an `AnalysisResponse` without
/// mutating a `GameNode` (mirrors `kata-ui`'s extra-query isolation).
pub fn analysis_data_from_response(resp: &AnalysisResponse) -> AnalysisData {
    let mut data = AnalysisData {
        root: resp.root_info.clone(),
        ownership: resp.ownership.clone(),
        policy: resp.policy.clone(),
        human_policy: resp.human_policy.clone(),
        completed: !resp.is_during_search,
        ..AnalysisData::default()
    };
    for info in &resp.move_infos {
        data.update_move_analysis(info.clone());
    }
    data
}

/// Render a clean, LLM-friendly ASCII Go board with coordinates, star points,
/// last-move indicator, captures, and current analysis summary.
pub fn render_board_text(game: &Game) -> String {
    let size = game.tree.board_size;
    let node = game.tree.node(game.current);
    let last_coord = node.primary_move().and_then(|m| m.coords);
    let stars = star_point_set(size);

    let mut out = String::new();
    let header_cols: String = (0..size.x)
        .map(|x| {
            let ch = GTP_COLS.get(x as usize).copied().unwrap_or(b'?') as char;
            format!(" {ch} ")
        })
        .collect();
    out.push_str(&format!("    {header_cols}\n"));

    for y in (0..size.y).rev() {
        let row_num = y + 1;
        out.push_str(&format!("{row_num:>2}  "));
        for x in 0..size.x {
            let c = Coord::new(x, y);
            let is_last = last_coord == Some(c);
            let cell = match game.board.at(c) {
                Some(Color::Black) if is_last => "[X]",
                Some(Color::Black) => " X ",
                Some(Color::White) if is_last => "(O)",
                Some(Color::White) => " O ",
                None if stars.contains(&c) => " + ",
                None => " . ",
            };
            out.push_str(cell);
        }
        out.push_str(&format!("  {row_num:<2}\n"));
    }
    out.push_str(&format!("    {header_cols}\n"));

    let last_str = node
        .primary_move()
        .map(|m| format!("{} {}", m.player.as_str(), m.to_gtp()))
        .unwrap_or_else(|| "none".to_string());
    out.push_str(&format!(
        "Move: {} | Next: {} | Last: {} | Captures: B={} W={} | Komi: {:.1} | Rules: {}",
        node.depth,
        game.next_player().as_str(),
        last_str,
        game.board.prisoners_black,
        game.board.prisoners_white,
        game.tree.komi,
        game.tree.ruleset.as_canonical_str()
    ));
    if let Some(res) = game.end_result() {
        out.push_str(&format!(" | Result: {res}"));
    }
    if let (Some(wr), Some(sc)) = (node.analysis.winrate(), node.analysis.score()) {
        let lead = if sc >= 0.0 {
            format!("B+{sc:.1}")
        } else {
            format!("W+{:.1}", sc.abs())
        };
        out.push_str(&format!(
            "\nAnalysis: B {:.1}% | Score {lead} | Visits {}",
            wr * 100.0,
            format_visits(node.analysis.root_visits())
        ));
    }
    out
}

fn star_point_set(size: BoardSize) -> Vec<Coord> {
    fn axis(n: u8) -> Vec<u8> {
        if n < 7 {
            Vec::new()
        } else if n < 13 {
            let mut v = vec![2, n - 3];
            if n % 2 == 1 {
                v.push(n / 2);
            }
            v
        } else {
            let mut v = vec![3, n - 4];
            if n % 2 == 1 {
                v.push(n / 2);
            }
            v
        }
    }
    let xs = axis(size.x);
    let ys = axis(size.y);
    let mut out = Vec::new();
    for &x in &xs {
        for &y in &ys {
            out.push(Coord::new(x, y));
        }
    }
    out
}

pub fn format_rank_opt(rank: Option<f64>) -> Option<String> {
    rank.map(|r| format_rank_label(r, Lang::En))
}

fn atomic_write_text(path: &Path, content: &str) -> Result<(), McpError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("sgf.tmp");
    std::fs::write(&tmp, content)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Board-aware deterministic mock `AnalysisEngine` for `--mock` mode & tests.
///
/// Inspects the actual `GameTree` position at `node_id` and produces valid,
/// unoccupied legal candidate moves, policy/human_policy arrays, and ownership
/// maps so every MCP tool and all 17 LanKe AI strategies work offline!
pub struct HeuristicMockEngine {
    on_event: Arc<dyn Fn(EngineEvent) + Send + Sync>,
    counter: AtomicU64,
    generation: AtomicU64,
}

impl HeuristicMockEngine {
    pub fn new(on_event: Arc<dyn Fn(EngineEvent) + Send + Sync>) -> Self {
        Self {
            on_event,
            counter: AtomicU64::new(0),
            generation: AtomicU64::new(0),
        }
    }
}

impl AnalysisEngine for HeuristicMockEngine {
    fn request_analysis(
        &self,
        tree: &GameTree,
        node_id: NodeId,
        opts: QueryOptions,
        ai_request_id: Option<u64>,
    ) -> Result<QueryId, EngineError> {
        let n = self.counter.fetch_add(1, Ordering::AcqRel) + 1;
        let qid = QueryId(format!("MOCK:{n}"));
        let generation = self.generation.load(Ordering::Acquire);
        let size = tree.board_size;
        let next = tree.next_player(node_id);

        // Rebuild current board to find truly legal unoccupied intersections.
        let mut board = kata_core::BoardState::new(size);
        let _ = board.rebuild_from_path(tree, node_id);
        let visits = opts.visits.unwrap_or(50).max(1) as u64;

        // Score open legal moves preferring star points & 3rd/4th-line corners.
        let mut scored: Vec<(f64, Move)> = Vec::new();
        for y in 0..size.y {
            for x in 0..size.x {
                let c = Coord::new(x, y);
                if board.at(c).is_some() {
                    continue;
                }
                if let Some(roi) = opts.region_of_interest
                    && !roi.contains(c)
                {
                    continue;
                }
                let mv = Move::play(next, x, y);
                let mut test_board = board.clone();
                if test_board.play_move(mv, &tree.ruleset, false).is_err() {
                    continue;
                }
                let dx = x.min(size.x - 1 - x) as f64;
                let dy = y.min(size.y - 1 - y) as f64;
                let target_line = if size.x >= 13 { 3.0 } else { 2.0 };
                let line_score = 1.0 / (1.0 + (dx - target_line).abs() + (dy - target_line).abs());
                let tie = ((x as usize * 31 + y as usize * 17) % 97) as f64 * 1e-4;
                scored.push((line_score + tie, mv));
            }
        }
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));

        let total_sq = size.len();
        let mut policy = vec![-1.0_f32; total_sq + 1];
        let weight_sum: f64 = scored
            .iter()
            .map(|(s, _)| s.max(1e-4))
            .sum::<f64>()
            .max(1.0);
        for &(score, mv) in &scored {
            if let Some(c) = mv.coords {
                let idx = (size.y - 1 - c.y) as usize * size.x as usize + c.x as usize;
                policy[idx] = (score.max(1e-4) / weight_sum) as f32;
            }
        }
        policy[total_sq] = if scored.is_empty() { 1.0 } else { 0.001 };

        let ownership: Vec<f32> = (0..size.y)
            .rev()
            .flat_map(|y| {
                let board_ref = &board;
                (0..size.x).map(move |x| match board_ref.at(Coord::new(x, y)) {
                    Some(Color::Black) => 0.85,
                    Some(Color::White) => -0.85,
                    None => 0.0,
                })
            })
            .collect();

        let root_score =
            (board.prisoners_white as f64 - board.prisoners_black as f64) - tree.komi * 0.2;
        let root_wr = (0.5 + root_score * 0.02).clamp(0.05, 0.95);

        let mut move_infos = Vec::new();
        for (order, &(score, mv)) in scored.iter().take(8).enumerate() {
            let loss = order as f64 * 0.45;
            let cand_score = root_score - next.sign() * loss;
            let cand_wr = (root_wr - next.sign() * loss * 0.015).clamp(0.02, 0.98);
            let mv_visits = (visits / (order as u64 + 1)).max(1);
            let pv_second = scored
                .get(order + 1)
                .map(|(_, m)| m.to_gtp())
                .unwrap_or_else(|| "pass".to_string());
            move_infos.push(MoveInfo {
                move_gtp: mv.to_gtp(),
                visits: mv_visits,
                edge_visits: mv_visits,
                winrate: cand_wr,
                score_lead: cand_score,
                score_mean: cand_score,
                score_selfplay: cand_score,
                score_stdev: 6.0,
                prior: (score / weight_sum).clamp(0.001, 0.99),
                human_prior: Some((score / weight_sum).clamp(0.001, 0.99)),
                utility: cand_wr * 2.0 - 1.0,
                order: order as i32,
                pv: vec![mv.to_gtp(), pv_second],
                ownership: Some(ownership.clone()),
                ..MoveInfo::default()
            });
        }

        let resp = AnalysisResponse {
            id: qid.0.clone(),
            is_during_search: false,
            no_results: false,
            turn_number: tree.node(node_id).depth,
            move_infos,
            root_info: Some(RootInfo {
                current_player: next.as_str().to_string(),
                score_lead: root_score,
                score_selfplay: root_score,
                score_stdev: 6.0,
                winrate: root_wr,
                utility: root_wr * 2.0 - 1.0,
                visits,
                ..RootInfo::default()
            }),
            ownership: Some(ownership),
            policy: Some(policy.clone()),
            human_policy: Some(policy),
            ..AnalysisResponse::default()
        };

        (self.on_event)(EngineEvent::AnalysisResult {
            query_id: qid.clone(),
            node_id,
            generation,
            response: Box::new(resp),
            partial: false,
            refine_move: opts.next_move,
            find_alternatives: opts.find_alternatives,
            region_of_interest: opts.region_of_interest,
            ai_request_id,
        });

        Ok(qid)
    }

    fn terminate_query(&self, _id: &QueryId) {}
    fn terminate_node_queries(&self, _node_id: NodeId) {}
    fn terminate_all(&self) {}
    fn stop_pondering(&self) {}
    fn on_new_game(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
    fn restart(&self) -> Result<(), EngineError> {
        Ok(())
    }
    fn shutdown(&self) {}
    fn is_idle(&self) -> bool {
        true
    }
    fn queries_remaining(&self) -> usize {
        0
    }
    fn capabilities(&self) -> ProtocolCapabilities {
        ProtocolCapabilities {
            backend_kind: "mock".to_string(),
            human_model_configured: Some(true),
            ownership_enabled: true,
        }
    }
    fn status(&self) -> EngineStatus {
        EngineStatus::Ready
    }
    fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }
}
