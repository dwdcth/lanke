//! KataGo Analysis protocol query construction.
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! KataGo Analysis Engine JSON query protocol builder.
//!
//! Query builder for KataGo's JSON analysis protocol.
//! plus the terminate-query helpers and the ponder-equivalence check used by the writer thread
//! (`engine.py:409-424` / `remote_engine.py:327-344`).

use kata_core::{Coord, EngineConfig, GameTree, Move, RegionOfInterest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::error::EngineError;

/// Visits forced onto pondering (infinite, cancellable) queries. See `engine.py:420`.
pub const PONDER_MAX_VISITS: u32 = 10_000_000;
/// Progress-report interval (seconds) for pondering queries (`PONDERING_REPORT_DT`).
pub const PONDERING_REPORT_DT: f64 = 0.25;
/// Marker the mock/tests use to identify a pondering query (upstream `PONDER_KEY`).
pub const PONDER_KEY: &str = "_kt_continuous";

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
    /// Opt-in per-move ownership arrays (`includeMovesOwnership`). Off by default
    /// because only `ai:simple` / `ai:settle` strategies read `MoveInfo.ownership`,
    /// saving ~10x-30x JSON payload & memory on regular analysis/pondering.
    pub include_moves_ownership: Option<bool>,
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

/// Serialize a move pair as KataGo expects it: `[ "<B|W>", "<gtp>" ]`.
fn move_pair(mv: &Move) -> [String; 2] {
    [mv.player.as_str().to_string(), mv.to_gtp()]
}

/// Build `avoidMoves` for a region of interest: avoid every intersection outside the ROI for
/// BOTH players (`engine.py:491-505`).
fn roi_avoid_moves(roi: RegionOfInterest, tree: &GameTree) -> Vec<AvoidMoves> {
    let size = tree.board_size;
    let mut outside = Vec::new();
    for y in 0..size.y {
        for x in 0..size.x {
            let coord = Coord { x, y };
            if !roi.contains(coord) {
                outside.push(Move::play(kata_core::Color::Black, x, y).to_gtp());
            }
        }
    }
    ["B", "W"]
        .iter()
        .map(|&player| AvoidMoves {
            player: player.to_string(),
            moves: outside.clone(),
            until_depth: 1,
        })
        .collect()
}

/// Build `avoidMoves` for "find alternatives": avoid the already-analyzed candidate moves of the
/// player to move (`engine.py:483-490`).
fn alternatives_avoid_moves(tree: &GameTree, node_id: kata_core::NodeId) -> Vec<AvoidMoves> {
    let node = tree.node(node_id);
    let mut moves: Vec<String> = node.analysis.moves.keys().cloned().collect();
    moves.sort();
    if moves.is_empty() {
        return Vec::new();
    }
    vec![AvoidMoves {
        player: tree.next_player(node_id).as_str().to_string(),
        moves,
        until_depth: 1,
    }]
}

/// Build the KataGo analysis query for `node_id`, mirroring `engine.py:446-536` field by field.
///
/// `base_priority` is the per-game priority offset maintained by `AnalysisClient`
/// (`engine.py:127`, bumped by `on_new_game`), so finished games always outrank older ones.
///
/// Returns `Ok(None)` when the path from the root contains AE (clear placement)
/// commands: upstream logs one debug line and silently drops such requests
/// (`engine.py:466-469`, M5-21) — no query is sent and no error surfaces.
pub fn build_analysis_query(
    id: String,
    tree: &GameTree,
    node_id: kata_core::NodeId,
    config: &EngineConfig,
    base_priority: i32,
    opts: &QueryOptions,
) -> Result<Option<AnalysisQuery>, EngineError> {
    let path = tree.nodes_from_root(node_id);
    for &nid in &path {
        if !tree.node(nid).clear_placements.is_empty() {
            // Silent skip (M5-21): "Not analyzing node as there are AE commands in
            // the path" — debug-only upstream, never an error.
            crate::debug_log::append_engine_log(&format!(
                "Not analyzing node {node_id:?}: AE (clear placement) commands in path from root"
            ));
            return Ok(None);
        }
    }

    let mut moves: Vec<Move> = path
        .iter()
        .flat_map(|&nid| tree.node(nid).moves.iter().copied())
        .collect();
    let initial_stones: Vec<Move> = path
        .iter()
        .flat_map(|&nid| tree.node(nid).placements.iter().copied())
        .collect();

    if let Some(next_move) = opts.next_move {
        moves.push(next_move);
    }

    let ownership = opts
        .ownership
        .unwrap_or(config.enable_ownership && opts.next_move.is_none());

    let visits = opts.visits.unwrap_or({
        let mut v = config.max_visits;
        if opts.analyze_fast && config.fast_visits > 0 {
            v = config.fast_visits;
        }
        v
    });

    let avoid = if opts.find_alternatives {
        alternatives_avoid_moves(tree, node_id)
    } else if let Some(roi) = opts.region_of_interest {
        roi_avoid_moves(roi, tree)
    } else {
        Vec::new()
    };

    // Forced engine-side settings (engine.py:129, 509-512) merged with per-query overrides.
    let mut override_settings = BTreeMap::new();
    override_settings.insert(
        "reportAnalysisWinratesAs".to_string(),
        serde_json::json!("BLACK"),
    );
    override_settings.insert(
        "wideRootNoise".to_string(),
        serde_json::json!(config.wide_root_noise),
    );
    if opts.time_limit {
        override_settings.insert("maxTime".to_string(), serde_json::json!(config.max_time));
    }
    for (k, v) in &opts.extra_settings {
        override_settings.insert(k.clone(), v.clone());
    }

    let next_move_present = opts.next_move.is_some();
    Ok(Some(AnalysisQuery {
        id,
        rules: tree.ruleset.to_katago_json(),
        priority: base_priority + opts.priority,
        analyze_turns: vec![moves.len()],
        max_visits: visits,
        komi: tree.komi,
        board_x_size: tree.board_size.x,
        board_y_size: tree.board_size.y,
        include_ownership: ownership && !next_move_present,
        include_moves_ownership: opts.include_moves_ownership.unwrap_or(false) && !next_move_present,
        include_policy: opts.include_policy,
        initial_stones: initial_stones.iter().map(move_pair).collect(),
        initial_player: tree.initial_player.as_str().to_string(),
        moves: moves.iter().map(move_pair).collect(),
        override_settings,
        report_during_search_every: opts.report_every,
        avoid_moves: avoid,
    }))
}

/// Canonical signature used to decide whether an active pondering query can be kept running
/// (`engine.py:412-417`): identical modulo `id`, `maxVisits` and `reportDuringSearchEvery`.
pub fn ponder_signature(query: &AnalysisQuery) -> String {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct PonderKey<'a> {
        rules: &'a serde_json::Value,
        priority: i32,
        analyze_turns: &'a [usize],
        komi: f64,
        board_x_size: u8,
        board_y_size: u8,
        include_ownership: bool,
        include_moves_ownership: bool,
        include_policy: bool,
        initial_stones: &'a [[String; 2]],
        initial_player: &'a str,
        moves: &'a [[String; 2]],
        override_settings: &'a BTreeMap<String, serde_json::Value>,
        #[serde(skip_serializing_if = "slice_is_empty")]
        avoid_moves: &'a [AvoidMoves],
    }
    fn slice_is_empty<T>(s: &&[T]) -> bool {
        s.is_empty()
    }
    let key = PonderKey {
        rules: &query.rules,
        priority: query.priority,
        analyze_turns: &query.analyze_turns,
        komi: query.komi,
        board_x_size: query.board_x_size,
        board_y_size: query.board_y_size,
        include_ownership: query.include_ownership,
        include_moves_ownership: query.include_moves_ownership,
        include_policy: query.include_policy,
        initial_stones: &query.initial_stones,
        initial_player: &query.initial_player,
        moves: &query.moves,
        override_settings: &query.override_settings,
        avoid_moves: &query.avoid_moves,
    };
    serde_json::to_string(&key).unwrap_or_default()
}

