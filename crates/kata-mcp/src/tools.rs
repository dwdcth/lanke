//! MCP Tool definitions (14 Go-playing & analysis tools + coach/records
//! extensions) and dispatcher.

use kata_ai::{ParamKind, depth_filter_from_fractions, generate_game_report};
use kata_core::{
    BoardSize, Color, Game, GameTree, Move, NodeId, RegionOfInterest, Ruleset, SgfSaveOptions,
    serialize_sgf, tsumego_frame_nodes,
};
use kata_engine::QueryOptions;
use serde_json::{Value, json};

use crate::error::McpError;
use crate::protocol::{ToolDefinition, tool_result_error, tool_result_json};
use crate::session::{CreateGameSpec, McpGameSession, format_rank_opt, render_board_text};
use crate::{tools_coach, tools_learn, tools_rating, tools_records};

pub fn list_tools() -> Vec<ToolDefinition> {
    let mut tools = vec![
        ToolDefinition {
            name: "new_game",
            description: "Start a new Go/Baduk game (9x9, 13x13, 19x19, or custom rectangular size) with optional handicap, komi, ruleset, and AI player assignments.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "game_id": { "type": "string", "description": "Optional game slot identifier (default: 'default')." },
                    "board_size": { "description": "Integer size (e.g. 19, 13, 9) or 'W:H' string (e.g. '9:13'). Default: 19." },
                    "komi": { "type": "number", "description": "Komi points for White (default: 7.5; 0.5 for handicap >= 2 unless set explicitly)." },
                    "handicap": { "type": "integer", "minimum": 0, "maximum": 9, "description": "Number of Black handicap stones (default: 0)." },
                    "ruleset": { "type": "string", "description": "Ruleset: chinese (default), japanese, korean, aga, tromp-taylor, new zealand, stone_scoring." },
                    "black_ai": { "type": "string", "description": "Optional LanKe AI strategy key for Black (e.g. 'ai:default', 'ai:p:rank')." },
                    "white_ai": { "type": "string", "description": "Optional LanKe AI strategy key for White." }
                }
            }),
        },
        ToolDefinition {
            name: "get_board",
            description: "Return an ASCII Go board diagram and full structured JSON state (stones, prisoners, next player, last move, variations, and latest KataGo evaluation).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "game_id": { "type": "string", "description": "Optional game slot identifier (default: active game)." }
                }
            }),
        },
        ToolDefinition {
            name: "play_move",
            description: "Play a Go move using GTP coordinates (e.g. 'D4', 'Q16', or 'pass') with full Go rule enforcement (captures, ko, suicide). Optionally auto-replies if opponent is configured as AI.",
            input_schema: json!({
                "type": "object",
                "required": ["move"],
                "properties": {
                    "game_id": { "type": "string" },
                    "move": { "type": "string", "description": "GTP coordinate such as 'D4', 'Q16', or 'pass'." },
                    "color": { "type": "string", "enum": ["B", "W"], "description": "Optional explicit color override (default: next_player)." },
                    "ignore_ko": { "type": "boolean", "description": "Allow ko recapture (default: false)." },
                    "auto_reply_ai": { "type": "boolean", "description": "If true and the next player is configured as AI with an engine attached, automatically play the AI response." }
                }
            }),
        },
        ToolDefinition {
            name: "ai_move",
            description: "Ask any of the 17 LanKe AI strategies (e.g. 'ai:default', 'ai:p:rank', 'ai:human', 'ai:pro', 'ai:simple', 'ai:scoreloss', 'ai:jigo') to choose and optionally play a move.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "game_id": { "type": "string" },
                    "strategy": { "type": "string", "description": "Strategy key (default: current player's configured AI or 'ai:default')." },
                    "settings": { "type": "object", "description": "Optional parameter overrides for the strategy (e.g. {\"kyu_rank\": 5})." },
                    "visits": { "type": "integer", "minimum": 1, "description": "Optional KataGo visits override." },
                    "play": { "type": "boolean", "description": "Whether to commit the chosen move onto the board (default: true)." }
                }
            }),
        },
        ToolDefinition {
            name: "analyze_position",
            description: "Run KataGo analysis on the current board position, returning Black winrate, score lead, visits, top candidate moves with PVs, and optional ownership/policy summaries.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "game_id": { "type": "string" },
                    "visits": { "type": "integer", "minimum": 1, "description": "KataGo search visits (default: config max_visits)." },
                    "find_alternatives": { "type": "boolean", "description": "Avoid already-analyzed candidate moves to search fresh alternatives." },
                    "include_ownership": { "type": "boolean", "description": "Include per-intersection ownership array (default: false in summary output)." },
                    "include_policy": { "type": "boolean", "description": "Include top policy moves list (default: true)." },
                    "max_candidates": { "type": "integer", "minimum": 1, "maximum": 30, "description": "Max candidate moves returned (default: 8)." },
                    "region_of_interest": {
                        "type": "object",
                        "description": "Optional bounding box [x_min, x_max, y_min, y_max] (0-indexed from A1).",
                        "properties": {
                            "x_min": { "type": "integer" },
                            "x_max": { "type": "integer" },
                            "y_min": { "type": "integer" },
                            "y_max": { "type": "integer" }
                        },
                        "required": ["x_min", "x_max", "y_min", "y_max"]
                    }
                }
            }),
        },
        ToolDefinition {
            name: "undo",
            description: "Undo N moves along the current branch (default: 1).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "game_id": { "type": "string" },
                    "steps": { "type": "integer", "minimum": 1, "description": "Number of moves to undo (default: 1)." }
                }
            }),
        },
        ToolDefinition {
            name: "redo",
            description: "Redo N moves along the primary ordered variation (default: 1).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "game_id": { "type": "string" },
                    "steps": { "type": "integer", "minimum": 1, "description": "Number of moves to redo (default: 1)." }
                }
            }),
        },
        ToolDefinition {
            name: "resign",
            description: "Resign the game for the current (or specified) player.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "game_id": { "type": "string" },
                    "player": { "type": "string", "enum": ["B", "W"], "description": "Player resigning (default: next_player)." }
                }
            }),
        },
        ToolDefinition {
            name: "navigate",
            description: "Navigate the game tree: jump to 'root', 'end', a specific mainline 'move' number, an explicit 'node_id', or switch sibling variations.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "game_id": { "type": "string" },
                    "target": { "type": "string", "enum": ["root", "end"], "description": "Jump to start or end of current mainline." },
                    "move": { "type": "integer", "minimum": 0, "description": "Jump to mainline depth N." },
                    "node_id": { "type": "integer", "minimum": 0, "description": "Jump directly to arena NodeId." },
                    "branch_delta": { "type": "integer", "description": "Switch to sibling branch offset (e.g. +1 or -1)." }
                }
            }),
        },
        ToolDefinition {
            name: "load_sgf",
            description: "Load a Go game from raw SGF text or a local .sgf file path (automatically decoding embedded KT analysis chunks).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "game_id": { "type": "string" },
                    "sgf": { "type": "string", "description": "Raw SGF content." },
                    "path": { "type": "string", "description": "Path to a local .sgf file." },
                    "rewind": { "type": "boolean", "description": "Stay at root (true) or advance to end of mainline (false, default: false)." }
                }
            }),
        },
        ToolDefinition {
            name: "export_sgf",
            description: "Serialize the game tree to SGF FF[4] (optionally including embedded KT analysis and MA/SQ top-move marks, and optionally writing to disk).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "game_id": { "type": "string" },
                    "save_analysis": { "type": "boolean", "description": "Embed KT analysis payloads (default: false)." },
                    "save_marks": { "type": "boolean", "description": "Embed MA/SQ candidate marks (default: false)." },
                    "output_path": { "type": "string", "description": "Optional file path to save the exported SGF." }
                }
            }),
        },
        ToolDefinition {
            name: "game_report",
            description: "Generate LanKe's post-game report: Black & White accuracy %, mean/weighted/max point loss, AI Top1/Top5 match rate, complexity, estimated rank, and mistake buckets.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "game_id": { "type": "string" },
                    "phase": { "type": "string", "enum": ["all", "opening", "midgame", "endgame"], "description": "Game phase filter (default: 'all')." }
                }
            }),
        },
        ToolDefinition {
            name: "list_ai_strategies",
            description: "List all 17 LanKe AI strategies registered in AiRegistry along with category, estimated rank, and parameter schemas.",
            input_schema: json!({
                "type": "object",
                "properties": {}
            }),
        },
        ToolDefinition {
            name: "tsumego_frame",
            description: "Generate a KataGo tsumego life-and-death frame surrounding the current position (returns frame placements, komi, and analysis_region; optionally applies as a new framed position).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "game_id": { "type": "string" },
                    "ko": { "type": "boolean", "description": "Include ko threats in the frame (default: false)." },
                    "margin": { "type": "integer", "minimum": 0, "maximum": 10, "description": "Empty margin around problem stones (default: 2)." },
                    "apply": { "type": "boolean", "description": "If true, replace current game with the framed position and set ROI (default: false)." }
                }
            }),
        },
    ];
    // Wave A additions: offline coaching + record library (append-only so the
    // original 14 names, schemas and ordering stay byte-for-byte identical).
    tools.extend(tools_coach::tool_definitions());
    tools.extend(tools_records::tool_definitions());
    tools.extend(tools_learn::tool_definitions());
    tools.extend(tools_rating::rating_tool_definitions());
    tools
}

