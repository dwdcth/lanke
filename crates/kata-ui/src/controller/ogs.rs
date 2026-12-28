//! OGS state & kernel anti-cheat hard lock (ZERO `cpui`).
//!
//! When an active OGS game is registered (`active_game.is_some()`), EVERY
//! analysis / AI / coach / progressive-hint / Analyze-mode / selfplay /
//! setup-position entry point refuses to run and tears down running engines.

use kata_core::{AppMode, Color, OgsConfig};

use crate::controller::AppController;

pub const OGS_LOCK_MESSAGE: &str = "OGS 活跃对局中已强制锁定：禁用引擎分析、AI 落子与讲棋";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OgsActiveGame {
    pub game_id: u64,
    pub player_color: Color,
    pub opponent_name: String,
}

#[derive(Debug, Default)]
pub struct OgsControllerState {
    pub active_game: Option<OgsActiveGame>,
    /// One-shot spectator fetch request consumed by `KataApp::poll_ogs_jobs`.
    pub pending_fetch_game_id: Option<u64>,
    pub loading: bool,
    pub last_summary: Option<String>,
    pub error: Option<String>,
}

impl AppController {
    /// Kernel anti-cheat hard lock: true whenever the user is in an active OGS game.
    pub fn is_ogs_analysis_blocked(&self) -> bool {
        self.ogs.active_game.is_some()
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
        self.teardown_engine();
        self.cancel_coach();
        self.clear_progressive_hint();
        // Scrub any pre-existing stored engine evaluations so locked play shows zero analysis.
        for nid in self.game.tree.nodes_in_tree() {
            self.game.tree.node_mut(nid).analysis.clear();
        }
        self.pondering = false;
        self.selfplaying = false;
        self.mode = AppMode::Play;
        self.set_status(OGS_LOCK_MESSAGE);
        self.bump_board();
    }

    pub(crate) fn leave_ogs_active_game(&mut self) {
        self.ogs.active_game = None;
        self.set_status("已退出 OGS 活跃对局，分析与讲棋锁定已解除");
        self.bump_board();
    }

    pub(crate) fn update_ogs_config(&mut self, cfg: OgsConfig) {
        self.config.ogs = cfg;
        self.persist_config();
        self.ogs.error = None;
        self.set_status("OGS 配置已保存");
    }

    pub(crate) fn request_ogs_spectator_fetch(&mut self, game_id: u64) {
        if self.is_ogs_analysis_blocked() {
            self.ogs.error = Some(OGS_LOCK_MESSAGE.into());
            self.set_status(OGS_LOCK_MESSAGE);
            return;
        }
        if game_id == 0 {
            self.ogs.error = Some("请输入有效的 OGS 对局 ID".into());
            return;
        }
        self.ogs.loading = true;
        self.ogs.error = None;
        self.ogs.pending_fetch_game_id = Some(game_id);
        self.set_status(format!("正在只读拉取 OGS 观战棋谱 #{game_id}…"));
    }

    pub fn on_ogs_fetch_finished(&mut self, result: Result<(String, String), String>) {
        self.ogs.loading = false;
        if self.is_ogs_analysis_blocked() {
            self.ogs.error = Some(OGS_LOCK_MESSAGE.into());
            self.set_status(OGS_LOCK_MESSAGE);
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
                        self.set_status(format!("已载入 OGS 观战棋谱：{summary}"));
                    }
                    Err(e) => {
                        self.ogs.error = Some(format!("解析 OGS SGF 失败: {e}"));
                        self.set_status(format!("解析 OGS SGF 失败: {e}"));
                    }
                }
            }
            Err(e) => {
                self.ogs.error = Some(e.clone());
                self.set_status(format!("拉取 OGS 棋谱失败: {e}"));
            }
        }
    }
}
