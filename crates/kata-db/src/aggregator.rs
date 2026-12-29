//! Streaming `player_games` style aggregation, Welford baseline calibration,
//! empirical-Bayes shrinkage, pure-Rust normal CDF percentile mapping, and
//! localized `StyleTag` archetype generation.

use fjall::Keyspace;
use serde::{Deserialize, Serialize};

use crate::error::DbResult;
use crate::schema::{
    PerGameStyleVec, STYLE_FLAG_DRAW, STYLE_FLAG_HANDICAP, STYLE_FLAG_LOSS, STYLE_FLAG_STD19,
    STYLE_FLAG_TRASHED, STYLE_FLAG_WIN, VALID_CONTACT, VALID_CORNER_PREF, VALID_GAME_SAMPLE,
    VALID_OPENING_LOW, VALID_TENUKI, player_game_range,
};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct MetricNorm {
    pub mean: f64,
    pub std_dev: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StyleBaseline {
    pub opening_low_line: MetricNorm,
    pub contact_rate: MetricNorm,
    pub first_contact_ply: MetricNorm,
    pub tenuki_rate: MetricNorm,
    pub star_rate: MetricNorm,
    pub sansan_per_game: MetricNorm,
    pub ko_move_rate: MetricNorm,
    pub ko_init_per_game: MetricNorm,
    pub ai_delta_stdev: MetricNorm,
    pub ai_opening_acpl: MetricNorm,
    pub ai_middlegame_acpl: MetricNorm,
    pub ai_endgame_acpl: MetricNorm,
}

impl Default for StyleBaseline {
    fn default() -> Self {
        Self {
            opening_low_line: MetricNorm { mean: 0.48, std_dev: 0.11 },
            contact_rate: MetricNorm { mean: 0.27, std_dev: 0.07 },
            first_contact_ply: MetricNorm { mean: 22.0, std_dev: 10.0 },
            tenuki_rate: MetricNorm { mean: 0.29, std_dev: 0.07 },
            star_rate: MetricNorm { mean: 0.52, std_dev: 0.24 },
            sansan_per_game: MetricNorm { mean: 0.28, std_dev: 0.30 },
            ko_move_rate: MetricNorm { mean: 0.035, std_dev: 0.030 },
            ko_init_per_game: MetricNorm { mean: 0.35, std_dev: 0.35 },
            ai_delta_stdev: MetricNorm { mean: 0.00, std_dev: 0.45 },
            ai_opening_acpl: MetricNorm { mean: 0.45, std_dev: 0.25 },
            ai_middlegame_acpl: MetricNorm { mean: 0.85, std_dev: 0.45 },
            ai_endgame_acpl: MetricNorm { mean: 0.55, std_dev: 0.35 },
        }
    }
}

/// Pure-Rust standard normal CDF mapped to `0.0..=100.0` (Abramowitz & Stegun 7.1.26).
#[inline]
pub fn z_to_percentile(z: f64) -> f32 {
    if !z.is_finite() || z == 0.0 {
        return 50.0;
    }
    let zc = z.clamp(-6.0, 6.0);
    let x = zc.abs() / std::f64::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.3275911 * x);
    let poly = t
        * (0.254829592
            + t * (-0.284496736
                + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429))));
    let erf_abs = 1.0 - poly * (-x * x).exp();
    let erf = if zc >= 0.0 { erf_abs } else { -erf_abs };
    let cdf = 0.5 * (1.0 + erf);
    ((cdf * 100.0) as f32).clamp(0.0, 100.0)
}

#[derive(Default)]
struct WelfordStat {
    n: u64,
    mean: f64,
    m2: f64,
}

impl WelfordStat {
    #[inline]
    fn push(&mut self, x: f64) {
        if !x.is_finite() {
            return;
        }
        self.n += 1;
        let delta = x - self.mean;
        self.mean += delta / (self.n as f64);
        let delta2 = x - self.mean;
        self.m2 += delta * delta2;
    }

    fn to_norm(&self, fallback: MetricNorm) -> MetricNorm {
        if self.n < 20 {
            return fallback;
        }
        let variance = self.m2 / ((self.n - 1) as f64);
        MetricNorm {
            mean: self.mean,
            std_dev: variance.sqrt().max(1e-4),
        }
    }
}