pub fn call_tool(
    session: &mut McpGameSession,
    name: &str,
    args: &Value,
) -> Result<Value, McpError> {
    let outcome = match name {
        "new_game" => tool_new_game(session, args),
        "get_board" => tool_get_board(session, args),
        "play_move" => tool_play_move(session, args),
        "ai_move" => tool_ai_move(session, args),
        "analyze_position" => tool_analyze_position(session, args),
        "undo" => tool_undo(session, args),
        "redo" => tool_redo(session, args),
        "resign" => tool_resign(session, args),
        "navigate" => tool_navigate(session, args),
        "load_sgf" => tool_load_sgf(session, args),
        "export_sgf" => tool_export_sgf(session, args),
        "game_report" => tool_game_report(session, args),
        "list_ai_strategies" => tool_list_ai_strategies(session),
        "tsumego_frame" => tool_tsumego_frame(session, args),
        "explain_move" => tools_coach::explain_move(session, args),
        "explain_candidates" => tools_coach::explain_candidates(session, args),
        "game_annotations" => tools_coach::game_annotations(session, args),
        "edit_comment" => tools_coach::edit_comment(session, args),
        "diagnose_engine" => tools_coach::diagnose_engine(session, args),
        "branch_action" => tools_coach::branch_action(session, args),
        "records_list" => tools_records::records_list(session, args),
        "records_open" => tools_records::records_open(session, args),
        "records_save" => tools_records::records_save(session, args),
        "joseki_lookup" => tools_learn::joseki_lookup(session, args),
        "progressive_hint" => tools_learn::progressive_hint(session, args),
        "dojo_extract_mistake" => tools_learn::dojo_extract_mistake(session, args),
        "dojo_next_problem" => tools_learn::dojo_next_problem(session, args),
        "dojo_load_problem" => tools_learn::dojo_load_problem(session, args),
        "dojo_submit_move" => tools_learn::dojo_submit_move(session, args),
        "player_skill_radar" => tools_rating::player_skill_radar(session, args),
        #[cfg(feature = "ogs")]
        "ogs_fetch_game" => tools_rating::ogs_fetch_game(session, args),
        other => {
            return Err(McpError::InvalidParams(format!("unknown tool: {other}")));
        }
    };
    match outcome {
        Ok(val) => Ok(val),
        Err(err) => Ok(tool_result_error(&err.to_string())),
    }
}

