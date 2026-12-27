use kata_core::{EngineConfig, GameTree, Move, NodeId, RegionOfInterest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::error::EngineError;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct QueryId(pub String);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AvoidMoves {
    pub player: String,
    pub moves: Vec<String>,
    pub until_depth: u32,
}

#[derive(Debug, Clone, Default)]
pub struct QueryOptions {
    pub visits: Option<u32>,
    pub analyze_fast: bool,
    pub time_limit: bool,
    pub find_alternatives: bool,
    pub region_of_interest: Option<RegionOfInterest>,
    pub priority: i32,
    pub ponder: bool,
    pub ownership: Option<bool>,
    pub next_move: Option<Move>,
    pub extra_settings: BTreeMap<String, serde_json::Value>,
    pub include_policy: bool,
    pub report_every: Option<f64>,
}

impl QueryOptions {
    pub fn standard() -> Self {
        Self {
            time_limit: true,
            include_policy: true,
            report_every: Some(1.0),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisQuery {
    pub id: String,
    pub rules: serde_json::Value,
    pub priority: i32,
    pub analyze_turns: Vec<usize>,
    pub max_visits: u32,
    pub komi: f64,
    pub board_x_size: u8,
    pub board_y_size: u8,
    pub include_ownership: bool,
    pub include_moves_ownership: bool,
    pub include_policy: bool,
    pub initial_stones: Vec<[String; 2]>,
    pub initial_player: String,
    pub moves: Vec<[String; 2]>,
    pub override_settings: BTreeMap<String, serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report_during_search_every: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub avoid_moves: Vec<AvoidMoves>,
}

pub fn build_analysis_query(
    _id: String,
    _tree: &GameTree,
    _node_id: NodeId,
    _config: &EngineConfig,
    _base_priority: i32,
    _opts: &QueryOptions,
) -> Result<AnalysisQuery, EngineError> {
    Err(EngineError::Protocol("not implemented in skeleton".into()))
}