/// Single-pass Welford calibration over non-trashed valid rows in `ks_player_games`.
pub fn calibrate_baseline_from_keyspace(ks_player_games: &Keyspace) -> DbResult<StyleBaseline> {
    let mut low = WelfordStat::default();
    let mut contact = WelfordStat::default();
    let mut first_ct = WelfordStat::default();
    let mut tenuki = WelfordStat::default();
    let mut star = WelfordStat::default();
    let mut sansan = WelfordStat::default();
    let mut ko_rate = WelfordStat::default();
    let mut ko_init = WelfordStat::default();
    let mut delta_sd = WelfordStat::default();
    let mut open_acpl = WelfordStat::default();
    let mut mid_acpl = WelfordStat::default();
    let mut end_acpl = WelfordStat::default();

    for guard in ks_player_games.iter() {
        let (_k, val) = guard.into_inner()?;
        let Ok(v) = postcard::from_bytes::<PerGameStyleVec>(&val) else {
            continue;
        };
        if (v.flags & STYLE_FLAG_TRASHED) != 0
            || (v.flags & STYLE_FLAG_STD19) == 0
            || (v.flags & STYLE_FLAG_HANDICAP) != 0
            || (v.valid_mask & VALID_GAME_SAMPLE) == 0
        {
            continue;
        }
        if (v.valid_mask & VALID_OPENING_LOW) != 0 {
            low.push(f64::from(v.opening_low_line_ratio));
        }
        if (v.valid_mask & VALID_CONTACT) != 0 {
            contact.push(f64::from(v.contact_move_ratio));
            let fc = if v.first_contact_ply <= 0.0 {
                150.0
            } else {
                f64::from(v.first_contact_ply)
            };
            first_ct.push(fc);
        }
        if (v.valid_mask & VALID_TENUKI) != 0 {
            tenuki.push(f64::from(v.tenuki_ratio));
        }
        if (v.valid_mask & VALID_CORNER_PREF) != 0 {
            star.push(f64::from(v.star_point_ratio));
            sansan.push(f64::from(v.early_sansan_invasions));
        }
        ko_rate.push(f64::from(v.ko_move_ratio));
        ko_init.push(f64::from(v.ko_fights_initiated));
        if v.ai_analyzed {
            delta_sd.push(f64::from(v.avg_delta_stdev));
            open_acpl.push(f64::from(v.opening_acpl));
            mid_acpl.push(f64::from(v.middlegame_acpl));
            end_acpl.push(f64::from(v.endgame_acpl));
        }
    }

    let def = StyleBaseline::default();
    Ok(StyleBaseline {
        opening_low_line: low.to_norm(def.opening_low_line),
        contact_rate: contact.to_norm(def.contact_rate),
        first_contact_ply: first_ct.to_norm(def.first_contact_ply),
        tenuki_rate: tenuki.to_norm(def.tenuki_rate),
        star_rate: star.to_norm(def.star_rate),
        sansan_per_game: sansan.to_norm(def.sansan_per_game),
        ko_move_rate: ko_rate.to_norm(def.ko_move_rate),
        ko_init_per_game: ko_init.to_norm(def.ko_init_per_game),
        ai_delta_stdev: delta_sd.to_norm(def.ai_delta_stdev),
        ai_opening_acpl: open_acpl.to_norm(def.ai_opening_acpl),
        ai_middlegame_acpl: mid_acpl.to_norm(def.ai_middlegame_acpl),
        ai_endgame_acpl: end_acpl.to_norm(def.ai_endgame_acpl),
    })
}

#[derive(Debug, Clone)]
pub struct StyleQueryConfig {
    /// `Some(false)` = Black only, `Some(true)` = White only, `None` = both.
    pub filter_white: Option<bool>,
    /// Include only standard 19x19 games (default `true` to match 19x19 empirical baselines).
    pub std19_only: bool,
    /// Exclude handicap games (default `true`).
    pub exclude_handicap: bool,
    pub date_range: Option<(u32, u32)>,
    pub max_recent_games: usize,
    pub recency_half_life_games: Option<f64>,
    pub shrinkage_kappa: f64,
    pub min_games_for_tags: u32,
    pub min_ai_games_for_tags: u32,
}

