//! M5-52/M5-55: KataGo contribute (distributed self-play training) controller.
//!
//! Upstream-Source: katrain/core/contribute_engine.py:90-137, 250-304
//! (`advance_showing_game`, `_read_stdout_thread` game handling) plus
//! `_do_katago_contribute` and the message-loop GUI lock
//! (katrain/__main__.py:335-365, 404-417).
//!
//! The subprocess itself is driven by [`kata_engine::contribute`]; this module
//! owns the UI-facing half: buffering the streamed games, picking which one to
//! show, advancing it at `movespeed` cadence, saving finished games and
//! locking the GUI while contributing.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc;

use kata_core::{AnalysisResponse, BoardSize, Color, Game, GameTree, Move, Ruleset};
use kata_engine::contribute::{
    CONTRIBUTE_DEFAULT_MAX_GAMES, CONTRIBUTE_GIVE_UP_AFTER, CONTRIBUTE_SHOW_RESULT_TIME,
    ContributeEvent, ContributeEventSink, ContributeGameInfo, KataGoContributeEngine,
};

use crate::controller::AppController;
use crate::i18n::tr_ui;

/// One buffered distributed-training game plus the spectator display state
/// (upstream `KataGoContributeEngine` attributes).
#[derive(Default)]
pub struct ContributeControllerState {
    pub engine: Option<KataGoContributeEngine>,
    pub active_games: HashMap<String, Game>,
    pub finished_games: HashSet<String>,
    pub showing_game: Option<String>,
    /// Seconds accumulated towards the next display advance (dt-fed, not
    /// wall-clock, so tests can drive the cadence).
    pub last_advance: f64,
    pub event_rx: Option<mpsc::Receiver<ContributeEvent>>,
    /// The user's game, stashed on Start and restored on Stop.
    pub saved_game: Option<Game>,
}

impl ContributeControllerState {
    /// M5-55: the GUI is locked while a contribute engine is attached
    /// (upstream `self.contributing`).
    pub fn gui_locked(&self) -> bool {
        self.engine.is_some()
    }
}

/// The KaTrain data folder (`~/.katrain` in production). kata-ui does not
/// depend on `dirs`, so resolve the home directory from the environment.
fn katrain_data_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".katrain")
}

fn parse_player_code(code: &str) -> Option<Color> {
    match code.trim() {
        "B" | "b" => Some(Color::Black),
        "W" | "w" => Some(Color::White),
        _ => None,
    }
}

/// Defense in depth: contribute event texts are produced by the sanitized
/// engine side, but if a password ever leaks into one, mask it before it can
/// reach the status line.
fn scrub_password(password: &str, text: String) -> String {
    if !password.is_empty() && text.contains(password) {
        text.replace(password, "***")
    } else {
        text
    }
}

impl AppController {
    // ------------------------------------------------------------------
    // Start / stop / pause
    // ------------------------------------------------------------------

    /// M5-52/M5-54: start contributing. Credentials are required (upstream
    /// would just fail to log in server-side; we refuse up front).
    pub(crate) fn start_contribute(&mut self) {
        if self.is_ogs_analysis_blocked() {
            self.set_status(crate::controller::OGS_LOCK_MESSAGE);
            return;
        }
        let cc = self.config.contribute.clone();
        let lang = self.config.general.parsed_lang();
        if cc.username.trim().is_empty() || cc.password.trim().is_empty() {
            self.set_status(tr_ui(lang, "contrib:need-credentials"));
            return;
        }
        let (tx, rx) = mpsc::channel::<ContributeEvent>();
        let sink: ContributeEventSink = std::sync::Arc::new(move |ev: ContributeEvent| {
            let _ = tx.send(ev);
        });
        let data_dir = self
            .contribute_data_dir
            .clone()
            .unwrap_or_else(katrain_data_dir);
        match KataGoContributeEngine::new(&cc, &data_dir, sink) {
            Ok(mut engine) => {
                // `_do_katago_contribute` (__main__.py:404-417): analysis
                // view, no pondering, the contribute engine replaces the
                // analysis engine.
                if self.mode == kata_core::AppMode::Play {
                    self.mode = kata_core::AppMode::Analyze;
                }
                self.animating_pv = None;
                self.edit.active = false;
                self.teardown_engine();
                // A failed start reports through the event channel
                // (`StartFailed`, sanitized engine-side); contributing stays
                // engaged exactly like upstream.
                let _ = engine.start();
                self.contribute.saved_game = Some(self.game.clone());
                self.contribute.engine = Some(engine);
                self.contribute.event_rx = Some(rx);
                self.set_status(tr_ui(lang, "contrib:starting"));
                self.bump_board();
            }
            Err(e) => {
                self.set_status(tr_ui(lang, "contrib:start-failed").replace("{e}", &e.to_string()))
            }
        }
    }

