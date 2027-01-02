//! Glicko-2 rating, campaigns (让子关/十番棋/擂台升降赛), self-play presets,
//! and pure-data Battle Card snapshot builder (ZERO `cpui`).

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use kata_ai::{
    AnnotationThresholds, MoveAnnotation, SkillRadar, annotate_game, compute_skill_radar,
    generate_game_report,
};
use kata_core::{
    AppMode, BoardSize, CampaignOutcome, Color, Game, PlayerProfile, PlayerType, Ruleset,
    SkillRadarPoint, find_campaign, format_go_rank_zh,
};

use crate::controller::{AppController, apply_player_info};

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Pure data snapshot driving both `DLG_BATTLE_CARD` and headless PNG export.
#[derive(Debug, Clone)]
pub struct BattleCardSnapshot {
    pub title: String,
    pub black_name: String,
    pub white_name: String,
    pub ruleset_label: String,
    pub result_label: String,
    pub move_count: usize,
    pub black_radar: SkillRadar,
    pub white_radar: SkillRadar,
    pub score_series: Vec<f64>,
    pub brilliant_count: usize,
    pub good_count: usize,
    pub inaccuracy_count: usize,
    pub mistake_count: usize,
    pub blunder_count: usize,
    pub glicko_rating: f64,
    pub glicko_rd: f64,
    pub glicko_rank_zh: String,
    pub estimated_rank_zh: String,
    pub badges: Vec<String>,
}

#[derive(Debug)]
pub struct RatingControllerState {
    pub profile: PlayerProfile,
    /// Test / CLI override so tests never touch `~/.lanke`.
    pub profile_path_override: Option<PathBuf>,
    pub active_campaign_id: Option<String>,
    pub selected_campaign_id: String,
    pub last_battle_card_status: String,
    pub last_error: Option<String>,
    /// Session-scoped AI rank override for the running campaign stage (never persisted to `config.ai`).
    pub(crate) campaign_ai_kyu_override: Option<f64>,
    /// Session-scoped Human SL profile override for campaign stages using `ai:human`.
    pub(crate) campaign_human_profile_override: Option<String>,
    /// Guards against silently overwriting a corrupt profile JSON with default data.
    pub(crate) profile_corrupt: bool,
}

impl Default for RatingControllerState {
    fn default() -> Self {
        Self {
            profile: PlayerProfile::default(),
            profile_path_override: None,
            active_campaign_id: None,
            selected_campaign_id: "handicap_ladder".into(),
            last_battle_card_status: String::new(),
            last_error: None,
            campaign_ai_kyu_override: None,
            campaign_human_profile_override: None,
            profile_corrupt: false,
        }
    }
}

impl AppController {
    /// Resolve persistence path: explicit override, then configured `rating_file`,
    /// then sibling `rating_profile.json` next to `config_path`.
    /// Returns `None` in isolated tests when none of those are set so tests
    /// NEVER write to the real home directory.
    pub(crate) fn resolved_profile_path(&self) -> Option<PathBuf> {
        if let Some(p) = &self.rating.profile_path_override {
            return Some(p.clone());
        }
        let configured = self.config.rating.rating_file.trim();
        if !configured.is_empty() {
            return Some(PathBuf::from(configured));
        }
        self.config_path
            .as_ref()
            .and_then(|cp| cp.parent())
            .map(|dir| dir.join("rating_profile.json"))
    }

    pub(crate) fn refresh_rating_profile(&mut self) {
        let Some(path) = self.resolved_profile_path() else {
            self.rating.profile.player_name = self.config.rating.player_name.clone();
            return;
        };
        match PlayerProfile::load_from(&path) {
            Ok(mut profile) => {
                if profile.player_name.trim().is_empty() {
                    profile.player_name = self.config.rating.player_name.clone();
                }
                self.rating.profile = profile;
                self.rating.last_error = None;
                self.rating.profile_corrupt = false;
            }
            Err(e) => {
                let lang = self.config.general.parsed_lang();
                self.rating.profile_corrupt = true;
                self.rating.last_error = Some(crate::i18n::tr_bi(
                    lang,
                    &format!("读取段位档案失败（已备份坏文件并禁止覆盖）: {e}"),
                    &format!("Failed to read rating profile (corrupt file backed up; overwrite disabled): {e}"),
                ));
            }
        }
    }

