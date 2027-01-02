//! OGS state, in-memory OAuth2 session token, and kernel anti-cheat hard lock (ZERO `cpui`).
//!
//! When an active OGS game is registered (`active_game.is_some()`), EVERY
//! analysis / AI / coach / progressive-hint / Analyze-mode / selfplay /
//! setup-position entry point refuses to run and tears down running engines.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use kata_core::{AppMode, Color, OgsConfig};
use kata_engine::{OgsGameSummary, redact_secrets, validate_ogs_base_url};

use crate::controller::AppController;

pub const OGS_LOCK_MESSAGE: &str = "OGS 活跃对局中已强制锁定：禁用引擎分析、AI 落子与讲棋";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OgsActiveGame {
    pub game_id: u64,
    pub player_color: Color,
    pub opponent_name: String,
}

#[derive(Default)]
pub struct OgsControllerState {
    pub active_game: Option<OgsActiveGame>,
    /// One-shot spectator fetch request consumed by `KataApp::poll_ogs_jobs`.
    pub pending_fetch_game_id: Option<u64>,
    /// In-memory-only OAuth2 access token (NEVER persisted to disk or printed in Debug).
    session_access_token: Option<String>,
    pub pending_oauth_login: bool,
    pub oauth_in_progress: bool,
    pub oauth_epoch: u64,
    pub oauth_cancel: Option<Arc<AtomicBool>>,
    pub pending_active_games_fetch: bool,
    pub active_games: Vec<OgsGameSummary>,
    pub loading: bool,
    pub last_summary: Option<String>,
    pub error: Option<String>,
}

impl std::fmt::Debug for OgsControllerState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OgsControllerState")
            .field("active_game", &self.active_game)
            .field("pending_fetch_game_id", &self.pending_fetch_game_id)
            .field(
                "session_access_token",
                &self.session_access_token.as_ref().map(|_| "***"),
            )
            .field("pending_oauth_login", &self.pending_oauth_login)
            .field("oauth_in_progress", &self.oauth_in_progress)
            .field("pending_active_games_fetch", &self.pending_active_games_fetch)
            .field("active_games_len", &self.active_games.len())
            .field("loading", &self.loading)
            .field("last_summary", &self.last_summary)
            .field("error", &self.error)
            .finish()
    }
}

impl OgsControllerState {
    pub fn session_token(&self) -> Option<&str> {
        self.session_access_token
            .as_deref()
            .filter(|s| !s.trim().is_empty())
    }
}

impl AppController {
    /// Kernel anti-cheat hard lock: true whenever the user is in an active OGS game.
    pub fn is_ogs_analysis_blocked(&self) -> bool {
        self.ogs.active_game.is_some()
    }

    pub fn has_ogs_auth(&self) -> bool {
        self.ogs.session_token().is_some() || !self.config.ogs.token_env.trim().is_empty()
    }

    pub(crate) fn enter_ogs_active_game(
        &mut self,
        game_id: u64,
        player_color: Color,
        opponent_name: String,
    ) {
        self.ogs.active_game = Some(OgsActiveGame {
            game_id,
            player_color,
            opponent_name,
        });
        self.ogs.pending_fetch_game_id = None;
        self.ogs.loading = false;
        self.ogs.error = None;
        self.exit_all_isolated_modes();
        self.stop_contribute();
        self.teardown_engine();
        self.cancel_coach();
        self.clear_progressive_hint();
        // Scrub any pre-existing stored engine evaluations so locked play shows zero analysis.
        for nid in self.game.tree.nodes_in_tree() {
            self.game.tree.node_mut(nid).analysis.clear();
        }
        self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
        self.reset_clocks();
        self.pondering = false;
        self.selfplaying = false;
        self.mode = AppMode::Play;
        self.set_status(self.ogs_lock_message());
        self.bump_board();
    }

