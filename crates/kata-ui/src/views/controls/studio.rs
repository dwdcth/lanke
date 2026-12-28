//! The right resizable studio panel: side-by-side player cards, the
//! horizontal move tree strip, the dual-curve graph, the stats strip and the
//! Info | Candidates | Notes tab card. Compact enough that everything shows
//! at 1360x860 without scrolling away.
//!
//! M9-46/M10-21: the graph / stats / info sections are collapsible panels
//! (upstream `CollapsablePanel`, panels.py:210-347) whose open/closed state
//! and per-panel options persist to `ui_state.extra["panels"]` in the
//! upstream `["open", {option: bool}]` shape (controlspanel.py:31-38).

use cpui::{IconName, Style, Ui};
use kata_core::{AppMode, GameCommentOptions, Lang};

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::{badge_pill, format_clock, panel_card_style, stat_card};
use crate::i18n::{tr_key, tr_ui};
use crate::view_model::InfoViewModel;

/// Upstream panel ids (gui.kv `CollapsablePanel` ids) used as the
/// `ui_state.extra["panels"]` keys.
pub(crate) const PANEL_GRAPH: &str = "graph_panel";
pub(crate) const PANEL_STATS: &str = "stats_panel";
pub(crate) const PANEL_NOTES: &str = "notes_panel";

/// Read a panel's open/closed state (M9-46). Missing or malformed entries
/// default to open, matching upstream `state = OptionProperty("open")`.
pub(crate) fn panel_open(ctrl: &AppController, id: &str) -> bool {
    ctrl.config
        .ui_state
        .extra
        .get("panels")
        .and_then(|panels| panels.get(id))
        .and_then(|entry| entry.as_array())
        .and_then(|entry| entry.first())
        .and_then(|state| state.as_str())
        .is_none_or(|state| state != "closed")
}

/// Read one per-panel boolean option (upstream `option_state` dict).
pub(crate) fn panel_option(ctrl: &AppController, id: &str, key: &str) -> Option<bool> {
    ctrl.config
        .ui_state
        .extra
        .get("panels")
        .and_then(|panels| panels.get(id))
        .and_then(|entry| entry.as_array())
        .and_then(|entry| entry.get(1))
        .and_then(|options| options.get(key))
        .and_then(|value| value.as_bool())
}

/// Persist a panel's state as `["open"|"closed", {option: bool}]` and write
/// the config file (upstream `save_ui_state`, controlspanel.py:32-40).
pub(crate) fn save_panel_state(
    ctrl: &mut AppController,
    id: &str,
    open: bool,
    options: &[(&str, bool)],
) {
    let opts = options
        .iter()
        .map(|(k, v)| ((*k).to_string(), serde_json::Value::Bool(*v)))
        .collect::<serde_json::Map<String, serde_json::Value>>();
    let entry = serde_json::Value::Array(vec![
        serde_json::Value::String(if open { "open" } else { "closed" }.to_string()),
        serde_json::Value::Object(opts),
    ]);
    let panels = ctrl
        .config
        .ui_state
        .extra
        .entry("panels".to_string())
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    if let Some(obj) = panels.as_object_mut() {
        obj.insert(id.to_string(), entry);
        ctrl.persist_config();
    }
}

/// Compact collapse/expand chevron for the collapsible panels (M10-21).
pub(crate) fn collapse_chevron(ui: &mut Ui<'_>, open: bool, tip: &str) -> bool {
    ui.button("")
        .icon(if open {
            IconName::ChevronUp
        } else {
            IconName::ChevronDown
        })
        .small()
        .ghost()
        .tooltip(tip)
        .clicked()
}

/// The right studio panel (resizable 340..480px from the app shell).
pub fn studio_panel(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    ui.container(panel_card_style(&t).w_fill().h_fill().p(8).gap(6))
        .children(|ui| {
            ui.scroll().w_fill().h_fill().gap(6).children(|ui| {
                // Dedicated Dojo solver workspace while solving on the main board.
                if ctrl.dojo.board_mode && ctrl.dojo.active_problem.is_some() {
                    dojo_studio_panel(ui, ctrl, state);
                    return;
                }
                // Dedicated Joseki drill or exploration banner when active.
                if ctrl.joseki.drill.is_some() {
                    joseki_drill_banner(ui, ctrl, state);
                } else if ctrl.joseki.explore_mode {
                    joseki_explore_banner(ui, ctrl, state);
                }
                // 1. Side-by-side player cards (equal 2-column grid, stretched height).
                ui.container(Style::grid_cols(2).gap(6).items_stretch())
                    .children(|ui| {
                        player_card(ui, ctrl, state, kata_core::Color::Black);
                        player_card(ui, ctrl, state, kata_core::Color::White);
                    });
                // 1b. Phase D: side-by-side Draft vs Actual / AI comparison bar.
                if let Some(cmp) = crate::view_model::DraftComparisonView::build(ctrl) {
                    draft_comparison_bar(ui, ctrl, &cmp);
                }
                // 2. Horizontal interactive move tree.
                let tree_vm = crate::view_model::MoveTreeViewModel::build(ctrl);
                crate::views::movetree::declare(
                    ui,
                    ctrl,
                    tree_vm,
                    &mut state.tree,
                    &mut state.modals,
                );
                // 3. Dual-curve graph (collapsible, M10-21).
                let graph_vm = crate::view_model::GraphViewModel::build(ctrl);
                crate::views::graph::declare(ui, ctrl, graph_vm, &mut state.graph);
                // 4. Stats strip (collapsible, M10-21).
                stats_panel(ui, ctrl);
                // 5. Info / Candidates / Notes tabs (collapsible, M10-21).
                tabbed_card(ui, ctrl, state);
            });
        });
}