    /// Persist `self.rating.profile` atomically when not marked corrupt.
    pub(crate) fn save_rating_profile(&mut self) {
        if self.rating.profile_corrupt {
            return;
        }
        if let Some(path) = self.resolved_profile_path()
            && let Err(e) = self.rating.profile.save_atomic(&path)
        {
            let lang = self.config.general.parsed_lang();
            self.rating.last_error = Some(crate::i18n::tr_bi(
                lang,
                &format!("保存段位档案失败: {e}"),
                &format!("Failed to save rating profile: {e}"),
            ));
        }
    }

    pub(crate) fn record_rated_game(
        &mut self,
        player_color: Color,
        score: f64,
        opponent_name: String,
        opponent_rating: f64,
    ) {
        let report = generate_game_report(&self.game, &self.config.trainer.eval_thresholds, None);
        let anns = annotate_game(&self.game.tree, &AnnotationThresholds::default());
        let radar = compute_skill_radar(&report, player_color, &anns);
        let ts = now_unix_ms();
        let radar_pt = SkillRadarPoint {
            timestamp_ms: ts,
            opening: radar.opening,
            fighting: radar.fighting,
            whole_board: radar.whole_board,
            endgame: radar.endgame,
            stability: radar.stability,
            estimated_rank_label: radar.estimated_rank_label.clone(),
        };
        let handicap = self
            .game
            .tree
            .node(self.game.tree.root)
            .get_property("HA")
            .and_then(|v| v.trim().parse::<u8>().ok())
            .unwrap_or(0);
        let ruleset = self.game.tree.ruleset.as_canonical_str();
        let campaign_id = self.rating.active_campaign_id.clone();

        self.rating.profile.player_name = self.config.rating.player_name.clone();
        let outcome = self.rating.profile.record_rated_game(
            ts,
            opponent_name,
            opponent_rating,
            120.0,
            score,
            handicap,
            ruleset,
            campaign_id,
            Some(radar_pt),
        );
        if self.rating.profile_corrupt {
            let msg = "段位档案曾解析失败，已拒绝覆盖原文件以防历史丢失。";
            self.rating.last_error = Some(msg.into());
            self.set_status_bi(
                msg,
                "Rating profile failed to parse earlier; refusing to overwrite history.",
            );
            return;
        }
        if let Some(path) = self.resolved_profile_path()
            && let Err(e) = self.rating.profile.save_atomic(&path)
        {
            let lang = self.config.general.parsed_lang();
            self.rating.last_error = Some(crate::i18n::tr_bi(
                lang,
                &format!("保存段位档案失败: {e}"),
                &format!("Failed to save rating profile: {e}"),
            ));
            self.set_status_bi(
                format!("保存段位档案失败: {e}"),
                format!("Failed to save rating profile: {e}"),
            );
            return;
        }
        self.rating.last_error = None;
        let rank_zh = format_go_rank_zh(self.rating.profile.glicko.rating);
        let rank_en = kata_core::format_go_rank_en(self.rating.profile.glicko.rating);
        let (msg_zh, msg_en) = match outcome {
            Some(CampaignOutcome::CampaignCompleted { badge }) => (
                format!("定级已记录（{rank_zh}）· 恭喜通关获颁「{badge}」徽章！"),
                format!("Rating recorded ({rank_en}) · Campaign cleared! Badge: {badge}"),
            ),
            Some(CampaignOutcome::StageCleared { next_stage, .. }) => (
                format!("定级已记录（{rank_zh}）· 晋级第 {} 关！", next_stage + 1),
                format!("Rating recorded ({rank_en}) · Advanced to stage {}!", next_stage + 1),
            ),
            Some(CampaignOutcome::StageDemoted { prev_stage }) => (
                format!("定级已记录（{rank_zh}）· 擂台降回第 {} 关。", prev_stage + 1),
                format!("Rating recorded ({rank_en}) · Returned to stage {}.", prev_stage + 1),
            ),
            _ => (
                format!(
                    "定级已记录：{:.0} ± {:.0}（{rank_zh}）",
                    self.rating.profile.glicko.rating, self.rating.profile.glicko.rd
                ),
                format!(
                    "Rating recorded: {:.0} ± {:.0} ({rank_en})",
                    self.rating.profile.glicko.rating, self.rating.profile.glicko.rd
                ),
            ),
        };
        self.set_status_bi(msg_zh, msg_en);
    }

