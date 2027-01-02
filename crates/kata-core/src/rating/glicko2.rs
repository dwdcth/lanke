//! Pure-math Glicko-2 rating engine (Glickman 2012) and Go rank mapping.

use serde::{Deserialize, Serialize};

pub const GLICKO2_SCALE: f64 = 173.7178;
pub const DEFAULT_RATING: f64 = 1500.0;
pub const DEFAULT_RD: f64 = 350.0;
pub const DEFAULT_VOLATILITY: f64 = 0.06;
pub const DEFAULT_TAU: f64 = 0.5;

const MIN_RATING: f64 = 100.0;
const MAX_RATING: f64 = 3500.0;
const MIN_RD: f64 = 30.0;
const MAX_RD: f64 = 350.0;
const MIN_VOL: f64 = 0.01;
const MAX_VOL: f64 = 0.2;

/// Player rating state on the standard Glicko-2 display scale.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Glicko2Rating {
    pub rating: f64,
    pub rd: f64,
    pub volatility: f64,
}

impl Default for Glicko2Rating {
    fn default() -> Self {
        Self {
            rating: DEFAULT_RATING,
            rd: DEFAULT_RD,
            volatility: DEFAULT_VOLATILITY,
        }
    }
}

/// One opponent encounter within a rating period (`score`: `1.0` win, `0.5` draw, `0.0` loss).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Glicko2Match {
    pub opponent_rating: f64,
    pub opponent_rd: f64,
    pub score: f64,
}

impl Glicko2Rating {
    /// Sanitize finite bounds without panicking on corrupted/NaN inputs.
    pub fn sanitized(self) -> Self {
        let rating = if self.rating.is_finite() {
            self.rating.clamp(MIN_RATING, MAX_RATING)
        } else {
            DEFAULT_RATING
        };
        let rd = if self.rd.is_finite() {
            self.rd.clamp(MIN_RD, MAX_RD)
        } else {
            DEFAULT_RD
        };
        let volatility = if self.volatility.is_finite() {
            self.volatility.clamp(MIN_VOL, MAX_VOL)
        } else {
            DEFAULT_VOLATILITY
        };
        Self {
            rating,
            rd,
            volatility,
        }
    }

    /// Advance one rating period using `tau = DEFAULT_TAU`.
    pub fn update_period(self, matches: &[Glicko2Match]) -> Self {
        self.update_period_with_tau(matches, DEFAULT_TAU)
    }

    /// Advance one rating period with an explicit system constant `tau`.
    pub fn update_period_with_tau(self, matches: &[Glicko2Match], tau: f64) -> Self {
        let base = self.sanitized();
        let tau = if tau.is_finite() && tau > 0.0 {
            tau
        } else {
            DEFAULT_TAU
        };
        let mu = (base.rating - DEFAULT_RATING) / GLICKO2_SCALE;
        let phi = base.rd / GLICKO2_SCALE;
        let sigma = base.volatility;

        // No games in period: RD inflates per step 6 of Glickman (2012).
        if matches.is_empty() {
            let phi_star = phi.hypot(sigma);
            return Self {
                rating: base.rating,
                rd: (phi_star * GLICKO2_SCALE).clamp(MIN_RD, MAX_RD),
                volatility: sigma,
            };
        }

        let mut v_inv = 0.0;
        let mut delta_sum = 0.0;
        for m in matches {
            let opp_r = if m.opponent_rating.is_finite() {
                m.opponent_rating.clamp(MIN_RATING, MAX_RATING)
            } else {
                DEFAULT_RATING
            };
            let opp_rd = if m.opponent_rd.is_finite() {
                m.opponent_rd.clamp(MIN_RD, MAX_RD)
            } else {
                DEFAULT_RD
            };
            let s = if m.score.is_finite() {
                m.score.clamp(0.0, 1.0)
            } else {
                0.5
            };
            let mu_j = (opp_r - DEFAULT_RATING) / GLICKO2_SCALE;
            let phi_j = opp_rd / GLICKO2_SCALE;
            let g = g_fn(phi_j);
            let e = e_fn(mu, mu_j, g);
            v_inv += g * g * e * (1.0 - e);
            delta_sum += g * (s - e);
        }
        if v_inv <= 1e-12 || !v_inv.is_finite() {
            return base;
        }
        let v = 1.0 / v_inv;
        let delta = v * delta_sum;

        let new_sigma = solve_volatility(phi, sigma, v, delta, tau);
        let phi_star = phi.hypot(new_sigma);
        let new_phi = 1.0 / ((1.0 / (phi_star * phi_star)) + (1.0 / v)).sqrt();
        let new_mu = mu + new_phi * new_phi * delta_sum;

        Self {
            rating: (new_mu * GLICKO2_SCALE + DEFAULT_RATING).clamp(MIN_RATING, MAX_RATING),
            rd: (new_phi * GLICKO2_SCALE).clamp(MIN_RD, MAX_RD),
            volatility: new_sigma.clamp(MIN_VOL, MAX_VOL),
        }
    }

