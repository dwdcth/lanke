//! Offline zero-hallucination coaching tools: move facts, candidate
//! explanations, game annotations, comment editing, engine diagnostics, and
//! undoable branch actions.
//!
//! 防幻觉分工（与 `kata-ai::coach` 同一铁律）：点位、好坏、数值全部由
//! 程序算好，返回的 `offline_prompt` 只供外部 LLM 解释「为什么」。

use std::path::Path;

use kata_ai::{
    AnnotationThresholds, CoachCandidateLine, ExplainPromptContext, MoveAnnotation,
    RecentMoveItem, VerdictGrade, annotate_game, board_region, build_explain_prompt_for,
    coach_system_prompt_for, compute_move_facts, compute_skill_radar, find_turning_points,
    generate_game_report, hand_verdict,
};
use kata_core::{BoardState, CoachAudienceLevel, CoachPromptProfile, Color, Game, GameTree, Move, NodeId};
use kata_engine::{detect_system_gpus, probe_katago_backend};
use serde_json::{Value, json};

use crate::error::McpError;
use crate::protocol::{ToolDefinition, tool_result_json};
use crate::session::McpGameSession;
use crate::tools::opt_str;

/// 工具/资源共用的离线讲解结果：`payload` 进 structuredContent，`summary`
/// 是给用户的一两句中文摘要。
pub(crate) struct CoachExplain {
    pub payload: Value,
    pub summary: String,
}

fn color_name_zh(color: Color) -> &'static str {
    match color {
        Color::Black => "黑棋",
        Color::White => "白棋",
    }
}

/// 解析可选 `node_id` 参数（缺省当前节点），校验在树内。
pub(crate) fn resolve_node_id(game: &Game, args: &Value) -> Result<NodeId, McpError> {
    match args.get("node_id") {
        None | Some(Value::Null) => Ok(game.current),
        Some(Value::Number(n)) => {
            let idx = n.as_u64().ok_or_else(|| {
                McpError::InvalidParams("node_id must be a non-negative integer".into())
            })? as usize;
            if idx >= game.tree.nodes.len() {
                return Err(McpError::InvalidParams(format!("invalid node_id {idx}")));
            }
            Ok(NodeId(idx))
        }
        _ => Err(McpError::InvalidParams("node_id must be an integer".into())),
    }
}

/// 父局面（落子前）与子局面（落子后）的胜率差（按行棋方视角，跌落为正）。
///
/// 与 `kata-ai/src/annotate.rs::winrate_drop_between` 及 UI `controller/coach.rs`
/// 完全同一公式：KataGo 根信息的 `winrate` 恒为黑方视角（`reportAnalysisWinratesAs = BLACK`），
/// 故 `player.sign() * (parent_wr - child_wr)`。任一端无分析返回 `None`。
fn winrate_drop_between(
    tree: &GameTree,
    parent_id: NodeId,
    child_id: NodeId,
    player: Color,
) -> Option<f64> {
    let parent_wr = tree.node(parent_id).analysis.winrate()?;
    let child_wr = tree.node(child_id).analysis.winrate()?;
    Some(player.sign() * (parent_wr - child_wr))
}

/// 计算某个落子节点的离线讲解事实包（`explain_move` 工具与
/// `kata://game/coach_facts` 资源共用）。
pub(crate) fn coach_explain(game: &Game, node_id: NodeId) -> Result<CoachExplain, McpError> {
    coach_explain_with_audience(game, node_id, CoachAudienceLevel::Intermediate)
}