pub(crate) fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn parse_board_size_arg(args: &Value) -> Result<BoardSize, McpError> {
    match args.get("board_size") {
        None | Some(Value::Null) => Ok(BoardSize::square(19)),
        Some(Value::Number(n)) => {
            let sz = n
                .as_u64()
                .ok_or_else(|| McpError::InvalidParams("board_size must be positive int".into()))?;
            if !(2..=25).contains(&sz) {
                return Err(McpError::InvalidParams(
                    "board_size must be between 2 and 25".into(),
                ));
            }
            Ok(BoardSize::square(sz as u8))
        }
        Some(Value::String(s)) => {
            let bs = BoardSize::parse_sgf(s)?;
            if !(2..=25).contains(&bs.x) || !(2..=25).contains(&bs.y) {
                return Err(McpError::InvalidParams(
                    "board_size dimensions must be between 2 and 25".into(),
                ));
            }
            Ok(bs)
        }
        _ => Err(McpError::InvalidParams(
            "board_size must be integer or 'W:H' string".into(),
        )),
    }
}

fn tool_new_game(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let size = parse_board_size_arg(args)?;
    let handicap = args.get("handicap").and_then(Value::as_u64).unwrap_or(0) as u8;
    if handicap > 9 {
        return Err(McpError::InvalidParams("handicap must be 0..=9".into()));
    }
    // product default: chinese rules, 7.5 komi; handicap games default to 0.5
    // unless komi was passed explicitly
    let komi = args
        .get("komi")
        .and_then(Value::as_f64)
        .unwrap_or(if handicap >= 2 { 0.5 } else { 7.5 });
    let ruleset = opt_str(args, "ruleset")
        .map(Ruleset::parse)
        .unwrap_or_default();
    let gid = session.create_game(CreateGameSpec {
        game_id: opt_str(args, "game_id").map(ToOwned::to_owned),
        size,
        komi,
        handicap,
        ruleset,
        black_ai: opt_str(args, "black_ai").map(ToOwned::to_owned),
        white_ai: opt_str(args, "white_ai").map(ToOwned::to_owned),
    })?;
    let board_text = render_board_text(session.game(Some(&gid))?);
    let payload = session.board_json(Some(&gid))?;
    Ok(tool_result_json(&board_text, &payload))
}