    /// Convenience update for a single completed game.
    pub fn record_single_match(self, opponent_rating: f64, opponent_rd: f64, score: f64) -> Self {
        self.update_period(&[Glicko2Match {
            opponent_rating,
            opponent_rd,
            score,
        }])
    }
}

fn g_fn(phi: f64) -> f64 {
    1.0 / (1.0 + 3.0 * phi * phi / (std::f64::consts::PI * std::f64::consts::PI)).sqrt()
}

fn e_fn(mu: f64, mu_j: f64, g: f64) -> f64 {
    let x = (-g * (mu - mu_j)).clamp(-40.0, 40.0);
    1.0 / (1.0 + x.exp())
}

/// Illinois root-finding algorithm for step 5 of Glickman (2012).
fn solve_volatility(phi: f64, sigma: f64, v: f64, delta: f64, tau: f64) -> f64 {
    let a = (sigma * sigma).ln();
    let phi2 = phi * phi;
    let delta2 = delta * delta;
    let tau2 = tau * tau;
    let eps = 1e-6;

    let f = |x: f64| -> f64 {
        let ex = x.clamp(-20.0, 20.0).exp();
        let denom = phi2 + v + ex;
        let term1 = ex * (delta2 - phi2 - v - ex) / (2.0 * denom * denom);
        let term2 = (x - a) / tau2;
        term1 - term2
    };

    let mut lo = a;
    let mut hi = if delta2 > phi2 + v {
        (delta2 - phi2 - v).ln()
    } else {
        let mut k = 1.0_f64;
        while f(a - k * tau) < 0.0 && k < 64.0 {
            k += 1.0;
        }
        a - k * tau
    };

    let mut f_lo = f(lo);
    let mut f_hi = f(hi);
    for _ in 0..100 {
        if (hi - lo).abs() <= eps {
            break;
        }
        let denom = f_hi - f_lo;
        if denom.abs() < 1e-18 || !denom.is_finite() {
            break;
        }
        let next = lo + (lo - hi) * f_lo / denom;
        let f_next = f(next);
        if f_next * f_hi <= 0.0 {
            lo = hi;
            f_lo = f_hi;
        } else {
            f_lo *= 0.5;
        }
        hi = next;
        f_hi = f_next;
    }

    let sigma_prime = (lo * 0.5).exp();
    if sigma_prime.is_finite() {
        sigma_prime.clamp(MIN_VOL, MAX_VOL)
    } else {
        sigma.clamp(MIN_VOL, MAX_VOL)
    }
}

/// Convert a Glicko-2 rating into a continuous kyu value (`18.0` = 18K,
/// `1.0` = 1K, `0.0` = 1D, `-8.0` = 9D). Anchored at `2000.0 = 1D` (100 pts/stone).
pub fn rating_to_kyu_rank(rating: f64) -> f64 {
    if !rating.is_finite() {
        return 5.0;
    }
    ((2000.0 - rating) / 100.0).clamp(-8.0, 18.0)
}

