//! Interactive joseki drill (定式闯关) session state machine.

use serde::{Deserialize, Serialize};

use crate::types::{Color, Coord};

use super::index::{JosekiCategory, JosekiIndex};
use crate::types::BoardSize;

/// Outcome of one move played during a joseki drill session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DrillOutcome {
    CorrectContinue {
        next_index: usize,
        label: String,
    },
    Completed {
        moves_played: usize,
        mistakes: usize,
    },
    WrongMove {
        expected: Coord,
        hint: String,
    },
}

/// Pure, UI-agnostic state machine driving joseki memorization drills.
#[derive(Debug, Clone)]
pub struct JosekiDrillSession {
    pub family: String,
    pub sequence: Vec<(Coord, Color, JosekiCategory, String)>,
    pub step_index: usize,
    pub moves_played: usize,
    pub mistakes: usize,
    pub hints_used: usize,
    pub completed: bool,
}

impl JosekiDrillSession {
    pub fn start(index: &JosekiIndex, family: Option<&str>, size: BoardSize) -> Option<Self> {
        let sequence = index.drill_sequence(family, size);
        if sequence.is_empty() {
            return None;
        }
        let label = family
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| sequence[0].3.clone());
        Some(Self {
            family: label,
            sequence,
            step_index: 0,
            moves_played: 0,
            mistakes: 0,
            hints_used: 0,
            completed: false,
        })
    }

    pub fn expected_next(&self) -> Vec<(Coord, JosekiCategory, String)> {
        if self.completed {
            return Vec::new();
        }
        self.sequence
            .get(self.step_index)
            .map(|(coord, _, cat, label)| vec![(*coord, *cat, label.clone())])
            .unwrap_or_default()
    }

    pub fn step(&mut self, coord: Coord) -> DrillOutcome {
        if self.completed {
            return DrillOutcome::Completed {
                moves_played: self.moves_played,
                mistakes: self.mistakes,
            };
        }
        let Some(&(expected, _, _, ref label)) = self.sequence.get(self.step_index) else {
            self.completed = true;
            return DrillOutcome::Completed {
                moves_played: self.moves_played,
                mistakes: self.mistakes,
            };
        };
        if coord == expected {
            self.step_index += 1;
            self.moves_played += 1;
            if self.step_index >= self.sequence.len() {
                self.completed = true;
                DrillOutcome::Completed {
                    moves_played: self.moves_played,
                    mistakes: self.mistakes,
                }
            } else {
                DrillOutcome::CorrectContinue {
                    next_index: self.step_index,
                    label: label.clone(),
                }
            }
        } else {
            self.mistakes += 1;
            self.hints_used += 1;
            DrillOutcome::WrongMove {
                expected,
                hint: label.clone(),
            }
        }
    }
}