fn tool_get_board(session: &McpGameSession, args: &Value) -> Result<Value, McpError> {
    let gid = opt_str(args, "game_id");
    let board_text = render_board_text(session.game(gid)?);
    let payload = session.board_json(gid)?;
    Ok(tool_result_json(&board_text, &payload))
}

fn tool_play_move(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let gid = session
        .resolve_game_id(opt_str(args, "game_id"))
        .to_string();
    let mv_str = opt_str(args, "move")
        .ok_or_else(|| McpError::InvalidParams("missing required field `move`".into()))?;
    let ignore_ko = args
        .get("ignore_ko")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let auto_reply_ai = args
        .get("auto_reply_ai")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let (played, captures_this_move, next_ai_strat) = {
        let game = session.game_mut(Some(&gid))?;
        let color = match opt_str(args, "color") {
            Some(c) => Color::from_str_code(c)
                .ok_or_else(|| McpError::InvalidParams(format!("invalid color `{c}`")))?,
            None => game.next_player(),
        };
        let mv = Move::from_gtp(mv_str, color)?;
        let before_cap = game.board.prisoners_black + game.board.prisoners_white;
        game.play(mv, ignore_ko)?;
        let after_cap = game.board.prisoners_black + game.board.prisoners_white;
        let next = game.next_player();
        let next_ai =
            if auto_reply_ai && game.end_result().is_none() && game.player_info(next).is_ai() {
                Some(game.player_info(next).strategy_key().to_string())
            } else {
                None
            };
        (mv, after_cap.saturating_sub(before_cap), next_ai)
    };
    session.sync_active_sgf()?;

    let mut ai_reply: Option<Value> = None;
    if let Some(strat) = next_ai_strat
        && session.has_engine()
    {
        let (reply_mv, thoughts, est_rank) =
            session.choose_ai_move(Some(&gid), &strat, None, None, true)?;
        ai_reply = Some(json!({
            "player": reply_mv.player.as_str(),
            "move": reply_mv.to_gtp(),
            "strategy": strat,
            "estimated_rank": format_rank_opt(est_rank),
            "thoughts": thoughts,
        }));
    }

    let board_text = render_board_text(session.game(Some(&gid))?);
    let mut payload = session.board_json(Some(&gid))?;
    if let Value::Object(map) = &mut payload {
        map.insert(
            "played".to_string(),
            json!({
                "player": played.player.as_str(),
                "move": played.to_gtp(),
                "captures": captures_this_move,
            }),
        );
        if let Some(reply) = ai_reply {
            map.insert("ai_reply".to_string(), reply);
        }
    }
    Ok(tool_result_json(&board_text, &payload))
}