fn dojo_studio_panel(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let Some(prob) = ctrl.dojo.active_problem.clone() else {
        return;
    };
    let total = ctrl.dojo.problems.len();
    let cur_idx = ctrl
        .dojo
        .problems
        .iter()
        .position(|p| p.id == prob.id)
        .unwrap_or(0);
    let prev_id = if total > 1 {
        let idx = if cur_idx == 0 { total - 1 } else { cur_idx - 1 };
        Some(ctrl.dojo.problems[idx].id.clone())
    } else {
        None
    };
    let next_id = if total > 1 {
        Some(ctrl.dojo.problems[(cur_idx + 1) % total].id.clone())
    } else {
        None
    };

    // Header row.
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        badge_pill(
            ui,
            &tr_ui(lang, "dojo:studio_badge"),
            t.accent,
            t.foreground,
        );
        if total > 0 {
            ui.text(format!("{}/{}", cur_idx + 1, total))
                .text_sm()
                .mono()
                .muted();
        }
        ui.spacer();
        if ui
            .button(tr_ui(lang, "dojo:problems"))
            .icon(IconName::FileText)
            .small()
            .clicked()
        {
            state.modals.request(crate::views::modals::ModalId::Dojo);
        }
        if ui
            .button(tr_ui(lang, "dojo:exit"))
            .small()
            .clicked()
        {
            state.dojo_hint_problem = None;
            ctrl.dispatch(UserAction::SetDojoBoardMode(false));
        }
    });

    // Problem info card.
    ui.container(
        Style::column()
            .w_fill()
            .p(10)
            .gap(6)
            .bg(t.muted)
            .border(1, t.border)
            .rounded(t.radius),
    )
    .children(|ui| {
        ui.text(prob.title.clone()).text_sm().font_semibold();
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            badge_pill(ui, prob.topic.label_zh(), t.accent, t.foreground);
            ui.text(prob.rank_label.clone()).text_sm().mono();
            ui.spacer();
            ui.text(format!(
                "{}×{} · {} {}",
                prob.board_size.x,
                prob.board_size.y,
                tr_ui(lang, "dojo:first"),
                if prob.first_player == kata_core::Color::Black {
                    tr_ui(lang, "dojo:color_black")
                } else {
                    tr_ui(lang, "dojo:color_white")
                }
            ))
            .text_size(11.0)
            .mono()
            .muted();
        });
        if !prob.source_note.is_empty() {
            ui.text(prob.source_note.clone()).text_size(11.0).muted();
        }
        if let Some(brief) = prob.lesson_brief.clone() {
            ui.container(
                Style::column()
                    .w_fill()
                    .p(8)
                    .gap(2)
                    .bg(t.accent.alpha(0.10))
                    .border(1, t.accent.alpha(0.45))
                    .rounded(t.radius_sm),
            )
            .children(|ui| {
                ui.text(tr_ui(lang, "dojo:lesson_brief_title"))
                    .text_size(11.0)
                    .font_semibold()
                    .text_color(t.accent);
                ui.text(brief).text_sm();
            });
        }
        ui.text(tr_ui(lang, "dojo:board_click_hint"))
            .text_sm()
            .text_color(t.accent);
    });

    // Verdict / status card.
    if ctrl.dojo.judging {
        badge_pill(ui, &tr_ui(lang, "dojo:judging"), t.warning, t.foreground);
    }
    if let Some(err) = ctrl.dojo.last_error.clone() {
        ui.container(
            Style::row()
                .w_fill()
                .p(8)
                .bg(t.danger.alpha(0.12))
                .border(1, t.danger.alpha(0.45))
                .rounded(t.radius_sm),
        )
        .children(|ui| {
            ui.text(err).text_sm().text_color(t.danger);
        });
    }
    if let Some(verdict) = ctrl.dojo.last_verdict.clone() {
        let (badge, col, note) = match verdict {
            kata_ai::DojoVerdict::Solved { note_zh } => {
                (tr_ui(lang, "dojo:verdict_solved"), t.success, note_zh)
            }
            kata_ai::DojoVerdict::Continue { note_zh, .. } => {
                (tr_ui(lang, "dojo:verdict_continue"), t.accent, note_zh)
            }
            kata_ai::DojoVerdict::Ko { note_zh, .. } => {
                (tr_ui(lang, "dojo:verdict_ko"), t.warning, note_zh)
            }
            kata_ai::DojoVerdict::Failed { note_zh, .. } => {
                (tr_ui(lang, "dojo:verdict_failed"), t.danger, note_zh)
            }
        };
        ui.container(
            Style::column()
                .w_fill()
                .p(10)
                .gap(4)
                .bg(col.alpha(0.12))
                .border(1, col.alpha(0.5))
                .rounded(t.radius),
        )
        .children(|ui| {
            badge_pill(ui, &badge, col, t.foreground);
            ui.text(note).text_sm();
            if matches!(
                ctrl.dojo.last_verdict,
                Some(kata_ai::DojoVerdict::Solved { .. })
            ) && ui
                .button(tr_ui(lang, "dojo:master_and_next"))
                .icon(IconName::Play)
                .small()
                .primary()
                .clicked()
            {
                state.dojo_hint_problem = None;
                ctrl.dispatch(UserAction::MasterAndNextDojoProblem);
            }
        });
    }

    // Actions row: Reset / Prev / Next / Hint toggle.
    let hint_open = state.dojo_hint_problem.as_deref() == Some(prob.id.as_str());
    ui.flow().gap(6).children(|ui| {
        if ui
            .button(tr_ui(lang, "dojo:reset"))
            .icon(IconName::RotateCcw)
            .small()
            .clicked()
        {
            ctrl.dispatch(UserAction::ResetDojoProblem);
        }
        if ui
            .button(tr_ui(lang, "dojo:prev"))
            .small()
            .disabled(prev_id.is_none())
            .clicked()
            && let Some(id) = prev_id
        {
            state.dojo_hint_problem = None;
            ctrl.dispatch(UserAction::OpenDojoProblem(id));
        }
        if ui
            .button(tr_ui(lang, "dojo:next"))
            .small()
            .disabled(next_id.is_none())
            .clicked()
            && let Some(id) = next_id
        {
            state.dojo_hint_problem = None;
            ctrl.dispatch(UserAction::OpenDojoProblem(id));
        }
        if ui
            .button(tr_ui(
                lang,
                if hint_open {
                    "dojo:hide_hint"
                } else {
                    "dojo:show_hint"
                },
            ))
            .icon(IconName::Sparkle)
            .small()
            .clicked()
        {
            state.dojo_hint_problem = if hint_open {
                None
            } else {
                Some(prob.id.clone())
            };
        }
    });

    if hint_open
        && let Some(tree) = &ctrl.dojo.active_tree
    {
        let cur = ctrl.dojo.active_node;
        let next_moves: Vec<(kata_core::Coord, String)> = tree
            .node(cur)
            .children
            .iter()
            .filter_map(|&cid| {
                let mv = tree.node(cid).primary_move()?;
                Some((mv.coords?, mv.to_gtp()))
            })
            .collect();
        if !next_moves.is_empty() {
            ui.container(
                Style::column()
                    .w_fill()
                    .p(8)
                    .gap(4)
                    .bg(t.muted)
                    .border(1, t.border)
                    .rounded(t.radius_sm),
            )
            .children(|ui| {
                ui.flow().gap(6).children(|ui| {
                    ui.text(tr_ui(lang, "dojo:try_moves")).text_sm().muted();
                    for (coord, gtp) in next_moves {
                        ui.key(format!("st-dojo-mv-{gtp}"), |ui| {
                            if ui.button(gtp).small().clicked() {
                                ctrl.dispatch(UserAction::PlayDojoMove(coord));
                            }
                        });
                    }
                });
            });
        }
    }

    // SM-2 rating card.
    ui.container(
        Style::column()
            .w_fill()
            .p(10)
            .gap(6)
            .bg(t.muted)
            .border(1, t.border)
            .rounded(t.radius),
    )
    .children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(tr_ui(lang, "dojo:srs_rate"))
                .text_sm()
                .font_semibold();
            ui.spacer();
            let due_text = tr_ui(lang, "dojo:due_badge")
                .replace("{n}", &ctrl.dojo.due_count.to_string());
            ui.text(format!("EF {:.2} · {due_text}", prob.srs.ease_factor))
                .text_size(11.0)
                .mono()
                .muted();
        });
        ui.flow().gap(6).children(|ui| {
            for rating in [
                kata_core::ReviewRating::Again,
                kata_core::ReviewRating::Hard,
                kata_core::ReviewRating::Good,
                kata_core::ReviewRating::Easy,
            ] {
                ui.key(format!("st-dojo-rate-{}", rating.label_zh()), |ui| {
                    if ui.button(rating.label_zh()).small().clicked() {
                        ctrl.dispatch(UserAction::RateDojoProblem(rating));
                    }
                });
            }
        });
    });
}

