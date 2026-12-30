//! Multi-dimensional Go analytics built directly over `fjall`'s `player_games`
//! covering index and `GameMeta`: Head-to-Head matchups, Opening repertoire
//! stats, Career era trends, and Win-method / Game-length profiles.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::aggregator::{StyleQueryConfig, combine_z, damped_z, z_to_percentile};
use crate::error::DbResult;
use crate::schema::{
    GameMeta, GameResultCode, OPENING_UNKNOWN, PerGameStyleVec, STYLE_FLAG_DRAW,
    STYLE_FLAG_HANDICAP, STYLE_FLAG_LOSS, STYLE_FLAG_STD19, STYLE_FLAG_TRASHED, STYLE_FLAG_WIN,
    VALID_CONTACT, VALID_CORNER_PREF, VALID_GAME_SAMPLE, VALID_OPENING_LOW, VALID_TENUKI,
    player_game_range,
};
use crate::store::GoDatabase;

const H2H_MAX_SCAN: usize = 5_000;
const OPENING_MAX_CONTRIB: usize = 500;
const OPENING_MAX_CHECKED: usize = 2_500;
const TREND_MAX_ROWS: usize = 800;
const PROFILE_MAX_GAMES: u32 = 500;
const L2_DEEP_MAX_GAMES: u32 = 100;
const L2_DEEP_MAX_SCAN_ROWS: usize = 2_000;

/// Advanced L2 KataGo analytics derived from `PerGameStyleVec` + `GameAiEval` archives.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlayerL2DeepStats {
    pub ai_games: u32,
    /// Games where the player trailed `< 20%` winrate at or after ply 40 and won.
    pub comeback_wins: u32,
    /// Games where the player led `> 80%` winrate at or after ply 40 and lost.
    pub blown_leads: u32,
    pub deep_deficit_games: u32,
    pub big_lead_games: u32,
    pub top1_match_rate: Option<f32>,
    /// Moves with `point_loss >= 6.0` in competitive positions per 100 evaluated player moves
    /// (counts pass moves when competitive).
    pub blunders_per_100: Option<f32>,
    /// Mean `|ownership|` (`0.0..=100.0`) from the midgame snapshot closest to ply 100.
    pub territory_solidity: Option<f32>,
    pub overall_acpl: Option<f32>,
    pub estimated_rank_band: Option<String>,
}

/// Rough human rank band heuristic from competitive-position average centipoint/point loss.
pub fn estimate_rank_band_from_acpl(acpl: f32) -> &'static str {
    if acpl < 0.55 {
        "Pro / 9d+"
    } else if acpl < 0.95 {
        "6d–8d"
    } else if acpl < 1.45 {
        "3d–5d"
    } else if acpl < 2.10 {
        "1d–2d"
    } else if acpl < 3.00 {
        "1k–3k"
    } else if acpl < 4.50 {
        "4k–7k"
    } else {
        "8k+"
    }
}

