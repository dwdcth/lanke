//! Phase B MCP learning tools: joseki lookup, 3-tier progressive hints, and
//! Dojo mistake extraction / SM-2 review queue.

use std::time::{SystemTime, UNIX_EPOCH};

use kata_ai::{
    DojoVerdict, HintTier, ProgressiveHint, compute_progressive_hint, judge_from_analysis_step,
    judge_from_solution_tree,
};
use kata_core::{
    Color, Game, Move, NodeId, RegionOfInterest, ReviewRating, Ruleset, extract_mistake_problem,
    parse_sgf,
};
use kata_engine::QueryOptions;
use serde_json::{Value, json};

use crate::error::McpError;
use crate::protocol::{ToolDefinition, tool_result_json};
use crate::session::{ActiveDojoSession, McpGameSession, render_board_text};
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
        ToolDefinition {
            name: "dojo_load_problem",
            description: "Load a Dojo problem by id into a game session with its setup stones, first player, komi, and ROI for interactive solving via dojo_submit_move.",
            input_schema: json!({
                "type": "object",
                "required": ["problem_id"],
                "properties": {
                    "problem_id": { "type": "string" },
                    "game_id": { "type": "string", "description": "Optional target game slot (default: dojo:<problem_id>)." }
                }
            }),
        },
        ToolDefinition {
            name: "dojo_submit_move",
            description: "Submit a move (GTP coord like 'D4') for the currently loaded Dojo problem. Evaluates against the SGF solution tree first, then falls back to engine ROI analysis if available.",
            input_schema: json!({
                "type": "object",
                "required": ["coord"],
                "properties": {
                    "coord": { "type": "string", "description": "GTP coordinate (e.g. 'D4')." },
                    "game_id": { "type": "string" }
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

pub fn dojo_load_problem(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let pid = opt_str(args, "problem_id")
        .ok_or_else(|| McpError::InvalidParams("missing required field `problem_id`".into()))?;
    let _ = session.dojo.ensure_builtin_starters()?;
    let problem = session.dojo.load(pid)?;
    let mut game = Game::new(problem.board_size, problem.komi, Ruleset::Chinese, 0);
    {
        let root = game.tree.node_mut(game.tree.root);
        root.placements = problem.setup_stones.clone();
        root.set_property("PL", problem.first_player.as_str());
    }
    game.set_current_node(game.tree.root)?;
    if let Some((x_min, x_max, y_min, y_max)) = problem.roi {
        game.region_of_interest = Some(RegionOfInterest {
            x_min,
            x_max,
            y_min,
            y_max,
        });
    }
    let gid = opt_str(args, "game_id")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("dojo:{}", problem.id));
    let (solution_tree, solution_parse_error) = if problem.solution_tree_sgf.trim().is_empty() {
        (None, None)
    } else {
        match parse_sgf(&problem.solution_tree_sgf) {
            Ok(t) => (Some(t), None),
            Err(e) => (None, Some(e.to_string())),
        }
    };
    let solution_node = solution_tree
        .as_ref()
        .map_or(NodeId(0), |t| t.root);
    let board_text = render_board_text(&game);
    session.notify_engine_new_game();
    session.games.insert(gid.clone(), game);
    session.active_game_id = gid.clone();
    session.sync_active_sgf()?;
    session.active_dojo = Some(ActiveDojoSession {
        problem: problem.clone(),
        solution_tree,
        solution_node,
        game_id: gid.clone(),
        solver_moves_played: 0,
    });
    let mut payload = json!({
        "game_id": gid,
        "problem_id": problem.id,
        "title": problem.title,
        "topic": problem.topic,
        "rank_label": problem.rank_label,
        "first_player": problem.first_player.as_str(),
        "roi": problem.roi,
        "has_solution_tree": session.active_dojo.as_ref().is_some_and(|d| d.solution_tree.is_some()),
    });
    if let Some(err) = solution_parse_error {
        payload["solution_parse_error"] = json!(err);
    }
    let summary = format!("已载入道场题目「{}」（{}）。\n{board_text}", problem.title, problem.id);
    Ok(tool_result_json(&summary, &payload))
}

pub fn dojo_submit_move(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let coord_str = opt_str(args, "coord")
        .ok_or_else(|| McpError::InvalidParams("missing required field `coord`".into()))?;
    let mut dojo = session
        .active_dojo
        .clone()
        .ok_or_else(|| McpError::InvalidParams("no active dojo problem; call dojo_load_problem first".into()))?;
    if let Some(gid_arg) = opt_str(args, "game_id")
        && gid_arg != dojo.game_id
    {
        return Err(McpError::InvalidParams(format!(
            "game_id `{gid_arg}` does not match active dojo game `{}`",
            dojo.game_id
        )));
    }
    let solver: Color = dojo.problem.first_player;
    if session.game(Some(&dojo.game_id))?.next_player() != solver {
        return Err(McpError::InvalidParams(
            "active dojo turn does not match solver; call dojo_load_problem to restart".into(),
        ));
    }
    let mv = Move::from_gtp(coord_str, solver)
        .map_err(|e| McpError::InvalidParams(format!("invalid coord `{coord_str}`: {e}")))?;
    let coord = mv
        .coords
        .ok_or_else(|| McpError::InvalidParams("pass is not allowed in dojo_submit_move".into()))?;

    let (before_analysis, before_node, size, roi) = {
        let game = session.game(Some(&dojo.game_id))?;
        (
            game.tree.node(game.current).analysis.clone(),
            game.current,
            game.tree.board_size,
            game.region_of_interest,
        )
    };
    let solver_moves_before = dojo.solver_moves_played;
    let tree_hit = dojo
        .solution_tree
        .as_ref()
        .and_then(|t| judge_from_solution_tree(t, dojo.solution_node, coord));

    // Play the student's move onto the active dojo board.
    {
        let game = session.game_mut(Some(&dojo.game_id))?;
        game.play(mv, false)?;
    }
    dojo.solver_moves_played += 1;

    let had_tree_hit = tree_hit.is_some();
    if !had_tree_hit {
        dojo.solution_tree = None;
    }
    let verdict = if let Some((next_sol_node, v)) = tree_hit {
        dojo.solution_node = next_sol_node;
        v
    } else if session.has_engine() {
        let res = (|| -> Result<DojoVerdict, McpError> {
            let before = if before_analysis.is_complete() && before_analysis.root_visits() > 0 {
                before_analysis
            } else {
                let mut opts = QueryOptions::standard();
                opts.region_of_interest = roi;
                let _ = session.run_analysis_blocking(
                    Some(&dojo.game_id),
                    before_node,
                    opts,
                    true,
                    None,
                )?;
                session
                    .game(Some(&dojo.game_id))?
                    .tree
                    .node(before_node)
                    .analysis
                    .clone()
            };
            let after_node = session.game(Some(&dojo.game_id))?.current;
            let mut opts = QueryOptions::standard();
            opts.region_of_interest = roi;
            let _ = session.run_analysis_blocking(
                Some(&dojo.game_id),
                after_node,
                opts,
                true,
                None,
            )?;
            let after = session
                .game(Some(&dojo.game_id))?
                .tree
                .node(after_node)
                .analysis
                .clone();
            Ok(judge_from_analysis_step(
                roi,
                &before,
                &after,
                solver,
                size,
                solver_moves_before + 1,
                2,
            ))
        })();
        match res {
            Ok(v) => v,
            Err(e) => {
                let _ = session.game_mut(Some(&dojo.game_id)).map(|g| g.undo(1));
                return Err(e);
            }
        }
    } else {
        DojoVerdict::Failed {
            refutation: None,
            note_zh: "未命中题解树，且当前未连接引擎无法动态评判。".into(),
        }
    };

    let (status, reply_opt, note_zh) = match &verdict {
        DojoVerdict::Solved { note_zh } => ("solved", None, note_zh.clone()),
        DojoVerdict::Continue { reply, note_zh } => ("continue", *reply, note_zh.clone()),
        DojoVerdict::Ko { reply, note_zh } => ("ko", *reply, note_zh.clone()),
        DojoVerdict::Failed { refutation, note_zh } => ("failed", *refutation, note_zh.clone()),
    };

    if let Some(reply_mv) = reply_opt {
        let game = session.game_mut(Some(&dojo.game_id))?;
        let _ = game.play(reply_mv, false);
        if had_tree_hit
            && let Some(t) = &dojo.solution_tree
            && let Some(&next_id) = t.node(dojo.solution_node).children.iter().find(|&&cid| {
                t.node(cid).primary_move().and_then(|m| m.coords) == reply_mv.coords
            })
        {
            dojo.solution_node = next_id;
        }
    }

    let board_text = render_board_text(session.game(Some(&dojo.game_id))?);
    let reply_gtp = reply_opt.map(|m| m.to_gtp());
    let session_ended = matches!(verdict, DojoVerdict::Solved { .. }) || reply_opt.is_none();
    if session_ended {
        session.active_dojo = None;
    } else {
        session.active_dojo = Some(dojo);
    }
    let payload = json!({
        "status": status,
        "played": mv.to_gtp(),
        "reply": reply_gtp,
        "note_zh": note_zh,
        "session_ended": session_ended,
    });
    let summary = format!("道场判题结果：{status}（{note_zh}）\n{board_text}");
    Ok(tool_result_json(&summary, &payload))
}
