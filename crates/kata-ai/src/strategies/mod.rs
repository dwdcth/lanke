//! Upstream-Source: katrain/core/ai.py (shared strategy machinery)
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372
//! Shared machinery for the built-in strategies plus the strategy families
//! ported from `katrain/core/ai.py`.

pub mod engine;
pub mod human;
pub mod locality;
pub mod ownership;
pub mod pick;
pub mod policy;

use kata_core::analysis::AnalysisData;
use kata_core::{Move, PRIORITY_EXTRA_AI_QUERY};
use kata_engine::QueryOptions;
use serde_json::Value;

use crate::error::AiError;
use crate::strategy::{AiMoveDecision, StrategyContext};

// ---------------------------------------------------------------------------
// settings access (upstream reads config.json values with code-level fallbacks)
// ---------------------------------------------------------------------------

pub(crate) fn s_f64(settings: &Value, key: &str, default: f64) -> f64 {
    settings.get(key).and_then(Value::as_f64).unwrap_or(default)
}

pub(crate) fn s_bool(settings: &Value, key: &str, default: bool) -> bool {
    settings
        .get(key)
        .and_then(Value::as_bool)
        .unwrap_or(default)
}

pub(crate) fn s_usize(settings: &Value, key: &str, default: usize) -> usize {
    settings
        .get(key)
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .unwrap_or(default)
}

/// Python `round()` uses round-half-to-even; the calibrated rank formula relies
/// on it (`max(1, round(n_moves))` upstream).
pub(crate) fn round_half_even(x: f64) -> f64 {
    let floor = x.floor();
    let diff = x - floor;
    if diff > 0.5 {
        floor + 1.0
    } else if diff < 0.5 {
        floor
    } else {
        // banker's rounding: ties go to the even neighbour
        round_half_even(floor + ((floor as i64) % 2 != 0) as u32 as f64)
    }
}

// ---------------------------------------------------------------------------
// analysis helpers
// ---------------------------------------------------------------------------

pub(crate) fn node_analysis<'a>(ctx: &StrategyContext<'a>) -> Result<&'a AnalysisData, AiError> {
    let node = ctx.game.tree.node(ctx.node_id);
    if node.analysis.exists() {
        Ok(&node.analysis)
    } else {
        Err(AiError::AnalysisMissing)
    }
}

/// Core of upstream `DefaultStrategy.generate_move`: top candidate move, pass
/// when no candidates exist.
pub(crate) fn default_decision(
    ctx: &StrategyContext<'_>,
    analysis: &AnalysisData,
) -> Result<AiMoveDecision, AiError> {
    let size = ctx.game.tree.board_size;
    let next = ctx.game.tree.next_player(ctx.node_id);
    let cands = analysis.candidate_moves(next, size);
    let top = match cands.first() {
        None => Move::pass(next),
        Some(c) => Move::from_gtp(&c.info.move_gtp, next)?,
    };
    let thoughts = format!(
        "Default strategy found {} moves returned from the engine and chose {} as top move",
        cands.len(),
        top.to_gtp()
    );
    Ok(AiMoveDecision { mv: top, thoughts })
}

/// Query options for the extra per-move AI queries (upstream
/// `AIStrategy.request_analysis`: priority `PRIORITY_EXTRA_AI_QUERY`,
/// `ownership=False`).
pub(crate) fn extra_query_opts(extra_settings: Vec<(String, Value)>) -> QueryOptions {
    QueryOptions {
        priority: PRIORITY_EXTRA_AI_QUERY,
        ownership: Some(false),
        time_limit: true,
        include_policy: true,
        extra_settings: extra_settings.into_iter().collect(),
        ..QueryOptions::default()
    }
}

// ---------------------------------------------------------------------------
// formatting helpers (upstream GameNode.format_score / format_winrate)
// ---------------------------------------------------------------------------

pub(crate) fn format_score_lead(score: f64) -> String {
    let leader = if score >= 0.0 { "B" } else { "W" };
    format!("{leader}+{:.1}", score.abs())
}

