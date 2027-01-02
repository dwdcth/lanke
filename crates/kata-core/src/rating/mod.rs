//! Glicko-2 rating engine, original Chinese Go campaigns, and player profile persistence.

pub mod campaign;
pub mod glicko2;
pub mod profile;

pub use campaign::{
    CampaignKind, CampaignOutcome, CampaignPreset, CampaignStage, CampaignState,
    builtin_campaigns, find_campaign,
};
pub use glicko2::{
    DEFAULT_RATING, DEFAULT_RD, DEFAULT_TAU, DEFAULT_VOLATILITY, GLICKO2_SCALE, Glicko2Match,
    Glicko2Rating, format_go_rank, format_go_rank_en, format_go_rank_zh, rating_to_kyu_rank,
};
pub use profile::{
    MAX_HISTORY_ENTRIES, PROFILE_SCHEMA_VERSION, PlayerProfile, RatedGameEntry, SkillRadarPoint,
};