fn tool_ai_move(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let gid = session
        .resolve_game_id(opt_str(args, "game_id"))
        .to_string();
    let strategy = match opt_str(args, "strategy") {
        Some(s) if !s.trim().is_empty() => s.trim().to_string(),
        _ => {
            let game = session.game(Some(&gid))?;
            let next = game.next_player();
            game.player_info(next).strategy_key().to_string()
        }
    };
    let settings = args.get("settings").cloned();
    let visits = args.get("visits").and_then(Value::as_u64).map(|v| v as u32);
    let play = args.get("play").and_then(Value::as_bool).unwrap_or(true);

    let (mv, thoughts, est_rank) =
        session.choose_ai_move(Some(&gid), &strategy, settings, visits, play)?;
    let board_text = render_board_text(session.game(Some(&gid))?);
    let mut payload = session.board_json(Some(&gid))?;
    if let Value::Object(map) = &mut payload {
        map.insert(
            "ai_decision".to_string(),
            json!({
                "player": mv.player.as_str(),
                "move": mv.to_gtp(),
                "played": play,
                "strategy": strategy,
                "estimated_rank": format_rank_opt(est_rank),
                "thoughts": thoughts,
            }),
        );
    }
    Ok(tool_result_json(&board_text, &payload))
}

fn tool_analyze_position(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let gid = session
        .resolve_game_id(opt_str(args, "game_id"))
        .to_string();
    let (node_id, board_size) = {
        let g = session.game(Some(&gid))?;
        (g.current, g.tree.board_size)
    };
    let mut opts = QueryOptions::standard();
    opts.visits = args.get("visits").and_then(Value::as_u64).map(|v| v as u32);
    opts.find_alternatives = args
        .get("find_alternatives")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let include_ownership = args
        .get("include_ownership")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let include_policy = args
        .get("include_policy")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    opts.ownership = Some(include_ownership);
    opts.include_policy = include_policy;
    opts.report_every = None;

    if let Some(roi_obj) = args.get("region_of_interest") {
        let x_min = roi_obj
            .get("x_min")
            .and_then(Value::as_u64)
            .ok_or_else(|| McpError::InvalidParams("region_of_interest.x_min required".into()))?
            as u8;
        let x_max = roi_obj
            .get("x_max")
            .and_then(Value::as_u64)
            .ok_or_else(|| McpError::InvalidParams("region_of_interest.x_max required".into()))?
            as u8;
        let y_min = roi_obj
            .get("y_min")
            .and_then(Value::as_u64)
            .ok_or_else(|| McpError::InvalidParams("region_of_interest.y_min required".into()))?
            as u8;
        let y_max = roi_obj
            .get("y_max")
            .and_then(Value::as_u64)
            .ok_or_else(|| McpError::InvalidParams("region_of_interest.y_max required".into()))?
            as u8;
        opts.region_of_interest =
            RegionOfInterest::normalized(x_min, x_max, y_min, y_max, board_size);
    }

    let _resp = session.run_analysis_blocking(Some(&gid), node_id, opts, true, None)?;
    session.sync_active_sgf()?;

    let max_candidates = args
        .get("max_candidates")
        .and_then(Value::as_u64)
        .unwrap_or(8)
        .clamp(1, 30) as usize;
    let game = session.game(Some(&gid))?;
    let node = game.tree.node(node_id);
    let cands: Vec<Value> = game
        .tree
        .candidate_moves(node_id)
        .into_iter()
        .take(max_candidates)
        .map(|c| {
            json!({
                "move": c.info.move_gtp,
                "order": c.info.order,
                "visits": c.info.visits,
                "winrate_black": c.info.winrate,
                "score_lead_black": c.info.score_lead,
                "points_lost": c.points_lost,
                "prior": c.info.prior,
                "pv": c.info.pv,
            })
        })
        .collect();
    let top_policy: Vec<Value> = if include_policy {
        game.tree
            .policy_ranking(node_id)
            .unwrap_or_default()
            .into_iter()
            .take(10)
            .map(|(p, m)| json!({ "move": m.to_gtp(), "policy": p }))
            .collect()
    } else {
        Vec::new()
    };

    let mut payload = json!({
        "game_id": gid,
        "node_id": node_id.0,
        "next_player": game.next_player().as_str(),
        "visits": node.analysis.root_visits(),
        "winrate_black": node.analysis.winrate(),
        "score_lead_black": node.analysis.score(),
        "candidates": cands,
        "top_policy": top_policy,
    });
    if include_ownership
        && let Value::Object(map) = &mut payload
        && let Some(own) = &node.analysis.ownership
    {
        map.insert("ownership".to_string(), json!(own));
    }
    let summary = render_board_text(game);
    Ok(tool_result_json(&summary, &payload))
}