pub(crate) fn format_winrate(winrate: f64) -> String {
    let leader = if winrate > 0.5 { "B" } else { "W" };
    format!("{leader} {:.1}%", winrate.max(1.0 - winrate) * 100.0)
}

// ---------------------------------------------------------------------------
// ParamSpec builders shared by the strategies' metadata
// ---------------------------------------------------------------------------

fn label_key_for(key: &str) -> &'static str {
    // leak-free: label keys are compile-time constants per call site
    label_keys::lookup(key)
}

mod label_keys {
    pub fn lookup(key: &str) -> &'static str {
        match key {
            "automatic" => "ai/param/automatic",
            "pda" => "ai/param/pda",
            "target_score" => "ai/param/target_score",
            "strength" => "ai/param/strength",
            "opening_moves" => "ai/param/opening_moves",
            "max_points_lost" => "ai/param/max_points_lost",
            "min_visits" => "ai/param/min_visits",
            "settled_weight" => "ai/param/settled_weight",
            "opponent_fac" => "ai/param/opponent_fac",
            "attach_penalty" => "ai/param/attach_penalty",
            "tenuki_penalty" => "ai/param/tenuki_penalty",
            "weaken_fac" => "ai/param/weaken_fac",
            "pick_override" => "ai/param/pick_override",
            "pick_override_two" => "ai/param/pick_override_two",
            "lower_bound" => "ai/param/lower_bound",
            "pick_n" => "ai/param/pick_n",
            "pick_frac" => "ai/param/pick_frac",
            "endgame" => "ai/param/endgame",
            "stddev" => "ai/param/stddev",
            "threshold" => "ai/param/threshold",
            "line_weight" => "ai/param/line_weight",
            "kyu_rank" => "ai/param/kyu_rank",
            "human_kyu_rank" => "ai/param/human_kyu_rank",
            "modern_style" => "ai/param/modern_style",
            "pro_year" => "ai/param/pro_year",
            _ => "ai/param/unknown",
        }
    }
}

pub(crate) fn float_param(
    key: &'static str,
    default: f64,
    min: f64,
    max: f64,
    step: f64,
    is_key_property: bool,
) -> crate::strategy::ParamSpec {
    crate::strategy::ParamSpec {
        key,
        label_key: label_key_for(key),
        kind: crate::strategy::ParamKind::Float { min, max, step },
        default: serde_json::json!(default),
        is_key_property,
    }
}

pub(crate) fn int_param(
    key: &'static str,
    default: i64,
    min: i64,
    max: i64,
    step: i64,
    is_key_property: bool,
) -> crate::strategy::ParamSpec {
    crate::strategy::ParamSpec {
        key,
        label_key: label_key_for(key),
        kind: crate::strategy::ParamKind::Int { min, max, step },
        default: serde_json::json!(default),
        is_key_property,
    }
}

pub(crate) fn bool_param(
    key: &'static str,
    default: bool,
    is_key_property: bool,
) -> crate::strategy::ParamSpec {
    crate::strategy::ParamSpec {
        key,
        label_key: label_key_for(key),
        kind: crate::strategy::ParamKind::Bool,
        default: serde_json::json!(default),
        is_key_property,
    }
}

pub(crate) fn choice_param(
    key: &'static str,
    values: Vec<(serde_json::Value, String)>,
    default: serde_json::Value,
    is_key_property: bool,
) -> crate::strategy::ParamSpec {
    crate::strategy::ParamSpec {
        key,
        label_key: label_key_for(key),
        kind: crate::strategy::ParamKind::Choice(values),
        default,
        is_key_property,
    }
}

/// Numeric choice values with plain labels, e.g. `AI_OPTION_VALUES["strength"]`.
pub(crate) fn numeric_choice(values: &[f64]) -> Vec<(serde_json::Value, String)> {
    values
        .iter()
        .map(|v| (serde_json::json!(v), format!("{v}")))
        .collect()
}