fn joseki_drill_banner(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let Some((family, step_index, total_steps, mistakes, completed)) =
        ctrl.joseki.drill.as_ref().map(|d| {
            (
                d.family.clone(),
                d.step_index,
                d.sequence.len(),
                d.mistakes,
                d.completed,
            )
        })
    else {
        return;
    };
    let feedback = ctrl.joseki.drill_feedback.clone();
    let fb_col = if completed {
        t.success
    } else if feedback.contains("偏离") {
        t.danger
    } else {
        t.accent
    };
    ui.container(
        Style::column()
            .w_fill()
            .p(8)
            .gap(6)
            .bg(t.accent.alpha(0.10))
            .border(1, t.accent)
            .rounded(t.radius),
    )
    .children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            badge_pill(
                ui,
                &tr_ui(lang, "joseki:drill_badge"),
                t.accent,
                t.foreground,
            );
            ui.text(family.clone()).text_sm().font_semibold().truncate();
            ui.spacer();
            ui.text(format!(
                "{}: {step_index}/{total_steps} · {}: {mistakes}",
                tr_ui(lang, "joseki:drill_progress"),
                tr_ui(lang, "joseki:drill_mistakes")
            ))
            .text_size(11.0)
            .mono()
            .muted();
        });
        if step_index == 0 {
            ui.text(tr_ui(lang, "joseki:drill_start_hint"))
                .text_sm()
                .text_color(t.accent);
        }
        if !feedback.is_empty() {
            ui.text(feedback).text_sm().text_color(fb_col);
        }
        ui.flow().gap(6).children(|ui| {
            if !completed
                && ui
                    .button(tr_ui(lang, "joseki:drill_hint_btn"))
                    .icon(IconName::Sparkle)
                    .small()
                    .primary()
                    .clicked()
            {
                ctrl.dispatch(UserAction::ShowJosekiDrillHint);
            }
            if ui
                .button(tr_ui(lang, "joseki:drill_retry"))
                .icon(IconName::RotateCcw)
                .small()
                .clicked()
            {
                ctrl.dispatch(UserAction::StartJosekiDrill(Some(family)));
            }
            if ui
                .button(tr_ui(lang, "joseki:open_library"))
                .icon(IconName::Bookmark)
                .small()
                .clicked()
            {
                state.modals.request(crate::views::modals::ModalId::Joseki);
            }
            if ui
                .button(tr_ui(lang, "joseki:drill_stop"))
                .small()
                .clicked()
            {
                ctrl.dispatch(UserAction::StopJosekiDrill);
            }
        });
    });
}

fn joseki_explore_banner(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let title = ctrl.joseki.explore_title.clone();
    let size = ctrl.game.tree.board_size;
    let matches = ctrl.joseki.matches.clone();
    // Collect lettered branch entries mirroring `BoardViewModel::build`.
    let mut seen_coords: Vec<kata_core::Coord> = Vec::new();
    let mut lettered: Vec<(String, kata_core::Coord, kata_core::Color, kata_core::JosekiCategory, String)> =
        Vec::new();
    for m in &matches {
        for b in &m.branches {
            let Some(coord) = b.board_coord else {
                continue;
            };
            if !size.contains(coord)
                || ctrl.game.board.at(coord).is_some()
                || seen_coords.contains(&coord)
            {
                continue;
            }
            let idx = seen_coords.len();
            if idx >= 12 {
                break;
            }
            seen_coords.push(coord);
            lettered.push((
                ((b'A' + idx as u8) as char).to_string(),
                coord,
                b.color,
                b.category,
                b.label.clone(),
            ));
        }
        if seen_coords.len() >= 12 {
            break;
        }
    }

    ui.container(
        Style::column()
            .w_fill()
            .p(8)
            .gap(6)
            .bg(t.accent.alpha(0.10))
            .border(1, t.accent)
            .rounded(t.radius),
    )
    .children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            badge_pill(
                ui,
                &tr_ui(lang, "joseki:explore_badge"),
                t.accent,
                t.foreground,
            );
            ui.text(title).text_sm().font_semibold().truncate();
        });
        ui.flow().gap(6).children(|ui| {
            if ui
                .button(tr_ui(lang, "joseki:explore_back"))
                .icon(IconName::RotateCcw)
                .small()
                .clicked()
            {
                ctrl.dispatch(UserAction::Undo(1));
            }
            if ui
                .button(tr_ui(lang, "joseki:ai_health"))
                .icon(IconName::Sparkle)
                .small()
                .disabled(ctrl.joseki.health_checking)
                .clicked()
            {
                ctrl.dispatch(UserAction::AnalyzeJosekiBranches);
            }
            if ui
                .button(tr_ui(lang, "joseki:open_library"))
                .icon(IconName::Bookmark)
                .small()
                .clicked()
            {
                state.modals.request(crate::views::modals::ModalId::Joseki);
            }
            if ui
                .button(tr_ui(lang, "joseki:explore_exit"))
                .small()
                .primary()
                .clicked()
            {
                ctrl.dispatch(UserAction::StopJosekiExplore);
            }
        });
        if lettered.is_empty() {
            ui.text(tr_ui(lang, "joseki:empty")).text_sm().muted();
        } else {
            for (bi, (letter, coord, color, category, label)) in lettered.into_iter().enumerate() {
                let gtp = kata_core::Move::play(color, coord.x, coord.y).to_gtp();
                let col = match category {
                    kata_core::JosekiCategory::Standard => t.success,
                    kata_core::JosekiCategory::AiModern => t.accent,
                    kata_core::JosekiCategory::Variation => t.warning,
                    kata_core::JosekiCategory::Trick => t.danger,
                };
                ui.key(format!("st-exp-b-{letter}-{bi}"), |ui| {
                    ui.row().w_fill().gap(4).items_center().children(|ui| {
                        badge_pill(ui, &letter, col, t.foreground);
                        if ui.button(gtp).small().clicked() {
                            ctrl.dispatch(UserAction::PlayJosekiBranch(coord));
                        }
                        badge_pill(ui, category.label_zh(), col, t.foreground);
                        ui.text(label).text_size(11.0).truncate();
                        if ctrl.config.joseki.show_ai_delta
                            && let Some(&delta) = ctrl.joseki.live_deltas.get(&coord)
                        {
                            ui.spacer();
                            let dcol = if delta >= -0.5 {
                                t.success
                            } else if delta >= -2.0 {
                                t.warning
                            } else {
                                t.danger
                            };
                            ui.text(format!("{delta:+.1}"))
                                .text_size(11.0)
                                .mono()
                                .text_color(dcol);
                        }
                    });
                });
            }
        }
    });
}