impl Default for StyleQueryConfig {
    fn default() -> Self {
        Self {
            filter_white: None,
            std19_only: true,
            exclude_handicap: true,
            date_range: None,
            max_recent_games: 200,
            recency_half_life_games: Some(120.0),
            shrinkage_kappa: 8.0,
            min_games_for_tags: 5,
            min_ai_games_for_tags: 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StyleTag {
    TerritoryMaster,
    InfluenceArtist,
    FierceFighter,
    PeacefulStrategist,
    FlexibleTenuki,
    LocalFocused,
    ModernStarSanSan,
    ClassicalKomoku,
    KoSpecialist,
    SharpTactician,
    SolidSimplifier,
    BalancedAllRounder,
}

impl StyleTag {
    pub fn i18n_key(self) -> &'static str {
        match self {
            Self::TerritoryMaster => "style:tag_territory_master",
            Self::InfluenceArtist => "style:tag_influence_artist",
            Self::FierceFighter => "style:tag_fierce_fighter",
            Self::PeacefulStrategist => "style:tag_peaceful_strategist",
            Self::FlexibleTenuki => "style:tag_flexible_tenuki",
            Self::LocalFocused => "style:tag_local_focused",
            Self::ModernStarSanSan => "style:tag_modern_star",
            Self::ClassicalKomoku => "style:tag_classical_komoku",
            Self::KoSpecialist => "style:tag_ko_specialist",
            Self::SharpTactician => "style:tag_sharp_tactician",
            Self::SolidSimplifier => "style:tag_solid_simplifier",
            Self::BalancedAllRounder => "style:tag_balanced",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlayerStyleProfile {
    pub player_id: u32,
    pub games_scanned: u32,
    pub valid_games: u32,
    pub ai_games: u32,
    pub wins: u32,
    pub losses: u32,
    pub draws: u32,
    // 6-axis radar percentiles (0.0..=100.0)
    pub territory: f32,
    pub aggression: f32,
    pub flexibility: f32,
    pub modern_opening: f32,
    pub ko_tenacity: f32,
    pub sharpness: Option<f32>,
    // Raw weighted means
    pub raw_opening_low_line: Option<f32>,
    pub raw_contact_ratio: Option<f32>,
    pub raw_tenuki_ratio: Option<f32>,
    pub raw_star_ratio: Option<f32>,
    pub raw_ko_ratio: Option<f32>,
    // L2 stage ACPLs (lower is better)
    pub opening_acpl: Option<f32>,
    pub middlegame_acpl: Option<f32>,
    pub endgame_acpl: Option<f32>,
    pub tags: Vec<StyleTag>,
}

#[derive(Default)]
struct WeightedMean {
    sum_xw: f64,
    sum_w: f64,
    n: u32,
}

impl WeightedMean {
    #[inline]
    fn push(&mut self, x: f64, w: f64) {
        if x.is_finite() && w > 0.0 {
            self.sum_xw += x * w;
            self.sum_w += w;
            self.n += 1;
        }
    }

    fn mean(&self) -> Option<f64> {
        (self.n > 0 && self.sum_w > 0.0).then_some(self.sum_xw / self.sum_w)
    }
}

pub(crate) fn damped_z(mean: f64, norm: MetricNorm, n: u32, kappa: f64) -> f64 {
    let damp = f64::from(n) / (f64::from(n) + kappa.max(0.0));
    damp * ((mean - norm.mean) / norm.std_dev.max(1e-4))
}

/// Combine two correlated standardized z-scores (ρ = 0.4) with variance normalization
/// so composite axes do not collapse toward the 50th percentile.
#[inline]
pub fn combine_z(w1: f64, z1: f64, w2: f64, z2: f64) -> f64 {
    const RHO: f64 = 0.4;
    let denom = (w1 * w1 + w2 * w2 + 2.0 * RHO * w1 * w2).sqrt();
    (w1 * z1 + w2 * z2) / denom
}

/// Stream a player's recent games from `ks_player_games` (chronological newest-first)
/// with zero-decode color filtering on `key[8]` and O(1) trash skipping via flags.
pub fn aggregate_player_style(
    ks_player_games: &Keyspace,
    player_id: u32,
    baseline: &StyleBaseline,
    cfg: &StyleQueryConfig,
) -> DbResult<PlayerStyleProfile> {
    let (min_date, max_date) = cfg.date_range.unwrap_or((0, u32::MAX));
    let (start_k, end_k) = player_game_range(player_id, min_date, max_date);

    let mut out = PlayerStyleProfile {
        player_id,
        territory: 50.0,
        aggression: 50.0,
        flexibility: 50.0,
        modern_opening: 50.0,
        ko_tenacity: 50.0,
        ..PlayerStyleProfile::default()
    };

    let mut low = WeightedMean::default();
    let mut contact = WeightedMean::default();
    let mut first_ct = WeightedMean::default();
    let mut tenuki = WeightedMean::default();
    let mut star = WeightedMean::default();
    let mut sansan = WeightedMean::default();
    let mut ko_rate = WeightedMean::default();
    let mut ko_init = WeightedMean::default();
    let mut delta_sd = WeightedMean::default();
    let mut o_acpl = WeightedMean::default();
    let mut m_acpl = WeightedMean::default();
    let mut e_acpl = WeightedMean::default();

    let max_n = if cfg.max_recent_games == 0 {
        200
    } else {
        cfg.max_recent_games
    };

    let max_scan = max_n.saturating_mul(4);
    for guard in ks_player_games.range(start_k..=end_k).rev() {
        let (_k, opt_val) = guard.into_inner_if(|k| {
            k.len() == 17 && cfg.filter_white.is_none_or(|w| (k[8] != 0) == w)
        })?;
        let Some(val) = opt_val else {
            continue;
        };
        let Ok(v) = postcard::from_bytes::<PerGameStyleVec>(&val) else {
            continue;
        };
        if (v.flags & STYLE_FLAG_TRASHED) != 0 {
            continue;
        }
        if cfg.std19_only && (v.flags & STYLE_FLAG_STD19) == 0 {
            continue;
        }
        if cfg.exclude_handicap && (v.flags & STYLE_FLAG_HANDICAP) != 0 {
            continue;
        }

        out.games_scanned += 1;
        if (v.flags & STYLE_FLAG_WIN) != 0 {
            out.wins += 1;
        } else if (v.flags & STYLE_FLAG_LOSS) != 0 {
            out.losses += 1;
        } else if (v.flags & STYLE_FLAG_DRAW) != 0 {
            out.draws += 1;
        }

        if (v.valid_mask & VALID_GAME_SAMPLE) != 0 {
            let age = f64::from(out.valid_games);
            let decay = match cfg.recency_half_life_games {
                Some(hl) if hl > 0.0 => 0.5_f64.powf(age / hl),
                _ => 1.0,
            };
            let plies = f64::from(v.player_plies.max(1));
            out.valid_games += 1;

            if (v.valid_mask & VALID_OPENING_LOW) != 0 {
                low.push(f64::from(v.opening_low_line_ratio), plies.min(30.0) * decay);
            }
            if (v.valid_mask & VALID_CONTACT) != 0 {
                contact.push(f64::from(v.contact_move_ratio), plies.min(75.0) * decay);
                let fc = if v.first_contact_ply <= 0.0 {
                    150.0
                } else {
                    f64::from(v.first_contact_ply)
                };
                first_ct.push(fc, decay);
            }
            if (v.valid_mask & VALID_TENUKI) != 0 {
                tenuki.push(f64::from(v.tenuki_ratio), plies.min(90.0) * decay);
            }
            if (v.valid_mask & VALID_CORNER_PREF) != 0 {
                let cw = f64::from(v.corners_occupied.max(1)) * decay;
                star.push(f64::from(v.star_point_ratio), cw);
                sansan.push(f64::from(v.early_sansan_invasions), decay);
            }
            ko_rate.push(f64::from(v.ko_move_ratio), plies * decay);
            ko_init.push(f64::from(v.ko_fights_initiated), decay);

            if v.ai_analyzed {
                out.ai_games += 1;
                delta_sd.push(f64::from(v.avg_delta_stdev), plies * decay);
                o_acpl.push(f64::from(v.opening_acpl), decay);
                m_acpl.push(f64::from(v.middlegame_acpl), decay);
                e_acpl.push(f64::from(v.endgame_acpl), decay);
            }
        }

        if out.valid_games as usize >= max_n || out.games_scanned as usize >= max_scan {
            break;
        }
    }

    let k = cfg.shrinkage_kappa;
    if let Some(m) = low.mean() {
        out.raw_opening_low_line = Some(m as f32);
        out.territory = z_to_percentile(damped_z(m, baseline.opening_low_line, low.n, k));
    }
    if let Some(cm) = contact.mean() {
        out.raw_contact_ratio = Some(cm as f32);
        let zc = damped_z(cm, baseline.contact_rate, contact.n, k);
        let zf = first_ct
            .mean()
            .map(|fm| -damped_z(fm, baseline.first_contact_ply, first_ct.n, k))
            .unwrap_or(0.0);
        out.aggression = z_to_percentile(combine_z(0.75, zc, 0.25, zf));
    }
    if let Some(m) = tenuki.mean() {
        out.raw_tenuki_ratio = Some(m as f32);
        out.flexibility = z_to_percentile(damped_z(m, baseline.tenuki_rate, tenuki.n, k));
    }
    if let Some(sm) = star.mean() {
        out.raw_star_ratio = Some(sm as f32);
        let zs = damped_z(sm, baseline.star_rate, star.n, k);
        let zi = sansan
            .mean()
            .map(|im| damped_z(im, baseline.sansan_per_game, sansan.n, k))
            .unwrap_or(0.0);
        out.modern_opening = z_to_percentile(combine_z(0.70, zs, 0.30, zi));
    }
    if let Some(km) = ko_rate.mean() {
        out.raw_ko_ratio = Some(km as f32);
        let zk = damped_z(km, baseline.ko_move_rate, ko_rate.n, k);
        let zi = ko_init
            .mean()
            .map(|im| damped_z(im, baseline.ko_init_per_game, ko_init.n, k))
            .unwrap_or(0.0);
        out.ko_tenacity = z_to_percentile(combine_z(0.65, zk, 0.35, zi));
    }
    if out.ai_games >= cfg.min_ai_games_for_tags
        && let Some(dm) = delta_sd.mean()
    {
        out.sharpness = Some(z_to_percentile(damped_z(
            dm,
            baseline.ai_delta_stdev,
            delta_sd.n,
            k,
        )));
    }
    out.opening_acpl = o_acpl.mean().map(|v| v as f32);
    out.middlegame_acpl = m_acpl.mean().map(|v| v as f32);
    out.endgame_acpl = e_acpl.mean().map(|v| v as f32);

    // Derive crisp archetype tags once enough valid games accumulate.
    if out.valid_games >= cfg.min_games_for_tags {
        if out.territory >= 68.0 {
            out.tags.push(StyleTag::TerritoryMaster);
        } else if out.territory <= 32.0 {
            out.tags.push(StyleTag::InfluenceArtist);
        }
        if out.aggression >= 68.0 {
            out.tags.push(StyleTag::FierceFighter);
        } else if out.aggression <= 32.0 {
            out.tags.push(StyleTag::PeacefulStrategist);
        }
        if out.flexibility >= 68.0 {
            out.tags.push(StyleTag::FlexibleTenuki);
        } else if out.flexibility <= 32.0 {
            out.tags.push(StyleTag::LocalFocused);
        }
        if out.modern_opening >= 68.0 {
            out.tags.push(StyleTag::ModernStarSanSan);
        } else if out.modern_opening <= 32.0 {
            out.tags.push(StyleTag::ClassicalKomoku);
        }
        if out.ko_tenacity >= 72.0 {
            out.tags.push(StyleTag::KoSpecialist);
        }
        if let Some(sh) = out.sharpness {
            if sh >= 68.0 {
                out.tags.push(StyleTag::SharpTactician);
            } else if sh <= 32.0 {
                out.tags.push(StyleTag::SolidSimplifier);
            }
        }
        if out.tags.is_empty() {
            out.tags.push(StyleTag::BalancedAllRounder);
        }
    }
    Ok(out)
}