    pub(crate) fn start_campaign_stage(&mut self, campaign_id: &str) {
        if self.is_ogs_analysis_blocked() {
            self.set_status(self.ogs_lock_message());
            return;
        }
        let Some(preset) = find_campaign(campaign_id) else {
            let lang = self.config.general.parsed_lang();
            self.rating.last_error = Some(crate::i18n::tr_bi(
                lang,
                &format!("未找到挑战赛预设：{campaign_id}"),
                &format!("Campaign preset not found: {campaign_id}"),
            ));
            return;
        };
        let state = self
            .rating
            .profile
            .campaigns
            .entry(campaign_id.to_string())
            .or_default()
            .clone();
        let idx = state.stage_index.min(preset.stages.len().saturating_sub(1));
        let Some(stage) = preset.stages.get(idx) else {
            return;
        };
        let mut game = Game::new(
            BoardSize::square(19),
            stage.komi,
            Ruleset::Chinese,
            stage.handicap,
        );
        let human_model_ok = self
            .engine
            .as_ref()
            .and_then(|e| e.capabilities().human_model_configured)
            .unwrap_or_else(|| {
                !self.config.engine.humanlike_model.trim().is_empty()
                    || !kata_engine::local::resolve_default_human_model("")
                        .trim()
                        .is_empty()
            });
        let effective_strategy = if stage.ai_strategy == "ai:human" && !human_model_ok {
            "ai:p:rank"
        } else {
            stage.ai_strategy.as_str()
        };
        apply_player_info(&mut game, Color::Black, PlayerType::Human, "game:normal");
        apply_player_info(&mut game, Color::White, PlayerType::Ai, effective_strategy);
        game.player_info_mut(Color::Black).name = self.config.rating.player_name.clone();
        game.player_info_mut(Color::White).name = stage.opponent_name_zh.clone();
        let kyu_override = if effective_strategy == "ai:p:rank" {
            stage.ai_kyu_rank
        } else {
            None
        };
        let human_profile_override = if effective_strategy == "ai:human" {
            stage.human_style_profile.clone()
        } else {
            None
        };
        let root = game.tree.root;
        game.tree
            .node_mut(root)
            .set_property("PB", self.config.rating.player_name.clone());
        game.tree
            .node_mut(root)
            .set_property("PW", stage.opponent_name_zh.clone());
        self.rating.active_campaign_id = Some(campaign_id.to_string());
        self.rating.selected_campaign_id = campaign_id.to_string();
        self.start_game(game, None, AppMode::Play);
        self.rating.campaign_ai_kyu_override = kyu_override;
        self.rating.campaign_human_profile_override = human_profile_override;
        self.set_status_bi(
            format!(
                "开始挑战：{} · {}（让 {} 子，贴 {} 目）",
                preset.title_zh, stage.title_zh, stage.handicap, stage.komi
            ),
            format!(
                "Campaign started: {} · {} (handicap {}, komi {})",
                preset.title_zh, stage.title_zh, stage.handicap, stage.komi
            ),
        );
        self.maybe_trigger_ai_turn();
    }

    pub(crate) fn start_selfplay_preset(&mut self, preset_id: &str) {
        if self.is_ogs_analysis_blocked() {
            self.set_status(self.ogs_lock_message());
            return;
        }
        let (black_strat, white_strat, b_name, w_name, title) = match preset_id {
            "classical_vs_modern" => (
                "ai:p:influence",
                "ai:default",
                "古典厚势棋风",
                "现代 KataGo",
                "古典棋风 vs 现代 AI 参考谱",
            ),
            _ => (
                "ai:default",
                "ai:default",
                "现代高段 AI（黑）",
                "现代高段 AI（白）",
                "高段巅峰自战参考谱",
            ),
        };
        let mut game = Game::new(BoardSize::square(19), 7.5, Ruleset::Chinese, 0);
        apply_player_info(&mut game, Color::Black, PlayerType::Ai, black_strat);
        apply_player_info(&mut game, Color::White, PlayerType::Ai, white_strat);
        game.player_info_mut(Color::Black).name = b_name.into();
        game.player_info_mut(Color::White).name = w_name.into();
        let root = game.tree.root;
        game.tree.node_mut(root).set_property("PB", b_name);
        game.tree.node_mut(root).set_property("PW", w_name);
        self.rating.active_campaign_id = None;
        self.start_game(game, None, AppMode::Analyze);
        self.set_status_bi(format!("已创建：{title}"), format!("Created: {title}"));
        self.selfplay_to_end();
    }

