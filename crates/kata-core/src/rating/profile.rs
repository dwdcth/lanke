//! Path-safe atomic persistence for `PlayerProfile`, rated history, and 5-axis radar trends.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::sgf::patch::write_file_atomic;

use super::campaign::{CampaignOutcome, CampaignState, find_campaign};
use super::glicko2::Glicko2Rating;

pub const PROFILE_SCHEMA_VERSION: u32 = 1;
pub const MAX_HISTORY_ENTRIES: usize = 500;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkillRadarPoint {
    pub timestamp_ms: u64,
    pub opening: f64,
    pub fighting: f64,
    pub whole_board: f64,
    pub endgame: f64,
    pub stability: f64,
    pub estimated_rank_label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RatedGameEntry {
    pub timestamp_ms: u64,
    pub opponent_name: String,
    pub opponent_rating: f64,
    pub score: f64,
    pub handicap: u8,
    pub ruleset: String,
    pub rating_before: f64,
    pub rating_after: f64,
    pub rd_after: f64,
    pub campaign_id: Option<String>,
    pub radar: Option<SkillRadarPoint>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerProfile {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default = "default_player_name")]
    pub player_name: String,
    #[serde(default)]
    pub glicko: Glicko2Rating,
    #[serde(default)]
    pub games_played: u32,
    #[serde(default)]
    pub wins: u32,
    #[serde(default)]
    pub losses: u32,
    #[serde(default)]
    pub draws: u32,
    #[serde(default)]
    pub history: Vec<RatedGameEntry>,
    #[serde(default)]
    pub campaigns: BTreeMap<String, CampaignState>,
    #[serde(default)]
    pub badges: Vec<String>,
    #[serde(default)]
    pub assessments: Vec<crate::assessment::AssessmentRecord>,
}

const fn default_version() -> u32 {
    PROFILE_SCHEMA_VERSION
}

fn default_player_name() -> String {
    "棋手".into()
}

impl Default for PlayerProfile {
    fn default() -> Self {
        Self {
            version: PROFILE_SCHEMA_VERSION,
            player_name: default_player_name(),
            glicko: Glicko2Rating::default(),
            games_played: 0,
            wins: 0,
            losses: 0,
            draws: 0,
            history: Vec::new(),
            campaigns: BTreeMap::new(),
            badges: Vec::new(),
            assessments: Vec::new(),
        }
    }
}