    /// Stop contributing: the deliberate shutdown ladder (`stop`, which
    /// `Drop` also runs) — forcequit, a bounded graceful wait, then kill.
    /// (The old extra `graceful_stop()` wrote a contradictory `quit` "let
    /// the games finish" that `stop()` immediately overrode with forcequit,
    /// emitting a misleading status while waiting anyway.) Then drop all
    /// contribute state and restore the user's game.
    pub(crate) fn stop_contribute(&mut self) {
        let lang = self.config.general.parsed_lang();
        if let Some(mut engine) = self.contribute.engine.take() {
            engine.stop();
        }
        self.contribute.active_games.clear();
        self.contribute.finished_games.clear();
        self.contribute.showing_game = None;
        self.contribute.last_advance = 0.0;
        self.contribute.event_rx = None;
        if let Some(saved) = self.contribute.saved_game.take() {
            let filename = saved.sgf_filename.clone();
            self.start_game(saved, filename, kata_core::AppMode::Analyze);
        }
        self.set_status(tr_ui(lang, "contrib:stopped"));
        self.bump_board();
    }

    pub(crate) fn toggle_contribute_pause(&mut self) {
        let Some(engine) = self.contribute.engine.as_mut() else {
            return;
        };
        let now_paused = !engine.is_paused();
        engine.set_paused(now_paused);
        // The engine also emits `Paused(bool)`; set the status immediately so
        // the toggle feels instant.
        self.set_status(self.contrib_pause_status(now_paused));
    }

    /// Translated pause/resume status (shared by the toggle and the engine's
    /// own `Paused` event).
    fn contrib_pause_status(&self, paused: bool) -> String {
        let lang = self.config.general.parsed_lang();
        tr_ui(
            lang,
            if paused {
                "contrib:paused"
            } else {
                "contrib:resumed"
            },
        )
    }

    // ------------------------------------------------------------------
    // Event pump
    // ------------------------------------------------------------------

    /// Drain buffered contribute events (bounded so one frame cannot stall on
    /// a chatty engine). Call from the app tick.
    pub fn pump_contribute_events(&mut self) {
        for _ in 0..64 {
            let ev = {
                let Some(rx) = &self.contribute.event_rx else {
                    return;
                };
                match rx.try_recv() {
                    Ok(ev) => ev,
                    Err(_) => return,
                }
            };
            self.handle_contribute_event(ev);
        }
    }

    fn handle_contribute_event(&mut self, ev: ContributeEvent) {
        match ev {
            ContributeEvent::GameUpdate { info, analysis } => {
                self.contribute_game_update(info, analysis)
            }
            // The engine keeps its own uploaded-games counter.
            ContributeEvent::GameUploaded => {}
            ContributeEvent::ServerError(msg) => {
                let password = self.config.contribute.password.clone();
                self.set_status(scrub_password(&password, msg));
                // The server rejected us — stop contributing and release the
                // GUI lock (dropping the engine runs the full `stop` ladder;
                // its reader threads suppress the follow-up "died" event).
                self.contribute.engine = None;
            }
            ContributeEvent::StartFailed(msg) => {
                let password = self.config.contribute.password.clone();
                let lang = self.config.general.parsed_lang();
                let text = tr_ui(lang, "contrib:start-failed").replace("{e}", &msg);
                self.set_status(scrub_password(&password, text));
            }
            ContributeEvent::Died { exit_code } => {
                // Keep the buffered games visible; only the engine goes away.
                let lang = self.config.general.parsed_lang();
                let c = exit_code
                    .map(|code| code.to_string())
                    .unwrap_or_else(|| "unknown".to_string());
                self.set_status(tr_ui(lang, "contrib:exited").replace("{c}", &c));
                self.contribute.engine = None;
            }
            ContributeEvent::Paused(paused) => {
                self.set_status(self.contrib_pause_status(paused));
            }
            ContributeEvent::StderrLine(_) | ContributeEvent::StdoutLine(_) => {}
        }
    }

