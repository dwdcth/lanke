//! Pure data derivation from [`AppController`]: everything the views draw is
//! precomputed here so `views/` only paints and never computes. ZERO `cpui`
//! imports (colors are expressed as eval classes / kata-core `Color`s).

use kata_core::{
    BoardSize, CandidateMove, Color, Coord, Move, NodeId, RegionOfInterest, TopMoveDisplay,
    evaluation_class, format_visits, var_to_grid,
};

use crate::controller::AppController;

// ---------------------------------------------------------------------
// Board
// ---------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct StoneView {
    pub coord: Coord,
    pub color: Color,
    pub number: Option<u32>,
    pub last_move: bool,
    /// Evaluation tier of the move that placed this stone (for the dot color).
    pub eval_class: Option<usize>,
    /// Dot size in [0.25, 1.0]: the realized penalty ratio relative to the
    /// largest threshold (bigger blunders draw bigger dots).
    pub eval_dot_scale: f32,
}

#[derive(Debug, Clone)]
pub struct CandidateView {
    /// `None` for the pass move.
    pub coord: Option<Coord>,
    pub order: i32,
    pub eval_class: usize,
    pub is_best: bool,
    pub primary: String,
    pub secondary: String,
    pub pv: Vec<Move>,
    pub winrate: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct PolicyCell {
    pub coord: Coord,
    pub prob: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct OwnershipCell {
    pub coord: Coord,
    /// Positive = black territory, negative = white.
    pub value: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct PvStone {
    pub coord: Coord,
    pub color: Color,
    pub number: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct GhostStone {
    /// Tree node of the child (for click-to-navigate).
    pub node: NodeId,
    pub coord: Coord,
    pub color: Color,
    /// Teaching auto-undo verdict for this child (drawn dimmed when Some(true)).
    pub auto_undo: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct BoardViewModel {
    pub board_size: BoardSize,
    pub rotation: u8,
    pub show_coords: bool,
    pub show_move_numbers: bool,
    pub show_children: bool,
    pub show_eval_dots: bool,
    pub show_hints: bool,
    pub show_policy: bool,
    pub show_ownership: bool,
    pub stones: Vec<StoneView>,
    pub last_move: Option<Coord>,
    pub marks: Vec<kata_core::SgfMark>,
    pub candidates: Vec<CandidateView>,
    pub policy: Vec<PolicyCell>,
    pub ownership: Vec<OwnershipCell>,
    pub ghosts: Vec<GhostStone>,
    pub pv_preview: Vec<PvStone>,
    pub roi: Option<RegionOfInterest>,
    pub insert_mode: bool,
    pub next_player: Color,
    pub prisoners_black: u32,
    pub prisoners_white: u32,
}

fn top_move_text(display: TopMoveDisplay, cand: &CandidateMove, next: Color) -> String {
    let wr = cand.info.winrate;
    let wr = if next == Color::White { 1.0 - wr } else { wr };
    match display {
        TopMoveDisplay::Score => format!("{:+.1}", cand.info.score_lead),
        TopMoveDisplay::DeltaScore => format!("{:+.1}", -cand.points_lost),
        TopMoveDisplay::Winrate => format!("{:.0}%", wr * 100.0),
        TopMoveDisplay::DeltaWinrate => format!("{:+.1}%", -cand.winrate_lost * 100.0),
        TopMoveDisplay::Visits => format_visits(cand.info.visits),
        TopMoveDisplay::Nothing => String::new(),
    }
}

fn candidate_views(ctrl: &AppController, limit: usize) -> Vec<CandidateView> {
    let node = ctrl.game.current;
    let next = ctrl.game.next_player();
    let thresholds = &ctrl.config.trainer.eval_thresholds;
    ctrl.game
        .tree
        .candidate_moves(node)
        .into_iter()
        .take(limit)
        .map(|c| {
            let coord = Move::from_gtp(&c.info.move_gtp, next)
                .ok()
                .and_then(|m| m.coords);
            let eval_class = evaluation_class(c.points_lost, thresholds);
            CandidateView {
                coord,
                order: c.info.order,
                eval_class,
                is_best: c.info.order == 0,
                primary: top_move_text(ctrl.config.trainer.top_moves_show, &c, next),
                secondary: top_move_text(ctrl.config.trainer.top_moves_show_secondary, &c, next),
                pv: c
                    .info
                    .pv
                    .iter()
                    .filter_map(|g| Move::from_gtp(g, next).ok())
                    .collect(),
                winrate: c.info.winrate,
            }
        })
        .collect()
}

impl BoardViewModel {
    pub fn build(ctrl: &AppController) -> Self {
        let game = &ctrl.game;
        let node_id = game.current;
        let node = game.tree.node(node_id);
        let overlays = match ctrl.mode {
            kata_core::AppMode::Play => &ctrl.config.ui_state.play_overlays,
            kata_core::AppMode::Analyze => &ctrl.config.ui_state.analyze_overlays,
        };
        let size = game.tree.board_size;

        // Stones with move numbers / last move / eval dots.
        let last_move = node.primary_move().and_then(|m| m.coords);
        let mut stones = Vec::new();
        for mv in game.board.stones() {
            let Some(coord) = mv.coords else {
                continue;
            };
            stones.push(StoneView {
                coord,
                color: mv.player,
                number: None,
                last_move: Some(coord) == last_move,
                eval_class: None,
                eval_dot_scale: 1.0,
            });
        }
        if ctrl.show_move_numbers {
            let path = game.tree.nodes_from_root(node_id);
            for (i, &nid) in path.iter().enumerate() {
                if let Some(coord) = game.tree.node(nid).primary_move().and_then(|m| m.coords)
                    && let Some(stone) = stones.iter_mut().find(|s| s.coord == coord)
                {
                    stone.number = Some(i as u32);
                }
            }
        }
        // Eval dots on the last N real moves (per trainer config).
        if overlays.eval {
            let path = game.tree.nodes_from_root(node_id);
            let show_last = ctrl.config.trainer.eval_on_show_last;
            let show_ai = ctrl.config.trainer.eval_show_ai;
            let dots_configured = &ctrl.config.trainer.show_dots;
            let start = path.len().saturating_sub(show_last.max(1));
            for &nid in &path[start..] {
                let mv = game.tree.node(nid).primary_move();
                let Some(mv) = mv else { continue };
                if mv.is_pass() {
                    continue;
                }
                let player_info = game.player_info(mv.player);
                if player_info.is_ai() && !show_ai {
                    continue;
                }
                let Some(loss) = game.tree.points_lost(nid) else {
                    continue;
                };
                let class = evaluation_class(loss, &ctrl.config.trainer.eval_thresholds);
                // Radius dimension from the REALIZED loss (parent-relative),
                // clamped to [0.25, 1.0] of the largest threshold.
                let realized = game
                    .tree
                    .parent_realized_points_lost(nid)
                    .unwrap_or(loss)
                    .abs();
                let worst = ctrl
                    .config
                    .trainer
                    .eval_thresholds
                    .first()
                    .copied()
                    .unwrap_or(loss.abs());
                let dot_scale = (realized / worst.max(1e-9)) as f32;
                let dot_scale = dot_scale.clamp(0.25, 1.0);
                let shows = dots_configured.get(class).copied().unwrap_or(true);
                if !shows {
                    continue;
                }
                if let Some(coord) = mv.coords
                    && let Some(stone) = stones.iter_mut().find(|s| s.coord == coord)
                {
                    stone.eval_class = Some(class);
                    stone.eval_dot_scale = dot_scale;
                }
            }
        }

        // Marks (MA / SQ / TR / CR / LB) from raw SGF properties.
        let marks = node_marks(&game.tree, node_id);

        // Policy / ownership heatmaps.
        let policy = node
            .analysis
            .policy
            .as_ref()
            .map(|p| var_to_grid(p, size))
            .map(|grid| {
                grid.iter()
                    .enumerate()
                    .flat_map(|(y, row)| {
                        row.iter().enumerate().map(move |(x, &prob)| PolicyCell {
                            coord: Coord::new(x as u8, y as u8),
                            prob,
                        })
                    })
                    .filter(|c| c.prob > 0.01)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let ownership = node
            .analysis
            .ownership
            .as_ref()
            .map(|o| var_to_grid(o, size))
            .map(|grid| {
                grid.iter()
                    .enumerate()
                    .flat_map(|(y, row)| {
                        row.iter().enumerate().map(move |(x, &v)| OwnershipCell {
                            coord: Coord::new(x as u8, y as u8),
                            value: v,
                        })
                    })
                    .filter(|c| c.value.abs() > 0.15)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        // Children ghost stones.
        let ghosts = if overlays.show_children {
            game.tree
                .ordered_children(node_id)
                .into_iter()
                .filter_map(|cid| {
                    let child = game.tree.node(cid);
                    let mv = child.primary_move()?;
                    Some(GhostStone {
                        node: cid,
                        coord: mv.coords?,
                        color: mv.player,
                        auto_undo: child.auto_undo,
                    })
                })
                .collect()
        } else {
            Vec::new()
        };

        // PV preview stones (up to the animated index).
        let next = game.next_player();
        let pv_preview = ctrl
            .animating_pv
            .as_ref()
            .map(|pv| {
                pv.iter()
                    .take(ctrl.pv_index + 1)
                    .enumerate()
                    .filter_map(|(i, mv)| {
                        Some(PvStone {
                            coord: mv.coords?,
                            color: mv.player,
                            number: i + 1,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let candidates = if overlays.hints {
            candidate_views(ctrl, 10)
        } else {
            Vec::new()
        };

        Self {
            board_size: size,
            rotation: ctrl.rotation,
            show_coords: ctrl.show_coords,
            show_move_numbers: ctrl.show_move_numbers,
            show_children: overlays.show_children,
            show_eval_dots: overlays.eval,
            show_hints: overlays.hints,
            show_policy: overlays.policy,
            show_ownership: overlays.ownership,
            stones,
            last_move,
            marks,
            candidates,
            policy,
            ownership,
            ghosts,
            pv_preview,
            roi: game.region_of_interest,
            insert_mode: game.insert_mode,
            next_player: next,
            prisoners_black: game.board.prisoners_black,
            prisoners_white: game.board.prisoners_white,
        }
    }
}

/// SGF marks of a node parsed straight from the raw property map (works with
/// any core version; avoids depending on core-side helpers).
pub fn node_marks(tree: &kata_core::GameTree, node: NodeId) -> Vec<kata_core::SgfMark> {
    let node = tree.node(node);
    let size = tree.board_size;
    let decode = |raw: &str| -> Option<Coord> {
        Move::from_sgf(raw, size, Color::Black)
            .ok()
            .and_then(|m| m.coords)
    };
    let mut marks = Vec::new();
    for (key, values) in &node.properties {
        match key.as_str() {
            "MA" | "SQ" | "TR" | "CR" => {
                for v in values {
                    if let Some(coord) = decode(v) {
                        marks.push(match key.as_str() {
                            "MA" => kata_core::SgfMark::Cross(coord),
                            "SQ" => kata_core::SgfMark::Square(coord),
                            "TR" => kata_core::SgfMark::Triangle(coord),
                            _ => kata_core::SgfMark::Circle(coord),
                        });
                    }
                }
            }
            "LB" => {
                for v in values {
                    if let Some((coord_raw, text)) = v.split_once(':')
                        && let Some(coord) = decode(coord_raw)
                    {
                        marks.push(kata_core::SgfMark::Label(coord, text.to_string()));
                    }
                }
            }
            _ => {}
        }
    }
    marks
}

// ---------------------------------------------------------------------
// Graph
// ---------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct GraphPoint {
    pub node: NodeId,
    pub move_number: usize,
    /// Black-perspective winrate 0..1 (analysis reports as BLACK).
    pub winrate_black: f64,
    /// Black-perspective score lead.
    pub score_black: f64,
    pub is_current: bool,
}

#[derive(Debug, Clone)]
pub struct GraphViewModel {
    /// One point per node along the path from the root to the current node.
    pub points: Vec<GraphPoint>,
    pub current: NodeId,
}

impl GraphViewModel {
    pub fn build(ctrl: &AppController) -> Self {
        let game = &ctrl.game;
        let path = game.tree.nodes_from_root(game.current);
        let points = path
            .iter()
            .enumerate()
            .map(|(i, &nid)| {
                let analysis = &game.tree.node(nid).analysis;
                GraphPoint {
                    node: nid,
                    move_number: i,
                    winrate_black: analysis.winrate().unwrap_or(f64::NAN),
                    score_black: analysis.score().unwrap_or(f64::NAN),
                    is_current: nid == game.current,
                }
            })
            .collect();
        Self {
            points,
            current: game.current,
        }
    }
}

// ---------------------------------------------------------------------
// Move tree
// ---------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct TreeNodeView {
    pub node: NodeId,
    pub parent: Option<NodeId>,
    pub depth: usize,
    /// Layout row (0 = top); first child continues the parent's row.
    pub row: usize,
    pub is_mainline: bool,
    pub is_current: bool,
    pub is_on_current_path: bool,
    pub label: String,
    pub is_pass: bool,
    pub player: Option<Color>,
    pub has_analysis: bool,
    pub auto_undo: Option<bool>,
    pub collapsed_shortcut: bool,
    pub shortcut_target: bool,
}

#[derive(Debug, Clone)]
pub struct MoveTreeViewModel {
    pub nodes: Vec<TreeNodeView>,
    pub max_depth: usize,
    pub max_row: usize,
    pub current: NodeId,
}

impl MoveTreeViewModel {
    pub fn build(ctrl: &AppController) -> Self {
        let tree = &ctrl.game.tree;
        let current_path: Vec<NodeId> = ctrl.game.tree.nodes_from_root(ctrl.game.current);
        let mut nodes = Vec::with_capacity(tree.nodes.len());
        let mut next_free_row: usize = 0;
        // Iterative DFS: (node, row, is-mainline). The first (main) child
        // keeps the parent's row; variations fan out into fresh rows below
        // everything allocated so far.
        let mut stack = vec![(tree.root, 0usize, true)];
        while let Some((nid, row, mainline_here)) = stack.pop() {
            let node = tree.node(nid);
            if row >= next_free_row {
                next_free_row = row + 1;
            }
            let mv = node.primary_move();
            let is_current = nid == ctrl.game.current;
            let is_on_current_path = current_path.contains(&nid);
            nodes.push(TreeNodeView {
                node: nid,
                parent: node.parent,
                depth: node.depth,
                row,
                is_mainline: mainline_here,
                is_current,
                is_on_current_path,
                label: mv
                    .map(|m| match m.coords {
                        Some(c) => crate::board_geometry::gtp_label(c),
                        None => "pass".to_string(),
                    })
                    .unwrap_or_else(|| "root".to_string()),
                is_pass: mv.is_some_and(Move::is_pass),
                player: mv.map(|m| m.player),
                has_analysis: node.analysis.exists(),
                auto_undo: node.auto_undo,
                collapsed_shortcut: node.shortcut_from.is_some(),
                shortcut_target: !node.shortcuts_to.is_empty(),
            });
            let children = tree.ordered_children(nid);
            // Push in reverse so the main (first) child is processed first.
            for (index, &cid) in children.iter().enumerate().rev() {
                let child_row = if index == 0 { row } else { next_free_row };
                stack.push((cid, child_row, mainline_here && index == 0));
            }
        }
        nodes.sort_by_key(|n| (n.row, n.depth));
        let max_depth = nodes.iter().map(|n| n.depth).max().unwrap_or(1);
        let max_row = nodes.iter().map(|n| n.row).max().unwrap_or(1);
        Self {
            nodes,
            max_depth: max_depth.max(1),
            max_row: max_row.max(1),
            current: ctrl.game.current,
        }
    }
}

// ---------------------------------------------------------------------
// Analysis info card
// ---------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct CandidateLine {
    pub coord: Option<Coord>,
    pub label: String,
    pub visits: String,
    pub score: String,
    pub winrate: f64,
    pub pv: String,
    pub eval_class: usize,
}

#[derive(Debug, Clone)]
pub struct InfoViewModel {
    pub move_number: usize,
    pub next_player: Color,
    pub score_lead: Option<f64>,
    pub winrate: Option<f64>,
    pub visits: u64,
    pub queries_remaining: usize,
    pub engine_busy: bool,
    pub candidates: Vec<CandidateLine>,
    pub note: String,
    pub ai_thoughts: String,
    pub status: String,
}

impl InfoViewModel {
    pub fn build(ctrl: &AppController) -> Self {
        let game = &ctrl.game;
        let node = game.tree.node(game.current);
        let analysis = &node.analysis;
        let candidates = candidate_views(ctrl, 5)
            .into_iter()
            .map(|c| {
                let pv_text =
                    c.pv.iter()
                        .take(6)
                        .filter_map(|m| m.coords.map(crate::board_geometry::gtp_label))
                        .collect::<Vec<_>>()
                        .join(",");
                CandidateLine {
                    label: c
                        .coord
                        .map(crate::board_geometry::gtp_label)
                        .unwrap_or_else(|| "pass".into()),
                    coord: c.coord,
                    visits: c.secondary.clone(),
                    score: c.primary.clone(),
                    winrate: c.winrate,
                    pv: pv_text,
                    eval_class: c.eval_class,
                }
            })
            .collect();
        let busy = ctrl
            .engine
            .as_ref()
            .is_some_and(|e| e.queries_remaining() > 0 || !e.is_idle());
        Self {
            move_number: node.depth,
            next_player: game.next_player(),
            score_lead: analysis.score(),
            winrate: analysis.winrate(),
            visits: analysis.root_visits(),
            queries_remaining: ctrl.queries_remaining,
            engine_busy: busy,
            candidates,
            note: node.note.clone(),
            ai_thoughts: node.ai_thoughts.clone(),
            status: ctrl.status_message.clone(),
        }
    }
}