impl PlayerProfile {
    /// Record one rated game, update Glicko-2 + optional campaign state, and cap history.
    #[allow(clippy::too_many_arguments)]
    pub fn record_rated_game(
        &mut self,
        timestamp_ms: u64,
        opponent_name: String,
        opponent_rating: f64,
        opponent_rd: f64,
        score: f64,
        handicap: u8,
        ruleset: String,
        campaign_id: Option<String>,
        radar: Option<SkillRadarPoint>,
    ) -> Option<CampaignOutcome> {
        let clamped_score = if score.is_finite() {
            score.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let rating_before = self.glicko.rating;
        let updated = self
            .glicko
            .record_single_match(opponent_rating, opponent_rd, clamped_score);
        self.glicko = updated;
        self.games_played = self.games_played.saturating_add(1);
        if clamped_score >= 0.99 {
            self.wins = self.wins.saturating_add(1);
        } else if clamped_score <= 0.01 {
            self.losses = self.losses.saturating_add(1);
        } else {
            self.draws = self.draws.saturating_add(1);
        }

        self.history.push(RatedGameEntry {
            timestamp_ms,
            opponent_name,
            opponent_rating,
            score: clamped_score,
            handicap,
            ruleset,
            rating_before,
            rating_after: updated.rating,
            rd_after: updated.rd,
            campaign_id: campaign_id.clone(),
            radar,
        });
        if self.history.len() > MAX_HISTORY_ENTRIES {
            let overflow = self.history.len() - MAX_HISTORY_ENTRIES;
            self.history.drain(0..overflow);
        }

        let cid = campaign_id?;
        let preset = find_campaign(&cid)?;
        let st = self.campaigns.entry(cid).or_default();
        let outcome = st.record_result(&preset, clamped_score >= 0.99, clamped_score > 0.01 && clamped_score < 0.99);
        match &outcome {
            CampaignOutcome::StageCleared { badge: Some(b), .. }
            | CampaignOutcome::CampaignCompleted { badge: b }
                if !self.badges.contains(b) =>
            {
                self.badges.push(b.clone());
            }
            _ => {}
        }
        Some(outcome)
    }

    /// Compute the average 5-axis skill radar across the most recent `last_n` rated games.
    pub fn average_radar(&self, last_n: usize) -> Option<SkillRadarPoint> {
        let cap = last_n.max(1);
        let points: Vec<&SkillRadarPoint> = self
            .history
            .iter()
            .rev()
            .filter_map(|e| e.radar.as_ref())
            .take(cap)
            .collect();
        if points.is_empty() {
            return None;
        }
        let n = points.len() as f64;
        let avg = |f: fn(&SkillRadarPoint) -> f64| -> f64 {
            (points.iter().map(|p| f(p)).sum::<f64>() / n).clamp(0.0, 100.0)
        };
        Some(SkillRadarPoint {
            timestamp_ms: points[0].timestamp_ms,
            opening: avg(|p| p.opening),
            fighting: avg(|p| p.fighting),
            whole_board: avg(|p| p.whole_board),
            endgame: avg(|p| p.endgame),
            stability: avg(|p| p.stability),
            estimated_rank_label: points[0].estimated_rank_label.clone(),
        })
    }

    /// Store an assessment report, capped at `MAX_ASSESSMENT_RECORDS`.
    pub fn record_assessment(&mut self, rec: crate::assessment::AssessmentRecord) {
        self.assessments.push(rec);
        let cap = crate::assessment::MAX_ASSESSMENT_RECORDS;
        if self.assessments.len() > cap {
            let overflow = self.assessments.len() - cap;
            self.assessments.drain(0..overflow);
        }
    }

    /// Apply an assessment estimate to the player's Glicko-2 profile:
    /// initializes directly when `< 3` rated games played, otherwise blends conservatively.
    pub fn apply_assessment_to_glicko(&mut self, rec: &crate::assessment::AssessmentRecord) {
        let target_r = rec.rating.clamp(200.0, 2850.0);
        let target_rd = rec.rd.clamp(55.0, 300.0);
        if self.games_played < 3 {
            self.glicko.rating = target_r;
            self.glicko.rd = target_rd;
        } else {
            self.glicko.rating = (self.glicko.rating * 0.65 + target_r * 0.35).clamp(200.0, 2850.0);
            self.glicko.rd = self.glicko.rd.min((self.glicko.rd + target_rd) * 0.5);
        }
    }

    /// Load a profile from `path`, returning `Default` when the file does not exist.
    /// On JSON corruption, backs up the corrupt file to `<path>.corrupt.bak` before returning the error.
    pub fn load_from(path: &Path) -> Result<Self, CoreError> {
        match std::fs::read_to_string(path) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(p) => Ok(p),
                Err(e) => {
                    let bak = path.with_extension("json.corrupt.bak");
                    let _ = std::fs::copy(path, bak);
                    Err(CoreError::Json(e))
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(CoreError::Io(e)),
        }
    }

    /// Validate `path` and atomically write JSON via sibling temp file + rename.
    pub fn save_atomic(&self, path: &Path) -> Result<(), CoreError> {
        if path.as_os_str().is_empty() || path.is_dir() {
            return Err(CoreError::Config("invalid profile file path".into()));
        }
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_vec_pretty(self)?;
        write_file_atomic(path, &json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn profile_atomic_roundtrip_and_history_cap() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "kata_rs_profile_test_{}_{nanos}",
            std::process::id()
        ));
        let file = dir.join("profile.json");

        let missing = PlayerProfile::load_from(&file).unwrap();
        assert_eq!(missing.games_played, 0);

        let mut profile = PlayerProfile::default();
        for i in 0..520u64 {
            profile.record_rated_game(
                i,
                "AI".into(),
                1500.0,
                120.0,
                1.0,
                0,
                "chinese".into(),
                Some("handicap_ladder".into()),
                Some(SkillRadarPoint {
                    timestamp_ms: i,
                    opening: 70.0,
                    fighting: 60.0,
                    whole_board: 80.0,
                    endgame: 75.0,
                    stability: 65.0,
                    estimated_rank_label: "3级".into(),
                }),
            );
        }
        assert_eq!(profile.history.len(), MAX_HISTORY_ENTRIES);
        assert!(profile.badges.contains(&"初登让子关".to_string()));
        let avg = profile.average_radar(10).unwrap();
        assert!((avg.opening - 70.0).abs() < 1e-9);

        profile.save_atomic(&file).unwrap();
        let reloaded = PlayerProfile::load_from(&file).unwrap();
        assert_eq!(reloaded.games_played, 520);
        assert_eq!(reloaded.history.len(), MAX_HISTORY_ENTRIES);
        assert!((reloaded.glicko.rating - profile.glicko.rating).abs() < 1e-9);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