fn tool_undo(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let gid = session
        .resolve_game_id(opt_str(args, "game_id"))
        .to_string();
    let steps = args
        .get("steps")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1) as usize;
    session.game_mut(Some(&gid))?.undo(steps);
    session.sync_active_sgf()?;
    let board_text = render_board_text(session.game(Some(&gid))?);
    let payload = session.board_json(Some(&gid))?;
    Ok(tool_result_json(&board_text, &payload))
}

fn tool_redo(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let gid = session
        .resolve_game_id(opt_str(args, "game_id"))
        .to_string();
    let steps = args
        .get("steps")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1) as usize;
    session.game_mut(Some(&gid))?.redo(steps);
    session.sync_active_sgf()?;
    let board_text = render_board_text(session.game(Some(&gid))?);
    let payload = session.board_json(Some(&gid))?;
    Ok(tool_result_json(&board_text, &payload))
}

fn tool_resign(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let gid = session
        .resolve_game_id(opt_str(args, "game_id"))
        .to_string();
    let game = session.game_mut(Some(&gid))?;
    let player = match opt_str(args, "player") {
        Some(p) => Color::from_str_code(p)
            .ok_or_else(|| McpError::InvalidParams(format!("invalid player `{p}`")))?,
        None => game.next_player(),
    };
    game.resign(player);
    session.sync_active_sgf()?;
    let board_text = render_board_text(session.game(Some(&gid))?);
    let payload = session.board_json(Some(&gid))?;
    Ok(tool_result_json(&board_text, &payload))
}

fn tool_navigate(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let gid = session
        .resolve_game_id(opt_str(args, "game_id"))
        .to_string();
    {
        let game = session.game_mut(Some(&gid))?;
        if let Some(nid) = args.get("node_id").and_then(Value::as_u64) {
            let idx = nid as usize;
            if idx >= game.tree.nodes.len() {
                return Err(McpError::InvalidParams(format!("invalid node_id {idx}")));
            }
            game.set_current_node(NodeId(idx))?;
        } else if let Some(target) = opt_str(args, "target") {
            match target {
                "root" => game.set_current_node(game.tree.root)?,
                "end" => {
                    let mut cur = game.current;
                    while let Some(&c) = game.tree.ordered_children(cur).first() {
                        cur = c;
                    }
                    game.set_current_node(cur)?;
                }
                other => {
                    return Err(McpError::InvalidParams(format!("unknown target `{other}`")));
                }
            }
        } else if let Some(move_num) = args.get("move").and_then(Value::as_u64) {
            let mut cur = game.tree.root;
            for _ in 0..move_num {
                let Some(&c) = game.tree.ordered_children(cur).first() else {
                    break;
                };
                cur = c;
            }
            game.set_current_node(cur)?;
        } else if let Some(delta) = args.get("branch_delta").and_then(Value::as_i64) {
            if let Some(parent) = game.tree.node(game.current).parent {
                let siblings = game.tree.ordered_children(parent);
                if let Some(pos) = siblings.iter().position(|&c| c == game.current) {
                    let len = siblings.len() as isize;
                    let next_idx = (pos as isize + delta as isize).rem_euclid(len) as usize;
                    game.set_current_node(siblings[next_idx])?;
                }
            }
        } else {
            return Err(McpError::InvalidParams(
                "provide one of `target`, `move`, `node_id`, or `branch_delta`".into(),
            ));
        }
    }
    session.sync_active_sgf()?;
    let board_text = render_board_text(session.game(Some(&gid))?);
    let payload = session.board_json(Some(&gid))?;
    Ok(tool_result_json(&board_text, &payload))
}