    /// Build a complete Battle Card data snapshot from the active game & profile.
    pub fn build_battle_card_snapshot(&self) -> BattleCardSnapshot {
        let report = generate_game_report(&self.game, &self.config.trainer.eval_thresholds, None);
        let anns = annotate_game(&self.game.tree, &AnnotationThresholds::default());
        let black_radar = compute_skill_radar(&report, Color::Black, &anns);
        let white_radar = compute_skill_radar(&report, Color::White, &anns);

        let mut brilliant = 0;
        let mut good = 0;
        let mut inaccuracy = 0;
        let mut mistake = 0;
        let mut blunder = 0;
        for a in &anns {
            match a.annotation {
                MoveAnnotation::Brilliant => brilliant += 1,
                MoveAnnotation::Good => good += 1,
                MoveAnnotation::Inaccuracy => inaccuracy += 1,
                MoveAnnotation::Mistake => mistake += 1,
                MoveAnnotation::Blunder => blunder += 1,
                MoveAnnotation::Normal => {}
            }
        }

        let mut score_series = Vec::new();
        let path = self.game.tree.nodes_from_root(self.game.current);
        for &nid in &path {
            if let Some(s) = self.game.tree.node(nid).analysis.score() {
                score_series.push(s.clamp(-40.0, 40.0));
            }
        }

        let lang = self.config.general.parsed_lang();
        let ruleset_name = match self.game.tree.ruleset {
            Ruleset::Custom(_) => crate::i18n::tr_ui(lang, "custom"),
            _ => kata_core::tr(lang, &self.game.tree.ruleset.as_canonical_str()),
        };

        let b_name = {
            let n = self.game.player_info(Color::Black).name.trim();
            if n.is_empty() {
                crate::i18n::tr_ui(lang, "black_player")
            } else {
                n.to_string()
            }
        };
        let w_name = {
            let n = self.game.player_info(Color::White).name.trim();
            if n.is_empty() {
                crate::i18n::tr_ui(lang, "white_player")
            } else {
                n.to_string()
            }
        };
        let result_label = self
            .game
            .end_result()
            .map(|r| crate::i18n::format_end_result(lang, &r))
            .or_else(|| {
                score_series.last().map(|s| {
                    if *s >= 0.0 {
                        format!("{}+{s:.1}", kata_core::tr(lang, "short color B"))
                    } else {
                        format!("{}+{:.1}", kata_core::tr(lang, "short color W"), s.abs())
                    }
                })
            })
            .unwrap_or_else(|| crate::i18n::tr_ui(lang, "battle_card:in_progress"));

        let est = black_radar.estimated_rank_label.clone();
        BattleCardSnapshot {
            title: crate::i18n::tr_ui(lang, "battle_card:card_title"),
            black_name: b_name,
            white_name: w_name,
            ruleset_label: kata_core::i18n::tr_format(
                lang,
                "battle_card:komi_suffix",
                &[
                    ("ruleset", kata_core::i18n::FmtArg::Text(ruleset_name)),
                    (
                        "komi",
                        kata_core::i18n::FmtArg::Text(format!("{:.1}", self.game.tree.komi)),
                    ),
                ],
            ),
            result_label,
            move_count: path.len().saturating_sub(1),
            black_radar,
            white_radar,
            score_series,
            brilliant_count: brilliant,
            good_count: good,
            inaccuracy_count: inaccuracy,
            mistake_count: mistake,
            blunder_count: blunder,
            glicko_rating: self.rating.profile.glicko.rating,
            glicko_rd: self.rating.profile.glicko.rd,
            glicko_rank_zh: format_go_rank_zh(self.rating.profile.glicko.rating),
            estimated_rank_zh: est,
            badges: self.rating.profile.badges.clone(),
        }
    }
}