fn draft_comparison_bar(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    cmp: &crate::view_model::DraftComparisonView,
) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let fmt_opt = |v: Option<f64>| v.map(|x| format!("{x:+.1}")).unwrap_or_else(|| "-".into());
    ui.container(
        Style::column()
            .w_fill()
            .p(6)
            .gap(4)
            .bg(t.accent.alpha(0.12))
            .border(1, t.accent)
            .rounded(t.radius_sm),
    )
    .children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            badge_pill(ui, &tr_ui(lang, "draft:compare_badge"), t.accent, t.foreground);
            ui.text(format!("#{} → #{}", cmp.origin_depth, cmp.current_depth))
                .text_size(11.0)
                .mono()
                .muted();
            ui.spacer();
            if ui
                .button(tr_ui(lang, "draft:exit_restore"))
                .icon(IconName::RotateCcw)
                .small()
                .clicked()
            {
                ctrl.dispatch(UserAction::ToggleDraftMode);
            }
        });
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text(format!(
                "{}: {}",
                tr_ui(lang, "draft:actual_score"),
                fmt_opt(cmp.actual_score_lead)
            ))
            .text_size(11.0)
            .mono();
            ui.text(format!(
                "{}: {} ({})",
                tr_ui(lang, "draft:cur_score"),
                fmt_opt(cmp.draft_score_lead),
                fmt_opt(cmp.delta_vs_actual)
            ))
            .text_size(11.0)
            .mono();
            if let Some(gtp) = &cmp.ai_best_gtp {
                ui.text(format!(
                    "{}: {gtp} ({})",
                    tr_ui(lang, "draft:ai_best"),
                    fmt_opt(cmp.delta_vs_ai)
                ))
                .text_size(11.0)
                .mono()
                .muted();
            }
        });
    });
}

