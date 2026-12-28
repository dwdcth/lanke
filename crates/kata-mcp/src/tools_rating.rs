//! Phase C MCP tools: `player_skill_radar` and strictly read-only `ogs_fetch_game`.
//!
//! Security boundary: NO OGS live move-playing tool is ever registered here.

use kata_ai::{AnnotationThresholds, annotate_game, compute_skill_radar, generate_game_report};
use kata_core::{Color, format_go_rank_en, format_go_rank_zh};
#[cfg(feature = "ogs")]
use kata_core::parse_sgf_with_default_ruleset;
use serde_json::{Value, json};

use crate::error::McpError;
use crate::protocol::ToolDefinition;
use crate::session::McpGameSession;

pub fn rating_tool_definitions() -> Vec<ToolDefinition> {
    #[allow(unused_mut)]
    let mut defs = vec![ToolDefinition {
        name: "player_skill_radar",
        description: "Return the local player's Glicko-2 rating, RD, dual-track Go rank, campaign badges, historical average 5-axis skill radar, and live radar for the active game.",
        input_schema: json!({
            "type": "object",
            "properties": {
                "game_id": { "type": "string", "description": "Optional game slot id (default: active game)." },
                "history_window": { "type": "integer", "minimum": 1, "maximum": 500, "description": "Recent rated games to average (default: 20)." }
            }
        }),
    }];
    #[cfg(feature = "ogs")]
    defs.push(ToolDefinition {
        name: "ogs_fetch_game",
        description: "Read-only spectator fetch for a public OGS game's metadata and SGF. Never submits moves or accesses live player move endpoints.",
        input_schema: json!({
            "type": "object",
            "required": ["game_id"],
            "properties": {
                "game_id": { "type": "integer", "minimum": 1, "description": "Public OGS game ID." },
                "load_into_session": { "type": "boolean", "description": "Optional: load fetched SGF into the active MCP session for spectator review (default: false)." }
            }
        }),
    });
    defs
}

fn tool_result_json(summary: &str, payload: &Value) -> Value {
    json!({
        "content": [
            { "type": "text", "text": summary },
            { "type": "text", "text": serde_json::to_string_pretty(payload).unwrap_or_default() }
        ],
        "structuredContent": payload,
        "isError": false,
    })
}

pub fn rating_resource_payload(session: &McpGameSession) -> Value {
    let p = &session.profile;
    let avg = p.average_radar(20);
    json!({
        "player_name": p.player_name,
        "glicko": {
            "rating": p.glicko.rating,
            "rd": p.glicko.rd,
            "volatility": p.glicko.volatility,
            "rank_zh": format_go_rank_zh(p.glicko.rating),
            "rank_en": format_go_rank_en(p.glicko.rating),
        },
        "record": {
            "games_played": p.games_played,
            "wins": p.wins,
            "losses": p.losses,
            "draws": p.draws,
        },
        "badges": p.badges,
        "campaigns": p.campaigns,
        "average_radar": avg,
        "recent_history": p.history.iter().rev().take(20).cloned().collect::<Vec<_>>(),
    })
}

pub fn player_skill_radar(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let window = args
        .get("history_window")
        .and_then(Value::as_u64)
        .unwrap_or(20)
        .clamp(1, 500) as usize;
    let game_id = args.get("game_id").and_then(Value::as_str);
    let game = session.game(game_id)?;
    let report = generate_game_report(game, &session.config.trainer.eval_thresholds, None);
    let anns = annotate_game(&game.tree, &AnnotationThresholds::default());
    let radar_b = compute_skill_radar(&report, Color::Black, &anns);
    let radar_w = compute_skill_radar(&report, Color::White, &anns);

    let p = &session.profile;
    let payload = json!({
        "player_name": p.player_name,
        "glicko": {
            "rating": p.glicko.rating,
            "rd": p.glicko.rd,
            "volatility": p.glicko.volatility,
            "rank_zh": format_go_rank_zh(p.glicko.rating),
            "rank_en": format_go_rank_en(p.glicko.rating),
        },
        "games_played": p.games_played,
        "wins": p.wins,
        "losses": p.losses,
        "draws": p.draws,
        "badges": p.badges,
        "average_radar": p.average_radar(window),
        "current_game_radar": {
            "black": radar_b,
            "white": radar_w,
        },
    });
    Ok(tool_result_json(
        &format!(
            "Skill radar ready (Glicko-2 {:.0} ± {:.0}, {}).",
            p.glicko.rating,
            p.glicko.rd,
            format_go_rank_en(p.glicko.rating)
        ),
        &payload,
    ))
}

#[cfg(feature = "ogs")]
pub fn ogs_fetch_game(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let game_id = args
        .get("game_id")
        .and_then(Value::as_u64)
        .filter(|&id| id >= 1)
        .ok_or_else(|| McpError::InvalidParams("missing positive integer 'game_id'".into()))?;
    let load = args
        .get("load_into_session")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let client = kata_engine::OgsClient::new(&session.config.ogs.base_url, "")
        .map_err(|e| McpError::InvalidParams(e.to_string()))?;
    let summary = client.fetch_public_game(game_id)?;
    let sgf = client.fetch_game_sgf(game_id)?;
    if load {
        let tree = parse_sgf_with_default_ruleset(&sgf, session.config.game.ruleset())
            .map_err(|e| McpError::InvalidParams(format!("failed to parse OGS SGF: {e}")))?;
        let game = kata_core::Game::from_tree(tree, None)
            .map_err(|e| McpError::InvalidParams(format!("invalid OGS game tree: {e}")))?;
        let active = session.active_game_id.clone();
        session.games.insert(active, game);
    }
    let payload = json!({
        "summary": summary,
        "sgf": sgf,
        "loaded": load,
        "mode": "read_only_spectator",
    });
    Ok(tool_result_json(
        &format!("Fetched public OGS game {game_id} (read-only spectator)."),
        &payload,
    ))
}
