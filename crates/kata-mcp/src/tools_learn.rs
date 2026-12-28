//! Phase B MCP learning tools: joseki lookup, 3-tier progressive hints, and
//! Dojo mistake extraction / SM-2 review queue.

use std::time::{SystemTime, UNIX_EPOCH};

use kata_ai::{HintTier, ProgressiveHint, compute_progressive_hint};
use kata_core::{ReviewRating, extract_mistake_problem};
use serde_json::{Value, json};

use crate::error::McpError;
use crate::protocol::{ToolDefinition, tool_result_json};
use crate::session::McpGameSession;
use crate::tools::opt_str;

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn tool_definitions() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: "joseki_lookup",
            description: "Match all four corners of the active board against the D4-symmetric joseki dictionary (returns family, category tags, and live board continuation coordinates).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "game_id": { "type": "string" },
                    "window": { "type": "integer", "minimum": 5, "maximum": 13, "description": "Corner window size (default: 9)." }
                }
            }),
        },
        ToolDefinition {
            name: "progressive_hint",
            description: "Return a 3-tier progressive Go hint: tier 1 = 5x5 focus region with zero coordinate leakage; tier 2 = top 3 candidate intersections without exact winrates; tier 3 = best move, score lead, and PV.",
            input_schema: json!({
                "type": "object",
                "required": ["tier"],
                "properties": {
                    "game_id": { "type": "string" },
                    "tier": { "type": "integer", "enum": [1, 2, 3] },
                    "node_id": { "type": "integer", "description": "Optional node index (default: current node)." }
                }
            }),
        },
        ToolDefinition {
            name: "dojo_extract_mistake",
            description: "Extract a mistake move from the active game into a standalone Tsumego/Tesuji Dojo problem (framed via tsumego_frame_nodes) and save it to the Dojo library.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "game_id": { "type": "string" },
                    "node_id": { "type": "integer", "description": "Optional node index (default: current node)." },
                    "ko": { "type": "boolean", "description": "Frame for ko fights (default: false)." },
                    "margin": { "type": "integer", "description": "Wall margin around problem stones (default: 4)." },
                    "title": { "type": "string", "description": "Optional custom problem title." }
                }
            }),
        },
        ToolDefinition {
            name: "dojo_next_problem",
            description: "Optionally record an SM-2 review rating for the previous problem, then return the next due Dojo problem and total due count.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "rate_problem_id": { "type": "string", "description": "Optional problem id to rate before fetching the next problem." },
                    "rating": { "type": "string", "enum": ["again", "hard", "good", "easy"], "description": "SM-2 rating for rate_problem_id." }
                }
            }),
        },
    ]
}

pub(crate) fn joseki_lookup_payload(session: &McpGameSession, game_id: Option<&str>, window: u8) -> Result<Value, McpError> {
    let game = session.game(game_id)?;
    let matches = session.joseki.lookup_corners(&game.board, window);
    let items: Vec<Value> = matches
        .iter()
        .map(|m| {
            let branches: Vec<Value> = m
                .branches
                .iter()
                .map(|b| {
                    let gtp = b
                        .board_coord
                        .map(|c| kata_core::Move::play(b.color, c.x, c.y).to_gtp());
                    json!({
                        "coord": gtp,
                        "color": b.color.as_str(),
                        "category": b.category.as_str(),
                        "category_zh": b.category.label_zh(),
                        "label": b.label,
                        "comment": b.comment,
                        "cached_score_lead": b.cached_score_lead,
                    })
                })
                .collect();
            json!({
                "quadrant": m.quadrant.label_zh(),
                "family": m.family,
                "comment": m.comment,
                "next_player": m.next_player.as_str(),
                "branches": branches,
            })
        })
        .collect();
    Ok(json!({
        "pack_count": session.joseki.packs.len(),
        "matches": items,
    }))
}

pub fn joseki_lookup(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let window = args
        .get("window")
        .and_then(Value::as_u64)
        .unwrap_or(u64::from(session.config.joseki.corner_window_size))
        .clamp(5, 13) as u8;
    let payload = joseki_lookup_payload(session, opt_str(args, "game_id"), window)?;
    let count = payload["matches"].as_array().map_or(0, Vec::len);
    Ok(tool_result_json(
        &format!("Matched {count} corner joseki position(s)."),
        &payload,
    ))
}