fn tool_load_sgf(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let sgf_text = match (opt_str(args, "sgf"), opt_str(args, "path")) {
        (Some(s), _) => s.to_string(),
        (None, Some(path)) => {
            let bytes = std::fs::read(path)?;
            kata_core::sgf::decode_sgf_bytes(&bytes)
        }
        (None, None) => {
            return Err(McpError::InvalidParams(
                "provide either `sgf` text or `path` to an .sgf file".into(),
            ));
        }
    };
    let rewind = args.get("rewind").and_then(Value::as_bool).unwrap_or(false);
    let gid = session.load_sgf_into(
        opt_str(args, "game_id").map(ToOwned::to_owned),
        &sgf_text,
        rewind,
    )?;
    let board_text = render_board_text(session.game(Some(&gid))?);
    let payload = session.board_json(Some(&gid))?;
    Ok(tool_result_json(&board_text, &payload))
}

fn tool_export_sgf(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let gid = session
        .resolve_game_id(opt_str(args, "game_id"))
        .to_string();
    let opts = SgfSaveOptions {
        save_analysis: args
            .get("save_analysis")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        save_marks: args
            .get("save_marks")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        eval_thresholds: session.config.trainer.eval_thresholds.clone(),
        ..SgfSaveOptions::default()
    };
    let output_path = opt_str(args, "output_path").map(std::path::PathBuf::from);
    let sgf = if let Some(path) = &output_path {
        let game = session.game_mut(Some(&gid))?;
        game.write_sgf(path, &opts)?;
        serialize_sgf(&game.tree, &opts)
    } else {
        let game = session.game(Some(&gid))?;
        serialize_sgf(&game.tree, &opts)
    };
    let payload = json!({
        "game_id": gid,
        "output_path": output_path.map(|p| p.to_string_lossy().into_owned()),
        "sgf": sgf,
    });
    Ok(tool_result_json(&sgf, &payload))
}

fn tool_game_report(session: &McpGameSession, args: &Value) -> Result<Value, McpError> {
    let gid = opt_str(args, "game_id");
    let game = session.game(gid)?;
    let size = game.tree.board_size;
    let phase = opt_str(args, "phase").unwrap_or("all");
    let depth_filter = match phase {
        "all" => None,
        "opening" => Some(depth_filter_from_fractions(size, 0.0, 0.14)),
        "midgame" => Some(depth_filter_from_fractions(size, 0.14, 0.40)),
        "endgame" => Some(depth_filter_from_fractions(size, 0.40, 10.0)),
        other => {
            return Err(McpError::InvalidParams(format!("unknown phase `{other}`")));
        }
    };
    let thresholds = &session.config.trainer.eval_thresholds;
    let rep = generate_game_report(game, thresholds, depth_filter);

    let fmt_player = |p: &kata_ai::PlayerReportStats| {
        let buckets: Vec<Value> = rep
            .thresholds
            .iter()
            .rev()
            .enumerate()
            .map(|(i, &th)| {
                json!({
                    "threshold": th,
                    "count": p.mistake_buckets.get(i).copied().unwrap_or(0),
                })
            })
            .collect();
        json!({
            "num_moves": p.num_moves,
            "accuracy": p.accuracy,
            "mean_point_loss": p.mean_point_loss,
            "aim_weighted_loss": p.aim_weighted_loss,
            "max_point_loss": p.max_point_loss,
            "estimated_rank": format_rank_opt(p.estimated_rank),
            "top_move_matches": p.top_move_matches,
            "ai_top3_matches": p.ai_top3_matches,
            "ai_top5_matches": p.ai_top5_matches,
            "hawk_eye_score": p.hawk_eye_score,
            "complexity": p.complexity,
            "mistake_buckets": buckets,
        })
    };
    let payload = json!({
        "phase": phase,
        "depth_filter": rep.depth_filter,
        "black": fmt_player(&rep.black),
        "white": fmt_player(&rep.white),
    });
    let summary = format!(
        "Game Report ({phase}): Black {} moves (acc {:?}, mean loss {:.2}) | White {} moves (acc {:?}, mean loss {:.2})",
        rep.black.num_moves,
        rep.black.accuracy.map(|a| format!("{a:.1}%")),
        rep.black.mean_point_loss,
        rep.white.num_moves,
        rep.white.accuracy.map(|a| format!("{a:.1}%")),
        rep.white.mean_point_loss,
    );
    Ok(tool_result_json(&summary, &payload))
}