/// Combined single-pass analytics bundle returned for the selected player.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlayerAnalyticsBundle {
    pub h2h: Option<HeadToHeadReport>,
    pub openings: Vec<OpeningStat>,
    pub trend: Vec<CareerBucket>,
    pub game_stats: PlayerGameProfileStats,
    pub l2_deep: PlayerL2DeepStats,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HeadToHeadReport {
    pub player_a: u32,
    pub player_b: u32,
    pub total_games: u32,
    pub a_wins: u32,
    pub b_wins: u32,
    pub draws: u32,
    pub a_as_black_wins: u32,
    pub a_as_black_losses: u32,
    pub a_as_white_wins: u32,
    pub a_as_white_losses: u32,
    pub avg_moves: f32,
    pub first_date: u32,
    pub last_date: u32,
    /// Up to 10 most recent games: `(game_id, yyyymmdd, outcome)` where
    /// `1 = A win`, `-1 = B win`, `0 = draw (jigo)`, `2 = unknown/void`.
    pub recent_results: Vec<(u64, u32, i8)>,
    /// Top 5 openings: `(opening_code, games, a_wins)`.
    pub top_openings: Vec<(u16, u32, u32)>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OpeningStat {
    pub opening_code: u16,
    pub games: u32,
    pub wins: u32,
    pub losses: u32,
    pub draws: u32,
    pub as_black: u32,
    pub black_wins: u32,
    pub as_white: u32,
    pub white_wins: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CareerBucket {
    pub start_year: u16,
    pub end_year: u16,
    pub games: u32,
    pub valid_games: u32,
    pub wins: u32,
    pub losses: u32,
    pub draws: u32,
    pub winrate_pct: f32,
    pub territory: f32,
    pub aggression: f32,
    pub modern_opening: f32,
    pub flexibility: f32,
    pub avg_moves: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlayerGameProfileStats {
    pub games: u32,
    pub resign_wins: u32,
    pub resign_losses: u32,
    pub counted_wins: u32,
    pub counted_losses: u32,
    pub close_wins: u32,
    pub close_losses: u32,
    pub short_games: u32,
    pub short_wins: u32,
    pub long_games: u32,
    pub long_wins: u32,
    pub avg_moves: f32,
}

#[derive(Default)]
struct SimpleMean {
    sum: f64,
    n: u32,
}

impl SimpleMean {
    #[inline]
    fn push(&mut self, v: f64) {
        if v.is_finite() {
            self.sum += v;
            self.n += 1;
        }
    }
    fn mean(&self) -> Option<f64> {
        (self.n > 0).then_some(self.sum / f64::from(self.n))
    }
}

#[derive(Default)]
struct BucketAccum {
    games: u32,
    valid_games: u32,
    wins: u32,
    losses: u32,
    draws: u32,
    moves_sum: u64,
    moves_n: u32,
    low: SimpleMean,
    contact: SimpleMean,
    first_ct: SimpleMean,
    tenuki: SimpleMean,
    star: SimpleMean,
    sansan: SimpleMean,
}

fn passes_filters(v: &PerGameStyleVec, cfg: &StyleQueryConfig) -> bool {
    if (v.flags & STYLE_FLAG_TRASHED) != 0 {
        return false;
    }
    if cfg.std19_only && (v.flags & STYLE_FLAG_STD19) == 0 {
        return false;
    }
    if cfg.exclude_handicap && (v.flags & STYLE_FLAG_HANDICAP) != 0 {
        return false;
    }
    true
}

struct H2hAccum {
    out: HeadToHeadReport,
    total_moves: u64,
    move_games: u32,
    opening_counts: HashMap<u16, (u32, u32)>,
}

impl H2hAccum {
    fn new(pid_a: u32, pid_b: u32) -> Self {
        Self {
            out: HeadToHeadReport {
                player_a: pid_a,
                player_b: pid_b,
                ..HeadToHeadReport::default()
            },
            total_moves: 0,
            move_games: 0,
            opening_counts: HashMap::new(),
        }
    }

    fn push(&mut self, gid: u64, date: u32, a_is_white: bool, v: &PerGameStyleVec, meta: &GameMeta) {
        let opp = if a_is_white { meta.black_id } else { meta.white_id };
        if opp != self.out.player_b {
            return;
        }
        self.out.total_games += 1;
        if date > 0 {
            if self.out.first_date == 0 || date < self.out.first_date {
                self.out.first_date = date;
            }
            if date > self.out.last_date {
                self.out.last_date = date;
            }
        }
        if meta.move_count > 0 {
            self.total_moves += u64::from(meta.move_count);
            self.move_games += 1;
        }
        let a_won = (v.flags & STYLE_FLAG_WIN) != 0;
        let a_lost = (v.flags & STYLE_FLAG_LOSS) != 0;
        let is_draw = (v.flags & STYLE_FLAG_DRAW) != 0;
        let outcome: i8 = if a_won {
            self.out.a_wins += 1;
            if a_is_white {
                self.out.a_as_white_wins += 1;
            } else {
                self.out.a_as_black_wins += 1;
            }
            1
        } else if a_lost {
            self.out.b_wins += 1;
            if a_is_white {
                self.out.a_as_white_losses += 1;
            } else {
                self.out.a_as_black_losses += 1;
            }
            -1
        } else if is_draw {
            self.out.draws += 1;
            0
        } else {
            2
        };
        if self.out.recent_results.len() < 10 {
            self.out.recent_results.push((gid, date, outcome));
        }
        if meta.opening_code != OPENING_UNKNOWN {
            let entry = self.opening_counts.entry(meta.opening_code).or_insert((0, 0));
            entry.0 += 1;
            if a_won {
                entry.1 += 1;
            }
        }
    }

    fn finish(mut self) -> HeadToHeadReport {
        if self.move_games > 0 {
            self.out.avg_moves = (self.total_moves as f64 / f64::from(self.move_games)) as f32;
        }
        let mut ops: Vec<(u16, u32, u32)> = self
            .opening_counts
            .into_iter()
            .map(|(code, (g, w))| (code, g, w))
            .collect();
        ops.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        ops.truncate(5);
        self.out.top_openings = ops;
        self.out
    }
}

fn record_opening(map: &mut HashMap<u16, OpeningStat>, is_white: bool, v: &PerGameStyleVec, meta: &GameMeta) {
    let st = map.entry(meta.opening_code).or_insert(OpeningStat {
        opening_code: meta.opening_code,
        ..OpeningStat::default()
    });
    st.games += 1;
    let won = (v.flags & STYLE_FLAG_WIN) != 0;
    let lost = (v.flags & STYLE_FLAG_LOSS) != 0;
    if won {
        st.wins += 1;
    } else if lost {
        st.losses += 1;
    } else if (v.flags & STYLE_FLAG_DRAW) != 0 {
        st.draws += 1;
    }
    if is_white {
        st.as_white += 1;
        if won {
            st.white_wins += 1;
        }
    } else {
        st.as_black += 1;
        if won {
            st.black_wins += 1;
        }
    }
}

fn finalize_openings(map: HashMap<u16, OpeningStat>) -> Vec<OpeningStat> {
    let mut out: Vec<OpeningStat> = map.into_values().collect();
    out.sort_by(|a, b| b.games.cmp(&a.games).then_with(|| a.opening_code.cmp(&b.opening_code)));
    out.truncate(12);
    out
}

#[derive(Default)]
struct StatsAccum {
    out: PlayerGameProfileStats,
    moves_sum: u64,
    moves_n: u32,
}

impl StatsAccum {
    fn push(&mut self, v: &PerGameStyleVec, meta: &GameMeta) {
        self.out.games += 1;
        let won = (v.flags & STYLE_FLAG_WIN) != 0;
        let lost = (v.flags & STYLE_FLAG_LOSS) != 0;
        match meta.result {
            GameResultCode::BlackResign | GameResultCode::WhiteResign => {
                if won {
                    self.out.resign_wins += 1;
                } else if lost {
                    self.out.resign_losses += 1;
                }
            }
            GameResultCode::BlackPoints(t) | GameResultCode::WhitePoints(t) => {
                let close = t.unsigned_abs() <= 25;
                if won {
                    self.out.counted_wins += 1;
                    if close {
                        self.out.close_wins += 1;
                    }
                } else if lost {
                    self.out.counted_losses += 1;
                    if close {
                        self.out.close_losses += 1;
                    }
                }
            }
            _ => {}
        }
        if meta.move_count > 0 {
            self.moves_sum += u64::from(meta.move_count);
            self.moves_n += 1;
            if meta.move_count < 150 {
                self.out.short_games += 1;
                if won {
                    self.out.short_wins += 1;
                }
            } else if meta.move_count >= 240 {
                self.out.long_games += 1;
                if won {
                    self.out.long_wins += 1;
                }
            }
        }
    }

    fn finish(mut self) -> PlayerGameProfileStats {
        if self.moves_n > 0 {
            self.out.avg_moves = (self.moves_sum as f64 / f64::from(self.moves_n)) as f32;
        }
        self.out
    }
}

#[derive(Default)]
struct L2DeepAccum {
    ai_games: u32,
    comeback_wins: u32,
    blown_leads: u32,
    deep_deficit_games: u32,
    big_lead_games: u32,
    top1_sum: f64,
    top1_n: u32,
    acpl_sum: f64,
    acpl_n: u32,
    blunder_cnt: u64,
    comp_moves: u64,
    solidity_sum: f64,
    solidity_n: u32,
}

impl L2DeepAccum {
    fn push(&mut self, is_white: bool, v: &PerGameStyleVec, eval: Option<&crate::l2_eval::GameAiEval>) {
        self.ai_games += 1;
        if v.top1_match_ratio.is_finite() {
            self.top1_sum += f64::from(v.top1_match_ratio);
            self.top1_n += 1;
        }
        let mut s_sum = 0.0_f64;
        let mut s_n = 0u32;
        for acpl in [v.opening_acpl, v.middlegame_acpl, v.endgame_acpl] {
            if acpl.is_finite() {
                s_sum += f64::from(acpl);
                s_n += 1;
            }
        }
        if s_n > 0 {
            self.acpl_sum += s_sum / f64::from(s_n);
            self.acpl_n += 1;
        }
        let Some(eval) = eval else {
            return;
        };
        let won = (v.flags & STYLE_FLAG_WIN) != 0;
        let lost = (v.flags & STYLE_FLAG_LOSS) != 0;
        let is_handicap = (v.flags & STYLE_FLAG_HANDICAP) != 0;
        let n_turns = eval.turns.len();
        let mut ever_below_20 = false;
        let mut ever_above_80 = false;
        for (ply, turn) in eval.turns.iter().enumerate() {
            let p_wr = if is_white {
                1.0 - turn.black_winrate
            } else {
                turn.black_winrate
            };
            if ply >= 40 {
                if p_wr < 0.20 {
                    ever_below_20 = true;
                }
                if p_wr > 0.80 {
                    ever_above_80 = true;
                }
            }
            if !is_handicap
                && ply + 1 < n_turns
                && (ply % 2 == 1) == is_white
                && (0.02..=0.98).contains(&p_wr)
            {
                self.comp_moves += 1;
                if turn.point_loss >= 6.0 {
                    self.blunder_cnt += 1;
                }
            }
        }
        if ever_below_20 {
            self.deep_deficit_games += 1;
            if won {
                self.comeback_wins += 1;
            }
        }
        if ever_above_80 {
            self.big_lead_games += 1;
            if lost {
                self.blown_leads += 1;
            }
        }
        if let Some((_, grid)) = eval
            .ownership_snapshots
            .iter()
            .filter(|(ply, g)| (50..=150).contains(ply) && !g.is_empty())
            .min_by_key(|(ply, _)| ply.abs_diff(100))
        {
            let mean_abs = grid
                .iter()
                .map(|&val| f64::from(i32::from(val).abs()))
                .sum::<f64>()
                / (grid.len() as f64);
            self.solidity_sum += mean_abs.clamp(0.0, 100.0);
            self.solidity_n += 1;
        }
    }

    fn finish(self) -> PlayerL2DeepStats {
        let overall_acpl = (self.acpl_n > 0).then_some((self.acpl_sum / f64::from(self.acpl_n)) as f32);
        PlayerL2DeepStats {
            ai_games: self.ai_games,
            comeback_wins: self.comeback_wins,
            blown_leads: self.blown_leads,
            deep_deficit_games: self.deep_deficit_games,
            big_lead_games: self.big_lead_games,
            top1_match_rate: (self.top1_n > 0).then_some((self.top1_sum / f64::from(self.top1_n)) as f32),
            blunders_per_100: (self.comp_moves > 0)
                .then_some((self.blunder_cnt as f64 / self.comp_moves as f64 * 100.0) as f32),
            territory_solidity: (self.solidity_n > 0)
                .then_some((self.solidity_sum / f64::from(self.solidity_n)) as f32),
            overall_acpl,
            estimated_rank_band: overall_acpl.map(|a| estimate_rank_band_from_acpl(a).to_string()),
        }
    }
}

fn finalize_career_trend(
    db: &GoDatabase,
    rows: Vec<(u16, PerGameStyleVec)>,
    min_y: u16,
    max_y: u16,
    bucket_years: Option<u16>,
    cfg: &StyleQueryConfig,
) -> Vec<CareerBucket> {
    if rows.is_empty() || min_y > max_y {
        return Vec::new();
    }
    let span = max_y - min_y + 1;
    let width = bucket_years
        .unwrap_or_else(|| {
            if span <= 8 {
                1
            } else if span <= 16 {
                2
            } else if span <= 28 {
                3
            } else if span <= 50 {
                5
            } else {
                (span / 10).max(5)
            }
        })
        .max(1);

    let mut buckets: BTreeMap<u16, BucketAccum> = BTreeMap::new();
    for (y, v) in rows {
        let start = min_y + ((y - min_y) / width) * width;
        let b = buckets.entry(start).or_default();
        b.games += 1;
        if (v.flags & STYLE_FLAG_WIN) != 0 {
            b.wins += 1;
        } else if (v.flags & STYLE_FLAG_LOSS) != 0 {
            b.losses += 1;
        } else if (v.flags & STYLE_FLAG_DRAW) != 0 {
            b.draws += 1;
        }
        if v.move_count > 0 {
            b.moves_sum += u64::from(v.move_count);
            b.moves_n += 1;
        }
        if (v.valid_mask & VALID_GAME_SAMPLE) != 0 {
            b.valid_games += 1;
            if (v.valid_mask & VALID_OPENING_LOW) != 0 {
                b.low.push(f64::from(v.opening_low_line_ratio));
            }
            if (v.valid_mask & VALID_CONTACT) != 0 {
                b.contact.push(f64::from(v.contact_move_ratio));
                let fc = if v.first_contact_ply <= 0.0 {
                    150.0
                } else {
                    f64::from(v.first_contact_ply)
                };
                b.first_ct.push(fc);
            }
            if (v.valid_mask & VALID_TENUKI) != 0 {
                b.tenuki.push(f64::from(v.tenuki_ratio));
            }
            if (v.valid_mask & VALID_CORNER_PREF) != 0 {
                b.star.push(f64::from(v.star_point_ratio));
                b.sansan.push(f64::from(v.early_sansan_invasions));
            }
        }
    }

    let baseline = db.style_baseline();
    let kappa = cfg.shrinkage_kappa;
    buckets
        .into_iter()
        .map(|(start, b)| {
            let decided = b.wins + b.losses;
            let wr = if decided > 0 {
                b.wins as f32 / decided as f32 * 100.0
            } else {
                50.0
            };
            let territory = b.low.mean().map_or(50.0, |m| {
                z_to_percentile(damped_z(m, baseline.opening_low_line, b.low.n, kappa))
            });
            let aggression = b.contact.mean().map_or(50.0, |cm| {
                let zc = damped_z(cm, baseline.contact_rate, b.contact.n, kappa);
                let zf = b.first_ct.mean().map_or(0.0, |fm| {
                    -damped_z(fm, baseline.first_contact_ply, b.first_ct.n, kappa)
                });
                z_to_percentile(combine_z(0.75, zc, 0.25, zf))
            });
            let modern_opening = b.star.mean().map_or(50.0, |sm| {
                let zs = damped_z(sm, baseline.star_rate, b.star.n, kappa);
                let zi = b.sansan.mean().map_or(0.0, |im| {
                    damped_z(im, baseline.sansan_per_game, b.sansan.n, kappa)
                });
                z_to_percentile(combine_z(0.70, zs, 0.30, zi))
            });
            let flexibility = b.tenuki.mean().map_or(50.0, |m| {
                z_to_percentile(damped_z(m, baseline.tenuki_rate, b.tenuki.n, kappa))
            });
            let avg_moves = if b.moves_n > 0 {
                (b.moves_sum as f64 / f64::from(b.moves_n)) as f32
            } else {
                0.0
            };
            CareerBucket {
                start_year: start,
                end_year: (start + width - 1).min(max_y),
                games: b.games,
                valid_games: b.valid_games,
                wins: b.wins,
                losses: b.losses,
                draws: b.draws,
                winrate_pct: wr,
                territory,
                aggression,
                modern_opening,
                flexibility,
                avg_moves,
            }
        })
        .collect()
}

impl GoDatabase {
    /// Compute H2H (optional), openings, career trend, and game profile stats in a
    /// single reverse scan of `pid`'s `player_games` index with deduplicated `GameMeta` reads.
    pub fn player_analytics_bundle(
        &self,
        pid: u32,
        cmp_pid: Option<u32>,
        cfg: &StyleQueryConfig,
    ) -> DbResult<PlayerAnalyticsBundle> {
        if pid == 0 {
            return Ok(PlayerAnalyticsBundle::default());
        }
        let target_cmp = cmp_pid.filter(|&b| b != 0 && b != pid);
        let mut h2h_acc = target_cmp.map(|b| H2hAccum::new(pid, b));
        let mut h2h_scanned = 0usize;
        let mut open_map: HashMap<u16, OpeningStat> = HashMap::new();
        let mut open_contrib = 0usize;
        let mut open_checked = 0usize;
        let mut trend_rows: Vec<(u16, PerGameStyleVec)> = Vec::new();
        let mut min_y = u16::MAX;
        let mut max_y = 0u16;
        let mut stats_acc = StatsAccum::default();
        let mut l2_acc = L2DeepAccum::default();
        let mut l2_scanned = 0usize;
        let mut meta_cache: HashMap<u64, Option<GameMeta>> = HashMap::new();

        let (min_d, max_d) = cfg.date_range.unwrap_or((0, u32::MAX));
        let (start_k, end_k) = player_game_range(pid, min_d, max_d);

        for guard in self.ks_player_games.range(start_k..=end_k).rev() {
            let do_h2h = h2h_acc.is_some() && h2h_scanned < H2H_MAX_SCAN;
            let do_open = open_contrib < OPENING_MAX_CONTRIB && open_checked < OPENING_MAX_CHECKED;
            let do_trend = trend_rows.len() < TREND_MAX_ROWS;
            let do_stats = stats_acc.out.games < PROFILE_MAX_GAMES;
            let do_l2 = l2_acc.ai_games < L2_DEEP_MAX_GAMES && l2_scanned < L2_DEEP_MAX_SCAN_ROWS;
            if !do_h2h && !do_open && !do_trend && !do_stats && !do_l2 {
                break;
            }
            let (k, val) = guard.into_inner()?;
            if k.len() != 17 {
                continue;
            }
            let is_white = k[8] != 0;
            if let Some(fw) = cfg.filter_white
                && is_white != fw
            {
                continue;
            }
            let Ok(v) = postcard::from_bytes::<PerGameStyleVec>(&val) else {
                continue;
            };
            if !passes_filters(&v, cfg) {
                continue;
            }
            let mut db_bytes = [0u8; 4];
            db_bytes.copy_from_slice(&k[4..8]);
            let date = u32::from_be_bytes(db_bytes);
            if do_trend {
                let y = (date / 10_000) as u16;
                if (1600..=2100).contains(&y) {
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                    trend_rows.push((y, v.clone()));
                }
            }
            let mut gb = [0u8; 8];
            gb.copy_from_slice(&k[9..17]);
            let gid = u64::from_be_bytes(gb);
            if do_l2 {
                l2_scanned += 1;
                if v.ai_analyzed {
                    let eval = self.get_game_ai_eval(gid).ok().flatten();
                    l2_acc.push(is_white, &v, eval.as_ref());
                }
            }
            if !do_h2h && !do_open && !do_stats {
                continue;
            }
            if do_h2h {
                h2h_scanned += 1;
            }
            if do_open {
                open_checked += 1;
            }
            let meta_opt = match meta_cache.get(&gid) {
                Some(m) => m.as_ref(),
                None => {
                    let loaded = self.get_game_meta(gid)?;
                    meta_cache.insert(gid, loaded);
                    meta_cache.get(&gid).and_then(|m| m.as_ref())
                }
            };
            let Some(meta) = meta_opt else {
                continue;
            };
            if meta.is_trashed() {
                continue;
            }
            if do_h2h && let Some(acc) = h2h_acc.as_mut() {
                acc.push(gid, date, is_white, &v, meta);
            }
            if do_open && meta.opening_code != OPENING_UNKNOWN {
                open_contrib += 1;
                record_opening(&mut open_map, is_white, &v, meta);
            }
            if do_stats {
                stats_acc.push(&v, meta);
            }
        }

        Ok(PlayerAnalyticsBundle {
            h2h: h2h_acc.map(H2hAccum::finish),
            openings: finalize_openings(open_map),
            trend: finalize_career_trend(self, trend_rows, min_y, max_y, None, cfg),
            game_stats: stats_acc.finish(),
            l2_deep: l2_acc.finish(),
        })
    }

    /// Compute advanced L2 metrics (comeback/blown leads, blunders/100, midgame
    /// territory solidity, top-1 match rate, ACPL rank band) over up to `L2_DEEP_MAX_GAMES`
    /// KataGo-analyzed games for `pid`.
    pub fn player_l2_deep_stats(
        &self,
        pid: u32,
        cfg: &StyleQueryConfig,
    ) -> DbResult<PlayerL2DeepStats> {
        if pid == 0 {
            return Ok(PlayerL2DeepStats::default());
        }
        let mut acc = L2DeepAccum::default();
        let mut scanned = 0usize;
        let (min_d, max_d) = cfg.date_range.unwrap_or((0, u32::MAX));
        let (start_k, end_k) = player_game_range(pid, min_d, max_d);
        for guard in self.ks_player_games.range(start_k..=end_k).rev() {
            let (k, val) = guard.into_inner()?;
            if k.len() != 17 {
                continue;
            }
            let is_white = k[8] != 0;
            if let Some(fw) = cfg.filter_white
                && is_white != fw
            {
                continue;
            }
            let Ok(v) = postcard::from_bytes::<PerGameStyleVec>(&val) else {
                continue;
            };
            if !passes_filters(&v, cfg) {
                continue;
            }
            scanned += 1;
            if v.ai_analyzed {
                let mut gb = [0u8; 8];
                gb.copy_from_slice(&k[9..17]);
                let gid = u64::from_be_bytes(gb);
                let eval = self.get_game_ai_eval(gid).ok().flatten();
                acc.push(is_white, &v, eval.as_ref());
                if acc.ai_games >= L2_DEEP_MAX_GAMES {
                    break;
                }
            }
            if scanned >= L2_DEEP_MAX_SCAN_ROWS {
                break;
            }
        }
        Ok(acc.finish())
    }

    /// Compute head-to-head matchup stats between `pid_a` and `pid_b`
    /// (bounded to scanning at most `H2H_MAX_SCAN` filtered rows).
    pub fn head_to_head(
        &self,
        pid_a: u32,
        pid_b: u32,
        cfg: &StyleQueryConfig,
    ) -> DbResult<HeadToHeadReport> {
        if pid_a == 0 || pid_b == 0 || pid_a == pid_b {
            return Ok(HeadToHeadReport {
                player_a: pid_a,
                player_b: pid_b,
                ..HeadToHeadReport::default()
            });
        }
        let mut acc = H2hAccum::new(pid_a, pid_b);
        let (min_d, max_d) = cfg.date_range.unwrap_or((0, u32::MAX));
        let (start_k, end_k) = player_game_range(pid_a, min_d, max_d);
        let mut scanned = 0usize;

        for guard in self.ks_player_games.range(start_k..=end_k).rev() {
            let (k, val) = guard.into_inner()?;
            if k.len() != 17 {
                continue;
            }
            let a_is_white = k[8] != 0;
            if let Some(fw) = cfg.filter_white
                && a_is_white != fw
            {
                continue;
            }
            let Ok(v) = postcard::from_bytes::<PerGameStyleVec>(&val) else {
                continue;
            };
            if !passes_filters(&v, cfg) {
                continue;
            }
            scanned += 1;
            let mut db = [0u8; 4];
            db.copy_from_slice(&k[4..8]);
            let date = u32::from_be_bytes(db);
            let mut gb = [0u8; 8];
            gb.copy_from_slice(&k[9..17]);
            let gid = u64::from_be_bytes(gb);

            if let Some(meta) = self.get_game_meta(gid)?
                && !meta.is_trashed()
            {
                acc.push(gid, date, a_is_white, &v, &meta);
            }
            if scanned >= H2H_MAX_SCAN {
                break;
            }
        }
        Ok(acc.finish())
    }

    /// Summarize a player's top classified openings (up to `OPENING_MAX_CONTRIB`
    /// contributing games, checking at most `OPENING_MAX_CHECKED` filtered rows).
    pub fn player_opening_report(
        &self,
        pid: u32,
        cfg: &StyleQueryConfig,
    ) -> DbResult<Vec<OpeningStat>> {
        if pid == 0 {
            return Ok(Vec::new());
        }
        let (min_d, max_d) = cfg.date_range.unwrap_or((0, u32::MAX));
        let (start_k, end_k) = player_game_range(pid, min_d, max_d);
        let mut map: HashMap<u16, OpeningStat> = HashMap::new();
        let mut contrib = 0usize;
        let mut checked = 0usize;

        for guard in self.ks_player_games.range(start_k..=end_k).rev() {
            let (k, val) = guard.into_inner()?;
            if k.len() != 17 {
                continue;
            }
            let is_white = k[8] != 0;
            if let Some(fw) = cfg.filter_white
                && is_white != fw
            {
                continue;
            }
            let Ok(v) = postcard::from_bytes::<PerGameStyleVec>(&val) else {
                continue;
            };
            if !passes_filters(&v, cfg) {
                continue;
            }
            checked += 1;
            let mut gb = [0u8; 8];
            gb.copy_from_slice(&k[9..17]);
            let gid = u64::from_be_bytes(gb);
            if let Some(meta) = self.get_game_meta(gid)?
                && !meta.is_trashed()
                && meta.opening_code != OPENING_UNKNOWN
            {
                contrib += 1;
                record_opening(&mut map, is_white, &v, &meta);
            }
            if contrib >= OPENING_MAX_CONTRIB || checked >= OPENING_MAX_CHECKED {
                break;
            }
        }
        Ok(finalize_openings(map))
    }

    /// Compute era-by-era winrate and style evolution buckets (up to 800 most recent dated games).
    pub fn player_career_trend(
        &self,
        pid: u32,
        bucket_years: Option<u16>,
        cfg: &StyleQueryConfig,
    ) -> DbResult<Vec<CareerBucket>> {
        if pid == 0 {
            return Ok(Vec::new());
        }
        let (min_d, max_d) = cfg.date_range.unwrap_or((0, u32::MAX));
        let (start_k, end_k) = player_game_range(pid, min_d, max_d);
        let mut rows: Vec<(u16, PerGameStyleVec)> = Vec::new();
        let mut min_y = u16::MAX;
        let mut max_y = 0u16;

        for guard in self.ks_player_games.range(start_k..=end_k).rev() {
            let (k, val) = guard.into_inner()?;
            if k.len() != 17 {
                continue;
            }
            let is_white = k[8] != 0;
            if let Some(fw) = cfg.filter_white
                && is_white != fw
            {
                continue;
            }
            let mut db = [0u8; 4];
            db.copy_from_slice(&k[4..8]);
            let date = u32::from_be_bytes(db);
            let y = (date / 10_000) as u16;
            if !(1600..=2100).contains(&y) {
                continue;
            }
            let Ok(v) = postcard::from_bytes::<PerGameStyleVec>(&val) else {
                continue;
            };
            if !passes_filters(&v, cfg) {
                continue;
            }
            min_y = min_y.min(y);
            max_y = max_y.max(y);
            rows.push((y, v));
            if rows.len() >= TREND_MAX_ROWS {
                break;
            }
        }
        Ok(finalize_career_trend(self, rows, min_y, max_y, bucket_years, cfg))
    }

    /// Summarize a player's win methods (resign vs counted vs close `<=2.5` pts)
    /// and game-length splits (short `<150` vs long `>=240` moves).
    pub fn player_game_profile_stats(
        &self,
        pid: u32,
        cfg: &StyleQueryConfig,
    ) -> DbResult<PlayerGameProfileStats> {
        if pid == 0 {
            return Ok(PlayerGameProfileStats::default());
        }
        let mut acc = StatsAccum::default();
        let (min_d, max_d) = cfg.date_range.unwrap_or((0, u32::MAX));
        let (start_k, end_k) = player_game_range(pid, min_d, max_d);

        for guard in self.ks_player_games.range(start_k..=end_k).rev() {
            let (k, val) = guard.into_inner()?;
            if k.len() != 17 {
                continue;
            }
            let is_white = k[8] != 0;
            if let Some(fw) = cfg.filter_white
                && is_white != fw
            {
                continue;
            }
            let Ok(v) = postcard::from_bytes::<PerGameStyleVec>(&val) else {
                continue;
            };
            if !passes_filters(&v, cfg) {
                continue;
            }
            let mut gb = [0u8; 8];
            gb.copy_from_slice(&k[9..17]);
            let gid = u64::from_be_bytes(gb);
            if let Some(meta) = self.get_game_meta(gid)?
                && !meta.is_trashed()
            {
                acc.push(&v, &meta);
            }
            if acc.out.games >= PROFILE_MAX_GAMES {
                break;
            }
        }
        Ok(acc.finish())
    }
}