pub(crate) fn coach_explain_with_audience(
    game: &Game,
    node_id: NodeId,
    audience: CoachAudienceLevel,
) -> Result<CoachExplain, McpError> {
    let tree = &game.tree;
    let node = tree.node(node_id);
    let mv = node.primary_move().ok_or_else(|| {
        McpError::InvalidParams(format!(
            "节点 {} 没有着法（根节点无落子可讲），请先导航到一个落子节点",
            node_id.0
        ))
    })?;
    let coord = mv.coords.ok_or_else(|| {
        McpError::InvalidParams(format!("节点 {} 是停一手，没有落点可讲", node_id.0))
    })?;
    let parent = node
        .parent
        .ok_or_else(|| McpError::InvalidParams(format!("节点 {} 缺少父节点", node_id.0)))?;
    let size = tree.board_size;

    // 重建落子前盘面，事实按「这一手落在什么局面上」计算。
    let mut board_before = BoardState::new(size);
    board_before.rebuild_from_path(tree, parent)?;

    let facts = compute_move_facts(&board_before, size, coord, mv.player);
    let points_lost = tree.points_lost(node_id);
    let winrate_drop = winrate_drop_between(tree, parent, node_id, mv.player);
    let has_analysis = tree.node(parent).analysis.exists() && node.analysis.exists();
    // 防幻觉：无引擎数据时不给好坏判定（按 0 亏目会把没分析的手捧成妙手），
    // 取中性的「可行」档并在摘要里说明。
    let grade = if has_analysis {
        hand_verdict(points_lost.unwrap_or(0.0), winrate_drop.unwrap_or(0.0))
    } else {
        VerdictGrade::Ok
    };
    let best_move = tree
        .candidate_moves(parent)
        .first()
        .filter(|c| c.info.order == 0)
        .map(|c| c.info.move_gtp.clone());

    let mut recent_moves = Vec::new();
    let mut cur = parent;
    while recent_moves.len() < 6 {
        let rn = tree.node(cur);
        if let Some(rm) = rn.primary_move() {
            let (move_gtp, region_zh, region_en) = if let Some(rc) = rm.coords {
                let reg = board_region(size, rc);
                (
                    Move::play(rm.player, rc.x, rc.y).to_gtp(),
                    reg.label_zh().to_string(),
                    reg.label_en().to_string(),
                )
            } else {
                ("pass".to_string(), "停一手".to_string(), "pass".to_string())
            };
            recent_moves.push(RecentMoveItem {
                move_number: rn.depth,
                color: rm.player,
                move_gtp,
                region_zh,
                region_en,
            });
        }
        let Some(next_p) = rn.parent else {
            break;
        };
        cur = next_p;
    }
    recent_moves.reverse();

    let top_candidates: Vec<CoachCandidateLine> = tree
        .candidate_moves(parent)
        .into_iter()
        .take(3)
        .map(|c| CoachCandidateLine {
            move_gtp: c.info.move_gtp,
            winrate_black: Some(c.info.winrate),
            score_lead_black: Some(c.info.score_lead),
            points_lost: c.points_lost.max(0.0),
            visits: c.info.visits,
            variation: c.info.pv.into_iter().take(6).collect(),
        })
        .collect();
    let actual_variation: Vec<String> = tree
        .candidate_moves(node_id)
        .into_iter()
        .next()
        .map(|c| c.info.pv.into_iter().take(6).collect())
        .unwrap_or_default();

    let external_note = (!node.note.trim().is_empty()).then(|| node.note.clone());
    let ctx = ExplainPromptContext {
        move_number: node.depth,
        player_color: Some(mv.player),
        points_lost,
        winrate_drop,
        best_move: best_move.clone(),
        external_note,
        board_size: Some(size),
        komi: Some(tree.komi),
        rules: Some(tree.ruleset.as_canonical_str()),
        winrate_before_black: tree.node(parent).analysis.winrate(),
        winrate_after_black: node.analysis.winrate(),
        score_lead_before_black: tree.node(parent).analysis.score(),
        score_lead_after_black: node.analysis.score(),
        recent_moves,
        top_candidates,
        actual_variation,
        audience,
    };
    let user_prompt =
        build_explain_prompt_for(&facts, grade, &ctx, CoachPromptProfile::GeneralLlm, "zh-CN");
    let sys_prompt =
        coach_system_prompt_for("zh-CN", CoachPromptProfile::GeneralLlm, audience);
    let logos_user =
        build_explain_prompt_for(&facts, grade, &ctx, CoachPromptProfile::LogosCompact, "zh-CN");
    let logos_sys =
        coach_system_prompt_for("zh-CN", CoachPromptProfile::LogosCompact, audience);

    let payload = json!({
        "node_id": node_id.0,
        "move": mv.to_gtp(),
        "player": mv.player.as_str(),
        "move_number": node.depth,
        "facts": serde_json::to_value(&facts)?,
        "grade": { "code": grade.as_str(), "label_zh": grade.label_zh() },
        "points_lost": points_lost,
        "winrate_drop": winrate_drop,
        "best_move": best_move,
        "has_analysis": has_analysis,
        "offline_prompt": {
            "system": sys_prompt,
            "user": user_prompt,
        },
        "logos_prompt": {
            "system": logos_sys,
            "user": logos_user,
        },
    });
    let summary = format!(
        "第 {} 手{} {}：判定「{}」。{}",
        node.depth,
        color_name_zh(mv.player),
        mv.to_gtp(),
        grade.label_zh(),
        if has_analysis {
            points_lost
                .map(|pl| format!("此手约亏 {pl:.1} 目。"))
                .unwrap_or_default()
        } else {
            "该手尚无引擎分析，仅按落点事实中性陈述。".to_string()
        }
    );
    Ok(CoachExplain { payload, summary })
}