    /// One streamed game line (upstream `_read_stdout_thread`,
    /// contribute_engine.py:250-304): create the game on first sight (initial
    /// stones → AB/AW, SZ/KM/RU/PB/PW root properties), sync the move branch
    /// and attach the streamed analysis.
    fn contribute_game_update(&mut self, info: ContributeGameInfo, analysis: AnalysisResponse) {
        let game_id = info.game_id.clone();
        if self.contribute.finished_games.contains(&game_id) {
            return;
        }
        let new_game = !self.contribute.active_games.contains_key(&game_id);
        if new_game {
            let size = BoardSize {
                x: info.board_x,
                y: info.board_y,
            };
            // `RU` = the raw KataGo rules JSON (upstream `json.dumps`).
            let mut tree = GameTree::new(size, info.komi, Ruleset::Custom(info.rules.clone()));
            let root = tree.root;
            {
                let root_node = tree.node_mut(root);
                for (player, gtp) in &info.initial_stones {
                    let Some(color) = parse_player_code(player) else {
                        continue;
                    };
                    if let Ok(mv) = Move::from_gtp(gtp, color) {
                        let key = if color == Color::Black { "AB" } else { "AW" };
                        // SGF AB/AW are multi-valued: APPEND per stone instead
                        // of overwriting, so every initial stone survives.
                        root_node
                            .properties
                            .entry(key.to_string())
                            .or_default()
                            .push(mv.to_sgf(size));
                        root_node.placements.push(mv);
                    }
                }
                root_node.set_property("PB", info.black_player.clone());
                root_node.set_property("PW", info.white_player.clone());
            }
            match Game::from_tree(tree, None) {
                Ok(game) => {
                    self.contribute.active_games.insert(game_id.clone(), game);
                }
                Err(_) => return,
            }
        }
        let Some(game) = self.contribute.active_games.get_mut(&game_id) else {
            return;
        };
        let moves: Vec<Move> = info
            .moves
            .iter()
            .filter_map(|(player, gtp)| {
                parse_player_code(player).and_then(|c| Move::from_gtp(gtp, c).ok())
            })
            .collect();
        // Upstream `sync_branch` never moves `current_node`
        // (game.py:225-230): the spectator keeps its display position while
        // the branch grows underneath it. Restore it after the sync. A line
        // containing an illegal move is skipped whole (kata-core validates
        // before mutating, leaving the tree untouched).
        let display = game.current;
        let Ok(last) = game.sync_branch(&moves) else {
            return;
        };
        game.tree
            .set_analysis(last, &analysis, None, false, None, false);
        if new_game {
            let _ = game.set_current_node(last);
        } else if game.current != display {
            let _ = game.set_current_node(display);
        }
        // Keep the displayed copy in sync when this is the shown game.
        if self.contribute.showing_game.as_deref() == Some(game_id.as_str()) {
            let snapshot = game.clone();
            self.game = snapshot;
            self.bump_board();
        }
    }

    // ------------------------------------------------------------------
    // Spectator advance loop
    // ------------------------------------------------------------------

