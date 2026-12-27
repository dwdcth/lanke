//! Live MCP resources (`resources/list` and `resources/read`).

use kata_core::{SgfSaveOptions, serialize_sgf};
use serde_json::Value;

use crate::error::McpError;
use crate::protocol::ResourceDefinition;
use crate::session::{McpGameSession, format_rank_opt, render_board_text};

pub fn list_resources() -> Vec<ResourceDefinition> {
    vec![
        ResourceDefinition {
            uri: "kata://game/board",
            name: "Active Go Board (ASCII)",
            description: "Human- and LLM-readable ASCII diagram of the active Go board with coordinates, captures, and evaluation.",
            mime_type: "text/plain",
        },
        ResourceDefinition {
            uri: "kata://game/status",
            name: "Active Game State (JSON)",
            description: "Structured JSON snapshot of the active Go game: stones, captures, komi, ruleset, variations, and latest analysis.",
            mime_type: "application/json",
        },
        ResourceDefinition {
            uri: "kata://game/sgf",
            name: "Active Game SGF",
            description: "Current game tree serialized in SGF FF[4] format.",
            mime_type: "application/x-go-sgf",
        },
        ResourceDefinition {
            uri: "kata://ai/strategies",
            name: "KaTrain AI Strategies Catalog",
            description: "All 17 registered KaTrain AI strategies with estimated ranks and parameter schemas.",
            mime_type: "application/json",
        },
    ]
}

pub fn read_resource(session: &McpGameSession, uri: &str) -> Result<Value, McpError> {
    match uri {
        "kata://game/board" => {
            let game = session.game(None)?;
            let text = render_board_text(game);
            Ok(serde_json::json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "text/plain",
                    "text": text,
                }]
            }))
        }
        "kata://game/status" => {
            let status = session.board_json(None)?;
            Ok(serde_json::json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": serde_json::to_string_pretty(&status)?,
                }]
            }))
        }
        "kata://game/sgf" => {
            let game = session.game(None)?;
            let sgf = serialize_sgf(&game.tree, &SgfSaveOptions::default());
            Ok(serde_json::json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/x-go-sgf",
                    "text": sgf,
                }]
            }))
        }
        "kata://ai/strategies" => {
            let list: Vec<Value> = session
                .ai_registry
                .list_metadata()
                .into_iter()
                .map(|m| {
                    let defaults = session.config.ai.settings_for(m.key);
                    let rank = session.ai_registry.estimate_rank(m.key, &defaults);
                    serde_json::json!({
                        "key": m.key,
                        "category": format!("{:?}", m.category),
                        "needs_extra_query": m.needs_extra_query,
                        "uses_human_model": m.uses_human_model,
                        "estimated_rank": format_rank_opt(rank),
                    })
                })
                .collect();
            Ok(serde_json::json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": serde_json::to_string_pretty(&list)?,
                }]
            }))
        }
        _ => Err(McpError::InvalidParams(format!(
            "unknown resource uri: {uri}"
        ))),
    }
}