pub(crate) fn tool_definitions() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: "explain_move",
            description: "Offline zero-hallucination explanation of one played move: verified board facts (position term, contact relations, corner counts), engine-derived grade (妙手..恶手), points lost, winrate drop, best move, and a ready-to-use offline LLM prompt pair. No engine needed for the facts.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "game_id": { "type": "string", "description": "Optional game slot identifier (default: active game)." },
                    "node_id": { "type": "integer", "minimum": 0, "description": "Node to explain (default: current node). Root and pass nodes are rejected with the reason." },
                    "audience": { "type": "string", "enum": ["beginner", "intermediate", "advanced"], "description": "Explanation depth for general LLM prompt (default: intermediate)." }
                }
            }),
        },
        ToolDefinition {
            name: "explain_candidates",
            description: "Explain the engine's top candidate moves for the CURRENT position (next player to move): each with move, points lost, prior, visits, variation line (变化图), and the same verified offline board facts as explain_move. Requires prior analyze_position.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "game_id": { "type": "string", "description": "Optional game slot identifier (default: active game)." },
                    "top_n": { "type": "integer", "minimum": 1, "maximum": 10, "description": "Number of candidates to explain (default: 4)." }
                }
            }),
        },
        ToolDefinition {
            name: "game_annotations",
            description: "Annotate every analyzed mainline move (妙手!!..恶手??), find turning points (转折点), and compute both players' five-dimension skill radar (布局/战斗/大局/官子/稳定度) with estimated rank labels.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "game_id": { "type": "string", "description": "Optional game slot identifier (default: active game)." }
                }
            }),
        },
        ToolDefinition {
            name: "edit_comment",
            description: "Set or clear the comment (SGF C property) of one node. An empty string removes the comment. The note is kept in sync with the board status output.",
            input_schema: json!({
                "type": "object",
                "required": ["comment"],
                "properties": {
                    "comment": { "type": "string", "description": "New comment text; empty string clears the comment." },
                    "game_id": { "type": "string", "description": "Optional game slot identifier (default: active game)." },
                    "node_id": { "type": "integer", "minimum": 0, "description": "Node to annotate (default: current node)." }
                }
            }),
        },
        ToolDefinition {
            name: "diagnose_engine",
            description: "Engine self-check: enumerate system GPUs with recommended KataGo backends, optionally probe the configured KataGo executable for its backend banner, and summarize engine config paths and limits. Read-only; the probe only runs the engine's `version` command.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "run_probes": { "type": "boolean", "description": "Run the KataGo `version` probe when an executable is configured (default: true)." }
                }
            }),
        },
        ToolDefinition {
            name: "branch_action",
            description: "Variation-tree maintenance: `delete_branch` (undoable removal of the branch rooted at node_id), `undo_delete_branch` (restore the most recent deletion; rejected across games or after further structural changes), and `draft_toggle` (enter/exit 试下 draft mode with zero-pollution rollback).",
            input_schema: json!({
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["delete_branch", "undo_delete_branch", "draft_toggle"] },
                    "game_id": { "type": "string", "description": "Optional game slot identifier (default: active game)." },
                    "node_id": { "type": "integer", "minimum": 0, "description": "Branch root to delete (required for `delete_branch`; ignored otherwise)." }
                }
            }),
        },
    ]
}

pub(crate) fn explain_move(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let gid = session
        .resolve_game_id(opt_str(args, "game_id"))
        .to_string();
    let audience = match opt_str(args, "audience") {
        Some("beginner") => CoachAudienceLevel::Beginner,
        Some("advanced") => CoachAudienceLevel::Advanced,
        Some("intermediate") | None => CoachAudienceLevel::Intermediate,
        Some(other) => {
            return Err(McpError::InvalidParams(format!(
                "invalid audience `{other}`; expected beginner | intermediate | advanced"
            )));
        }
    };
    let game = session.game(Some(&gid))?;
    let node_id = resolve_node_id(game, args)?;
    let explained = coach_explain_with_audience(game, node_id, audience)?;
    Ok(tool_result_json(&explained.summary, &explained.payload))
}