fn player_card(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    color: kata_core::Color,
) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let active = ctrl.game.next_player() == color;
    let card = Style::column()
        .w_fill()
        .h_fill()
        .min_w(0.0)
        .p(6)
        .gap(4)
        .bg(if active {
            t.accent.alpha(0.10)
        } else {
            t.muted
        })
        .border(1, if active { t.accent } else { t.border })
        .rounded(t.radius);
    ui.container(card).children(|ui| {
        ui.row().gap(4).children(|ui| {
            let stone = match color {
                kata_core::Color::Black => cpui::Color::hex(0x1A1A1E),
                kata_core::Color::White => cpui::Color::hex(0xF4F2EC),
            };
            let ring = if active { t.accent } else { t.border_strong };
            ui.canvas(16, 16).pointer_events_none().paint(move |p| {
                p.circle((8.0, 8.0), 6.5, 1.8, ring);
                p.circle((8.0, 8.0), 5.0, 1.0, stone);
            });
            ui.text(if color == kata_core::Color::Black {
                tr_ui(lang, "black_player")
            } else {
                tr_ui(lang, "white_player")
            })
            .text_sm()
            .font_semibold();
            let info = ctrl.game.player_info(color).clone();
            let kind_label = if info.is_being_taught() {
                tr_ui(lang, "teach_short")
            } else if info.is_ai() {
                tr_key(lang, "player:ai")
            } else {
                tr_key(lang, "player:human")
            };
            badge_pill(ui, &kind_label, t.muted_foreground, t.foreground);
        });
        // M9-34 / Phase D: inline editable player name (PB/PW).
        let info = ctrl.game.player_info(color).clone();
        if state.editing_player == Some(color) {
            ui.row().w_fill().gap(4).items_center().children(|ui| {
                ui.text_input(&mut state.player_name_draft)
                    .w_fill()
                    .placeholder(tr_ui(lang, "player:name_hint"));
                if ui.button(tr_ui(lang, "save")).small().primary().clicked() {
                    let next_name = state.player_name_draft.trim().to_string();
                    state.editing_player = None;
                    ctrl.dispatch(UserAction::RenamePlayer {
                        color,
                        name: next_name,
                    });
                }
                if ui.button(tr_ui(lang, "cancel")).small().ghost().clicked() {
                    state.editing_player = None;
                }
            });
        } else {
            ui.row().w_fill().gap(4).items_center().children(|ui| {
                let shown = if info.name.is_empty() {
                    "-".to_string()
                } else {
                    info.name.clone()
                };
                ui.text(shown).text_sm().truncate();
                ui.spacer();
                if ui
                    .button("")
                    .icon(IconName::Edit)
                    .small()
                    .ghost()
                    .tooltip(tr_ui(lang, "player:rename_tip"))
                    .clicked()
                {
                    state.editing_player = Some(color);
                    state.player_name_draft = info.name.clone();
                }
            });
        }
        ui.row().gap(4).children(|ui| {
            ui.text(ctrl.player_rank_label(color)).text_sm().muted();
            ui.spacer();
            ui.text(format!(
                "{} {}",
                tr_ui(lang, "captures"),
                prisoners_of(ctrl, color)
            ))
            .text_sm()
            .muted();
        });
        // Type switch (dispatches player updates).
        let current_info = ctrl.game.player_info(color).clone();
        let mut kind = kind_of(ctrl, color);
        let changed = ui.segmented(&mut kind).small().w_fill().children(|group| {
            group.item(0, tr_key(lang, "player:human"));
            group.item(1, tr_ui(lang, "teach_short"));
            group.item(2, tr_key(lang, "player:ai"));
        });
        if changed && kind != kind_of(ctrl, color) {
            let (player_type, subtype) = match kind {
                1 => (kata_core::PlayerType::Human, "game:teach".to_string()),
                2 => {
                    let strat = if current_info.subtype.starts_with("ai:") {
                        current_info.subtype.clone()
                    } else {
                        ctrl.config.ui_state.ai_strategy.clone()
                    };
                    (kata_core::PlayerType::Ai, strat)
                }
                _ => (kata_core::PlayerType::Human, "game:normal".to_string()),
            };
            ctrl.dispatch(UserAction::UpdatePlayer {
                color,
                player_type,
                subtype,
            });
        }
        // Per-player localized AI strategy dropdown when set to AI.
        if current_info.is_ai() {
            let metadata = ctrl.ai_registry.list_metadata();
            if !metadata.is_empty() {
                let options: Vec<(String, String)> = metadata
                    .iter()
                    .map(|m| (m.key.to_string(), kata_core::tr(lang, m.key)))
                    .collect();
                let current_key = if metadata.iter().any(|m| m.key == current_info.subtype) {
                    current_info.subtype.clone()
                } else {
                    "ai:default".to_string()
                };
                let mut selected = current_key.clone();
                ui.key(format!("player-ai-{}", color.as_str()), |ui| {
                    ui.select(&mut selected, &options).small().w_fill();
                });
                if selected != current_key {
                    ctrl.config.ui_state.ai_strategy = selected.clone();
                    ctrl.persist_config();
                    ctrl.dispatch(UserAction::UpdatePlayer {
                        color,
                        player_type: kata_core::PlayerType::Ai,
                        subtype: selected,
                    });
                }
            }
        }
        // Push clock row to bottom so both cards align flush when one shows the AI selector.
        ui.spacer();
        // Clock + pause control (M9-43/M9-48: pause button by the timer,
        // upstream theme.py:228 / __main__.py:784-785).
        let clock = &ctrl.clocks[color.index()];
        let in_play = ctrl.mode == AppMode::Play;
        // "--:--" without a configured clock is not a timeout: only flag
        // urgency red when some timing (main time or byo-yomi) exists.
        let timer_configured = ctrl.config.timer.main_time > 0 || ctrl.config.timer.byo_periods > 0;
        let clock_text = if !in_play {
            // No clock readout while analyzing.
            "-".to_string()
        } else if clock.main_left > 0.0 {
            format_clock(clock.main_left)
        } else if clock.byo_periods_left > 0 {
            format!(
                "{} {} · {}",
                tr_ui(lang, "byo_short"),
                clock.byo_periods_left,
                format_clock(clock.byo_left)
            )
        } else {
            "--:--".to_string()
        };
        // Read秒 low time / timeout highlight (M9-43).
        let urgent =
            in_play && timer_configured && (clock.main_left < 20.0 || clock.main_left <= 0.0);
        ui.row().w_fill().gap(4).items_center().children(|ui| {
            // Read秒 low time / timeout highlight (M9-43).
            let clock_color = if urgent {
                t.danger
            } else if ctrl.timer_paused {
                t.warning
            } else {
                t.foreground
            };
            ui.text(clock_text)
                .text_sm()
                .font_medium()
                .tabular_nums(true)
                .text_color(clock_color);
            ui.spacer();
            // Global pause toggle rendered on the card of the player to move.
            if in_play && active {
                let paused = ctrl.timer_paused;
                let tip = if paused {
                    tr_ui(lang, "timer:resume")
                } else {
                    tr_ui(lang, "timer:pause")
                };
                let clicked = if paused {
                    ui.button("")
                        .icon(IconName::Play)
                        .small()
                        .ghost()
                        .variant(cpui::ButtonVariant::Secondary)
                        .tooltip(tip)
                        .clicked()
                } else {
                    ui.button("")
                        .icon(IconName::Pause)
                        .small()
                        .ghost()
                        .tooltip(tip)
                        .clicked()
                };
                if clicked {
                    ctrl.dispatch(UserAction::ToggleTimerPause);
                }
            }
        });
    });
}

fn prisoners_of(ctrl: &AppController, color: kata_core::Color) -> u32 {
    if color == kata_core::Color::Black {
        ctrl.game.board.prisoners_black
    } else {
        ctrl.game.board.prisoners_white
    }
}

fn kind_of(ctrl: &AppController, color: kata_core::Color) -> usize {
    let info = ctrl.game.player_info(color);
    if info.is_being_taught() {
        1
    } else if info.is_ai() {
        2
    } else {
        0
    }
}

/// Cumulative points lost / gained per player over the moves on the current
/// path (M9-39; upstream widgets.py StatsBox uses the single current move,
/// this port aggregates per the feature spec). Returns
/// `((black lost, white lost), (black gained, white gained))`.
fn points_lost_summary(ctrl: &AppController) -> ((f64, f64), (f64, f64)) {
    let path = ctrl.game.tree.nodes_from_root(ctrl.game.current);
    let (mut lost_b, mut lost_w, mut gain_b, mut gain_w) = (0.0, 0.0, 0.0, 0.0);
    for &nid in &path {
        let node = ctrl.game.tree.node(nid);
        let Some(mv) = node.primary_move() else {
            continue;
        };
        let Some(pl) = ctrl.game.tree.points_lost(nid) else {
            continue;
        };
        let black = mv.player == kata_core::Color::Black;
        if pl >= 0.0 {
            if black {
                lost_b += pl;
            } else {
                lost_w += pl;
            }
        } else {
            let gained = -pl;
            if black {
                gain_b += gained;
            } else {
                gain_w += gained;
            }
        }
    }
    ((lost_b, lost_w), (gain_b, gain_w))
}

fn format_per_player(lang: Lang, black: f64, white: f64) -> String {
    format!(
        "{} {:.1} · {} {:.1}",
        tr_key(lang, "short color B"),
        black,
        tr_key(lang, "short color W"),
        white
    )
}

