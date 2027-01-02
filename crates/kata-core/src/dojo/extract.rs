//! Mistake-to-Dojo extractor wrapping `tsumego_frame_nodes`.
//!
//! Critical invariant: `tsumego_frame_nodes` returns *only* the outer wall
//! frame stones, so we combine the parent position's stones AND the frame
//! stones into `setup_stones`.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::board::BoardState;
use crate::error::CoreError;
use crate::game::Game;
use crate::tree::NodeId;
use crate::tsumego::tsumego_frame_nodes;
use crate::types::{Color, Move};

use super::problem::{DojoProblem, DojoTopic};
use super::srs::SrsCard;

/// Extract the move at `node_id` (a mistake/blunder) into a standalone
/// `DojoProblem` framed around the position *before* the move was played.
pub fn extract_mistake_problem(
    game: &Game,
    node_id: NodeId,
    ko: bool,
    margin: i32,
    title: Option<String>,
) -> Result<DojoProblem, CoreError> {
    if node_id.0 >= game.tree.nodes.len() {
        return Err(CoreError::Tsumego("node_id out of bounds".into()));
    }
    let node = game.tree.node(node_id);
    let Some(parent) = node.parent else {
        return Err(CoreError::Tsumego(
            "cannot extract a dojo problem from the root node".into(),
        ));
    };
    let Some(mistake_mv) = node.primary_move() else {
        return Err(CoreError::Tsumego("node has no move to extract".into()));
    };
    let size = game.tree.board_size;
    let first_player = mistake_mv.player;

    // Build a temporary game at `parent` (BEFORE the mistake) with `PL` set
    // to the player who made the mistake so `tsumego_frame_nodes` frames it
    // for the right side to move.
    let mut before_board = BoardState::new(size);
    before_board.rebuild_from_path(&game.tree, parent)?;
    let original_stones = before_board.stones();

    let mut temp = Game::new(size, game.tree.komi, game.tree.ruleset.clone(), 0);
    {
        let root_id = temp.tree.root;
        let root = temp.tree.node_mut(root_id);
        root.placements = original_stones.clone();
        root.set_property("PL", first_player.as_str());
    }
    temp.board = before_board;
    temp.invalidate_board_cache();

    let frame = tsumego_frame_nodes(&temp, ko, margin)?;

    // Combine original position stones + generated frame stones (no duplicates).
    let mut setup_stones = original_stones;
    for mv in frame.placements {
        if let Some(coord) = mv.coords
            && !setup_stones.iter().any(|s| s.coords == Some(coord))
        {
            setup_stones.push(mv);
        }
    }

    let roi = frame
        .analysis_region
        .map(|r| (r.x_min, r.x_max, r.y_min, r.y_max));

    // Build solution SGF containing setup stones + engine best move ([正解]) + played mistake ([失败]).
    let mut ab = String::new();
    let mut aw = String::new();
    for mv in &setup_stones {
        if mv.coords.is_none() {
            continue;
        }
        let code = format!("[{}]", mv.to_sgf(size));
        if mv.player == Color::Black {
            ab.push_str(&code);
        } else {
            aw.push_str(&code);
        }
    }
    let mut branches = String::new();
    if let Some(best) = game.tree.candidate_moves(parent).first()
        && let Ok(best_mv) = Move::from_gtp(&best.info.move_gtp, first_player)
        && best_mv.coords.is_some()
    {
        branches.push_str(&format!(
            "(;{}[{}]C[【正解】 引擎推荐最佳应对（{}）。])",
            first_player.as_str(),
            best_mv.to_sgf(size),
            best.info.move_gtp
        ));
    }
    if mistake_mv.coords.is_some() {
        let loss_note = game
            .tree
            .points_lost(node_id)
            .map(|p| format!("约亏 {:.1} 目", p.max(0.0)))
            .unwrap_or_else(|| "实战错手".into());
        branches.push_str(&format!(
            "(;{}[{}]C[【失败】 实战着法 {}（{loss_note}）。])",
            first_player.as_str(),
            mistake_mv.to_sgf(size),
            mistake_mv.to_gtp()
        ));
    }
    let mut sgf = format!(
        "(;GM[1]FF[4]SZ[{}]KM[{:.1}]PL[{}]",
        size.to_sgf(),
        frame.komi,
        first_player.as_str()
    );
    if !ab.is_empty() {
        sgf.push_str(&format!("AB{ab}"));
    }
    if !aw.is_empty() {
        sgf.push_str(&format!("AW{aw}"));
    }
    sgf.push_str(&branches);
    sgf.push(')');

    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    static EXTRACT_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = EXTRACT_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let id = format!("mistake_m{}_{}_{}", node.depth, now_ms % 1_000_000_000, seq);
    let problem_title = title
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("实战错题：第 {} 手 {}", node.depth, mistake_mv.to_gtp()));

    Ok(DojoProblem {
        id,
        title: problem_title,
        topic: DojoTopic::FromMistake,
        rank_label: "-".into(),
        board_size: size,
        first_player,
        komi: frame.komi,
        roi,
        setup_stones,
        solution_tree_sgf: sgf,
        source_note: format!("来自第 {} 手 {} 的实战错题", node.depth, mistake_mv.to_gtp()),
        source_game_gen: Some(game.game_gen),
        lesson_brief: None,
        srs: SrsCard::default(),
    })
}

/// Build a self-contained [`DojoProblem`] from the current edited position,
/// preserving live stones as `AB`/`AW`, `PL`, ROI, user notes, and all
/// descendant variation branches (including `TE`/`BM`/`DO`/`C[...]`/`N[...]`)
/// so the Dojo solution-tree judge grades every branch.
pub fn build_dojo_problem_from_edit(
    game: &Game,
    title: String,
    topic: DojoTopic,
    rank_label: String,
) -> Result<DojoProblem, CoreError> {
    let setup_stones = game.board.stones();
    if setup_stones.is_empty() {
        return Err(CoreError::Tsumego("当前棋盘为空，无法收进道场".into()));
    }
    let clean_title = title.trim().to_string();
    let final_title = if clean_title.is_empty() {
        "自建死活题".to_string()
    } else {
        clean_title
    };
    let clean_rank = rank_label.trim().to_string();
    let final_rank = if clean_rank.is_empty() {
        "-".to_string()
    } else {
        clean_rank
    };
    let temp_tree = game.build_truncated_setup_tree();
    let opts = crate::sgf::SgfSaveOptions {
        save_comments_player: [false, false],
        save_comments_class: Vec::new(),
        eval_thresholds: Vec::new(),
        save_analysis: false,
        save_marks: true,
    };
    let solution_tree_sgf = crate::sgf::serialize_sgf(&temp_tree, &opts);
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    static CUSTOM_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = CUSTOM_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let id = format!("custom_{}_{}", now_ms, seq);
    let roi = game
        .region_of_interest
        .map(|r| (r.x_min, r.x_max, r.y_min, r.y_max));
    let first_player = game.next_player();
    let source_note = {
        let n = game.node_name(game.current).trim();
        if n.is_empty() {
            "由编辑模式自建入库".to_string()
        } else {
            format!("自建题目：{n}")
        }
    };
    Ok(DojoProblem {
        id,
        title: final_title,
        topic,
        rank_label: final_rank,
        board_size: game.tree.board_size,
        first_player,
        komi: game.tree.komi,
        roi,
        setup_stones,
        solution_tree_sgf,
        source_note,
        source_game_gen: Some(game.game_gen),
        lesson_brief: None,
        srs: SrsCard::default(),
    })
}