pub(crate) fn explain_candidates(
    session: &mut McpGameSession,
    args: &Value,
) -> Result<Value, McpError> {
    let gid = session
        .resolve_game_id(opt_str(args, "game_id"))
        .to_string();
    let top_n = args
        .get("top_n")
        .and_then(Value::as_u64)
        .unwrap_or(4)
        .clamp(1, 10) as usize;
    let game = session.game(Some(&gid))?;
    let node_id = game.current;
    let next = game.next_player();
    let size = game.tree.board_size;
    let cands = game.tree.candidate_moves(node_id);
    let payload = json!({
        "game_id": gid,
        "node_id": node_id.0,
        "next_player": next.as_str(),
        "top_n": top_n,
        "candidates": Vec::<Value>::new(),
    });
    if cands.is_empty() {
        return Ok(tool_result_json(
            "当前节点尚无引擎分析，没有候选着法可讲；请先调用 analyze_position。",
            &payload,
        ));
    }

    let mut items = Vec::with_capacity(top_n);
    for c in cands.iter().take(top_n) {
        // 候选点事实在当前盘面上按下一手方视角计算；停一手没有落点，事实留空。
        let facts = Move::from_gtp(&c.info.move_gtp, next)
            .ok()
            .and_then(|m| m.coords)
            .map(|coord| serde_json::to_value(compute_move_facts(&game.board, size, coord, next)))
            .transpose()?
            .unwrap_or(Value::Null);
        items.push(json!({
            "move": c.info.move_gtp,
            "order": c.info.order,
            "points_lost": c.points_lost,
            "prior": c.info.prior,
            "visits": c.info.visits,
            "pv": c.info.pv,
            "facts": facts,
        }));
    }
    let moves_str = items
        .iter()
        .filter_map(|i| i["move"].as_str())
        .collect::<Vec<_>>()
        .join("、");
    let summary = format!(
        "轮到{}行棋，引擎前 {} 个候选：{}（各候选附核对过的事实与变化图）。",
        color_name_zh(next),
        items.len(),
        moves_str
    );
    let payload = json!({
        "game_id": gid,
        "node_id": node_id.0,
        "next_player": next.as_str(),
        "top_n": top_n,
        "candidates": items,
    });
    Ok(tool_result_json(&summary, &payload))
}

pub(crate) fn game_annotations(
    session: &mut McpGameSession,
    args: &Value,
) -> Result<Value, McpError> {
    let gid = session
        .resolve_game_id(opt_str(args, "game_id"))
        .to_string();
    let game = session.game(Some(&gid))?;
    let thresholds = AnnotationThresholds::default();
    let annotated = annotate_game(&game.tree, &thresholds);
    let turning_points: Vec<usize> = find_turning_points(&annotated)
        .into_iter()
        .map(|n| n.0)
        .collect();
    let report = generate_game_report(game, &session.config.trainer.eval_thresholds, None);
    let radar_black = compute_skill_radar(&report, Color::Black, &annotated);
    let radar_white = compute_skill_radar(&report, Color::White, &annotated);

    let count_grade = |g: MoveAnnotation| annotated.iter().filter(|a| a.annotation == g).count();
    let brilliant = count_grade(MoveAnnotation::Brilliant);
    let blunder = count_grade(MoveAnnotation::Blunder);

    let annotations_json: Vec<Value> = annotated
        .iter()
        .map(|a| {
            json!({
                "node_id": a.node_id.0,
                "depth": a.depth,
                "player": a.player.as_str(),
                "symbol": a.annotation.symbol(),
                "label_zh": a.annotation.label_zh(),
                "points_lost": a.points_lost,
                "winrate_drop": a.winrate_drop,
            })
        })
        .collect();
    let payload = json!({
        "game_id": gid,
        "annotations": annotations_json,
        "turning_points": turning_points,
        "radar": {
            "black": serde_json::to_value(&radar_black)?,
            "white": serde_json::to_value(&radar_white)?,
        },
        "thresholds": {
            "brilliant_points_lost": thresholds.brilliant_points_lost,
            "good_points_lost": thresholds.good_points_lost,
            "inaccuracy_points_lost": thresholds.inaccuracy_points_lost,
            "mistake_points_lost": thresholds.mistake_points_lost,
            "blunder_points_lost": thresholds.blunder_points_lost,
            "blunder_winrate_drop": thresholds.blunder_winrate_drop,
        },
    });
    let summary = format!(
        "全盘已标注 {} 手（妙手 {}、恶手 {}），转折点 {} 处，黑白双方五维棋力雷达已生成。",
        annotated.len(),
        brilliant,
        blunder,
        turning_points.len()
    );
    Ok(tool_result_json(&summary, &payload))
}