fn tool_list_ai_strategies(session: &McpGameSession) -> Result<Value, McpError> {
    let strategies: Vec<Value> = session
        .ai_registry
        .list_metadata()
        .into_iter()
        .map(|m| {
            let defaults = session.config.ai.settings_for(m.key);
            let rank = session.ai_registry.estimate_rank(m.key, &defaults);
            let params: Vec<Value> = m
                .params
                .iter()
                .map(|p| {
                    let kind = match &p.kind {
                        ParamKind::Float { min, max, step } => {
                            json!({ "type": "float", "min": min, "max": max, "step": step })
                        }
                        ParamKind::Int { min, max, step } => {
                            json!({ "type": "int", "min": min, "max": max, "step": step })
                        }
                        ParamKind::Bool => json!({ "type": "bool" }),
                        ParamKind::Choice(choices) => {
                            json!({
                                "type": "choice",
                                "options": choices.iter().map(|(v, l)| json!({ "value": v, "label": l })).collect::<Vec<_>>()
                            })
                        }
                    };
                    json!({
                        "key": p.key,
                        "default": p.default,
                        "is_key_property": p.is_key_property,
                        "schema": kind,
                    })
                })
                .collect();
            json!({
                "key": m.key,
                "category": format!("{:?}", m.category),
                "needs_extra_query": m.needs_extra_query,
                "uses_human_model": m.uses_human_model,
                "estimated_rank": format_rank_opt(rank),
                "params": params,
            })
        })
        .collect();
    let summary = format!("{} LanKe AI strategies available.", strategies.len());
    Ok(tool_result_json(
        &summary,
        &json!({ "strategies": strategies }),
    ))
}

fn tool_tsumego_frame(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let gid = session
        .resolve_game_id(opt_str(args, "game_id"))
        .to_string();
    let ko = args.get("ko").and_then(Value::as_bool).unwrap_or(false);
    let margin = args.get("margin").and_then(Value::as_i64).unwrap_or(2) as i32;
    let apply = args.get("apply").and_then(Value::as_bool).unwrap_or(false);

    let frame = {
        let game = session.game(Some(&gid))?;
        tsumego_frame_nodes(game, ko, margin)?
    };
    if apply {
        let game = session.game_mut(Some(&gid))?;
        let mut framed_tree =
            GameTree::new(game.tree.board_size, frame.komi, game.tree.ruleset.clone());
        framed_tree.initial_player = frame.next_player;
        {
            let root = framed_tree.node_mut(framed_tree.root);
            root.placements = frame.placements.clone();
            root.set_property("PL", frame.next_player.as_str());
        }
        let mut framed_game = Game::from_tree(framed_tree, None)?;
        framed_game.region_of_interest = frame.analysis_region;
        session.games.insert(gid.clone(), framed_game);
        session.sync_active_sgf()?;
    }

    let payload = json!({
        "game_id": gid,
        "applied": apply,
        "next_player": frame.next_player.as_str(),
        "komi": frame.komi,
        "placement_count": frame.placements.len(),
        "analysis_region": frame.analysis_region,
    });
    let summary = format!(
        "Tsumego frame generated ({} stones, komi {:.1}, next {}, applied={apply}).",
        frame.placements.len(),
        frame.komi,
        frame.next_player.as_str()
    );
    Ok(tool_result_json(&summary, &payload))
}