    pub(crate) fn leave_ogs_active_game(&mut self) {
        self.ogs.active_game = None;
        self.set_status_bi(
            "已退出 OGS 活跃对局，锁定已解除（可切至分析模式或按 F2 恢复复盘）",
            "Left active OGS game; lock lifted (switch to Analyze or press F2 to resume review)",
        );
        self.bump_board();
    }

    pub(crate) fn update_ogs_config(&mut self, cfg: OgsConfig) {
        self.config.ogs = cfg;
        self.persist_config();
        self.ogs.error = None;
        self.set_status_bi("OGS 配置已保存", "OGS settings saved");
    }

    pub(crate) fn start_ogs_oauth_login(&mut self) {
        if self.ogs.oauth_in_progress {
            return;
        }
        if self.config.ogs.client_id.trim().is_empty() {
            let lang = self.config.general.parsed_lang();
            self.ogs.error = Some(crate::i18n::tr_bi(
                lang,
                "请先填写 OGS OAuth Client ID 并保存",
                "Enter and save the OGS OAuth Client ID first",
            ));
            return;
        }
        if let Err(e) = validate_ogs_base_url(&self.config.ogs.base_url) {
            self.ogs.error = Some(e.to_string());
            return;
        }
        self.ogs.pending_oauth_login = true;
        self.ogs.oauth_in_progress = true;
        self.ogs.oauth_epoch = self.ogs.oauth_epoch.wrapping_add(1);
        self.ogs.error = None;
        self.set_status_bi(
            "正在打开浏览器进行 OGS OAuth2 授权…",
            "Opening browser for OGS OAuth2 login…",
        );
    }

    pub(crate) fn cancel_ogs_oauth_login(&mut self) {
        if let Some(flag) = self.ogs.oauth_cancel.take() {
            flag.store(true, Ordering::Release);
        }
        self.ogs.oauth_epoch = self.ogs.oauth_epoch.wrapping_add(1);
        self.ogs.pending_oauth_login = false;
        self.ogs.oauth_in_progress = false;
        self.set_status_bi("已取消 OGS 登录", "OGS login cancelled");
    }

    pub fn on_ogs_auth_finished_with_epoch(&mut self, epoch: u64, res: Result<String, String>) {
        if epoch != self.ogs.oauth_epoch {
            return;
        }
        self.on_ogs_auth_finished(res);
    }

    pub fn on_ogs_auth_finished(&mut self, res: Result<String, String>) {
        self.ogs.oauth_in_progress = false;
        self.ogs.oauth_cancel = None;
        match res {
            Ok(tok) if !tok.trim().is_empty() => {
                self.ogs.session_access_token = Some(tok);
                self.ogs.error = None;
                self.set_status_bi(
                    "OGS OAuth2 登录成功（令牌仅驻留内存）",
                    "OGS OAuth2 login succeeded (token kept in memory only)",
                );
            }
            Ok(_) => {
                let lang = self.config.general.parsed_lang();
                self.ogs.error = Some(crate::i18n::tr_bi(
                    lang,
                    "OGS OAuth2 返回了空令牌",
                    "OGS OAuth2 returned an empty token",
                ));
            }
            Err(e) => {
                let safe = redact_secrets(&e);
                self.ogs.error = Some(safe.clone());
                self.set_status_bi(
                    format!("OGS OAuth2 登录失败: {safe}"),
                    format!("OGS OAuth2 login failed: {safe}"),
                );
            }
        }
    }

    pub(crate) fn request_ogs_active_games(&mut self) {
        if !self.has_ogs_auth() {
            let lang = self.config.general.parsed_lang();
            self.ogs.error = Some(crate::i18n::tr_bi(
                lang,
                "请先完成 OGS OAuth2 登录或配置环境变量令牌",
                "Complete OGS OAuth2 login or configure a token env var first",
            ));
            return;
        }
        if self.ogs.loading {
            return;
        }
        self.ogs.loading = true;
        self.ogs.pending_active_games_fetch = true;
        self.ogs.error = None;
        self.set_status_bi(
            "正在拉取 OGS 进行中通信对局列表…",
            "Fetching active OGS correspondence games…",
        );
    }

