//! Original Go campaign presets: 让子关 / 十番棋 / 擂台升降赛.
//!
//! Strictly original Chinese Go challenge structures with zero proprietary
//! characters, portraits, or dialogue copied from commercial Go software.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CampaignKind {
    HandicapLadder,
    TenGameMatch,
    ArenaGauntlet,
}

impl CampaignKind {
    pub fn label_zh(self) -> &'static str {
        match self {
            CampaignKind::HandicapLadder => "让子关",
            CampaignKind::TenGameMatch => "十番棋",
            CampaignKind::ArenaGauntlet => "擂台升降赛",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            CampaignKind::HandicapLadder => "Handicap Ladder",
            CampaignKind::TenGameMatch => "Ten-Game Match",
            CampaignKind::ArenaGauntlet => "Arena Gauntlet",
        }
    }

    pub fn label(self, lang: crate::Lang) -> &'static str {
        match lang {
            crate::Lang::ZhCn | crate::Lang::ZhTw => self.label_zh(),
            _ => self.label_en(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CampaignStage {
    pub id: String,
    pub title_zh: String,
    pub title_en: String,
    pub opponent_name_zh: String,
    pub opponent_name_en: String,
    pub opponent_rating: f64,
    pub ai_strategy: String,
    pub ai_kyu_rank: Option<f64>,
    pub human_style_profile: Option<String>,
    pub handicap: u8,
    pub komi: f64,
    pub wins_needed: u32,
    pub total_games: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CampaignPreset {
    pub id: String,
    pub kind: CampaignKind,
    pub title_zh: String,
    pub title_en: String,
    pub description_zh: String,
    pub description_en: String,
    pub stages: Vec<CampaignStage>,
}

/// Persistent progress for one campaign preset.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CampaignState {
    pub stage_index: usize,
    pub stage_wins: u32,
    pub stage_losses: u32,
    pub stage_draws: u32,
    pub current_streak: u32,
    pub best_streak: u32,
    pub completed_stage_ids: Vec<String>,
    pub completed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CampaignOutcome {
    InProgress { stage_index: usize },
    StageCleared { next_stage: usize, badge: Option<String> },
    StageDemoted { prev_stage: usize },
    CampaignCompleted { badge: String },
}

impl CampaignState {
    /// Update progress for one finished game inside `preset`.
    pub fn record_result(
        &mut self,
        preset: &CampaignPreset,
        won: bool,
        draw: bool,
    ) -> CampaignOutcome {
        if preset.stages.is_empty() || self.completed {
            return CampaignOutcome::InProgress {
                stage_index: self.stage_index,
            };
        }
        let idx = self.stage_index.min(preset.stages.len() - 1);
        let stage = &preset.stages[idx];

        // In Arena Gauntlet mode, losing twice in a row steps down one tier.
        if draw {
            self.stage_draws += 1;
        } else if won {
            self.stage_wins += 1;
            self.current_streak += 1;
            self.best_streak = self.best_streak.max(self.current_streak);
        } else {
            self.stage_losses += 1;
            self.current_streak = 0;
        }

        if self.stage_wins >= stage.wins_needed {
            if !self.completed_stage_ids.contains(&stage.id) {
                self.completed_stage_ids.push(stage.id.clone());
            }
            self.stage_wins = 0;
            self.stage_losses = 0;
            self.stage_draws = 0;
            if idx + 1 >= preset.stages.len() {
                self.completed = true;
                let badge = match preset.kind {
                    CampaignKind::HandicapLadder => "初登让子关",
                    CampaignKind::TenGameMatch => "十番棋优胜",
                    CampaignKind::ArenaGauntlet => "擂台连胜",
                };
                return CampaignOutcome::CampaignCompleted {
                    badge: badge.to_string(),
                };
            }
            self.stage_index = idx + 1;
            let badge = (self.best_streak >= 3).then(|| "势如破竹".to_string());
            return CampaignOutcome::StageCleared {
                next_stage: self.stage_index,
                badge,
            };
        }

        // In Arena Gauntlet mode, losing twice in the current stage steps down one tier.
        if preset.kind == CampaignKind::ArenaGauntlet && self.stage_losses >= 2 && idx > 0 {
            self.stage_wins = 0;
            self.stage_losses = 0;
            self.stage_draws = 0;
            self.stage_index = idx - 1;
            return CampaignOutcome::StageDemoted {
                prev_stage: self.stage_index,
            };
        }

        // In Ten-Game Match, reaching total games without enough wins restarts the series.
        if preset.kind == CampaignKind::TenGameMatch
            && self.stage_wins + self.stage_losses + self.stage_draws >= stage.total_games
        {
            self.stage_wins = 0;
            self.stage_losses = 0;
            self.stage_draws = 0;
        }

        CampaignOutcome::InProgress {
            stage_index: self.stage_index,
        }
    }
}

/// Built-in original Chinese Go challenge campaigns (Chinese rules default).
pub fn builtin_campaigns() -> Vec<CampaignPreset> {
    vec![
        CampaignPreset {
            id: "handicap_ladder".into(),
            kind: CampaignKind::HandicapLadder,
            title_zh: "让子关：循序渐进".into(),
            title_en: "Handicap Ladder".into(),
            description_zh: "从让四子关一路稳步进阶至让先关（中国规则，让子贴 0.5 目）。".into(),
            description_en: "Climb from 4-stone handicap to no-komi even games (Chinese rules).".into(),
            stages: vec![
                CampaignStage {
                    id: "hl_4".into(),
                    title_zh: "让四子关".into(),
                    title_en: "4-Stone Gate".into(),
                    opponent_name_zh: "青竹弈者（10级）".into(),
                    opponent_name_en: "Bamboo Bot (10K)".into(),
                    opponent_rating: 1000.0,
                    ai_strategy: "ai:p:rank".into(),
                    ai_kyu_rank: Some(10.0),
                    human_style_profile: None,
                    handicap: 4,
                    komi: 0.5,
                    wins_needed: 2,
                    total_games: 3,
                },
                CampaignStage {
                    id: "hl_3".into(),
                    title_zh: "让三子关".into(),
                    title_en: "3-Stone Gate".into(),
                    opponent_name_zh: "松涛弈者（7级）".into(),
                    opponent_name_en: "Pine Bot (7K)".into(),
                    opponent_rating: 1300.0,
                    ai_strategy: "ai:p:rank".into(),
                    ai_kyu_rank: Some(7.0),
                    human_style_profile: None,
                    handicap: 3,
                    komi: 0.5,
                    wins_needed: 2,
                    total_games: 3,
                },
                CampaignStage {
                    id: "hl_2".into(),
                    title_zh: "让二子关".into(),
                    title_en: "2-Stone Gate".into(),
                    opponent_name_zh: "砚溪弈者（4级）".into(),
                    opponent_name_en: "Inkstone Bot (4K)".into(),
                    opponent_rating: 1600.0,
                    ai_strategy: "ai:p:rank".into(),
                    ai_kyu_rank: Some(4.0),
                    human_style_profile: None,
                    handicap: 2,
                    komi: 0.5,
                    wins_needed: 2,
                    total_games: 3,
                },
                CampaignStage {
                    id: "hl_1".into(),
                    title_zh: "让先关".into(),
                    title_en: "No-Komi Gate".into(),
                    opponent_name_zh: "云山弈者（1级）".into(),
                    opponent_name_en: "Cloud Bot (1K)".into(),
                    opponent_rating: 1900.0,
                    ai_strategy: "ai:p:rank".into(),
                    ai_kyu_rank: Some(1.0),
                    human_style_profile: None,
                    handicap: 0,
                    komi: 0.5,
                    wins_needed: 2,
                    total_games: 3,
                },
            ],
        },
        CampaignPreset {
            id: "ten_game_match".into(),
            kind: CampaignKind::TenGameMatch,
            title_zh: "十番棋：分先争锋".into(),
            title_en: "Ten-Game Match".into(),
            description_zh: "经典分先十番棋系列，率先取得 6 胜晋级（中国规则贴 7.5 目）。".into(),
            description_en: "Classic even-game 10-match series; win 6 games to advance.".into(),
            stages: vec![
                CampaignStage {
                    id: "tg_1d".into(),
                    title_zh: "业余初段十番棋".into(),
                    title_en: "1D Ten-Game Series".into(),
                    opponent_name_zh: "初段守擂 AI".into(),
                    opponent_name_en: "1D Challenger AI".into(),
                    opponent_rating: 2000.0,
                    ai_strategy: "ai:p:rank".into(),
                    ai_kyu_rank: Some(0.0),
                    human_style_profile: None,
                    handicap: 0,
                    komi: 7.5,
                    wins_needed: 6,
                    total_games: 10,
                },
                CampaignStage {
                    id: "tg_5d".into(),
                    title_zh: "业余五段十番棋".into(),
                    title_en: "5D Ten-Game Series".into(),
                    opponent_name_zh: "五段守擂 AI".into(),
                    opponent_name_en: "5D Challenger AI".into(),
                    opponent_rating: 2400.0,
                    ai_strategy: "ai:p:rank".into(),
                    ai_kyu_rank: Some(-4.0),
                    human_style_profile: None,
                    handicap: 0,
                    komi: 7.5,
                    wins_needed: 6,
                    total_games: 10,
                },
                CampaignStage {
                    id: "tg_peak".into(),
                    title_zh: "现代巅峰十番棋".into(),
                    title_en: "Modern Peak Series".into(),
                    opponent_name_zh: "现代全速 KataGo".into(),
                    opponent_name_en: "Modern Peak AI".into(),
                    opponent_rating: 2800.0,
                    ai_strategy: "ai:default".into(),
                    ai_kyu_rank: None,
                    human_style_profile: None,
                    handicap: 0,
                    komi: 7.5,
                    wins_needed: 6,
                    total_games: 10,
                },
            ],
        },
        CampaignPreset {
            id: "arena_gauntlet".into(),
            kind: CampaignKind::ArenaGauntlet,
            title_zh: "擂台升降赛：棋风百态".into(),
            title_en: "Style Arena Gauntlet".into(),
            description_zh: "四类棋风轮番守擂，累计负两局降台。".into(),
            description_en: "Face four distinct playing styles; win to climb, two losses demote.".into(),
            stages: vec![
                CampaignStage {
                    id: "ag_territory".into(),
                    title_zh: "一擂：实地派".into(),
                    title_en: "Stage 1: Territory".into(),
                    opponent_name_zh: "实地守擂者".into(),
                    opponent_name_en: "Territory Style".into(),
                    opponent_rating: 1700.0,
                    ai_strategy: "ai:p:territory".into(),
                    ai_kyu_rank: None,
                    human_style_profile: None,
                    handicap: 0,
                    komi: 7.5,
                    wins_needed: 2,
                    total_games: 3,
                },
                CampaignStage {
                    id: "ag_influence".into(),
                    title_zh: "二擂：厚势派".into(),
                    title_en: "Stage 2: Influence".into(),
                    opponent_name_zh: "厚势守擂者".into(),
                    opponent_name_en: "Influence Style".into(),
                    opponent_rating: 1950.0,
                    ai_strategy: "ai:p:influence".into(),
                    ai_kyu_rank: None,
                    human_style_profile: None,
                    handicap: 0,
                    komi: 7.5,
                    wins_needed: 2,
                    total_games: 3,
                },
                CampaignStage {
                    id: "ag_fighting".into(),
                    title_zh: "三擂：力战派".into(),
                    title_en: "Stage 3: Fighting".into(),
                    opponent_name_zh: "力战守擂者".into(),
                    opponent_name_en: "Fighting Style".into(),
                    opponent_rating: 2200.0,
                    ai_strategy: "ai:p:local".into(),
                    ai_kyu_rank: None,
                    human_style_profile: None,
                    handicap: 0,
                    komi: 7.5,
                    wins_needed: 2,
                    total_games: 3,
                },
                CampaignStage {
                    id: "ag_balanced".into(),
                    title_zh: "四擂：均衡派".into(),
                    title_en: "Stage 4: Balanced".into(),
                    opponent_name_zh: "均衡守擂者".into(),
                    opponent_name_en: "Balanced Style".into(),
                    opponent_rating: 2500.0,
                    ai_strategy: "ai:human".into(),
                    ai_kyu_rank: Some(-5.0),
                    human_style_profile: Some("proyear_2020".into()),
                    handicap: 0,
                    komi: 7.5,
                    wins_needed: 2,
                    total_games: 3,
                },
            ],
        },
    ]
}

pub fn find_campaign(id: &str) -> Option<CampaignPreset> {
    builtin_campaigns().into_iter().find(|c| c.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handicap_ladder_advances_and_completes() {
        let preset = find_campaign("handicap_ladder").unwrap();
        let mut st = CampaignState::default();
        assert_eq!(st.stage_index, 0);
        for _ in 0..preset.stages.len() - 1 {
            let _ = st.record_result(&preset, true, false);
            let out = st.record_result(&preset, true, false);
            assert!(matches!(out, CampaignOutcome::StageCleared { .. }));
        }
        let _ = st.record_result(&preset, true, false);
        let done = st.record_result(&preset, true, false);
        assert!(matches!(done, CampaignOutcome::CampaignCompleted { .. }));
        assert!(st.completed);
    }

    #[test]
    fn arena_gauntlet_demotes_on_two_losses() {
        let preset = find_campaign("arena_gauntlet").unwrap();
        let mut st = CampaignState::default();
        st.record_result(&preset, true, false);
        st.record_result(&preset, true, false);
        assert_eq!(st.stage_index, 1);

        st.record_result(&preset, false, false);
        let demoted = st.record_result(&preset, false, false);
        assert!(matches!(demoted, CampaignOutcome::StageDemoted { prev_stage: 0 }));
        assert_eq!(st.stage_index, 0);
    }
}