pub(crate) fn edit_comment(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let gid = session
        .resolve_game_id(opt_str(args, "game_id"))
        .to_string();
    let comment = opt_str(args, "comment")
        .ok_or_else(|| McpError::InvalidParams("missing required field `comment`".into()))?;
    let node_id = {
        let game = session.game_mut(Some(&gid))?;
        let node_id = resolve_node_id(game, args)?;
        let node = game.tree.node_mut(node_id);
        if comment.trim().is_empty() {
            node.properties.remove("C");
            node.note.clear();
        } else {
            node.properties
                .insert("C".to_string(), vec![comment.to_string()]);
            node.note = comment.to_string();
        }
        node_id
    };
    session.sync_active_sgf()?;
    let cleared = comment.trim().is_empty();
    let payload = json!({
        "game_id": gid,
        "node_id": node_id.0,
        "cleared": cleared,
        "comment_length": comment.chars().count(),
    });
    let summary = if cleared {
        format!("节点 {} 的注释已清除。", node_id.0)
    } else {
        format!(
            "节点 {} 的注释已更新（{} 字）。",
            node_id.0,
            comment.chars().count()
        )
    };
    Ok(tool_result_json(&summary, &payload))
}

pub(crate) fn diagnose_engine(
    session: &mut McpGameSession,
    args: &Value,
) -> Result<Value, McpError> {
    let run_probes = args
        .get("run_probes")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let gpus = detect_system_gpus();
    let gpus_json: Vec<Value> = gpus
        .iter()
        .map(|d| {
            json!({
                "vendor": format!("{:?}", d.vendor),
                "name": d.name,
                "backend_hint": d.backend_hint,
            })
        })
        .collect();
    let n_gpus = gpus_json.len();

    let engine_cfg = &session.config.engine;
    let katago = engine_cfg.katago.trim().to_string();
    let mut probe = json!({
        "run_probes": run_probes,
        "katago": katago,
        "probed": false,
        "backend": Value::Null,
        "error": Value::Null,
    });
    if run_probes && !katago.is_empty() {
        match probe_katago_backend(Path::new(&katago)) {
            Ok(banner) => {
                probe["probed"] = json!(true);
                probe["backend"] = json!(banner);
            }
            // 探针失败不影响整体体检结果：显卡枚举与配置概要照常返回。
            Err(err) => {
                probe["probed"] = json!(true);
                probe["error"] = json!(err.to_string());
            }
        }
    }

    let backend_line = if probe["probed"] == json!(true) {
        probe["backend"]
            .as_str()
            .map(ToOwned::to_owned)
            .or_else(|| probe["error"].as_str().map(ToOwned::to_owned))
            .unwrap_or_else(|| "探针无输出".to_string())
    } else if katago.is_empty() {
        "未配置 KataGo 可执行文件，跳过后端探针".to_string()
    } else {
        "已配置 KataGo 但按参数跳过了后端探针".to_string()
    };
    let user_models_dir = kata_core::Config::default_config_path()
        .parent()
        .map(|p| p.join("models"))
        .unwrap_or_else(|| std::path::PathBuf::from(".lanke/models"));
    let discovered_model = kata_engine::local::find_bundled_model()
        .or_else(|| kata_engine::local::find_bundled_model_in(&[user_models_dir]))
        .map(|p| p.to_string_lossy().into_owned());
    let discovered_katago = kata_engine::local::find_katago(&katago)
        .ok()
        .map(|p| p.to_string_lossy().into_owned());
    let payload = json!({
        "gpus": gpus_json,
        "engine": {
            "katago": engine_cfg.katago,
            "model": engine_cfg.model,
            "config": engine_cfg.config,
            "backend_setting": engine_cfg.backend,
            "max_visits": engine_cfg.max_visits,
            "engine_attached": session.has_engine(),
            "discovered_katago": discovered_katago,
            "discovered_model": discovered_model,
        },
        "katago_backend_probe": probe,
    });
    let summary = format!(
        "引擎体检：检测到 {n_gpus} 个显卡；KataGo 后端：{backend_line}；最大访问数 {}。",
        engine_cfg.max_visits
    );
    Ok(tool_result_json(&summary, &payload))
}