    /// M5-52: advance the shown contribute game. Drive from the app tick with
    /// the frame `dt` (upstream `advance_showing_game`,
    /// contribute_engine.py:90-137).
    pub fn tick_contribute(&mut self, dt: f64) {
        if self.contribute.engine.is_none() && self.contribute.active_games.is_empty() {
            return;
        }
        self.contribute.last_advance += dt;
        let Some(id) = self.contribute.showing_game.clone() else {
            self.pick_contribute_game_to_show();
            return;
        };
        if !self.contribute.active_games.contains_key(&id) {
            self.contribute.showing_game = None;
            return;
        }
        let end_result = self
            .contribute
            .active_games
            .get_mut(&id)
            .and_then(contribute_game_ended);
        if end_result.is_some() {
            self.contribute.finished_games.insert(id.clone());
            if self.contribute.last_advance > CONTRIBUTE_SHOW_RESULT_TIME {
                let save_opts = self.sgf_save_options();
                let save_path = if self.config.contribute.savesgf {
                    contribute_save_path(&self.config.contribute.savepath, &id)
                } else {
                    None
                };
                if let (Some(game), Some(path)) =
                    (self.contribute.active_games.get_mut(&id), save_path)
                {
                    let parent = path.parent().map(|p| p.to_path_buf());
                    if parent.is_some_and(|p| std::fs::create_dir_all(p).is_ok())
                        || path.parent().is_none()
                    {
                        let _ = game.write_sgf(&path, &save_opts);
                    }
                }
                self.contribute.active_games.remove(&id);
                self.contribute.showing_game = None;
                self.contribute.last_advance = 0.0;
                let lang = self.config.general.parsed_lang();
                self.set_status(tr_ui(lang, "contrib:next-game"));
            }
            return;
        }
        let maxgames = if self.config.contribute.maxgames == 0 {
            CONTRIBUTE_DEFAULT_MAX_GAMES
        } else {
            self.config.contribute.maxgames
        } as usize;
        let over_buffer = self.contribute.active_games.len() > 2 * maxgames;
        if self.contribute.last_advance > self.config.contribute.movespeed || over_buffer {
            let mut advanced = false;
            if let Some(game) = self.contribute.active_games.get_mut(&id)
                && !game.tree.ordered_children(game.current).is_empty()
            {
                game.redo(1);
                advanced = true;
                let snapshot = game.clone();
                self.game = snapshot;
            }
            if advanced {
                self.contribute.last_advance = 0.0;
                self.bump_board();
            } else if self.contribute.last_advance > CONTRIBUTE_GIVE_UP_AFTER {
                // Stuck at a leaf with no continuation — give up on showing it.
                self.contribute.showing_game = None;
                let lang = self.config.general.parsed_lang();
                self.set_status(tr_ui(lang, "contrib:abandon-stuck"));
            }
        }
    }

    /// Show the buffered game with the most moves left (upstream walks the
    /// `children[0]` chain counting remaining moves,
    /// contribute_engine.py:120-133).
    fn pick_contribute_game_to_show(&mut self) {
        if self.contribute.active_games.is_empty() {
            return;
        }
        let mut best: Option<(usize, String)> = None;
        let ids: Vec<String> = self.contribute.active_games.keys().cloned().collect();
        for gid in ids {
            let game = &self.contribute.active_games[&gid];
            let mut node = game.current;
            let mut count = 0usize;
            while let Some(&first) = game.tree.ordered_children(node).first() {
                node = first;
                count += 1;
            }
            if best.as_ref().is_none_or(|(c, _)| count > *c) {
                best = Some((count, gid));
            }
        }
        if let Some((remaining, gid)) = best {
            self.contribute.showing_game = Some(gid.clone());
            self.contribute.last_advance = 0.0;
            if let Some(game) = self.contribute.active_games.get(&gid) {
                self.game = game.clone();
            }
            let lang = self.config.general.parsed_lang();
            self.set_status(
                tr_ui(lang, "contrib:showing-game")
                    .replace("{gid}", &gid)
                    .replace("{n}", &remaining.to_string()),
            );
            self.bump_board();
        }
    }

    /// M5-52: spectator status line (upstream `KataGoContributeEngine.status`).
    pub fn contribute_status(&self) -> Option<String> {
        let engine = self.contribute.engine.as_ref()?;
        Some(engine.format_status_string(
            self.contribute.active_games.len(),
            self.contribute.finished_games.len(),
        ))
    }
}

/// Upstream `KataGoContributeEngine.game_ended` (contribute_engine.py:82-89):
/// a pass position whose analysis also prefers pass gets the second pass
/// played to actually end the game, then the end result decides.
fn contribute_game_ended(game: &mut Game) -> Option<String> {
    let cn = game.current;
    if game.tree.node(cn).is_pass() && game.tree.node(cn).analysis.exists() {
        let candidates = game.tree.candidate_moves(cn);
        if candidates
            .first()
            .is_some_and(|m| m.info.move_gtp == "pass")
        {
            let next = game.tree.next_player(cn);
            let _ = game.play(Move::pass(next), false);
        }
    }
    game.end_result()
}

/// Resolve `<savepath>/<game_id>.sgf`. Relative paths stay relative to the
/// current directory (upstream default `./dist_sgf/`); tests inject absolute
/// temp dirs.
fn contribute_save_path(savepath: &str, game_id: &str) -> Option<PathBuf> {
    let dir = savepath.trim();
    if dir.is_empty() {
        return None;
    }
    let mut name = game_id.to_string();
    for c in ['/', '\\', ':'] {
        name = name.replace(c, "_");
    }
    Some(PathBuf::from(dir).join(format!("{name}.sgf")))
}
