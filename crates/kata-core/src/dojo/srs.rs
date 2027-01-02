//! Standard SM-2 spaced-repetition scheduler for the Tsumego/Tesuji Dojo.

use serde::{Deserialize, Serialize};

const MS_PER_DAY: u64 = 86_400_000;

/// User recall rating fed back after attempting a dojo problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewRating {
    Again,
    Hard,
    Good,
    Easy,
}

impl ReviewRating {
    pub fn label_zh(self) -> &'static str {
        match self {
            ReviewRating::Again => "重来",
            ReviewRating::Hard => "困难",
            ReviewRating::Good => "良好",
            ReviewRating::Easy => "简单",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            ReviewRating::Again => "Again",
            ReviewRating::Hard => "Hard",
            ReviewRating::Good => "Good",
            ReviewRating::Easy => "Easy",
        }
    }

    pub fn label(self, lang: crate::Lang) -> &'static str {
        match lang {
            crate::Lang::ZhCn | crate::Lang::ZhTw => self.label_zh(),
            _ => self.label_en(),
        }
    }

    pub fn quality(self) -> u8 {
        match self {
            ReviewRating::Again => 1,
            ReviewRating::Hard => 3,
            ReviewRating::Good => 4,
            ReviewRating::Easy => 5,
        }
    }
}

/// Persistent SM-2 review state attached to one [`super::problem::DojoProblem`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SrsCard {
    pub ease_factor: f64,
    pub interval_days: u32,
    pub reps: u32,
    pub lapses: u32,
    pub next_due_ms: u64,
}

impl Default for SrsCard {
    fn default() -> Self {
        Self {
            ease_factor: 2.5,
            interval_days: 0,
            reps: 0,
            lapses: 0,
            next_due_ms: 0,
        }
    }
}

impl SrsCard {
    pub fn is_due(&self, now_ms: u64) -> bool {
        self.next_due_ms <= now_ms
    }

    /// Apply one SM-2 review rating at timestamp `now_ms`.
    pub fn review(&mut self, rating: ReviewRating, now_ms: u64) {
        let q = rating.quality() as f64;
        if matches!(rating, ReviewRating::Again) {
            self.reps = 0;
            self.lapses = self.lapses.saturating_add(1);
            self.interval_days = 1;
            self.ease_factor = (self.ease_factor - 0.2).max(1.3);
            self.next_due_ms = now_ms.saturating_add(MS_PER_DAY / 24); // retry in ~1h
            return;
        }
        let next_interval = match self.reps {
            0 => match rating {
                ReviewRating::Hard => 1,
                ReviewRating::Good => 1,
                ReviewRating::Easy => 4,
                ReviewRating::Again => 1,
            },
            1 => match rating {
                ReviewRating::Hard => 3,
                ReviewRating::Good => 6,
                ReviewRating::Easy => 10,
                ReviewRating::Again => 1,
            },
            _ => {
                let factor = match rating {
                    ReviewRating::Hard => (self.ease_factor * 0.8).max(1.2),
                    ReviewRating::Good => self.ease_factor,
                    ReviewRating::Easy => self.ease_factor * 1.3,
                    ReviewRating::Again => 1.0,
                };
                ((self.interval_days.max(1) as f64) * factor)
                    .round()
                    .clamp(1.0, 365.0) as u32
            }
        };
        let delta = 0.1 - (5.0 - q) * (0.08 + (5.0 - q) * 0.02);
        self.ease_factor = (self.ease_factor + delta).max(1.3);
        self.reps = self.reps.saturating_add(1);
        self.interval_days = next_interval;
        self.next_due_ms = now_ms.saturating_add(u64::from(next_interval) * MS_PER_DAY);
    }
}
