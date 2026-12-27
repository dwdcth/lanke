use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

use crate::error::CoreError;
use crate::types::{ADDITIONAL_MOVE_ORDER, BoardSize, Color};

pub const ANALYSIS_FORMAT_VERSION: &str = "1.0";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RootInfo {
    #[serde(default)]
    pub current_player: String,
    #[serde(default)]
    pub score_lead: f64,
    #[serde(default)]
    pub score_selfplay: f64,
    #[serde(default)]
    pub score_stdev: f64,
    #[serde(default)]
    pub winrate: f64,
    #[serde(default)]
    pub utility: f64,
    #[serde(default)]
    pub visits: u64,
    #[serde(default)]
    pub sym_hash: String,
    #[serde(default)]
    pub this_hash: String,
    #[serde(default)]
    pub raw_st_score_error: Option<f64>,
    #[serde(default)]
    pub raw_st_wr_error: Option<f64>,
    #[serde(default)]
    pub human_score_mean: Option<f64>,
    #[serde(default)]
    pub human_score_stdev: Option<f64>,
    #[serde(default)]
    pub human_winrate: Option<f64>,
    #[serde(default)]
    pub raw_lead: Option<f64>,
    /// Forward-compatible capture of newer upstream KataGo rootInfo fields.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveInfo {
    #[serde(rename = "move", default)]
    pub move_gtp: String,
    #[serde(default)]
    pub visits: u64,
    #[serde(default)]
    pub edge_visits: u64,
    #[serde(default)]
    pub winrate: f64,
    #[serde(default)]
    pub score_lead: f64,
    #[serde(default)]
    pub score_mean: f64,
    #[serde(default)]
    pub score_selfplay: f64,
    #[serde(default)]
    pub score_stdev: f64,
    #[serde(default)]
    pub prior: f64,
    #[serde(default)]
    pub human_prior: Option<f64>,
    #[serde(default)]
    pub utility: f64,
    #[serde(default)]
    pub utility_lcb: f64,
    #[serde(default)]
    pub lcb: f64,
    #[serde(default = "default_order")]
    pub order: i32,
    #[serde(default)]
    pub pv: Vec<String>,
    #[serde(default)]
    pub ownership: Option<Vec<f32>>,
    #[serde(default)]
    pub is_symmetry_of: Option<String>,
    /// Forward-compatible capture of newer upstream KataGo moveInfos fields.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

const fn default_order() -> i32 {
    ADDITIONAL_MOVE_ORDER
}

#[derive(Debug, Clone)]
pub struct CandidateMove {
    pub info: MoveInfo,
    pub points_lost: f64,
    pub relative_points_lost: f64,
    pub winrate_lost: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AnalysisData {
    #[serde(default)]
    pub moves: HashMap<String, MoveInfo>,
    #[serde(default)]
    pub root: Option<RootInfo>,
    #[serde(default)]
    pub ownership: Option<Vec<f32>>,
    #[serde(default)]
    pub policy: Option<Vec<f32>>,
    #[serde(default)]
    pub human_policy: Option<Vec<f32>>,
    #[serde(default)]
    pub completed: bool,
}

impl AnalysisData {
    pub fn exists(&self) -> bool {
        self.root.is_some()
    }

    pub fn is_complete(&self) -> bool {
        self.completed && self.root.is_some()
    }

    pub fn root_visits(&self) -> u64 {
        self.root.as_ref().map_or(0, |r| r.visits)
    }

    pub fn score(&self) -> Option<f64> {
        self.root.as_ref().map(|r| r.score_lead)
    }

    pub fn winrate(&self) -> Option<f64> {
        self.root.as_ref().map(|r| r.winrate)
    }

    pub fn clear(&mut self) {
        self.moves.clear();
        self.root = None;
        self.ownership = None;
        self.policy = None;
        self.human_policy = None;
        self.completed = false;
    }

    pub fn update_move_analysis(&mut self, mut info: MoveInfo) {
        let key = info.move_gtp.clone();
        match self.moves.get_mut(&key) {
            None => {
                self.moves.insert(key, info);
            }
            Some(cur) => {
                let min_order = cur.order.min(info.order);
                if cur.visits < info.visits {
                    info.order = min_order;
                    *cur = info;
                } else {
                    cur.order = min_order;
                    if cur.prior == 0.0 && info.prior != 0.0 {
                        cur.prior = info.prior;
                    }
                    if cur.human_prior.is_none() {
                        cur.human_prior = info.human_prior;
                    }
                    if cur.ownership.is_none() {
                        cur.ownership = info.ownership;
                    }
                    if cur.pv.is_empty() && !info.pv.is_empty() {
                        cur.pv = info.pv;
                    }
                }
            }
        }
    }

    pub fn candidate_moves(&self, next_player: Color, board_size: BoardSize) -> Vec<CandidateMove> {
        let Some(root) = &self.root else {
            return Vec::new();
        };
        if self.moves.is_empty() {
            let best_gtp = self
                .policy_best_gtp(board_size)
                .unwrap_or_else(|| "pass".to_string());
            let info = MoveInfo {
                move_gtp: best_gtp.clone(),
                visits: root.visits,
                winrate: root.winrate,
                score_lead: root.score_lead,
                score_selfplay: root.score_selfplay,
                score_stdev: root.score_stdev,
                utility: root.utility,
                order: 0,
                pv: vec![best_gtp],
                ..MoveInfo::default()
            };
            return vec![CandidateMove {
                info,
                points_lost: 0.0,
                relative_points_lost: 0.0,
                winrate_lost: 0.0,
            }];
        }
        let sign = next_player.sign();
        let top_score_lead = self
            .moves
            .values()
            .find(|m| m.order == 0)
            .map_or(root.score_lead, |m| m.score_lead);
        let mut out: Vec<CandidateMove> = self
            .moves
            .values()
            .cloned()
            .map(|info| {
                let points_lost = sign * (root.score_lead - info.score_lead);
                let relative_points_lost = sign * (top_score_lead - info.score_lead);
                let winrate_lost = sign * (root.winrate - info.winrate);
                CandidateMove {
                    info,
                    points_lost,
                    relative_points_lost,
                    winrate_lost,
                }
            })
            .collect();
        out.sort_by(|a, b| {
            a.info
                .order
                .cmp(&b.info.order)
                .then_with(|| a.points_lost.total_cmp(&b.points_lost))
        });
        out
    }

    fn policy_best_gtp(&self, board_size: BoardSize) -> Option<String> {
        let pol = self.policy.as_ref()?;
        let grid = var_to_grid(pol, board_size);
        let mut best_val = pol.last().copied().unwrap_or(-1.0);
        let mut best_mv = crate::types::Move::pass(Color::Black);
        for (y, row) in grid.iter().enumerate() {
            for (x, &p) in row.iter().enumerate() {
                if p > best_val {
                    best_val = p;
                    best_mv = crate::types::Move::play(Color::Black, x as u8, y as u8);
                }
            }
        }
        Some(best_mv.to_gtp())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisResponse {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub is_during_search: bool,
    #[serde(default)]
    pub no_results: bool,
    #[serde(default)]
    pub turn_number: usize,
    #[serde(default)]
    pub move_infos: Vec<MoveInfo>,
    #[serde(default)]
    pub root_info: Option<RootInfo>,
    #[serde(default)]
    pub ownership: Option<Vec<f32>>,
    #[serde(default)]
    pub policy: Option<Vec<f32>>,
    #[serde(default)]
    pub human_policy: Option<Vec<f32>>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub warning: Option<String>,
    #[serde(default)]
    pub terminate_id: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    /// Forward-compatible capture of newer upstream KataGo top-level fields.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// Convert flat KataGo ownership/policy array (top-row first) into `grid[y][x]` where `y=0` is bottom row (A1).
pub fn var_to_grid<T: Clone>(array: &[T], size: BoardSize) -> Vec<Vec<T>> {
    let sx = size.x as usize;
    let sy = size.y as usize;
    let mut grid = vec![Vec::new(); sy];
    let mut ix = 0;
    for y in (0..sy).rev() {
        let end = (ix + sx).min(array.len());
        if ix < end {
            grid[y] = array[ix..end].to_vec();
        }
        ix += sx;
    }
    grid
}

/// Pack f32 slice into IEEE-754 little-endian f16 bytes (compatible with KaTrain `struct.pack("Ne")`).
pub fn pack_floats(floats: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(floats.len() * 2);
    for &f in floats {
        out.extend_from_slice(&half::f16::from_f32(f).to_le_bytes());
    }
    out
}

/// Unpack IEEE-754 little-endian f16 bytes into Vec<f32>.
pub fn unpack_floats(bytes: &[u8], expected_len: usize) -> Result<Vec<f32>, CoreError> {
    if bytes.len() != expected_len * 2 {
        return Err(CoreError::AnalysisDecode(format!(
            "expected {} bytes for {} f16 floats, got {}",
            expected_len * 2,
            expected_len,
            bytes.len()
        )));
    }
    let mut out = Vec::with_capacity(expected_len);
    for chunk in bytes.chunks_exact(2) {
        out.push(half::f16::from_le_bytes([chunk[0], chunk[1]]).to_f32());
    }
    Ok(out)
}

pub fn encode_kt_analysis(_analysis: &AnalysisData) -> Result<Vec<String>, CoreError> {
    Err(CoreError::AnalysisDecode("not implemented in skeleton".into()))
}

pub fn decode_kt_analysis(_kt_values: &[String], _board_size: BoardSize) -> Result<AnalysisData, CoreError> {
    Err(CoreError::AnalysisDecode("not implemented in skeleton".into()))
}