/// Stats strip: 胜率 / 目差 / 损目得目 (M9-39) wrapped in a collapsible panel
/// (M10-21, upstream `closedlabel:movestats`).
fn stats_panel(ui: &mut Ui<'_>, ctrl: &mut AppController) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let open = panel_open(ctrl, PANEL_STATS);
    let title = tr_key(lang, "closedlabel:movestats");
    ui.container(panel_card_style(&t).p(8).gap(4))
        .children(|ui| {
            ui.row()
                .w_fill()
                .justify_between()
                .items_center()
                .children(|ui| {
                    if open {
                        ui.text(title.clone()).text_sm().font_semibold();
                    } else {
                        ui.text(title.clone()).text_sm().muted();
                    }
                    if collapse_chevron(ui, open, &title) {
                        save_panel_state(ctrl, PANEL_STATS, !open, &[]);
                    }
                });
            if open {
                let info = InfoViewModel::build(ctrl);
                let ((lost_b, lost_w), (gain_b, gain_w)) = points_lost_summary(ctrl);
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.row().w_fill().gap(6).children(|ui| {
                        stat_card(
                            ui,
                            &tr_key(lang, "stats:winrate"),
                            &info
                                .winrate
                                .map(|w| {
                                    let side = if w >= 0.5 {
                                        tr_key(lang, "short color B")
                                    } else {
                                        tr_key(lang, "short color W")
                                    };
                                    format!(
                                        "{side} {:.1}%",
                                        (if w >= 0.5 { w } else { 1.0 - w }) * 100.0
                                    )
                                })
                                .unwrap_or_else(|| "-".into()),
                        );
                        stat_card(
                            ui,
                            &tr_key(lang, "tab:score"),
                            &info
                                .score_lead
                                .map(|s| {
                                    if s >= 0.0 {
                                        format!("{}+{s:.1}", tr_key(lang, "short color B"))
                                    } else {
                                        format!("{}+{:.1}", tr_key(lang, "short color W"), -s)
                                    }
                                })
                                .unwrap_or_else(|| "-".into()),
                        );
                    });
                    ui.row().w_fill().gap(6).children(|ui| {
                        stat_card(
                            ui,
                            &tr_ui(lang, "visits"),
                            &kata_core::format_visits(info.visits),
                        );
                        stat_card(
                            ui,
                            &tr_ui(lang, "queue"),
                            &if info.queries_remaining > 0 {
                                info.queries_remaining.to_string()
                            } else {
                                "0".into()
                            },
                        );
                    });
                    // M9-39: 损目/得目 cumulative rows.
                    ui.row().w_fill().gap(6).children(|ui| {
                        stat_card(
                            ui,
                            &tr_key(lang, "stats:pointslost"),
                            &format_per_player(lang, lost_b, lost_w),
                        );
                        stat_card(
                            ui,
                            &tr_key(lang, "stats:pointsgained"),
                            &format_per_player(lang, gain_b, gain_w),
                        );
                    });
                });
            }
        });
}

/// Info | Candidates | Notes tab card, collapsible with a Details toggle
/// (M9-40, upstream `notes_panel` options `info/info-details/notes`).
fn tabbed_card(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let open = panel_open(ctrl, PANEL_NOTES);
    let details = panel_option(ctrl, PANEL_NOTES, "info-details").unwrap_or(false);
    ui.container(panel_card_style(&t).p(8).gap(6))
        .children(|ui| {
            let mut new_details = details;
            let mut tab = state.info_tab_index();
            let mut toggle_panel = false;
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                if open {
                    let changed = ui.segmented(&mut tab).small().children(|group| {
                        group.item(0, tr_key(lang, "tab:info"));
                        group.item(1, tr_ui(lang, "candidates"));
                        group.item(2, tr_ui(lang, "coach:tab"));
                        group.item(3, tr_ui(lang, "joseki:tab"));
                        group.item(4, tr_key(lang, "tab:notes"));
                    });
                    if changed {
                        state.set_info_tab_index(tab);
                    }
                    if tab == 0 {
                        ui.checkbox(&mut new_details, tr_key(lang, "tab:info-details"));
                    } else {
                        ui.spacer();
                    }
                } else {
                    ui.text(tr_key(lang, "closedlabel:info&notes"))
                        .text_sm()
                        .muted();
                    ui.spacer();
                }
                if collapse_chevron(ui, open, &tr_key(lang, "closedlabel:info&notes")) {
                    toggle_panel = true;
                }
            });
            if new_details != details {
                save_panel_state(ctrl, PANEL_NOTES, open, &[("info-details", new_details)]);
            } else if toggle_panel {
                save_panel_state(ctrl, PANEL_NOTES, !open, &[("info-details", details)]);
            }
            if open {
                match tab {
                    1 => candidates_tab(ui, ctrl, state),
                    2 => coach_tab(ui, ctrl, state),
                    3 => joseki_tab(ui, ctrl, state),
                    4 => note_tab(ui, ctrl, state),
                    _ => info_tab(ui, ctrl, state, new_details),
                }
            }
        });
}

fn info_tab(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState, details: bool) {
    let lang = ctrl.config.general.parsed_lang();
    let info = InfoViewModel::build(ctrl);
    // M9-40: the Details toggle gates the verbose engine thoughts; without
    // it the short comment (no `details` block) is shown instead.
    let detail_comment = if details {
        info.detail_comment.clone()
    } else {
        ctrl.game.format_comment_lang(
            ctrl.game.current,
            GameCommentOptions {
                sgf: true,
                teach: true,
                details: false,
            },
            lang,
        )
    };
    ui.column().gap(4).children(|ui| {
        ui.row().w_fill().justify_between().children(|ui| {
            ui.text(format!(
                "{} {} · {}",
                tr_ui(lang, "move_prefix"),
                info.move_number,
                if info.next_player == kata_core::Color::Black {
                    tr_ui(lang, "black_to_play")
                } else {
                    tr_ui(lang, "white_to_play")
                },
            ))
            .text_sm()
            .font_semibold();
            if info.engine_busy || info.queries_remaining > 0 {
                let t = ui.theme();
                badge_pill(
                    ui,
                    &tr_ui(lang, "engine_analyzing"),
                    t.warning,
                    t.foreground,
                );
            }
        });
        // M8-37: single click on an occupied stone surfaces that stone's
        // info here (upstream badukpan.py:196-219 fills the info panel).
        if let Some(coord) = state.board.stone_click {
            stone_info_block(ui, ctrl, lang, coord);
        }
        if !detail_comment.is_empty() {
            ui.text(detail_comment).text_sm().muted();
        } else {
            stat_card(
                ui,
                &tr_ui(lang, "score_lead"),
                &info
                    .score_lead
                    .map(|s| format!("{s:+.1}"))
                    .unwrap_or_else(|| "-".into()),
            );
            stat_card(
                ui,
                &tr_ui(lang, "black_winrate"),
                &info
                    .winrate
                    .map(|w| format!("{:.1}%", w * 100.0))
                    .unwrap_or_else(|| "-".into()),
            );
        }
        // `format_comment_lang` already embeds `ai_thoughts` when
        // `detail_comment` is populated; only render it separately as fallback.
        if !details && info.detail_comment.is_empty() && !info.ai_thoughts.is_empty() {
            crate::cpui_compat::section_title(ui, &tr_ui(lang, "ai_thoughts"));
            ui.text(info.ai_thoughts.clone()).text_sm().muted();
        }
        // PV animation step controls.
        if ctrl.animating_pv.is_some() {
            ui.row().gap(6).children(|ui| {
                if ui.button("‹").small().ghost().tooltip("PV -1").clicked() {
                    ctrl.pv_step(false);
                }
                ui.text(format!(
                    "PV {}/{}",
                    ctrl.pv_index + 1,
                    ctrl.animating_pv.as_ref().map(|p| p.len()).unwrap_or(0)
                ))
                .text_sm();
                if ui.button("›").small().ghost().tooltip("PV +1").clicked() {
                    ctrl.pv_step(true);
                }
            });
        }
    });
}

