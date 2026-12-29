//! Upstream-Source: katrain/core/game_node.py (analysis storage + KT codec)
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

use crate::error::CoreError;
use crate::i18n::{Lang, tr};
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
                    // upstream `cur.update(move_analysis)` only overwrites keys
                    // PRESENT in the incoming dict; a MoveInfo built from
                    // RootInfo lacks prior/lcb/pv etc, so keep the existing
                    // values for fields the new info does not carry
                    info.order = min_order;
                    if info.prior == 0.0 {
                        info.prior = cur.prior;
                    }
                    if info.lcb == 0.0 {
                        info.lcb = cur.lcb;
                    }
                    if info.utility_lcb == 0.0 {
                        info.utility_lcb = cur.utility_lcb;
                    }
                    if info.edge_visits == 0 {
                        info.edge_visits = cur.edge_visits;
                    }
                    if info.score_mean == 0.0 {
                        info.score_mean = cur.score_mean;
                    }
                    if info.human_prior.is_none() {
                        info.human_prior = cur.human_prior;
                    }
                    if info.ownership.is_none() {
                        info.ownership = cur.ownership.clone();
                    }
                    if info.pv.is_empty() {
                        info.pv = cur.pv.clone();
                    }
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

    pub fn policy_best_gtp(&self, board_size: BoardSize) -> Option<String> {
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
    pub ownership_stdev: Option<Vec<f32>>,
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
    let (chunks, _) = bytes.as_chunks::<2>();
    for chunk in chunks {
        out.push(half::f16::from_le_bytes([chunk[0], chunk[1]]).to_f32());
    }
    Ok(out)
}

pub fn encode_kt_analysis(analysis: &AnalysisData) -> Result<Vec<String>, CoreError> {
    // Main payload: {"moves": {...}, "root": {...}, "completed": bool} with
    // per-move ownership stripped (rarely used, expensive to store), mirroring
    // upstream `analysis_dumps`.
    let mut main = AnalysisData {
        moves: analysis.moves.clone(),
        root: analysis.root.clone(),
        ownership: None,
        policy: None,
        human_policy: analysis.human_policy.clone(),
        completed: analysis.completed,
    };
    for info in main.moves.values_mut() {
        info.ownership = None;
    }
    let main_data = serde_json::to_vec(&main)?;
    let ownership_data = analysis
        .ownership
        .as_ref()
        .map_or_else(Vec::new, |v| pack_floats(v));
    let policy_data = analysis
        .policy
        .as_ref()
        .map_or_else(Vec::new, |v| pack_floats(v));
    [ownership_data, policy_data, main_data]
        .into_iter()
        .map(|data| {
            gzip_compress(&data).map(|gz| {
                use base64::Engine as _;
                base64::engine::general_purpose::STANDARD.encode(gz)
            })
        })
        .collect()
}

pub fn decode_kt_analysis(
    kt_values: &[String],
    board_size: BoardSize,
) -> Result<AnalysisData, CoreError> {
    use base64::Engine as _;
    if kt_values.len() < 3 {
        return Err(CoreError::AnalysisDecode(format!(
            "expected 3 KT payloads, got {}",
            kt_values.len()
        )));
    }
    let mut payloads = Vec::with_capacity(3);
    for value in kt_values.iter().take(3) {
        let raw = base64::engine::general_purpose::STANDARD
            .decode(value.trim().as_bytes())
            .map_err(|e| CoreError::AnalysisDecode(format!("invalid base64 in KT payload: {e}")))?;
        payloads.push(gzip_decompress(&raw)?);
    }
    let squares = board_size.len();
    let ownership = if payloads[0].is_empty() {
        None
    } else {
        Some(unpack_floats(&payloads[0], squares)?)
    };
    let policy = if payloads[1].is_empty() {
        None
    } else {
        Some(unpack_floats(&payloads[1], squares + 1)?)
    };
    let mut analysis: AnalysisData = serde_json::from_slice(&payloads[2])?;
    analysis.ownership = ownership;
    analysis.policy = policy;
    Ok(analysis)
}

fn gzip_compress(data: &[u8]) -> Result<Vec<u8>, CoreError> {
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write as _;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::new(9));
    encoder.write_all(data)?;
    encoder.finish().map_err(CoreError::from)
}

