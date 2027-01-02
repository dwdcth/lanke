//! Pure data derivation from [`AppController`]: everything the views draw is
//! precomputed here so `views/` only paints and never computes. ZERO `cpui`
//! imports (colors are expressed as eval classes / kata-core `Color`s).

use kata_core::{
    BoardSize, CandidateMove, Color, Coord, GameCommentOptions, Move, NodeId, RegionOfInterest,
    TopMoveDisplay, evaluation_class, format_visits, var_to_grid,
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
    /// Realized-penalty ratio in `[0, 1]` (badukpan.py:652-657); drives the
    /// centered eval disc radius.
    pub eval_dot_scale: f32,
    /// Signed ownership at this stone's point (`None` while the teaching
    /// loss grid is up or no ownership exists); drives the dead-stone alpha
    /// and square mark (M8-17/M8-18).
    pub ownership: Option<f32>,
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
    pub tertiary: String,
    /// Point-loss string (`DeltaScore`), independent of bubble display slots.
    pub score_delta_text: String,
    pub pv: Vec<Move>,
    pub winrate: f64,
    pub visits: u64,
    /// Below `trainer.low_visits` and not the engine best: draw a small dot
    /// without text (badukpan.py:938-944).
    pub low_visits: bool,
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
    /// `None` for a pass move: painted as an off-board pass badge rather
    /// than on an intersection (M8-31).
    pub coord: Option<Coord>,
    pub color: Color,
    pub number: usize,
}