/// M8-37: info about a clicked stone — color, move number, point loss of the
/// move that placed it and its note, derived from the current game path.
fn stone_info_block(ui: &mut Ui<'_>, ctrl: &AppController, lang: Lang, coord: kata_core::Coord) {
    let tree = &ctrl.game.tree;
    let hit = tree
        .nodes_from_root(ctrl.game.current)
        .iter()
        .rev()
        .find_map(|&nid| {
            let node = tree.node(nid);
            let mv = node.primary_move()?;
            (mv.coords == Some(coord)).then_some(nid)
        });
    let Some(nid) = hit else {
        return;
    };
    let node = tree.node(nid);
    let Some(mv) = node.primary_move() else {
        return;
    };
    let t = ui.theme();
    let color_label = if mv.player == kata_core::Color::Black {
        tr_key(lang, "short color B")
    } else {
        tr_key(lang, "short color W")
    };
    ui.container(
        Style::column()
            .w_fill()
            .p(6)
            .gap(2)
            .bg(t.muted)
            .border(1, t.border)
            .rounded(t.radius_sm),
    )
    .children(|ui| {
        ui.row().w_fill().gap(6).children(|ui| {
            ui.text(format!(
                "{} {}",
                crate::board_geometry::gtp_label(coord),
                color_label
            ))
            .text_sm()
            .font_semibold();
            ui.spacer();
            ui.text(format!("{} {}", tr_ui(lang, "move_prefix"), node.depth))
                .text_sm()
                .muted();
        });
        if let Some(pl) = tree.points_lost(nid) {
            let (label, value) = if pl > 0.0 {
                (tr_key(lang, "stats:pointslost"), format!("{pl:.1}"))
            } else {
                (tr_key(lang, "stats:pointsgained"), format!("{:.1}", -pl))
            };
            ui.text(format!("{label} {value}")).text_sm().muted();
        }
        if !node.note.is_empty() {
            ui.text(node.note.clone()).text_sm().muted().truncate();
        }
    });
}

fn candidates_tab(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    let info = InfoViewModel::build(ctrl);
    if info.candidates.is_empty() {
        ui.text(tr_ui(lang, "no_analysis_yet")).text_sm().muted();
        return;
    }
    let col_move = tr_ui(lang, "move_col");
    let col_wr = tr_key(lang, "stats:winrate");
    let col_score = tr_key(lang, "tab:score");
    let col_visits = tr_ui(lang, "visits");
    let col_pv = tr_ui(lang, "pv_col");
    let columns = [
        cpui::TableColumn::new(&col_move).w(46.0),
        cpui::TableColumn::new(&col_wr).w(52.0),
        cpui::TableColumn::new(&col_score).w(50.0),
        cpui::TableColumn::new(&col_visits).w(50.0),
        cpui::TableColumn::new(&col_pv),
    ];
    let rows = info.candidates.len();
    // Clicking a candidate plays it on the board (clickable move list).
    let mut selected = state.candidate_selected.take();
    let resp = ui
        .table(&columns, rows)
        .row_height(20)
        .selected(&mut selected)
        .show(|row, i| {
            let cand = &info.candidates[i];
            let label = if cand.label == "pass" {
                tr_key(lang, "board-pass")
            } else {
                cand.label.clone()
            };
            row.text(label);
            row.text(cand.winrate.clone());
            row.text(cand.score.clone());
            row.text(cand.visits.clone()).muted();
            row.text(cand.pv.clone()).muted();
        });
    let clicked = resp.activated().or(selected.filter(|_| resp.changed()));
    if let Some(index) = clicked
        && let Some(coord) = info.candidates.get(index).and_then(|c| c.coord)
    {
        ctrl.dispatch(UserAction::PlayIntersection(coord));
    } else {
        state.candidate_selected = selected;
    }
}

fn coach_tab(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    ui.column().w_fill().gap(6).children(|ui| {
        ui.flow().gap(4).children(|ui| {
            if ui
                .button(tr_ui(lang, "coach:explain_move"))
                .icon(IconName::Sparkle)
                .small()
                .primary()
                .clicked()
            {
                ctrl.dispatch(UserAction::ExplainCurrentMove);
            }
            if ui
                .button(tr_ui(lang, "coach:explain_picks"))
                .icon(IconName::MessageSquare)
                .small()
                .clicked()
            {
                ctrl.dispatch(UserAction::ExplainTopPicks);
            }
            let batch_active = ctrl.coach.batch.as_ref().is_some_and(|b| b.active)
                || ctrl.coach.waiting_for_review_before_batch;
            if batch_active {
                if ui
                    .button(tr_ui(lang, "coach:batch_stop"))
                    .icon(IconName::Stop)
                    .small()
                    .clicked()
                {
                    ctrl.dispatch(UserAction::StopBatchCoach);
                }
            } else if ui
                .button(tr_ui(lang, "coach:batch_start"))
                .icon(IconName::Play)
                .small()
                .clicked()
            {
                ctrl.dispatch(UserAction::RequestBatchCoach);
            }
            if ui
                .button(tr_ui(lang, "coach:stop"))
                .icon(IconName::Stop)
                .small()
                .disabled(!ctrl.coach.running)
                .clicked()
            {
                ctrl.dispatch(UserAction::CancelCoach);
            }
            if ui
                .button(tr_ui(lang, "dojo:extract_mistake"))
                .icon(IconName::PlusCircle)
                .small()
                .clicked()
            {
                ctrl.dispatch(UserAction::ExtractCurrentMistakeToDojo);
                state.modals.request(crate::views::modals::ModalId::Dojo);
            }
            if ui
                .button(tr_ui(lang, "settings"))
                .icon(IconName::Settings)
                .small()
                .ghost()
                .clicked()
            {
                state.modals.request(crate::views::modals::ModalId::CoachSettings);
            }
        });

        if ctrl.coach.waiting_for_review_before_batch {
            ui.text(tr_ui(lang, "coach:waiting_review"))
                .text_sm()
                .text_color(t.warning);
        } else if let Some(b) = &ctrl.coach.batch {
            ui.text(
                tr_ui(lang, "coach:batch_progress")
                    .replace("{done}", &b.completed.to_string())
                    .replace("{total}", &b.total.to_string()),
            )
            .text_sm()
            .mono()
            .text_color(t.accent);
        }
        if !ctrl.coach.title.is_empty() {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.text(ctrl.coach.title.clone()).text_sm().font_semibold();
                if let Some(grade) = ctrl.coach.verdict {
                    let color = match grade {
                        kata_ai::VerdictGrade::Great | kata_ai::VerdictGrade::Good => t.success,
                        kata_ai::VerdictGrade::Ok => t.muted_foreground,
                        kata_ai::VerdictGrade::Inaccuracy => t.warning,
                        kata_ai::VerdictGrade::Mistake | kata_ai::VerdictGrade::Blunder => t.danger,
                    };
                    badge_pill(ui, grade.label_zh(), color, t.foreground);
                }
            });
        }
        if !ctrl.coach.verdict_text.is_empty() {
            ui.text(ctrl.coach.verdict_text.clone()).text_sm();
        }
        if let Some(facts) = ctrl.coach.facts.clone() {
            ui.container(
                Style::column()
                    .w_fill()
                    .p(6)
                    .gap(2)
                    .bg(t.muted)
                    .border(1, t.border)
                    .rounded(t.radius_sm),
            )
            .children(|ui| {
                ui.text(tr_ui(lang, "coach:facts_title"))
                    .text_size(11.0)
                    .font_semibold()
                    .muted();
                ui.text(format!(
                    "{}: {} ({})",
                    tr_ui(lang, "coach:facts_pos"),
                    facts.position_kind.label_zh(),
                    facts.gtp
                ))
                .text_sm();
                ui.text(format!(
                    "{}: {}",
                    tr_ui(lang, "coach:facts_touch"),
                    facts.touch_facts.describe_zh()
                ))
                .text_sm();
                ui.text(format!(
                    "{}: {}",
                    tr_ui(lang, "coach:facts_corners"),
                    facts.corner_facts.describe_zh()
                ))
                .text_sm()
                .muted();
            });
        }
        if let Some(err) = ctrl.coach.last_error.clone() {
            ui.text(err).text_sm().text_color(t.danger);
        }
        ui.scroll().w_fill().max_h(160.0).children(|ui| {
            if !ctrl.coach.display_text.is_empty() {
                ui.text(ctrl.coach.display_text.clone()).text_sm();
            } else if ctrl.coach.title.is_empty() {
                ui.text(tr_ui(lang, "coach:empty_hint")).text_sm().muted();
            }
        });
    });
}