    pub fn on_ogs_active_games_finished(&mut self, res: Result<Vec<OgsGameSummary>, String>) {
        self.ogs.loading = false;
        match res {
            Ok(games) => {
                let count = games.len();
                self.ogs.active_games = games;
                self.ogs.error = None;
                self.set_status_bi(
                    format!("已拉取 {count} 局进行中的 OGS 对局"),
                    format!("Fetched {count} active OGS game(s)"),
                );
            }
            Err(e) => {
                let safe = redact_secrets(&e);
                self.ogs.error = Some(safe.clone());
                self.set_status_bi(
                    format!("拉取 OGS 对局列表失败: {safe}"),
                    format!("Failed to fetch OGS active games: {safe}"),
                );
            }
        }
    }

    pub(crate) fn request_ogs_spectator_fetch(&mut self, game_id: u64) {
        if self.is_ogs_analysis_blocked() {
            self.ogs.error = Some(OGS_LOCK_MESSAGE.into());
            self.set_status(self.ogs_lock_message());
            return;
        }
        if game_id == 0 {
            let lang = self.config.general.parsed_lang();
            self.ogs.error = Some(crate::i18n::tr_bi(
                lang,
                "请输入有效的 OGS 对局 ID",
                "Enter a valid OGS game ID",
            ));
            return;
        }
        self.ogs.loading = true;
        self.ogs.error = None;
        self.ogs.pending_fetch_game_id = Some(game_id);
        self.set_status_bi(
            format!("正在只读拉取 OGS 观战棋谱 #{game_id}…"),
            format!("Fetching read-only OGS spectator game #{game_id}…"),
        );
    }

    pub fn on_ogs_fetch_finished(&mut self, result: Result<(String, String), String>) {
        self.ogs.loading = false;
        if self.is_ogs_analysis_blocked() {
            self.ogs.error = Some(OGS_LOCK_MESSAGE.into());
            self.set_status(self.ogs_lock_message());
            return;
        }
        match result {
            Ok((summary, sgf)) => {
                self.ogs.last_summary = Some(summary.clone());
                self.ogs.error = None;
                // Detach any active campaign so a spectator record never credits Glicko/campaign stats.
                self.rating.active_campaign_id = None;
                self.rating.campaign_ai_kyu_override = None;
                match self.load_sgf_content(&sgf) {
                    Ok(()) => {
                        if let Ok(db) = self.records_db() {
                            let label = if summary.trim().is_empty() {
                                "ogs_game.sgf".to_string()
                            } else {
                                format!("{summary}.sgf")
                            };
                            let prepared = kata_db::PreparedGame::from_tree(
                                &self.game.tree,
                                sgf.as_bytes(),
                                sgf.clone(),
                                kata_db::GameSource::Ogs,
                                label,
                            );
                            if db.ingest_game(prepared, None).is_ok() {
                                let _ = db.persist();
                            }
                        }
                        self.set_status_bi(
                            format!("已载入 OGS 观战棋谱：{summary}"),
                            format!("Loaded OGS spectator game: {summary}"),
                        );
                    }
                    Err(e) => {
                        let lang = self.config.general.parsed_lang();
                        self.ogs.error = Some(crate::i18n::tr_bi(
                            lang,
                            &format!("解析 OGS SGF 失败: {e}"),
                            &format!("Failed to parse OGS SGF: {e}"),
                        ));
                        self.set_status_bi(
                            format!("解析 OGS SGF 失败: {e}"),
                            format!("Failed to parse OGS SGF: {e}"),
                        );
                    }
                }
            }
            Err(e) => {
                self.ogs.error = Some(e.clone());
                self.set_status_bi(
                    format!("拉取 OGS 棋谱失败: {e}"),
                    format!("Failed to fetch OGS game: {e}"),
                );
            }
        }
    }
}
