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
        ResourceDefinition {
            uri: "kata://game/coach_facts",
            name: "Active Node Coach Facts (JSON)",
            description: "Offline zero-hallucination facts + grade for the active game's current move (same payload core as the explain_move tool).",
            mime_type: "application/json",
        },
        ResourceDefinition {
            uri: "kata://game/comments",
            name: "Mainline Comments (JSON)",
            description: "Every commented move along the mainline of the active game: node_id, move_number, player, move, and the C comment text.",
            mime_type: "application/json",
        },
        ResourceDefinition {
            uri: "kata://records/index",
            name: "Record Library Index (JSON)",
            description: "Records in the local library (sgf/ngf/gib/zgf) with sidecar flags, sniffed players, and modification times.",
            mime_type: "application/json",
        },
        ResourceDefinition {
            uri: "kata://joseki/current",
            name: "Active Corner Joseki Matches (JSON)",
            description: "D4-normalized joseki dictionary matches for the active game's four corners.",
            mime_type: "application/json",
        },
        ResourceDefinition {
            uri: "kata://dojo/queue",
            name: "Dojo Review Queue (JSON)",
            description: "SM-2 due count and next problem from the local Tsumego/Tesuji Dojo library.",
            mime_type: "application/json",
        },
        ResourceDefinition {
            uri: "kata://profile/rating",
            name: "Player Rating & Skill Profile (JSON)",
            description: "Local Glicko-2 rating, RD, dual-track Go rank, campaign progress, badges, and recent skill radar history.",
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
        "kata://game/coach_facts" => {
            let game = session.game(None)?;
            let explained = crate::tools_coach::coach_explain(game, game.current)?;
            Ok(serde_json::json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": serde_json::to_string_pretty(&explained.payload)?,
                }]
            }))
        }
        "kata://game/comments" => {
            let game = session.game(None)?;
            // 沿主线（root 沿原始 children[0]，与 annotate/report 同口径）收集
            // 带注释的手；comment 取 C 属性（edit_comment 写入），解析进来的
            // 棋谱 C 落在 node.note，同样算数。
            let mut items: Vec<Value> = Vec::new();
            let mut cur = game.tree.root;
            while let Some(&first) = game.tree.node(cur).children.first() {
                cur = first;
                let node = game.tree.node(cur);
                let Some(mv) = node.primary_move() else {
                    continue;
                };
                let comment = node
                    .properties
                    .get("C")
                    .and_then(|v| v.first())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        let note = node.note.trim();
                        (!note.is_empty()).then(|| note.to_string())
                    });
                if let Some(comment) = comment {
                    items.push(serde_json::json!({
                        "node_id": cur.0,
                        "move_number": node.depth,
                        "player": mv.player.as_str(),
                        "move": mv.to_gtp(),
                        "comment": comment,
                    }));
                }
            }
            let body = serde_json::json!({ "comments": items });
            Ok(serde_json::json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": serde_json::to_string_pretty(&body)?,
                }]
            }))
        }
        "kata://records/index" => {
            let entries = session.records.list()?;
            let records: Vec<Value> = entries
                .iter()
                .map(crate::tools_records::record_entry_json)
                .collect();
            let body = serde_json::json!({ "records": records });
            Ok(serde_json::json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": serde_json::to_string_pretty(&body)?,
                }]
            }))
        }
        "kata://joseki/current" => {
            let window = session.config.joseki.corner_window_size;
            let body = crate::tools_learn::joseki_lookup_payload(session, None, window)?;
            Ok(serde_json::json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": serde_json::to_string_pretty(&body)?,
                }]
            }))
        }
        "kata://dojo/queue" => {
            let body = crate::tools_learn::dojo_queue_payload(session)?;
            Ok(serde_json::json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": serde_json::to_string_pretty(&body)?,
                }]
            }))
        }
        "kata://profile/rating" => {
            let body = crate::tools_rating::rating_resource_payload(session);
            Ok(serde_json::json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": serde_json::to_string_pretty(&body)?,
                }]
            }))
        }
        _ => Err(McpError::InvalidParams(format!(
            "unknown resource uri: {uri}"
        ))),
    }
}