fn joseki_tab(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    ui.column().w_fill().gap(6).children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(tr_ui(lang, "joseki:matches_title"))
                .text_sm()
                .font_semibold();
            ui.spacer();
            if ui
                .button(tr_ui(lang, "joseki:ai_health"))
                .icon(IconName::Sparkle)
                .small()
                .ghost()
                .disabled(ctrl.joseki.health_checking)
                .clicked()
            {
                ctrl.dispatch(UserAction::AnalyzeJosekiBranches);
            }
            if ui
                .button(tr_ui(lang, "records:refresh"))
                .icon(IconName::Refresh)
                .small()
                .ghost()
                .clicked()
            {
                ctrl.dispatch(UserAction::RefreshJoseki);
            }
            if ui
                .button(tr_ui(lang, "joseki:title"))
                .small()
                .clicked()
            {
                state.modals.request(crate::views::modals::ModalId::Joseki);
            }
        });
        let matches = ctrl.joseki.matches.clone();
        if matches.is_empty() {
            ui.text(tr_ui(lang, "joseki:empty")).text_sm().muted();
            return;
        }
        ui.scroll().w_fill().max_h(180.0).gap(4).children(|ui| {
            for m in matches {
                ui.key(format!("st-jos-{}", m.quadrant.label_zh()), |ui| {
                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(6)
                            .gap(3)
                            .bg(t.muted)
                            .border(1, t.border)
                            .rounded(t.radius_sm),
                    )
                    .children(|ui| {
                        ui.row().w_fill().gap(4).items_center().children(|ui| {
                            badge_pill(ui, m.quadrant.label_zh(), t.accent, t.foreground);
                            ui.text(m.family.clone()).text_sm().font_semibold().truncate();
                        });
                        for (bi, b) in m.branches.iter().take(4).enumerate() {
                            let Some(coord) = b.board_coord else {
                                continue;
                            };
                            let gtp = kata_core::Move::play(b.color, coord.x, coord.y).to_gtp();
                            let col = match b.category {
                                kata_core::JosekiCategory::Standard => t.success,
                                kata_core::JosekiCategory::AiModern => t.accent,
                                kata_core::JosekiCategory::Variation => t.warning,
                                kata_core::JosekiCategory::Trick => t.danger,
                            };
                            ui.key(format!("st-jos-b-{gtp}-{bi}"), |ui| {
                                ui.row().w_fill().gap(4).items_center().children(|ui| {
                                    if ui.button(gtp).small().clicked() {
                                        ctrl.dispatch(UserAction::PlayJosekiBranch(coord));
                                    }
                                    badge_pill(ui, b.category.label_zh(), col, t.foreground);
                                    ui.text(b.label.clone()).text_size(11.0).truncate();
                                    if ctrl.config.joseki.show_ai_delta
                                        && let Some(&delta) = ctrl.joseki.live_deltas.get(&coord)
                                    {
                                        ui.spacer();
                                        let dcol = if delta >= -0.5 {
                                            t.success
                                        } else if delta >= -2.0 {
                                            t.warning
                                        } else {
                                            t.danger
                                        };
                                        ui.text(format!("{delta:+.1}"))
                                            .text_size(11.0)
                                            .mono()
                                            .text_color(dcol);
                                    }
                                });
                            });
                        }
                    });
                });
            }
        });
    });
}

fn note_tab(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    // Sync the draft when the current node changes.
    if state.note_node != Some(ctrl.game.current) {
        state.note_node = Some(ctrl.game.current);
        state.note_draft = ctrl.current_note();
    }
    ui.column().w_fill().gap(4).children(|ui| {
        ui.textarea(&mut state.note_draft)
            .h(96.0)
            .placeholder(tr_key(lang, "SGF Notes Hint"));
        if ctrl.records.active_name.is_some() {
            ui.row().w_fill().justify_end().children(|ui| {
                if ui
                    .button(tr_ui(lang, "note:save_inplace"))
                    .icon(IconName::Save)
                    .small()
                    .clicked()
                {
                    ctrl.dispatch(UserAction::SaveCommentAtCurrent(state.note_draft.clone()));
                }
            });
        }
    });
    // Auto-save on change (P1-10 ⑤). Clearing the note is a change too —
    // without the emptiness guard an emptied draft could never save.
    if state.note_draft != ctrl.current_note() {
        ctrl.dispatch(UserAction::SetNote(state.note_draft.clone()));
    }
}