pub fn progressive_hint(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let level = args
        .get("tier")
        .and_then(Value::as_u64)
        .ok_or_else(|| McpError::InvalidParams("missing required integer 'tier' (1..=3)".into()))?
        as u8;
    let tier = HintTier::from_level(level)
        .ok_or_else(|| McpError::InvalidParams("tier must be 1, 2, or 3".into()))?;
    let game = session.game(opt_str(args, "game_id"))?;
    let node_id = match args.get("node_id") {
        None | Some(Value::Null) => game.current,
        Some(v) => {
            let idx = v
                .as_u64()
                .ok_or_else(|| McpError::InvalidParams("node_id must be an integer".into()))?
                as usize;
            if idx >= game.tree.nodes.len() {
                return Err(McpError::InvalidParams(format!("invalid node_id {idx}")));
            }
            kata_core::NodeId(idx)
        }
    };
    let hint = compute_progressive_hint(game, node_id, tier)
        .map_err(|e| McpError::InvalidParams(e.to_string()))?;
    let payload = match hint {
        ProgressiveHint::Direction {
            focus_box: _,
            area_label_zh,
            direction_zh,
        } => json!({
            "tier": 1,
            "area_label_zh": area_label_zh,
            "direction_zh": direction_zh,
        }),
        ProgressiveHint::Candidates { options } => json!({
            "tier": 2,
            "options": options,
        }),
        ProgressiveHint::Reveal {
            best_coord,
            best_gtp,
            pv,
            score_lead,
            summary_zh,
        } => json!({
            "tier": 3,
            "best_coord": best_coord,
            "best_gtp": best_gtp,
            "pv": pv,
            "score_lead": score_lead,
            "summary_zh": summary_zh,
        }),
    };
    Ok(tool_result_json(
        &format!("Progressive hint tier {level} ready."),
        &payload,
    ))
}

pub fn dojo_extract_mistake(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let gid = opt_str(args, "game_id");
    let ko = args.get("ko").and_then(Value::as_bool).unwrap_or(false);
    let margin = args.get("margin").and_then(Value::as_i64).unwrap_or(4) as i32;
    let title = opt_str(args, "title").map(str::to_string);
    let problem = {
        let game = session.game(gid)?;
        let node_id = match args.get("node_id") {
            None | Some(Value::Null) => game.current,
            Some(v) => {
                let idx = v
                    .as_u64()
                    .ok_or_else(|| McpError::InvalidParams("node_id must be an integer".into()))?
                    as usize;
                kata_core::NodeId(idx)
            }
        };
        extract_mistake_problem(game, node_id, ko, margin, title)?
    };
    session.dojo.save(&problem)?;
    let summary = format!("Extracted dojo problem '{}' ({}).", problem.title, problem.id);
    Ok(tool_result_json(
        &summary,
        &json!({
            "id": problem.id,
            "title": problem.title,
            "topic": problem.topic,
            "setup_count": problem.setup_stones.len(),
            "roi": problem.roi,
        }),
    ))
}

pub(crate) fn dojo_queue_payload(session: &McpGameSession) -> Result<Value, McpError> {
    let now_ms = now_unix_ms();
    let due = session.dojo.due_problems(now_ms)?;
    let next = due.first().map(|p| {
        json!({
            "id": p.id,
            "title": p.title,
            "topic": p.topic,
            "rank_label": p.rank_label,
            "first_player": p.first_player.as_str(),
            "setup_count": p.setup_stones.len(),
            "roi": p.roi,
            "srs": p.srs,
        })
    });
    Ok(json!({
        "due_count": due.len(),
        "next_problem": next,
    }))
}

pub fn dojo_next_problem(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let now_ms = now_unix_ms();
    if let Some(pid) = opt_str(args, "rate_problem_id") {
        let rating_str = opt_str(args, "rating")
            .ok_or_else(|| McpError::InvalidParams("rating is required with rate_problem_id".into()))?;
        let rating = match rating_str {
            "again" => ReviewRating::Again,
            "hard" => ReviewRating::Hard,
            "good" => ReviewRating::Good,
            "easy" => ReviewRating::Easy,
            other => {
                return Err(McpError::InvalidParams(format!(
                    "invalid rating '{other}' (expected again|hard|good|easy)"
                )));
            }
        };
        let mut prob = session.dojo.load(pid)?;
        prob.srs.review(rating, now_ms);
        session.dojo.save(&prob)?;
    }
    let _ = session.dojo.ensure_builtin_starters()?;
    let payload = dojo_queue_payload(session)?;
    let due_count = payload["due_count"].as_u64().unwrap_or(0);
    Ok(tool_result_json(
        &format!("{due_count} dojo problem(s) due."),
        &payload,
    ))
}