fn gzip_decompress(data: &[u8]) -> Result<Vec<u8>, CoreError> {
    use flate2::read::GzDecoder;
    use std::io::Read as _;
    let mut decoder = GzDecoder::new(data);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out)?;
    Ok(out)
}

/// Format a score lead as e.g. `B+3.5`, localized short color name included.
pub fn format_score(score: f64, lang: Lang) -> String {
    let leading = if score >= 0.0 {
        Color::Black
    } else {
        Color::White
    };
    let color = tr(lang, &format!("short color {}", leading.as_str()));
    format!("{}+{:.1}", color, score.abs())
}

/// Format a win rate (0..1, black perspective) as e.g. `B 62.3%`.
pub fn format_winrate(win_rate: f64, lang: Lang) -> String {
    let leading = if win_rate > 0.5 {
        Color::Black
    } else {
        Color::White
    };
    let color = tr(lang, &format!("short color {}", leading.as_str()));
    format!("{} {:.1}%", color, win_rate.max(1.0 - win_rate) * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root_info(score_lead: f64, winrate: f64, visits: u64) -> RootInfo {
        RootInfo {
            score_lead,
            winrate,
            visits,
            ..RootInfo::default()
        }
    }

    fn move_info(
        gtp: &str,
        score_lead: f64,
        winrate: f64,
        visits: u64,
        order: i32,
        pv: &[&str],
    ) -> MoveInfo {
        MoveInfo {
            move_gtp: gtp.to_string(),
            score_lead,
            winrate,
            visits,
            order,
            pv: pv.iter().map(|s| s.to_string()).collect(),
            ..MoveInfo::default()
        }
    }

    #[test]
    fn f16_pack_unpack_roundtrip() {
        let floats: Vec<f32> = (0..100).map(|i| (i as f32 - 50.0) / 7.0).collect();
        let bytes = pack_floats(&floats);
        assert_eq!(bytes.len(), floats.len() * 2);
        let unpacked = unpack_floats(&bytes, floats.len()).unwrap();
        for (a, b) in floats.iter().zip(unpacked.iter()) {
            // f16 quantization is lossy; the invariant is exact round-trip
            // through the f16 representation (same as struct.pack("Ne"))
            assert_eq!(b, &half::f16::from_f32(*a).to_f32(), "{a}");
        }
        assert!(unpack_floats(&bytes, floats.len() + 1).is_err());
    }

    #[test]
    fn var_to_grid_y0_is_bottom_row() {
        let size = BoardSize::square(3);
        let array: Vec<i32> = vec![1, 2, 3, 4, 5, 6, 7, 8, 9];
        let grid = var_to_grid(&array, size);
        // KataGo flat arrays are top-row first: grid[0] must be the LAST 3 items.
        assert_eq!(grid[0], vec![7, 8, 9]);
        assert_eq!(grid[2], vec![1, 2, 3]);
        let rect_array: Vec<i32> = (1..=27).collect();
        let rect = var_to_grid(&rect_array, BoardSize::new(9, 3));
        assert_eq!(rect.len(), 3);
        assert_eq!(rect[0].len(), 9);
        assert_eq!(rect[0], vec![19, 20, 21, 22, 23, 24, 25, 26, 27]);
        assert_eq!(rect[2], vec![1, 2, 3, 4, 5, 6, 7, 8, 9]);
    }

    #[test]
    fn kt_roundtrip_full() {
        let mut analysis = AnalysisData {
            root: Some(root_info(3.5, 0.62, 800)),
            ownership: Some(vec![0.5; 25]),
            policy: Some(vec![0.01; 26]),
            human_policy: Some(vec![0.02; 26]),
            completed: true,
            ..AnalysisData::default()
        };
        analysis.moves.insert(
            "Q4".into(),
            move_info("Q4", 3.2, 0.61, 500, 0, &["Q4", "D16", "Q16"]),
        );
        analysis.moves.insert(
            "D4".into(),
            move_info("D4", 2.1, 0.58, 300, 1, &["D4", "Q16"]),
        );
        let kt = encode_kt_analysis(&analysis).unwrap();
        assert_eq!(kt.len(), 3);
        let decoded = decode_kt_analysis(&kt, BoardSize::square(5)).unwrap();
        assert_eq!(decoded.root.as_ref().unwrap().score_lead, 3.5);
        assert_eq!(decoded.root.as_ref().unwrap().visits, 800);
        assert!(decoded.completed);
        assert_eq!(decoded.ownership.as_ref().unwrap().len(), 25);
        assert_eq!(decoded.policy.as_ref().unwrap().len(), 26);
        assert_eq!(decoded.human_policy.as_ref().unwrap().len(), 26);
        assert_eq!(decoded.moves.len(), 2);
        let q4 = decoded.moves.get("Q4").unwrap();
        assert_eq!(
            q4.pv,
            vec!["Q4".to_string(), "D16".to_string(), "Q16".to_string()]
        );
        assert_eq!(q4.order, 0);
    }

    #[test]
    fn kt_roundtrip_missing_policy_and_ownership() {
        let analysis = AnalysisData {
            root: Some(root_info(-1.0, 0.45, 25)),
            policy: None,
            ownership: None,
            completed: false,
            ..AnalysisData::default()
        };
        let kt = encode_kt_analysis(&analysis).unwrap();
        let decoded = decode_kt_analysis(&kt, BoardSize::square(9)).unwrap();
        assert!(decoded.policy.is_none());
        assert!(decoded.ownership.is_none());
        assert_eq!(decoded.root.as_ref().unwrap().score_lead, -1.0);
        assert!(!decoded.completed);
    }

    #[test]
    fn kt_encode_strips_per_move_ownership() {
        let mut analysis = AnalysisData {
            root: Some(root_info(1.0, 0.5, 10)),
            ..AnalysisData::default()
        };
        let mut info = move_info("C3", 1.0, 0.5, 10, 0, &["C3"]);
        info.ownership = Some(vec![0.1; 81]);
        analysis.moves.insert("C3".into(), info);
        let kt = encode_kt_analysis(&analysis).unwrap();
        let decoded = decode_kt_analysis(&kt, BoardSize::square(9)).unwrap();
        assert!(decoded.moves.get("C3").unwrap().ownership.is_none());
    }

    #[test]
    fn kt_decode_bad_payload_errors() {
        assert!(decode_kt_analysis(&[], BoardSize::square(9)).is_err());
        assert!(
            decode_kt_analysis(
                &["!!!".to_string(), "!!!".to_string(), "!!!".to_string()],
                BoardSize::square(9)
            )
            .is_err()
        );
    }

    #[test]
    fn candidate_moves_sorting_and_losses() {
        let mut analysis = AnalysisData {
            root: Some(root_info(1.0, 0.60, 100)),
            ..AnalysisData::default()
        };
        analysis
            .moves
            .insert("Q16".into(), move_info("Q16", 0.9, 0.59, 50, 0, &["Q16"]));
        analysis
            .moves
            .insert("D4".into(), move_info("D4", -1.5, 0.40, 30, 1, &["D4"]));
        analysis
            .moves
            .insert("R14".into(), move_info("R14", 0.7, 0.58, 20, 2, &["R14"]));
        let cands = analysis.candidate_moves(Color::Black, BoardSize::square(19));
        assert_eq!(cands.len(), 3);
        // sorted by (order, points_lost) — upstream game_node.py:449
        assert_eq!(cands[0].info.move_gtp, "Q16");
        assert_eq!(cands[1].info.move_gtp, "D4");
        assert_eq!(cands[2].info.move_gtp, "R14");
        // black to play: points lost = +(root - move)
        assert!((cands[1].points_lost - 2.5).abs() < 1e-9);
        assert!((cands[1].winrate_lost - 0.20).abs() < 1e-9);
        // relative to the top move (order == 0)
        assert!((cands[1].relative_points_lost - 2.4).abs() < 1e-9);
        assert!((cands[0].points_lost - 0.1).abs() < 1e-9);
        assert!((cands[2].points_lost - 0.3).abs() < 1e-9);
    }

    #[test]
    fn candidate_moves_white_perspective() {
        let mut analysis = AnalysisData {
            root: Some(root_info(-2.0, 0.30, 100)),
            ..AnalysisData::default()
        };
        analysis
            .moves
            .insert("Q4".into(), move_info("Q4", -1.0, 0.35, 50, 0, &["Q4"]));
        let cands = analysis.candidate_moves(Color::White, BoardSize::square(19));
        // white to play: player_sign * (root - move)
        assert!((cands[0].points_lost - 1.0).abs() < 1e-9);
        assert!((cands[0].winrate_lost - 0.05).abs() < 1e-9);
    }

    #[test]
    fn candidate_moves_empty_falls_back_to_policy() {
        let analysis = AnalysisData {
            root: Some(root_info(0.0, 0.5, 1)),
            policy: Some({
                let mut p = vec![0.0f32; 10];
                p[3] = 0.9; // flat index 3 -> middle row (y=1), x=0 -> A2
                p[9] = 0.05; // pass
                p
            }),
            ..AnalysisData::default()
        };
        let cands = analysis.candidate_moves(Color::Black, BoardSize::square(3));
        assert_eq!(cands.len(), 1);
        assert_eq!(cands[0].info.move_gtp, "A2");
        assert_eq!(cands[0].info.order, 0);
        assert!((cands[0].points_lost).abs() < 1e-9);
    }

    #[test]
    fn candidate_moves_no_info_at_all_falls_back_to_pass() {
        let analysis = AnalysisData {
            root: Some(root_info(0.0, 0.5, 1)),
            ..AnalysisData::default()
        };
        let cands = analysis.candidate_moves(Color::Black, BoardSize::square(3));
        assert_eq!(cands.len(), 1);
        assert_eq!(cands[0].info.move_gtp, "pass");
    }

    #[test]
    fn unknown_katago_fields_survive_in_extra() {
        let json = r#"{
            "id": "q1",
            "turnNumber": 3,
            "isDuringSearch": false,
            "rootInfo": {"currentPlayer": "B", "scoreLead": 1.5, "visits": 10, "someNewField": 42},
            "moveInfos": [{"move": "Q4", "visits": 5, "scoreLead": 1.4, "pv": ["Q4"], "brandNewMoveField": "x"}],
            "topLevelNewField": true
        }"#;
        let response: AnalysisResponse = serde_json::from_str(json).unwrap();
        assert_eq!(response.turn_number, 3);
        assert_eq!(
            response
                .root_info
                .as_ref()
                .unwrap()
                .extra
                .get("someNewField"),
            Some(&serde_json::json!(42))
        );
        assert_eq!(
            response.move_infos[0].extra.get("brandNewMoveField"),
            Some(&serde_json::json!("x"))
        );
        assert_eq!(
            response.extra.get("topLevelNewField"),
            Some(&serde_json::json!(true))
        );
        // round-trip through serde preserves them
        let re = serde_json::to_string(&response).unwrap();
        assert!(re.contains("someNewField"));
        assert!(re.contains("brandNewMoveField"));
    }

    #[test]
    fn update_move_analysis_merges_partial_results() {
        let mut data = AnalysisData::default();
        data.update_move_analysis(move_info("C3", 1.0, 0.5, 10, 1, &[]));
        data.update_move_analysis(move_info("C3", 2.0, 0.6, 30, 5, &["C3", "D4"]));
        let m = data.moves.get("C3").unwrap();
        assert_eq!(m.visits, 30);
        assert_eq!(m.score_lead, 2.0);
        assert_eq!(m.order, 1); // min order kept
        assert_eq!(m.pv.len(), 2);
        // older result does not clobber newer
        data.update_move_analysis(move_info("C3", 1.0, 0.5, 10, 0, &[]));
        let m = data.moves.get("C3").unwrap();
        assert_eq!(m.visits, 30);
        assert_eq!(m.score_lead, 2.0);
        assert_eq!(m.order, 0);
    }

    #[test]
    fn format_score_and_winrate_localized() {
        assert_eq!(format_score(3.5, Lang::En), "B+3.5");
        assert_eq!(format_score(-0.25, Lang::En), "W+0.2");
        assert_eq!(format_score(0.0, Lang::En), "B+0.0");
        assert_eq!(format_winrate(0.623, Lang::En), "B 62.3%");
        assert_eq!(format_winrate(0.4, Lang::En), "W 60.0%");
        assert_eq!(format_winrate(0.5, Lang::En), "W 50.0%"); // upstream: B only when > 0.5
        // zh-CN short colors are localized
        assert_eq!(format_score(3.5, Lang::ZhCn), "黑+3.5");
        assert_eq!(format_winrate(0.623, Lang::ZhCn), "黑 62.3%");
    }
}