/// Format a Glicko-2 rating using traditional Chinese Go rank labels (`18级`..`1级`, `1段`..`9段`).
pub fn format_go_rank_zh(rating: f64) -> String {
    if !rating.is_finite() {
        return "5级".into();
    }
    let step = ((rating - 2000.0) / 100.0).round() as i32;
    if step >= 0 {
        format!("{}段", (1 + step).clamp(1, 9))
    } else {
        format!("{}级", (-step).clamp(1, 18))
    }
}

/// Format a Glicko-2 rating using compact English labels (`18K`..`1K`, `1D`..`9D`).
pub fn format_go_rank_en(rating: f64) -> String {
    if !rating.is_finite() {
        return "5K".into();
    }
    let step = ((rating - 2000.0) / 100.0).round() as i32;
    if step >= 0 {
        format!("{}D", (1 + step).clamp(1, 9))
    } else {
        format!("{}K", (-step).clamp(1, 18))
    }
}

/// Format a Glicko-2 rating according to `lang` (Chinese for ZH locales, English otherwise).
pub fn format_go_rank(lang: crate::Lang, rating: f64) -> String {
    match lang {
        crate::Lang::ZhCn | crate::Lang::ZhTw => format_go_rank_zh(rating),
        _ => format_go_rank_en(rating),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glickman_2012_benchmark_matches_paper() {
        let player = Glicko2Rating {
            rating: 1500.0,
            rd: 200.0,
            volatility: 0.06,
        };
        let matches = [
            Glicko2Match {
                opponent_rating: 1400.0,
                opponent_rd: 30.0,
                score: 1.0,
            },
            Glicko2Match {
                opponent_rating: 1550.0,
                opponent_rd: 100.0,
                score: 0.0,
            },
            Glicko2Match {
                opponent_rating: 1700.0,
                opponent_rd: 300.0,
                score: 0.0,
            },
        ];
        let updated = player.update_period_with_tau(&matches, 0.5);
        assert!(
            (updated.rating - 1464.06).abs() < 0.05,
            "rating={}",
            updated.rating
        );
        assert!((updated.rd - 151.52).abs() < 0.05, "rd={}", updated.rd);
        assert!(
            (updated.volatility - 0.05999).abs() < 0.0005,
            "vol={}",
            updated.volatility
        );
    }

    #[test]
    fn win_loss_draw_direction_and_rd_inflation() {
        let base = Glicko2Rating {
            rating: 1500.0,
            rd: 120.0,
            volatility: 0.06,
        };
        let won = base.record_single_match(1500.0, 120.0, 1.0);
        let drew = base.record_single_match(1500.0, 120.0, 0.5);
        let lost = base.record_single_match(1500.0, 120.0, 0.0);
        assert!(won.rating > base.rating);
        assert!((drew.rating - base.rating).abs() < 1e-9);
        assert!(lost.rating < base.rating);
        assert!(won.rd < base.rd);

        let idle = base.update_period(&[]);
        assert_eq!(idle.rating, base.rating);
        assert!(idle.rd > base.rd && idle.rd <= MAX_RD);
    }

    #[test]
    fn sanitizes_nan_and_maps_ranks() {
        let bad = Glicko2Rating {
            rating: f64::NAN,
            rd: -5.0,
            volatility: f64::INFINITY,
        };
        let clean = bad.update_period(&[Glicko2Match {
            opponent_rating: 1e9,
            opponent_rd: f64::NAN,
            score: 42.0,
        }]);
        assert!(clean.rating.is_finite() && (MIN_RATING..=MAX_RATING).contains(&clean.rating));
        assert!(clean.rd.is_finite() && (MIN_RD..=MAX_RD).contains(&clean.rd));
        assert!(clean.volatility.is_finite() && (MIN_VOL..=MAX_VOL).contains(&clean.volatility));

        assert_eq!(format_go_rank_zh(200.0), "18级");
        assert_eq!(format_go_rank_zh(1500.0), "5级");
        assert_eq!(format_go_rank_zh(1900.0), "1级");
        assert_eq!(format_go_rank_zh(2000.0), "1段");
        assert_eq!(format_go_rank_zh(2800.0), "9段");
        assert_eq!(format_go_rank_en(1500.0), "5K");
        assert_eq!(format_go_rank_en(2400.0), "5D");
    }
}