pub(crate) fn branch_action(session: &mut McpGameSession, args: &Value) -> Result<Value, McpError> {
    let action = opt_str(args, "action")
        .ok_or_else(|| McpError::InvalidParams("missing required field `action`".into()))?;
    let gid = session
        .resolve_game_id(opt_str(args, "game_id"))
        .to_string();
    match action {
        "delete_branch" => {
            let idx = args.get("node_id").and_then(Value::as_u64).ok_or_else(|| {
                McpError::InvalidParams("delete_branch 需要明确的 `node_id`".into())
            })? as usize;
            let outcome = {
                let game = session.game_mut(Some(&gid))?;
                if idx >= game.tree.nodes.len() {
                    return Err(McpError::InvalidParams(format!("invalid node_id {idx}")));
                }
                let Some(trash) = game.delete_branch_undoable(NodeId(idx)) else {
                    return Err(McpError::InvalidParams(format!(
                        "节点 {idx} 是根节点或越界，没有可剪除的分支"
                    )));
                };
                // delete_branch 只解除挂接（nodes 容量不缩），按在树节点数算差值。
                let removed =
                    trash.tree_snapshot.nodes_in_tree().len() - game.tree.nodes_in_tree().len();
                (trash, removed, game.current)
            };
            let (trash, removed, current) = outcome;
            session.last_trash = Some(trash);
            session.last_trash_game_id = Some(gid.clone());
            session.sync_active_sgf()?;
            let payload = json!({
                "game_id": gid,
                "action": action,
                "node_id": idx,
                "removed_nodes": removed,
                "current_node_id": current.0,
                "can_undo": true,
            });
            let summary = format!(
                "已剪除节点 {idx} 起的分支（移除 {removed} 个节点），可用 undo_delete_branch 恢复。"
            );
            Ok(tool_result_json(&summary, &payload))
        }
        "undo_delete_branch" => {
            let Some(trash) = session.last_trash.take() else {
                return Err(McpError::InvalidParams(
                    "没有最近一次可恢复的分支删除".into(),
                ));
            };
            let same_game = session.last_trash_game_id.as_deref() == Some(gid.as_str());
            if !same_game {
                session.last_trash = Some(trash);
                return Err(McpError::InvalidParams(
                    "待恢复的分支不属于当前对局，已保留撤销记录。".into(),
                ));
            }
            session.last_trash_game_id = None;
            let outcome = {
                let game = session.game_mut(Some(&gid))?;
                game.restore_branch(trash)
                    .map(|restored| (restored, game.current, game.tree_gen))
            };
            match outcome {
                Ok((restored, current, tree_gen)) => {
                    session.sync_active_sgf()?;
                    let payload = json!({
                        "game_id": gid,
                        "action": action,
                        "restored_node_id": restored.0,
                        "current_node_id": current.0,
                        "tree_gen": tree_gen,
                    });
                    let summary = format!(
                        "已恢复被剪除的分支（根节点 {0}），棋局回到删除前。",
                        restored.0
                    );
                    Ok(tool_result_json(&summary, &payload))
                }
                // 同局中途发生过其他结构性变更：消费陈旧撤销槽并透传原因。
                Err(err) => Err(err.into()),
            }
        }
        "draft_toggle" => {
            let (in_draft, game_gen, tree_gen, current) = {
                let game = session.game_mut(Some(&gid))?;
                let was = game.is_in_draft();
                if was {
                    game.exit_draft()?;
                } else {
                    game.enter_draft()?;
                }
                (!was, game.game_gen, game.tree_gen, game.current)
            };
            session.sync_active_sgf()?;
            let payload = json!({
                "game_id": gid,
                "action": action,
                "in_draft": in_draft,
                "game_gen": game_gen,
                "tree_gen": tree_gen,
                "current_node_id": current.0,
            });
            let summary = if in_draft {
                "已进入试下模式：草稿期间的落子与导航不会污染原棋局。".to_string()
            } else {
                "已退出试下模式，整树与当前节点恢复进入前的原状。".to_string()
            };
            Ok(tool_result_json(&summary, &payload))
        }
        other => Err(McpError::InvalidParams(format!(
            "unknown branch action `{other}`; expected delete_branch | undo_delete_branch | draft_toggle"
        ))),
    }
}