#[derive(Debug, Clone)]
pub struct GhostStone {
    /// Tree node of the child (for click-to-navigate).
    pub node: NodeId,
    pub coord: Coord,
    pub color: Color,
    /// Teaching auto-undo verdict for this child (drawn dimmed when Some(true)).
    pub auto_undo: Option<bool>,
    /// M8-26: the child move prefixed by its own best continuation — the PV
    /// previewed when hovering this ghost (badukpan.py:1033-1036).
    pub pv: Vec<Move>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnershipStyle {
    /// Smooth bilinear territory blend (upstream default, badukpan.py:793-830).
    Blended,
    /// Cell-aligned squares with gamma-shaded alpha.
    Shaded,
    /// Full-opacity squares where `|v| > 0.3`.
    Blocks,
    /// Small centered square marks sized by strength (badukpan.py:832-860).
    Marks,
}

impl OwnershipStyle {
    /// M8-16: read from `ui_state.extra["ownership_style"]`
    /// ("blended"/"shaded"/"blocks"/"marks"); anything else falls back to the
    /// upstream default `blended`.
    pub fn from_extra(extra: &serde_json::Value) -> Self {
        match extra.as_str() {
            Some("marks") => OwnershipStyle::Marks,
            Some("blocks") => OwnershipStyle::Blocks,
            Some("shaded") => OwnershipStyle::Shaded,
            _ => OwnershipStyle::Blended,
        }
    }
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
    pub crop: Option<RegionOfInterest>,
    pub insert_mode: bool,
    pub next_player: Color,
    pub prisoners_black: u32,
    pub prisoners_white: u32,
    /// Translucent stone previewed under the pointer (empty intersection).
    pub hover_ghost: Option<(Coord, Color)>,
    /// Pass / game-end badge drawn at the board center (`Pass` / `B+R` / `W+3.5`).
    pub end_badge: Option<String>,
    /// Dead stones under strong opposing ownership (`|v| > 0.5`, M8-17):
    /// `(coord, owner color, strength = min(1, |v|))` — the mark side scales
    /// with the strength (M8-17).
    pub dead_marks: Vec<(Coord, Color, f32)>,
    /// True while the last move was a pass (drives the center badge).
    pub last_move_is_pass: bool,
    /// M8-15/M8-16: territory rendering style from `ui_state.extra`.
    pub ownership_style: OwnershipStyle,
    /// M8-19: teaching-loss red-tint cells (`None`-valued until a teaching
    /// auto-undo produces `ctrl.teaching_loss_grid`); replaces the normal
    /// ownership display while present, exactly like upstream badukpan.py:618-631.
    pub teaching_loss: Vec<OwnershipCell>,
    /// Red square marks on stones inside the loss grid (upstream passes
    /// `loss` into `draw_stone`, badukpan.py:244-290): `(coord, strength)`.
    pub loss_marks: Vec<(Coord, f32)>,
    /// M9-19: `trainer.theme == "theme:red-green-colourblind"` selects the
    /// colourblind eval palette for dots / bubbles / policy tiers.
    pub colourblind: bool,
    /// M8-20: policy of the pass move (last element of the raw policy array)
    /// while the policy heatmap is shown; drives the pass indicator ring.
    pub pass_policy: Option<f32>,
    // --- Phase B: 3-tier progressive hint overlay ---
    pub hint_focus_box: Option<kata_ai::FocusBox>,
    pub hint_candidates: Vec<(Coord, String)>,
    // --- Joseki Explore / Drill on-board markers ---
    pub joseki_marks: Vec<(Coord, String, kata_core::JosekiCategory)>,
    // --- Stage 2 guess-next-move warm/cold feedback marker ---
    pub guess_marker: Option<(Coord, crate::controller::GuessFeedbackKind)>,
    // --- Stage 3 visual training display mode ---
    pub display_mode: crate::actions::BoardDisplayMode,
}

/// Upstream `badukpan.format_loss` (badukpan.py:882-890).
fn format_loss(x: f64, extra_precision: bool) -> String {
    if extra_precision {
        if x.abs() < 0.005 {
            return "0.0".to_string();
        }
        if (0.0..=0.995).contains(&x) {
            return format!("+{}", format!("{x:.2}").split_off(1));
        }
        if (-0.995..0.0).contains(&x) {
            return format!("-{}", format!("{x:.2}").split_off(2));
        }
        return format!("{x:+.1}");
    }
    if x.abs() < 0.05 {
        "0.0".to_string()
    } else {
        format!("{x:+.1}")
    }
}

fn top_move_text(
    display: TopMoveDisplay,
    cand: &CandidateMove,
    next: Color,
    extra_precision: bool,
    perspective_current: bool,
) -> String {
    let wr = if perspective_current && next == Color::White {
        1.0 - cand.info.winrate
    } else {
        cand.info.winrate
    };
    let score_sign = if perspective_current {
        next.sign()
    } else {
        1.0
    };
    match display {
        TopMoveDisplay::Score => {
            let v = score_sign * cand.info.score_lead;
            if v.abs() < 0.05 {
                "0.0".into()
            } else {
                format!("{v:+.1}")
            }
        }
        TopMoveDisplay::DeltaScore => format_loss(-cand.points_lost, extra_precision),
        TopMoveDisplay::Winrate => format!("{:.1}%", wr * 100.0),
        TopMoveDisplay::DeltaWinrate => format!("{:+.1}%", -cand.winrate_lost * 100.0),
        TopMoveDisplay::Visits => format_visits(cand.info.visits),
        TopMoveDisplay::Nothing => String::new(),
    }
}

/// Parse a GTP principal variation into `Move`s whose player tags alternate
/// starting with `first` — the tags drive the PV preview colors (M8-31).
fn parse_pv(gtp: &[String], first: Color) -> Vec<Move> {
    gtp.iter()
        .enumerate()
        .filter_map(|(i, g)| {
            let player = if i % 2 == 0 { first } else { first.opponent() };
            Move::from_gtp(g, player).ok()
        })
        .collect()
}

fn candidate_views(
    ctrl: &AppController,
    limit: usize,
    include_bubble_lines: bool,
) -> Vec<CandidateView> {
    let node = ctrl.game.current;
    let next = ctrl.game.next_player();
    let thresholds = &ctrl.config.trainer.eval_thresholds;
    let low_visits_threshold = ctrl.config.trainer.low_visits as u64;
    let child_moves: Vec<Option<Coord>> = ctrl
        .game
        .tree
        .ordered_children(node)
        .iter()
        .map(|&cid| {
            ctrl.game
                .tree
                .node(cid)
                .primary_move()
                .and_then(|m| m.coords)
        })
        .collect();
    let max_count = if ctrl.config.ui_state.candidate_max_count > 0 {
        ctrl.config.ui_state.candidate_max_count
    } else {
        limit
    };
    let max_pt_loss = ctrl.config.ui_state.candidate_max_point_loss;
    let max_wr_loss = ctrl.config.ui_state.candidate_max_winrate_loss;
    let all_cands = ctrl.game.tree.candidate_moves(node);
    let active_displays = ctrl.config.trainer.active_top_move_displays();
    all_cands
        .into_iter()
        .filter(|c| {
            if c.info.order == 0 {
                return true;
            }
            if max_pt_loss > 0.0 && c.points_lost > max_pt_loss {
                return false;
            }
            if max_wr_loss > 0.0 && c.winrate_lost > max_wr_loss {
                return false;
            }
            true
        })
        .take(max_count)
        .map(|c| {
            let coord = Move::from_gtp(&c.info.move_gtp, next)
                .ok()
                .and_then(|m| m.coords);
            let eval_class = evaluation_class(c.points_lost, thresholds);
            let is_best = c.info.order == 0;
            let low_visits =
                !is_best && c.info.visits < low_visits_threshold && !child_moves.contains(&coord);
            let mut slots: [String; 3] = Default::default();
            let mut slot_len = 0usize;
            let mut delta_score_slot = None;
            if include_bubble_lines {
                for &d in &active_displays {
                    if slot_len == 3 {
                        break;
                    }
                    let text = top_move_text(
                        d,
                        &c,
                        next,
                        ctrl.config.trainer.extra_precision,
                        ctrl.config.ui_state.winrate_perspective_current,
                    );
                    if !text.is_empty() {
                        if d == TopMoveDisplay::DeltaScore {
                            delta_score_slot = Some(slot_len);
                        }
                        slots[slot_len] = text;
                        slot_len += 1;
                    }
                }
            }
            let score_delta_text = match delta_score_slot {
                Some(idx) => slots[idx].clone(),
                None => top_move_text(
                    TopMoveDisplay::DeltaScore,
                    &c,
                    next,
                    ctrl.config.trainer.extra_precision,
                    ctrl.config.ui_state.winrate_perspective_current,
                ),
            };
            let [primary, secondary, tertiary] = slots;
            CandidateView {
                coord,
                order: c.info.order,
                eval_class,
                is_best,
                primary,
                secondary,
                tertiary,
                score_delta_text,
                pv: parse_pv(&c.info.pv, next),
                winrate: c.info.winrate,
                visits: c.info.visits,
                low_visits,
            }
        })
        .collect()
}

impl BoardViewModel {
    pub fn build(ctrl: &AppController) -> Self {
        // Phase D: project active Dojo problem board straight onto the main board.
        if ctrl.dojo.board_mode
            && let (Some(prob), Some(board)) =
                (&ctrl.dojo.active_problem, &ctrl.dojo.active_board)
        {
            let size = prob.board_size;
            let last_move = ctrl.dojo.last_move_coord;
            let stones = board
                .stones()
                .into_iter()
                .filter_map(|mv| {
                    let coord = mv.coords?;
                    Some(StoneView {
                        coord,
                        color: mv.player,
                        number: None,
                        last_move: Some(coord) == last_move,
                        eval_class: None,
                        eval_dot_scale: 1.0,
                        ownership: None,
                    })
                })
                .collect();
            let next = ctrl
                .dojo
                .active_tree
                .as_ref()
                .map(|t| {
                    if ctrl.dojo.active_node == t.root {
                        prob.first_player
                    } else {
                        t.next_player(ctrl.dojo.active_node)
                    }
                })
                .unwrap_or(prob.first_player);
            let hover_ghost = ctrl
                .hover_coord
                .filter(|c| size.contains(*c) && board.at(*c).is_none())
                .map(|c| (c, next));
            return Self {
                board_size: size,
                rotation: ctrl.rotation,
                show_coords: ctrl.show_coords,
                show_move_numbers: false,
                show_children: false,
                show_eval_dots: false,
                show_hints: false,
                show_policy: false,
                show_ownership: false,
                stones,
                last_move,
                marks: Vec::new(),
                candidates: Vec::new(),
                policy: Vec::new(),
                ownership: Vec::new(),
                ghosts: Vec::new(),
                pv_preview: Vec::new(),
                roi: prob.roi.and_then(|(x1, x2, y1, y2)| {
                    RegionOfInterest::normalized(x1, x2, y1, y2, size)
                }),
                crop: None,
                insert_mode: false,
                next_player: next,
                prisoners_black: board.prisoners_black,
                prisoners_white: board.prisoners_white,
                hover_ghost,
                end_badge: None,
                dead_marks: Vec::new(),
                last_move_is_pass: false,
                ownership_style: OwnershipStyle::Blended,
                teaching_loss: Vec::new(),
                loss_marks: Vec::new(),
                colourblind: false,
                pass_policy: None,
                hint_focus_box: None,
                hint_candidates: Vec::new(),
                joseki_marks: Vec::new(),
                guess_marker: None,
                display_mode: crate::actions::BoardDisplayMode::Normal,
            };
        }

        let game = &ctrl.game;
        let node_id = game.current;
        let node = game.tree.node(node_id);
        let overlays = match ctrl.mode {
            kata_core::AppMode::Play => &ctrl.config.ui_state.play_overlays,
            kata_core::AppMode::Analyze => &ctrl.config.ui_state.analyze_overlays,
        };
        let size = game.tree.board_size;

        // Stones with move numbers / last move / eval dots.
        let primary = node.primary_move();
        let last_move = primary.and_then(|m| m.coords);
        let last_move_is_pass = primary.is_some_and(Move::is_pass);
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
                ownership: None,
            });
        }
        // Build O(1) coordinate index once for move numbers, eval dots, dead marks, ownership & loss backfill.
        let stone_idx: std::collections::HashMap<Coord, usize> = stones
            .iter()
            .enumerate()
            .map(|(i, s)| (s.coord, i))
            .collect();
        if ctrl.show_move_numbers {
            apply_move_numbers_indexed(
                game,
                node_id,
                ctrl.move_number_mode,
                &mut stones,
                &stone_idx,
            );
        }
        // Eval dots on the last N real moves (per trainer config). The dot
        // radius uses the REALIZED loss: the penalty observed at the next move
        // actually played (badukpan.py:652-657), 1.0 for the current leaf.
        if overlays.eval {
            let path = game.tree.nodes_from_root(node_id);
            let show_last = ctrl.config.trainer.eval_on_show_last;
            let show_ai = ctrl.config.trainer.eval_show_ai;
            let dots_configured = &ctrl.config.trainer.show_dots;
            let start = path.len().saturating_sub(show_last.max(1));
            for (idx, &nid) in path.iter().enumerate().skip(start) {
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
                let realized = match path.get(idx + 1) {
                    Some(&child) => game.tree.parent_realized_points_lost(child),
                    None => None,
                };
                let dot_scale = realized_dot_scale(loss, realized);
                let shows = dots_configured.get(class).copied().unwrap_or(true);
                if !shows {
                    continue;
                }
                if let Some(coord) = mv.coords
                    && let Some(&si) = stone_idx.get(&coord)
                {
                    stones[si].eval_class = Some(class);
                    stones[si].eval_dot_scale = dot_scale;
                }
            }
        }

        // Marks (MA / SQ / TR / CR / LB) from raw SGF properties.
        let marks = node_marks(&game.tree, node_id);

        // Policy / ownership heatmaps.
        let raw_policy = node.analysis.policy.as_ref();
        let policy = raw_policy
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
                    // M8-20: keep every tier of the 6-step log scale visible
                    // (upstream draws all cells with p > 0); 1e-5 only cuts
                    // true-zero noise.
                    .filter(|c| c.prob >= 1e-5)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        // M8-20: the pass move's policy is the last element of the raw array
        // (board cells + pass) — shown as the pass indicator ring.
        let pass_policy = raw_policy
            .filter(|_| overlays.policy)
            .and_then(|p| {
                (p.len() == size.x as usize * size.y as usize + 1).then(|| p[p.len() - 1])
            })
            .filter(|&p| p > 0.0);
        // M8-15: the full grid is kept (no amplitude filter) so the blended
        // texture and the strength-scaled marks see real values.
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
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        // M8-19: teaching-loss red grid (badukpan.py:618-631) — replaces the
        // ownership display while present. Same flat layout as the raw
        // ownership array (controller computes it from those).
        let teaching_loss = if overlays.ownership {
            ctrl.teaching_loss_grid
                .as_ref()
                .filter(|g| g.len() == size.x as usize * size.y as usize)
                .map(|g| var_to_grid(g, size))
                .map(|grid| {
                    grid.iter()
                        .enumerate()
                        .flat_map(|(y, row)| {
                            row.iter().enumerate().map(move |(x, &v)| OwnershipCell {
                                coord: Coord::new(x as u8, y as u8),
                                value: v,
                            })
                        })
                        .filter(|c| c.value > 0.005)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let loss_active = !teaching_loss.is_empty();

        // Dead stones: stones on strongly opposing ownership (|v| > 0.5,
        // M8-17) get a strength-scaled square mark in the owner's color and
        // are drawn at reduced opacity (M8-18). Live stones keep their exact
        // ownership for the alpha ramp.
        let guess_active = ctrl.guess.active;
        let dead_marks = if !loss_active && !guess_active {
            ownership
                .iter()
                .filter_map(|cell| {
                    let owner = if cell.value > 0.0 {
                        Color::Black
                    } else {
                        Color::White
                    };
                    let &si = stone_idx.get(&cell.coord)?;
                    (stones[si].color != owner && cell.value.abs() > 0.5).then_some((
                        cell.coord,
                        owner,
                        cell.value.abs().min(1.0),
                    ))
                })
                .collect()
        } else {
            Vec::new()
        };
        if !loss_active {
            for cell in &ownership {
                if let Some(&si) = stone_idx.get(&cell.coord) {
                    stones[si].ownership = Some(cell.value);
                }
            }
        }
        // M8-19: red marks on stones inside the loss grid (upstream `loss`
        // argument of draw_stone, badukpan.py:259-290).
        let loss_marks = if loss_active {
            teaching_loss
                .iter()
                .filter_map(|cell| {
                    stone_idx
                        .contains_key(&cell.coord)
                        .then_some((cell.coord, cell.value.min(1.0)))
                })
                .collect()
        } else {
            Vec::new()
        };

        // Children ghost stones. M8-26: each analyzed child carries the PV
        // previewed on hover — the child move prefixed by its own best
        // continuation (badukpan.py:1033-1036).
        let ghosts = if overlays.show_children && !guess_active {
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
                        pv: ghost_pv(&game.tree, cid),
                    })
                })
                .collect()
        } else {
            Vec::new()
        };

        // PV preview stones (up to the animated index), colors taken from the
        // moves' own player tags. M8-28: capped at `general.anim_pv_moves`
        // (0 disables the preview entirely, like upstream). M8-31: pass moves
        // are kept (`coord == None`) and painted as off-board badges.
        let pv_preview = if ctrl.assessment.board_exam_active || guess_active {
            Vec::new()
        } else {
            ctrl.animating_pv
                .as_ref()
                .map(|pv| {
                    pv.iter()
                        .take((ctrl.pv_index + 1).min(ctrl.config.general.anim_pv_moves))
                        .enumerate()
                        .map(|(i, mv)| PvStone {
                            coord: mv.coords,
                            color: mv.player,
                            number: i + 1,
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let next = game.next_player();

        // Hints are suppressed while the policy heatmap is up (badukpan.py:909)
        // or during an active Joseki drill (so the top candidate does not spoil the answer).
        let candidates = if overlays.hints
            && !overlays.policy
            && ctrl.joseki.drill.is_none()
            && !guess_active
        {
            candidate_views(ctrl, 10, true)
        } else {
            Vec::new()
        };

        // Hover ghost stone: pointer over an EMPTY intersection.
        let hover_ghost = if ctrl.edit.active {
            match ctrl.edit.tool {
                crate::actions::EditTool::AutoMove => ctrl
                    .hover_coord
                    .filter(|coord| {
                        size.contains(*coord) && !stones.iter().any(|s| s.coord == *coord)
                    })
                    .map(|coord| (coord, next)),
                crate::actions::EditTool::BlackStone => ctrl
                    .hover_coord
                    .filter(|coord| size.contains(*coord))
                    .map(|coord| (coord, Color::Black)),
                crate::actions::EditTool::WhiteStone => ctrl
                    .hover_coord
                    .filter(|coord| size.contains(*coord))
                    .map(|coord| (coord, Color::White)),
                _ => None,
            }
        } else {
            ctrl.hover_coord
                .filter(|coord| size.contains(*coord) && !stones.iter().any(|s| s.coord == *coord))
                .map(|coord| (coord, next))
        };

        // Pass / game-end center badge (keep raw SGF `W+R` in `Game::end_result()`).
        let lang = ctrl.config.general.parsed_lang();
        let end_badge = game
            .end_result_with_lang(lang)
            .map(|r| crate::i18n::format_end_result(lang, &r))
            .or_else(|| last_move_is_pass.then(|| crate::i18n::tr_inline(lang, "board-pass")));

        // M8-16: territory style from the persisted UI-state extras.
        let ownership_style = OwnershipStyle::from_extra(
            ctrl.config
                .ui_state
                .extra
                .get("ownership_style")
                .unwrap_or(&serde_json::Value::Null),
        );
        // M9-19: colourblind eval palette switch (trainer theme, not the
        // board-wood theme).
        let colourblind = ctrl.config.trainer.theme == "theme:red-green-colourblind";

        let guess_active = ctrl.guess.active;
        let display_mode = if ctrl.edit.active
            || ctrl.dojo.board_mode
            || ctrl.assessment.board_exam_active
        {
            crate::actions::BoardDisplayMode::Normal
        } else {
            ctrl.display_mode
        };
        let (display_stones, display_last_move) = match display_mode {
            crate::actions::BoardDisplayMode::Normal => (stones, last_move),
            crate::actions::BoardDisplayMode::OneColorBlack => (
                stones
                    .into_iter()
                    .map(|mut s| {
                        s.color = Color::Black;
                        s
                    })
                    .collect(),
                last_move,
            ),
            crate::actions::BoardDisplayMode::OneColorWhite => (
                stones
                    .into_iter()
                    .map(|mut s| {
                        s.color = Color::White;
                        s
                    })
                    .collect(),
                last_move,
            ),
            crate::actions::BoardDisplayMode::Blindfold(0) => (Vec::new(), None),
            crate::actions::BoardDisplayMode::Blindfold(keep_n) => {
                let keep_coords: std::collections::HashSet<Coord> = game
                    .tree
                    .nodes_from_root(node_id)
                    .into_iter()
                    .rev()
                    .filter_map(|nid| game.tree.node(nid).primary_move().and_then(|m| m.coords))
                    .take(keep_n as usize)
                    .collect();
                let filtered: Vec<StoneView> = stones
                    .into_iter()
                    .filter(|s| keep_coords.contains(&s.coord))
                    .collect();
                let lm = last_move.filter(|c| keep_coords.contains(c));
                (filtered, lm)
            }
        };
        Self {
            board_size: size,
            rotation: ctrl.rotation,
            show_coords: ctrl.show_coords,
            show_move_numbers: ctrl.show_move_numbers,
            show_children: overlays.show_children && !guess_active,
            show_eval_dots: overlays.eval && !guess_active,
            show_hints: overlays.hints && !overlays.policy && !guess_active,
            show_policy: overlays.policy && !guess_active,
            show_ownership: overlays.ownership && !guess_active,
            stones: if guess_active {
                display_stones
                    .into_iter()
                    .map(|mut s| {
                        s.eval_class = None;
                        s.ownership = None;
                        s
                    })
                    .collect()
            } else {
                display_stones
            },
            last_move: display_last_move,
            marks,
            candidates,
            policy: if guess_active { Vec::new() } else { policy },
            ownership: if guess_active { Vec::new() } else { ownership },
            ghosts,
            pv_preview,
            roi: game.region_of_interest,
            crop: ctrl.active_board_crop(),
            insert_mode: game.insert_mode,
            next_player: next,
            prisoners_black: game.board.prisoners_black,
            prisoners_white: game.board.prisoners_white,
            hover_ghost,
            end_badge,
            dead_marks,
            last_move_is_pass,
            ownership_style,
            teaching_loss: if guess_active {
                Vec::new()
            } else {
                teaching_loss
            },
            loss_marks: if guess_active {
                Vec::new()
            } else {
                loss_marks
            },
            colourblind,
            pass_policy: if guess_active { None } else { pass_policy },
            hint_focus_box: if guess_active {
                ctrl.guess.show_hint_region.then_some(ctrl.guess.hint_box).flatten()
            } else {
                (ctrl.hint.node_id == Some(node_id))
                    .then_some(ctrl.hint.focus_box)
                    .flatten()
            },
            hint_candidates: if !guess_active && ctrl.hint.node_id == Some(node_id) {
                ctrl.hint
                    .candidates
                    .iter()
                    .enumerate()
                    .filter_map(|(i, c)| {
                        c.coord.map(|coord| {
                            let tag = if ctrl.hint.tier == 3 {
                                "★".to_string()
                            } else {
                                (i + 1).to_string()
                            };
                            (coord, tag)
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            },
            joseki_marks: if ctrl.joseki.explore_mode {
                let mut seen = Vec::new();
                let mut marks = Vec::new();
                for m in &ctrl.joseki.matches {
                    for b in &m.branches {
                        let Some(coord) = b.board_coord else {
                            continue;
                        };
                        if !size.contains(coord)
                            || game.board.at(coord).is_some()
                            || seen.contains(&coord)
                        {
                            continue;
                        }
                        let idx = seen.len();
                        if idx >= 12 {
                            break;
                        }
                        seen.push(coord);
                        let label = ((b'A' + idx as u8) as char).to_string();
                        marks.push((coord, label, b.category));
                    }
                    if seen.len() >= 12 {
                        break;
                    }
                }
                marks
            } else if let Some(drill) = &ctrl.joseki.drill {
                let mut marks = Vec::new();
                if let Some(hc) = ctrl.joseki.drill_hint_coord {
                    if size.contains(hc) && game.board.at(hc).is_none() {
                        marks.push((hc, "?".to_string(), kata_core::JosekiCategory::AiModern));
                    }
                } else if drill.step_index == 0
                    && let Some((c0, _, _)) = drill.expected_next().into_iter().next()
                    && size.contains(c0)
                    && game.board.at(c0).is_none()
                {
                    marks.push((c0, "1".to_string(), kata_core::JosekiCategory::AiModern));
                }
                marks
            } else {
                Vec::new()
            },
            guess_marker: if guess_active {
                ctrl.guess.last_guess
            } else {
                None
            },
            display_mode,
        }
    }
}

/// M8-26: PV previewed when hovering a child ghost — the child's move
/// prefixed by its own engine-best continuation
/// (upstream `[move.gtp()] + child.candidate_moves[0]["pv"]`).
fn ghost_pv(tree: &kata_core::GameTree, child: NodeId) -> Vec<Move> {
    let Some(mv) = tree.node(child).primary_move() else {
        return Vec::new();
    };
    let mut pv = vec![mv];
    if let Some(best) = tree.candidate_moves(child).into_iter().next() {
        pv.extend(parse_pv(&best.info.pv, tree.next_player(child)));
    }
    pv
}

/// badukpan.py:652-657: `loss <= 0.5 && realized <= 1.5` counts as no mistake;
/// otherwise the disc area scales with `realized / loss`. `None` (current
/// leaf move) defaults to the full-size disc.
fn realized_dot_scale(loss: f64, realized: Option<f64>) -> f32 {
    let Some(realized) = realized else {
        return 1.0;
    };
    if loss <= 0.5 && realized <= 1.5 {
        0.0
    } else if loss > 0.0 {
        (realized / loss).clamp(0.0, 1.0) as f32
    } else {
        1.0
    }
}

/// SGF marks of a node (delegates to `kata_core::sgf::node_marks`, covering
/// `MA`/`SQ`/`TR`/`CR`/`LB`/`AR`/`LN`/`DD` including compressed point ranges).
pub fn node_marks(tree: &kata_core::GameTree, node: NodeId) -> Vec<kata_core::SgfMark> {
    kata_core::sgf::node_marks(tree, node)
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
    /// Score standard deviation (`NaN` when unavailable).
    pub score_stdev: f64,
    /// Player color who moved to reach this node (`None` on root/setup nodes).
    pub played_color: Option<Color>,
    pub is_current: bool,
}

#[derive(Debug, Clone)]
pub struct GraphViewModel {
    /// One point per node along the path from the root to the current node,
    /// then on through the mainline (`ordered_children`) so the curve still
    /// shows the full game while rewound (upstream graphs the whole line).
    pub points: Vec<GraphPoint>,
    pub current: NodeId,
    pub winrate_perspective_current: bool,
    pub next_player: Color,
}

impl GraphViewModel {
    pub fn build(ctrl: &AppController) -> Self {
        let game = &ctrl.game;
        let mut path = game.tree.nodes_from_root(game.current);
        if !ctrl.guess.active {
            let mut cur = game.current;
            while let Some(&first) = game.tree.ordered_children(cur).first() {
                path.push(first);
                cur = first;
            }
        }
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
                    score_stdev: analysis
                        .root
                        .as_ref()
                        .map_or(f64::NAN, |r| r.score_stdev),
                    played_color: game.tree.node(nid).player(),
                    is_current: nid == game.current,
                }
            })
            .collect();
        Self {
            points,
            current: game.current,
            winrate_perspective_current: ctrl.config.ui_state.winrate_perspective_current,
            next_player: game.next_player(),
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
    pub child_count: usize,
    pub has_note: bool,
    pub is_bookmarked: bool,
    /// True when the node carries an SGF `IT` ("interesting") mark without `TE`/`DO`/`BM`.
    pub manual_interesting: bool,
    /// Optional move annotation (`!!` / `!` / `?!` / `?` / `??`), preferring
    /// manual SGF properties (`TE`/`DO`/`BM`) over AI-derived annotations.
    pub annotation: Option<kata_ai::MoveAnnotation>,
}

#[derive(Debug, Clone)]
pub struct MoveTreeViewModel {
    pub nodes: Vec<TreeNodeView>,
    pub max_depth: usize,
    pub max_row: usize,
    pub current: NodeId,
}

pub(crate) fn apply_move_numbers(
    game: &kata_core::Game,
    node_id: NodeId,
    mode: crate::actions::MoveNumberMode,
    stones: &mut [StoneView],
) {
    let stone_idx: std::collections::HashMap<Coord, usize> = stones
        .iter()
        .enumerate()
        .map(|(i, s)| (s.coord, i))
        .collect();
    apply_move_numbers_indexed(game, node_id, mode, stones, &stone_idx);
}

fn apply_move_numbers_indexed(
    game: &kata_core::Game,
    node_id: NodeId,
    mode: crate::actions::MoveNumberMode,
    stones: &mut [StoneView],
    stone_idx: &std::collections::HashMap<Coord, usize>,
) {
    let path = game.tree.nodes_from_root(node_id);
    let mut reset_idx = 0usize;
    let mut reset_val = 1u32;
    for (i, &nid) in path.iter().enumerate() {
        if let Some(mn) = game
            .tree
            .node(nid)
            .get_property("MN")
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|&v| v >= 1)
        {
            reset_idx = i;
            reset_val = mn;
        }
    }
    let mut numbered: Vec<(Coord, u32)> = Vec::new();
    let mut running = reset_val;
    for &nid in path.iter().skip(reset_idx) {
        if let Some(coord) = game.tree.node(nid).primary_move().and_then(|m| m.coords) {
            numbered.push((coord, running));
            running += 1;
        }
    }
    let start = match mode {
        crate::actions::MoveNumberMode::All => 0,
        crate::actions::MoveNumberMode::Last(n) => numbered.len().saturating_sub(n as usize),
        crate::actions::MoveNumberMode::FromBranch => {
            let branch_idx = path
                .iter()
                .enumerate()
                .skip(reset_idx)
                .rev()
                .find_map(|(i, &nid)| {
                    let parent = game.tree.node(nid).parent?;
                    (game.tree.node(parent).children.len() > 1).then_some(i)
                });
            if let Some(bi) = branch_idx {
                let mut skip_n = 0usize;
                for &nid in path.iter().take(bi).skip(reset_idx) {
                    if game
                        .tree
                        .node(nid)
                        .primary_move()
                        .and_then(|m| m.coords)
                        .is_some()
                    {
                        skip_n += 1;
                    }
                }
                // Renumber starting from 1 at the branch point itself.
                for (stone_num_idx, (coord, _)) in numbered.iter().skip(skip_n).enumerate() {
                    if let Some(&si) = stone_idx.get(coord) {
                        stones[si].number = Some((stone_num_idx + 1) as u32);
                    }
                }
                return;
            }
            0
        }
    };
    for (coord, num) in numbered.into_iter().skip(start) {
        if let Some(&si) = stone_idx.get(&coord) {
            stones[si].number = Some(num);
        }
    }
}

fn manual_move_annotation(node: &kata_core::GameNode) -> Option<kata_ai::MoveAnnotation> {
    if let Some(v) = node.get_property("TE") {
        if v.trim() == "2" {
            return Some(kata_ai::MoveAnnotation::Brilliant);
        }
        return Some(kata_ai::MoveAnnotation::Good);
    }
    if node.get_property("DO").is_some() {
        return Some(kata_ai::MoveAnnotation::Inaccuracy);
    }
    if let Some(v) = node.get_property("BM") {
        if v.trim() == "2" {
            return Some(kata_ai::MoveAnnotation::Blunder);
        }
        return Some(kata_ai::MoveAnnotation::Mistake);
    }
    None
}

impl MoveTreeViewModel {
    pub fn build(ctrl: &AppController) -> Self {
        let anns = kata_ai::annotate_game(
            &ctrl.game.tree,
            &kata_ai::AnnotationThresholds::default(),
        );
        Self::build_with_annotations(ctrl, &anns)
    }

    pub fn build_with_annotations(
        ctrl: &AppController,
        annotations: &[kata_ai::AnnotatedMove],
    ) -> Self {
        let tree = &ctrl.game.tree;
        let current_path: std::collections::HashSet<NodeId> = ctrl
            .game
            .tree
            .nodes_from_root(ctrl.game.current)
            .into_iter()
            .collect();
        let annotation_map: std::collections::HashMap<NodeId, kata_ai::MoveAnnotation> =
            annotations
                .iter()
                .filter(|a| a.annotation != kata_ai::MoveAnnotation::Normal)
                .map(|a| (a.node_id, a.annotation))
                .collect();
        let guess_active = ctrl.guess.active;
        let mut nodes = Vec::with_capacity(if guess_active {
            current_path.len()
        } else {
            tree.nodes.len()
        });
        let mut next_free_row: usize = 0;
        // Iterative DFS: (node, row, is-mainline). The first (main) child
        // keeps the parent's row; variations fan out into fresh rows below
        // everything allocated so far.
        let mut stack = vec![(tree.root, 0usize, true)];
        while let Some((nid, row, mainline_here)) = stack.pop() {
            if guess_active && !current_path.contains(&nid) {
                continue;
            }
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
                child_count: node.children.len(),
                has_note: !node.note.trim().is_empty()
                    || node
                        .get_property("N")
                        .is_some_and(|s| !s.trim().is_empty()),
                is_bookmarked: node
                    .get_property(crate::controller::SGF_BOOKMARK_PROP)
                    .is_some_and(|v| !v.is_empty()),
                manual_interesting: manual_move_annotation(node).is_none()
                    && node.get_property("IT").is_some(),
                annotation: manual_move_annotation(node)
                    .or_else(|| annotation_map.get(&nid).copied()),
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

/// Phase D: side-by-side comparison between Draft line and Actual / AI best.
#[derive(Debug, Clone, PartialEq)]
pub struct DraftComparisonView {
    pub origin_depth: usize,
    pub current_depth: usize,
    pub actual_move_gtp: Option<String>,
    pub actual_score_lead: Option<f64>,
    pub draft_score_lead: Option<f64>,
    pub delta_vs_actual: Option<f64>,
    pub ai_best_gtp: Option<String>,
    pub ai_best_score_lead: Option<f64>,
    pub delta_vs_ai: Option<f64>,
}

impl DraftComparisonView {
    pub fn build(ctrl: &AppController) -> Option<Self> {
        if !ctrl.game.is_in_draft()
            || ctrl.joseki.drill.is_some()
            || ctrl.joseki.explore_mode
            || ctrl.dojo.board_mode
            || ctrl.assessment.board_exam_active
        {
            return None;
        }
        let origin = ctrl.game.draft_origin_info()?;
        let cur_node = ctrl.game.tree.node(ctrl.game.current);
        let draft_score = cur_node.analysis.score();
        let delta_vs_actual = match (draft_score, origin.actual_score_lead) {
            (Some(d), Some(a)) => Some(d - a),
            _ => None,
        };
        let delta_vs_ai = match (draft_score, origin.ai_best_score_lead) {
            (Some(d), Some(b)) => Some(d - b),
            _ => None,
        };
        Some(Self {
            origin_depth: origin.origin_depth,
            current_depth: cur_node.depth,
            actual_move_gtp: origin.actual_move_gtp,
            actual_score_lead: origin.actual_score_lead,
            draft_score_lead: draft_score,
            delta_vs_actual,
            ai_best_gtp: origin.ai_best_gtp,
            ai_best_score_lead: origin.ai_best_score_lead,
            delta_vs_ai,
        })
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
    pub winrate: String,
    pub pv: String,
    pub pv_moves: Vec<Move>,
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
    /// Formatted analysis detail (`Game::format_comment_lang`).
    pub detail_comment: String,
    // --- Phase A additions ---
    pub in_draft: bool,
    pub can_undo_delete_branch: bool,
    pub eval_settled: bool,
    pub current_annotation: Option<kata_ai::MoveAnnotation>,
    pub winrate_perspective_current: bool,
}

impl InfoViewModel {
    pub fn build(ctrl: &AppController) -> Self {
        let anns = kata_ai::annotate_game(
            &ctrl.game.tree,
            &kata_ai::AnnotationThresholds::default(),
        );
        Self::build_with_annotations(ctrl, &anns, true)
    }

    pub fn build_with_annotations(
        ctrl: &AppController,
        annotations: &[kata_ai::AnnotatedMove],
        include_details: bool,
    ) -> Self {
        let game = &ctrl.game;
        let node = game.tree.node(game.current);
        let analysis = &node.analysis;
        let next = game.next_player();
        let cur_persp = ctrl.config.ui_state.winrate_perspective_current;
        let candidates = candidate_views(ctrl, 5, false)
            .into_iter()
            .map(|c| {
                let pv_text =
                    c.pv.iter()
                        .take(6)
                        .filter_map(|m| m.coords.map(crate::board_geometry::gtp_label))
                        .collect::<Vec<_>>()
                        .join(",");
                // Perspective toggle: Black (default) vs current player to move.
                let wr = if cur_persp && next == Color::White {
                    1.0 - c.winrate
                } else {
                    c.winrate
                };
                CandidateLine {
                    label: c
                        .coord
                        .map(crate::board_geometry::gtp_label)
                        .unwrap_or_else(|| "pass".into()),
                    coord: c.coord,
                    visits: format_visits(c.visits),
                    score: c.score_delta_text.clone(),
                    winrate: format!("{:.1}%", wr * 100.0),
                    pv: pv_text,
                    pv_moves: c.pv.clone(),
                    eval_class: c.eval_class,
                }
            })
            .collect();
        let busy = ctrl
            .engine
            .as_ref()
            .is_some_and(|e| e.queries_remaining() > 0 || !e.is_idle());
        let detail_comment = game.format_comment_lang(
            game.current,
            GameCommentOptions {
                sgf: true,
                teach: true,
                details: include_details,
            },
            ctrl.config.general.parsed_lang(),
        );
        let visits = analysis.root_visits();
        let current_annotation = annotations
            .iter()
            .find(|a| a.node_id == game.current)
            .map(|a| a.annotation)
            .filter(|&a| a != kata_ai::MoveAnnotation::Normal);
        Self {
            move_number: node.depth,
            next_player: next,
            score_lead: analysis.score(),
            winrate: analysis.winrate(),
            visits,
            queries_remaining: ctrl.queries_remaining,
            engine_busy: busy,
            candidates,
            note: node.note.clone(),
            ai_thoughts: node.ai_thoughts.clone(),
            status: ctrl.status_message.clone(),
            detail_comment,
            in_draft: game.is_in_draft(),
            can_undo_delete_branch: ctrl.last_deleted_branch.is_some(),
            eval_settled: ctrl.is_eval_settled(visits),
            current_annotation,
            winrate_perspective_current: cur_persp,
        }
    }
}