/// `{"action":"terminate","terminateId":"<id>"}` (`engine.py:233`).
/// KataGo requires a fresh `id` on EVERY message (upstream `send_query`
/// auto-fills one from its query counter — engine.py:406-408).
pub fn terminate_query_json(req_id: &str, id: &str) -> String {
    serde_json::json!({"id": req_id, "action": "terminate", "terminateId": id}).to_string()
}

/// `{"id":..,"action":"terminate_all"}` — KataGo's bulk cancel.
pub fn terminate_all_json(req_id: &str) -> String {
    serde_json::json!({"id": req_id, "action": "terminate_all"}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kata_core::{BoardSize, Color, GameNode, NodeId, Ruleset};
    use serde_json::json;

    fn tree_with_moves() -> (GameTree, NodeId) {
        let mut tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
        let n1 = tree.play_child(tree.root, Move::play(Color::Black, 2, 3));
        let n2 = tree.play_child(n1, Move::play(Color::White, 15, 2));
        (tree, n2)
    }

    fn engine_config() -> EngineConfig {
        EngineConfig {
            max_visits: 500,
            fast_visits: 25,
            max_time: 8.0,
            wide_root_noise: 0.04,
            ..EngineConfig::default()
        }
    }

    #[test]
    fn full_query_json_matches_katago_spec() {
        let (tree, node) = tree_with_moves();
        let opts = QueryOptions::standard();
        let query = build_analysis_query("QUERY:1".into(), &tree, node, &engine_config(), 0, &opts)
            .expect("query builds")
            .expect("no AE in path");
        let v: serde_json::Value = serde_json::to_value(&query).unwrap();
        assert_eq!(v["id"], json!("QUERY:1"));
        assert_eq!(v["rules"], json!("japanese"));
        assert_eq!(v["priority"], json!(0));
        assert_eq!(v["analyzeTurns"], json!([2]));
        assert_eq!(v["maxVisits"], json!(500));
        assert_eq!(v["komi"], json!(6.5));
        assert_eq!(v["boardXSize"], json!(19));
        assert_eq!(v["boardYSize"], json!(19));
        assert_eq!(v["includeOwnership"], json!(true));
        assert_eq!(v["includeMovesOwnership"], json!(false));
        assert_eq!(v["includePolicy"], json!(true));
        assert_eq!(v["initialStones"], json!([]));
        assert_eq!(v["initialPlayer"], json!("B"));
        assert_eq!(
            v["moves"],
            json!([["B", "C4"], ["W", "Q3"]]),
            "coords are GTP letters skipping I, bottom-left origin"
        );
        // forced override settings
        assert_eq!(
            v["overrideSettings"]["reportAnalysisWinratesAs"],
            json!("BLACK")
        );
        assert_eq!(v["overrideSettings"]["wideRootNoise"], json!(0.04));
        assert_eq!(v["overrideSettings"]["maxTime"], json!(8.0));
        assert_eq!(v["reportDuringSearchEvery"], json!(1.0));
        assert!(v.get("avoidMoves").is_none(), "empty avoidMoves skipped");
    }

    #[test]
    fn initial_stones_from_handicap_root() {
        let mut tree = GameTree::new(BoardSize::square(9), 0.5, Ruleset::Chinese);
        let node = tree.root;
        {
            let root = tree.node_mut(node);
            root.placements.push(Move::play(Color::Black, 2, 2));
            root.placements.push(Move::play(Color::Black, 6, 6));
        }
        tree.initial_player = Color::White;
        let opts = QueryOptions::standard();
        let query = build_analysis_query("Q".into(), &tree, node, &engine_config(), 0, &opts)
            .unwrap()
            .unwrap();
        let v: serde_json::Value = serde_json::to_value(&query).unwrap();
        assert_eq!(v["initialStones"], json!([["B", "C3"], ["B", "G7"]]));
        assert_eq!(v["initialPlayer"], json!("W"));
        assert_eq!(v["moves"], json!([]));
        assert_eq!(v["analyzeTurns"], json!([0]));
    }

    #[test]
    fn clear_placements_silently_skips_the_request() {
        let mut tree = GameTree::new(BoardSize::square(19), 6.5, Ruleset::Japanese);
        let n1 = tree.play_child(tree.root, Move::play(Color::Black, 3, 3));
        tree.node_mut(n1).clear_placements.push(Coord::new(3, 3));
        // M5-21: AE in path from root → Ok(None) (silent skip), never an error
        // (upstream engine.py:466-469 logs debug and returns).
        let skipped = build_analysis_query(
            "Q".into(),
            &tree,
            n1,
            &engine_config(),
            0,
            &QueryOptions::standard(),
        )
        .unwrap();
        assert!(skipped.is_none());
        // a clean sibling node still builds
        let n2 = tree.play_child(tree.root, Move::play(Color::Black, 4, 4));
        let built = build_analysis_query(
            "Q".into(),
            &tree,
            n2,
            &engine_config(),
            0,
            &QueryOptions::standard(),
        )
        .unwrap()
        .expect("no AE in path");
        assert_eq!(built.moves.len(), 1);
    }

    #[test]
    fn visits_selection() {
        let (tree, node) = tree_with_moves();
        let cfg = engine_config();

        let explicit = QueryOptions {
            visits: Some(1234),
            ..QueryOptions::standard()
        };
        assert_eq!(
            build_analysis_query("Q".into(), &tree, node, &cfg, 0, &explicit)
                .unwrap()
                .unwrap()
                .max_visits,
            1234
        );

        let fast = QueryOptions {
            analyze_fast: true,
            ..QueryOptions::standard()
        };
        assert_eq!(
            build_analysis_query("Q".into(), &tree, node, &cfg, 0, &fast)
                .unwrap()
                .unwrap()
                .max_visits,
            25
        );

        let no_time_limit = QueryOptions {
            time_limit: false,
            ..QueryOptions::standard()
        };
        let q = build_analysis_query("Q".into(), &tree, node, &cfg, 0, &no_time_limit)
            .unwrap()
            .unwrap();
        let v: serde_json::Value = serde_json::to_value(&q).unwrap();
        assert!(v["overrideSettings"].get("maxTime").is_none());
    }

    #[test]
    fn next_move_appends_move_and_disables_ownership() {
        let (tree, node) = tree_with_moves();
        let opts = QueryOptions {
            next_move: Some(Move::play(Color::Black, 4, 4)),
            ..QueryOptions::standard()
        };
        let q = build_analysis_query("Q".into(), &tree, node, &engine_config(), 0, &opts)
            .unwrap()
            .unwrap();
        let v: serde_json::Value = serde_json::to_value(&q).unwrap();
        assert_eq!(v["moves"].as_array().unwrap().len(), 3);
        assert_eq!(v["moves"][2], json!(["B", "E5"]));
        assert_eq!(v["analyzeTurns"], json!([3]));
        assert_eq!(v["includeOwnership"], json!(false));
        assert_eq!(v["includeMovesOwnership"], json!(false));
    }

    #[test]
    fn explicit_moves_ownership_opt_in() {
        let (tree, node) = tree_with_moves();
        let opts = QueryOptions {
            include_moves_ownership: Some(true),
            ..QueryOptions::standard()
        };
        let q = build_analysis_query("Q".into(), &tree, node, &engine_config(), 0, &opts)
            .unwrap()
            .unwrap();
        let v: serde_json::Value = serde_json::to_value(&q).unwrap();
        assert_eq!(v["includeOwnership"], json!(true));
        assert_eq!(v["includeMovesOwnership"], json!(true));
    }

    #[test]
    fn alternatives_avoid_uses_existing_candidate_moves() {
        let (mut tree, node) = tree_with_moves();
        let info = kata_core::MoveInfo {
            move_gtp: "Q16".into(),
            order: 0,
            ..kata_core::MoveInfo::default()
        };
        tree.node_mut(node)
            .analysis
            .moves
            .insert("Q16".into(), info);
        let info2 = kata_core::MoveInfo {
            move_gtp: "D4".into(),
            ..kata_core::MoveInfo::default()
        };
        tree.node_mut(node)
            .analysis
            .moves
            .insert("D4".into(), info2);

        let opts = QueryOptions {
            find_alternatives: true,
            ..QueryOptions::standard()
        };
        let q = build_analysis_query("Q".into(), &tree, node, &engine_config(), 0, &opts)
            .unwrap()
            .unwrap();
        assert_eq!(q.avoid_moves.len(), 1);
        let avoid = &q.avoid_moves[0];
        assert_eq!(avoid.player, "B", "next player after W move");
        assert_eq!(avoid.moves, vec!["D4".to_string(), "Q16".to_string()]);
        assert_eq!(avoid.until_depth, 1);
    }

    #[test]
    fn roi_avoid_covers_outside_for_both_players() {
        let (tree, node) = tree_with_moves();
        let roi = RegionOfInterest {
            x_min: 0,
            x_max: 3,
            y_min: 0,
            y_max: 3,
        };
        let opts = QueryOptions {
            region_of_interest: Some(roi),
            ..QueryOptions::standard()
        };
        let q = build_analysis_query("Q".into(), &tree, node, &engine_config(), 0, &opts)
            .unwrap()
            .unwrap();
        assert_eq!(q.avoid_moves.len(), 2);
        let players: Vec<&str> = q.avoid_moves.iter().map(|a| a.player.as_str()).collect();
        assert_eq!(players, vec!["B", "W"]);
        for avoid in &q.avoid_moves {
            assert_eq!(avoid.until_depth, 1);
            assert_eq!(avoid.moves.len(), 19 * 19 - 16);
            assert!(!avoid.moves.contains(&"A1".to_string()));
            assert!(!avoid.moves.contains(&"D4".to_string()));
            assert!(avoid.moves.contains(&"E1".to_string()));
            assert!(avoid.moves.contains(&"T19".to_string()));
        }
    }

    #[test]
    fn extra_settings_override_defaults() {
        let (tree, node) = tree_with_moves();
        let mut extra = BTreeMap::new();
        extra.insert("wideRootNoise".to_string(), json!(0.3));
        extra.insert("playoutDoublingAdvantage".to_string(), json!(-1.2));
        let opts = QueryOptions {
            extra_settings: extra,
            ..QueryOptions::standard()
        };
        let q = build_analysis_query("Q".into(), &tree, node, &engine_config(), 0, &opts)
            .unwrap()
            .unwrap();
        let v: serde_json::Value = serde_json::to_value(&q).unwrap();
        assert_eq!(v["overrideSettings"]["wideRootNoise"], json!(0.3));
        assert_eq!(
            v["overrideSettings"]["playoutDoublingAdvantage"],
            json!(-1.2)
        );
        assert_eq!(v["overrideSettings"]["maxTime"], json!(8.0));
        assert_eq!(
            v["overrideSettings"]["reportAnalysisWinratesAs"],
            json!("BLACK")
        );
    }

    #[test]
    fn ponder_signature_ignores_volatile_fields() {
        let (tree, node) = tree_with_moves();
        let opts = QueryOptions::standard();
        let a = build_analysis_query("QUERY:1".into(), &tree, node, &engine_config(), 0, &opts)
            .unwrap()
            .unwrap();
        let mut b = a.clone();
        b.id = "QUERY:99".into();
        b.max_visits = 10_000_000;
        b.report_during_search_every = Some(0.25);
        assert_eq!(ponder_signature(&a), ponder_signature(&b));

        let mut c = a.clone();
        c.priority += 1;
        assert_ne!(ponder_signature(&a), ponder_signature(&c));
    }

    #[test]
    fn terminate_json_builders() {
        // KataGo requires a non-empty id on every message (engine.py:406-408)
        let v: serde_json::Value =
            serde_json::from_str(&terminate_query_json("QUERY:8", "QUERY:7")).unwrap();
        assert_eq!(v["id"], json!("QUERY:8"));
        assert_eq!(v["action"], json!("terminate"));
        assert_eq!(v["terminateId"], json!("QUERY:7"));
        let v: serde_json::Value = serde_json::from_str(&terminate_all_json("QUERY:9")).unwrap();
        assert_eq!(v["id"], json!("QUERY:9"));
        assert_eq!(v["action"], json!("terminate_all"));
        assert!(v.get("terminateId").is_none());
    }

    #[test]
    fn custom_ruleset_passes_json_object() {
        let mut tree = GameTree::new(
            BoardSize::square(19),
            6.5,
            Ruleset::Custom(json!({"suicide": true, "ko": "SITUATIONAL"})),
        );
        let node = tree.root;
        // ensure root node exists with no moves
        assert_eq!(tree.node(node).moves.len(), 0);
        tree.nodes
            .push(GameNode::new(NodeId(1), Some(tree.root), 1));
        let opts = QueryOptions::standard();
        let q = build_analysis_query("Q".into(), &tree, tree.root, &engine_config(), 0, &opts)
            .unwrap()
            .unwrap();
        assert_eq!(q.rules, json!({"suicide": true, "ko": "SITUATIONAL"}));
    }
}