/// Kyu/dan rank choice list like `AI_OPTION_VALUES["kyu_rank"]` /
/// `["human_kyu_rank"]`: kyu counts descending, then dan ranks ascending.
pub(crate) fn rank_choice(min_kyu: i32, max_dan: i32) -> Vec<(serde_json::Value, String)> {
    let mut out = Vec::new();
    let mut k = min_kyu;
    while k >= 1 {
        out.push((serde_json::json!(k), format!("{k}k")));
        k -= 1;
    }
    let mut d = 1;
    while d <= max_dan {
        out.push((serde_json::json!(1 - d), format!("{d}d")));
        d += 1;
    }
    out
}

/// PDA choice list like `AI_OPTION_VALUES["pda"]`: -3.0..3.0 labelled `W+x` / `B+x`.
pub(crate) fn pda_choice() -> Vec<(serde_json::Value, String)> {
    let mut out = Vec::new();
    let mut x = -30i32;
    while x <= 30 {
        let v = x as f64 / 10.0;
        let label = format!("{}+{:.1}", if x < 0 { "W" } else { "B" }, v.abs());
        out.push((serde_json::json!(v), label));
        x += 1;
    }
    out
}

/// `AI_OPTION_VALUES["lower_bound"]` with percentage labels.
pub(crate) fn lower_bound_choice() -> Vec<(serde_json::Value, String)> {
    [0.0, 0.0001, 0.0005, 0.001, 0.005, 0.01, 0.05]
        .iter()
        .map(|v| (serde_json::json!(v), format!("{:.2}%", v * 100.0)))
        .collect()
}

// ---------------------------------------------------------------------------
// deterministic test kit shared by the strategy unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod testkit {
    use kata_core::analysis::{AnalysisData, MoveInfo, RootInfo};
    use kata_core::{BoardSize, Color, Game, Move, NodeId, Ruleset};

    pub fn game(size: u8) -> Game {
        Game::new(BoardSize::square(size), 6.5, Ruleset::Japanese, 0)
    }

    pub fn play(game: &mut Game, x: u8, y: u8) -> NodeId {
        let player = game.next_player();
        game.play(Move::play(player, x, y), true).expect("play")
    }

    pub fn root_info(score_lead: f64, winrate: f64, visits: u64) -> RootInfo {
        RootInfo {
            score_lead,
            winrate,
            visits,
            ..RootInfo::default()
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn move_info(
        gtp: &str,
        order: i32,
        score_lead: f64,
        winrate: f64,
        visits: u64,
        prior: f64,
        ownership: Option<Vec<f32>>,
    ) -> MoveInfo {
        MoveInfo {
            move_gtp: gtp.to_string(),
            order,
            score_lead,
            winrate,
            visits,
            prior,
            ownership,
            pv: vec![gtp.to_string()],
            ..MoveInfo::default()
        }
    }

    pub fn set_analysis(game: &mut Game, node: NodeId, root: RootInfo, moves: Vec<MoveInfo>) {
        let analysis = &mut game.tree.node_mut(node).analysis;
        analysis.root = Some(root);
        analysis.completed = true;
        for m in moves {
            analysis.update_move_analysis(m);
        }
    }

    pub fn set_policy(game: &mut Game, node: NodeId, policy: Vec<f32>) {
        game.tree.node_mut(node).analysis.policy = Some(policy);
    }

    pub fn set_stones(game: &mut Game, stones: &[(u8, u8, Color)]) {
        let sx = game.board.size.x as usize;
        for &(x, y, color) in stones {
            game.board.grid[y as usize * sx + x as usize] = Some(color);
        }
    }

    /// A fresh analysis payload mirroring a KataGo response (used for
    /// `select_from_analysis` calls).
    pub fn standalone_analysis(root: RootInfo, moves: Vec<MoveInfo>) -> AnalysisData {
        let mut analysis = AnalysisData {
            root: Some(root),
            completed: true,
            ..AnalysisData::default()
        };
        for m in moves {
            analysis.update_move_analysis(m);
        }
        analysis
    }
}
