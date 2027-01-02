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
use kata_core::{AppMode, Lang};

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
            // Full-takeover modes always scroll as a single column.
            if ctrl.assessment.board_exam_active {
                ui.scroll().w_fill().h_fill().gap(6).children(|ui| {
                    assessment_exam_panel(ui, ctrl);
                });
                return;
            }
            if ctrl.dojo.board_mode && ctrl.dojo.active_problem.is_some() {
                ui.scroll().w_fill().h_fill().gap(6).children(|ui| {
                    dojo_studio_panel(ui, ctrl, state);
                });
                return;
            }

            let anns = state.annotations_for(ctrl);
            let tree_vm = state.tree.view_model_for(ctrl, &anns);
            let graph_open = panel_open(ctrl, PANEL_GRAPH);
            let stats_open = panel_open(ctrl, PANEL_STATS);
            let notes_open = panel_open(ctrl, PANEL_NOTES);
            let has_extra_cards = ctrl.assessment.placement_active
                || ctrl.joseki.drill.is_some()
                || ctrl.joseki.explore_mode
                || ctrl.edit.active
                || ctrl.config.ui_state.show_mini_eval_board
                || ctrl.game.is_in_draft();
            let (_, win_h) = ui.window_size();
            let upper_h = 104.0
                + crate::views::movetree::estimated_height(&tree_vm)
                + if graph_open { 164.0 } else { 32.0 }
                + if stats_open { 188.0 } else { 38.0 }
                + 24.0;
            let pin_tabs = notes_open && !has_extra_cards && (win_h - 88.0 - upper_h) >= 195.0;

            if pin_tabs {
                ui.column().w_fill().h_fill().gap(6).children(|ui| {
                    let shared_info = studio_upper_sections(ui, ctrl, state, &anns, tree_vm);
                    let (_, tabs_r) = ui
                        .column()
                        .w_fill()
                        .h_fill()
                        .children_with_response(|ui| {
                            tabbed_card(ui, ctrl, state, shared_info.as_deref(), true);
                        });
                    crate::views::onboarding::anchor(state, "studio_tabs", tabs_r.rect());
                });
            } else {
                ui.scroll().w_fill().h_fill().gap(6).children(|ui| {
                    let shared_info = studio_upper_sections(ui, ctrl, state, &anns, tree_vm);
                    let (_, tabs_r) = ui.column().w_fill().children_with_response(|ui| {
                        tabbed_card(ui, ctrl, state, shared_info.as_deref(), false);
                    });
                    crate::views::onboarding::anchor(state, "studio_tabs", tabs_r.rect());
                });
            }
        });
}

fn studio_upper_sections(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    anns: &[kata_ai::AnnotatedMove],
    tree_vm: std::sync::Arc<crate::view_model::MoveTreeViewModel>,
) -> Option<std::sync::Arc<InfoViewModel>> {
    // Compact Placement Match banner while Mode C is running.
    if ctrl.assessment.placement_active {
        assessment_placement_banner(ui, ctrl);
    }
    // Dedicated Joseki drill or exploration banner when active.
    if ctrl.joseki.drill.is_some() {
        joseki_drill_banner(ui, ctrl, state);
    } else if ctrl.joseki.explore_mode {
        joseki_explore_banner(ui, ctrl, state);
    }
    // 1. Side-by-side player cards (equal 2-column grid, stretched height) + quick swap button.
    let (_, players_r) = ui
        .row()
        .w_fill()
        .gap(4)
        .items_center()
        .children_with_response(|ui| {
            ui.container(Style::grid_cols(2).w_fill().gap(6).items_stretch())
                .children(|ui| {
                    player_card(ui, ctrl, state, kata_core::Color::Black);
                    player_card(ui, ctrl, state, kata_core::Color::White);
                });
            if ui
                .button("")
                .icon(IconName::ArrowLeftRight)
                .small()
                .ghost()
                .tooltip(tr_ui(ctrl.config.general.parsed_lang(), "menu:swapplayers"))
                .clicked()
            {
                let black = ctrl.game.player_info(kata_core::Color::Black).clone();
                let white = ctrl.game.player_info(kata_core::Color::White).clone();
                ctrl.dispatch(UserAction::UpdatePlayer {
                    color: kata_core::Color::Black,
                    player_type: white.player_type,
                    subtype: white.subtype,
                });
                ctrl.dispatch(UserAction::UpdatePlayer {
                    color: kata_core::Color::White,
                    player_type: black.player_type,
                    subtype: black.subtype,
                });
            }
        });
    crate::views::onboarding::anchor_tip(ui, &players_r, ctrl, state, "studio_players", "");
    // 1b. Phase D: side-by-side Draft vs Actual / AI comparison bar.
    if let Some(cmp) = crate::view_model::DraftComparisonView::build(ctrl) {
        draft_comparison_bar(ui, ctrl, state, &cmp);
    }
    // 1c. Phase E: Edit Mode 3x3 nine-grid toolbox + inline node note/name editor.
    if ctrl.edit.active {
        let (_, tb_r) = ui.column().w_fill().children_with_response(|ui| {
            edit_toolbox_card(ui, ctrl, state);
        });
        crate::views::onboarding::anchor(state, "edit_toolbox", tb_r.rect());
        let (_, nt_r) = ui.column().w_fill().children_with_response(|ui| {
            edit_note_card(ui, ctrl, state);
        });
        crate::views::onboarding::anchor(state, "edit_notes", nt_r.rect());
    }
    // 2. Horizontal interactive move tree.
    let (_, mt_r) = ui.column().w_fill().children_with_response(|ui| {
        crate::views::movetree::declare_arc(ui, ctrl, tree_vm, &mut state.tree, &mut state.modals);
    });
    crate::views::onboarding::anchor(state, "studio_movetree", mt_r.rect());
    // 3. Dual-curve graph (collapsible, M10-21; cached & skipped when closed).
    let (_, gr_r) = ui.column().w_fill().children_with_response(|ui| {
        crate::views::graph::declare_cached(ui, ctrl, &mut state.graph);
    });
    crate::views::onboarding::anchor(state, "studio_graph", gr_r.rect());
    // Build InfoViewModel ONCE per change (cached on AppUiState, shared by stats + tabbed card).
    let stats_open = panel_open(ctrl, PANEL_STATS);
    let notes_open = panel_open(ctrl, PANEL_NOTES);
    let details = panel_option(ctrl, PANEL_NOTES, "info-details").unwrap_or(false);
    let need_details = notes_open && state.info_tab_index() == 0 && details;
    let shared_info = (stats_open || notes_open || ctrl.config.ui_state.show_mini_eval_board)
        .then(|| state.info_for(ctrl, anns, need_details));
    // 4. Stats strip (collapsible, M10-21).
    stats_panel(ui, ctrl, shared_info.as_deref());
    // 4b. Optional collapsible Mini Eval Board (pure CPU canvas).
    if ctrl.config.ui_state.show_mini_eval_board {
        mini_eval_board_card(ui, ctrl, shared_info.as_deref());
    }
    shared_info
}

fn dojo_studio_panel(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let Some((
        prob_id,
        prob_title,
        prob_topic,
        prob_rank_label,
        prob_board_size,
        prob_first_player,
        prob_ef,
        prob_source_note,
        prob_lesson_brief,
    )) = ctrl.dojo.active_problem.as_ref().map(|p| {
        (
            p.id.clone(),
            p.title.clone(),
            p.topic,
            p.rank_label.clone(),
            p.board_size,
            p.first_player,
            p.srs.ease_factor,
            p.source_note.clone(),
            p.lesson_brief.clone(),
        )
    })
    else {
        return;
    };
    let total = ctrl.dojo.problems.len();
    let cur_idx = ctrl
        .dojo
        .problems
        .iter()
        .position(|p| p.id == prob_id)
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
            ui.text(format!("{}/{}", cur_idx + 1, total)).selectable()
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
        ui.text(prob_title).selectable().text_sm().font_semibold();
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            badge_pill(ui, prob_topic.label(lang), t.accent, t.foreground);
            ui.text(prob_rank_label).selectable().text_sm().mono();
            ui.spacer();
            ui.text(format!(
                "{}×{} · {} {}",
                prob_board_size.x,
                prob_board_size.y,
                tr_ui(lang, "dojo:first"),
                if prob_first_player == kata_core::Color::Black {
                    tr_ui(lang, "dojo:color_black")
                } else {
                    tr_ui(lang, "dojo:color_white")
                }
            )).selectable()
            .text_size(11.0)
            .mono()
            .muted();
        });
        if !prob_source_note.is_empty() {
            ui.text(prob_source_note).selectable().text_size(11.0).muted();
        }
        if let Some(brief) = prob_lesson_brief {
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
                ui.text(tr_ui(lang, "dojo:lesson_brief_title")).selectable()
                    .text_size(11.0)
                    .font_semibold()
                    .text_color(t.accent);
                ui.text(brief).selectable().text_sm();
            });
        }
        ui.text(tr_ui(lang, "dojo:board_click_hint")).selectable()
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
            ui.text(err).selectable().text_sm().text_color(t.danger);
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
            ui.text(note).selectable().text_sm();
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
    let hint_open = state.dojo_hint_problem.as_deref() == Some(prob_id.as_str());
    ui.flow().gap(6).children(|ui| {
        if ui
            .button(tr_ui(lang, "dojo:reset"))
            .icon(IconName::RotateCcw)
            .small()
            .tooltip(tr_ui(lang, "dojo:reset_tip"))
            .clicked()
        {
            ctrl.dispatch(UserAction::ResetDojoProblem);
        }
        if ui
            .button(tr_ui(lang, "dojo:prev"))
            .small()
            .disabled(prev_id.is_none())
            .tooltip(tr_ui(lang, "dojo:prev_tip"))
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
            .tooltip(tr_ui(lang, "dojo:next_tip"))
            .clicked()
            && let Some(id) = next_id
        {
            state.dojo_hint_problem = None;
            ctrl.dispatch(UserAction::OpenDojoProblem(id));
        }
        if ui
            .button(tr_ui(lang, "coach:explain_dojo"))
            .icon(IconName::Sparkle)
            .small()
            .variant(cpui::ButtonVariant::Secondary)
            .tooltip(tr_ui(lang, "dojo:explain_tip"))
            .clicked()
        {
            ctrl.dispatch(UserAction::ExplainDojoProblem);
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
            .tooltip(tr_ui(lang, "dojo:hint_tip"))
            .clicked()
        {
            state.dojo_hint_problem = if hint_open {
                None
            } else {
                Some(prob_id.clone())
            };
        }
    });

    // Hint & reference variations card placed right below the action row.
    if hint_open && let Some(hint) = ctrl.dojo_hint_view() {
        ui.container(
            Style::column()
                .w_fill()
                .p(8)
                .gap(6)
                .bg(t.muted)
                .border(1, t.border)
                .rounded(t.radius_sm),
        )
        .children(|ui| {
            ui.text(tr_ui(lang, "dojo:hint_title"))
                .selectable()
                .text_size(11.0)
                .font_semibold()
                .text_color(t.accent);
            match hint.mode {
                crate::controller::DojoHintMode::TryMoves => {
                    ui.flow().gap(6).children(|ui| {
                        ui.text(tr_ui(lang, "dojo:try_moves"))
                            .selectable()
                            .text_sm()
                            .muted();
                        for (coord, gtp) in hint.playable_moves {
                            ui.key(format!("st-dojo-mv-{gtp}"), |ui| {
                                if ui.button(gtp).small().clicked() {
                                    ctrl.dispatch(UserAction::PlayDojoMove(coord));
                                }
                            });
                        }
                    });
                }
                crate::controller::DojoHintMode::Solved
                | crate::controller::DojoHintMode::KoTerminal
                | crate::controller::DojoHintMode::FailedLeaf => {
                    let summary_key = match hint.mode {
                        crate::controller::DojoHintMode::Solved => {
                            if hint.reference_branches.is_empty() {
                                "dojo:hint_solved_no_tree"
                            } else {
                                "dojo:hint_solved_summary"
                            }
                        }
                        crate::controller::DojoHintMode::KoTerminal => {
                            if hint.reference_branches.is_empty() {
                                "dojo:hint_solved_no_tree"
                            } else {
                                "dojo:hint_ko_terminal"
                            }
                        }
                        crate::controller::DojoHintMode::FailedLeaf => "dojo:hint_failed_leaf",
                        _ => "dojo:hint_no_preset",
                    };
                    ui.text(tr_ui(lang, summary_key))
                        .selectable()
                        .text_sm()
                        .muted();
                    for br in hint.reference_branches {
                        let (badge_key, badge_col) = match br.kind {
                            crate::controller::DojoHintBranchKind::Solved => {
                                ("dojo:verdict_solved", t.success)
                            }
                            crate::controller::DojoHintBranchKind::Continue => {
                                ("dojo:verdict_continue", t.accent)
                            }
                            crate::controller::DojoHintBranchKind::Ko => {
                                ("dojo:verdict_ko", t.warning)
                            }
                            crate::controller::DojoHintBranchKind::Failed => {
                                ("dojo:verdict_failed", t.danger)
                            }
                        };
                        ui.key(format!("st-dojo-ref-{}", br.gtp), |ui| {
                            ui.column().w_fill().gap(2).children(|ui| {
                                ui.row().w_fill().gap(6).items_center().children(|ui| {
                                    badge_pill(
                                        ui,
                                        &tr_ui(lang, badge_key),
                                        badge_col,
                                        t.foreground,
                                    );
                                    ui.text(br.gtp.clone())
                                        .selectable()
                                        .text_sm()
                                        .mono()
                                        .font_semibold();
                                    if br.is_played {
                                        ui.text(tr_ui(lang, "dojo:hint_played_tag"))
                                            .selectable()
                                            .text_size(11.0)
                                            .muted();
                                    }
                                });
                                if !br.note.is_empty() {
                                    ui.text(br.note.clone())
                                        .selectable()
                                        .text_sm()
                                        .muted();
                                }
                            });
                        });
                    }
                }
                crate::controller::DojoHintMode::NoPresetTree => {
                    ui.text(tr_ui(lang, "dojo:hint_no_preset"))
                        .selectable()
                        .text_sm()
                        .muted();
                }
            }
        });
    }

    // Inline AI explanation card for the active Dojo problem.
    if ctrl.coach.context_kind == crate::controller::CoachContextKind::Dojo
        && (ctrl.coach.running
            || !ctrl.coach.display_text.is_empty()
            || !ctrl.coach.verdict_text.is_empty()
            || ctrl.coach.last_error.is_some())
    {
        ui.container(
            Style::column()
                .w_fill()
                .p(8)
                .gap(4)
                .bg(t.surface)
                .border(1, t.accent.alpha(0.55))
                .rounded(t.radius_sm),
        )
        .children(|ui| {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.text(tr_ui(lang, "coach:inline_title"))
                    .text_size(11.0)
                    .font_semibold()
                    .text_color(t.accent)
                    .selectable();
                ui.spacer();
                if !ctrl.coach.display_text.is_empty()
                    && ui
                        .button(tr_ui(lang, "coach:copy_text"))
                        .icon(IconName::Copy)
                        .small()
                        .ghost()
                        .clicked()
                {
                    ui.copy_text(&ctrl.coach.display_text);
                    ctrl.set_status_pub(tr_ui(lang, "coach:copied"));
                }
                if ui
                    .button(tr_ui(lang, "coach:expand_panel"))
                    .icon(IconName::ZoomIn)
                    .small()
                    .ghost()
                    .clicked()
                {
                    state.modals.request(crate::views::modals::ModalId::CoachPanel);
                }
            });
            if ctrl.coach.running {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.spinner();
                    ui.text(tr_ui(lang, "coach:streaming"))
                        .text_sm()
                        .text_color(t.accent)
                        .selectable();
                });
            }
            if !ctrl.coach.display_text.is_empty() {
                ui.scroll().w_fill().max_h(160.0).children(|ui| {
                    ui.text(ctrl.coach.display_text.clone())
                        .text_sm()
                        .selectable();
                });
            } else if !ctrl.coach.verdict_text.is_empty() {
                ui.text(ctrl.coach.verdict_text.clone())
                    .text_sm()
                    .muted()
                    .selectable();
            }
            if let Some(err) = ctrl.coach.last_error.clone() {
                ui.text(err).text_sm().text_color(t.danger).selectable();
            }
        });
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
            ui.text(tr_ui(lang, "dojo:srs_rate")).selectable()
                .text_sm()
                .font_semibold();
            ui.spacer();
            let due_text = tr_ui(lang, "dojo:due_badge")
                .replace("{n}", &ctrl.dojo.due_count.to_string());
            ui.text(format!("EF {:.2} · {due_text}", prob_ef)).selectable()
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
                ui.key(format!("st-dojo-rate-{rating:?}"), |ui| {
                    let tip_key = match rating {
                        kata_core::ReviewRating::Again => "dojo:rate_again_tip",
                        kata_core::ReviewRating::Hard => "dojo:rate_hard_tip",
                        kata_core::ReviewRating::Good => "dojo:rate_good_tip",
                        kata_core::ReviewRating::Easy => "dojo:rate_easy_tip",
                    };
                    if ui
                        .button(rating.label(lang))
                        .small()
                        .disabled(ctrl.dojo.rated_this_attempt)
                        .tooltip(tr_ui(lang, tip_key))
                        .clicked()
                    {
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
    } else if ctrl.joseki.drill_last_wrong {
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
            ui.text(family.clone()).selectable().text_sm().font_semibold().truncate();
            ui.spacer();
            ui.text(format!(
                "{}: {step_index}/{total_steps} · {}: {mistakes}",
                tr_ui(lang, "joseki:drill_progress"),
                tr_ui(lang, "joseki:drill_mistakes")
            )).selectable()
            .text_size(11.0)
            .mono()
            .muted();
        });
        if step_index == 0 {
            ui.text(tr_ui(lang, "joseki:drill_start_hint")).selectable()
                .text_sm()
                .text_color(t.accent);
        }
        if !feedback.is_empty() {
            ui.text(feedback).selectable().text_sm().text_color(fb_col);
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
                .button(tr_ui(lang, "coach:explain_joseki"))
                .icon(IconName::MessageSquare)
                .small()
                .clicked()
            {
                ctrl.dispatch(UserAction::ExplainJosekiContext);
                state.modals.request(crate::views::modals::ModalId::CoachPanel);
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
            ui.text(title).selectable().text_sm().font_semibold().truncate();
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
                .button(tr_ui(lang, "coach:explain_joseki"))
                .icon(IconName::MessageSquare)
                .small()
                .clicked()
            {
                ctrl.dispatch(UserAction::ExplainJosekiContext);
                state.modals.request(crate::views::modals::ModalId::CoachPanel);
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
            ui.text(tr_ui(lang, "joseki:empty")).selectable().text_sm().muted();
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
                        badge_pill(
                            ui,
                            &crate::i18n::joseki_category_label(lang, category),
                            col,
                            t.foreground,
                        );
                        ui.text(label).selectable().text_size(11.0).truncate();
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
                            ui.text(format!("{delta:+.1}")).selectable()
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
    state: &mut AppUiState,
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
            ui.text(format!("#{} → #{}", cmp.origin_depth, cmp.current_depth)).selectable()
                .text_size(11.0)
                .mono()
                .muted();
            ui.spacer();
            if ui
                .button(tr_ui(lang, "coach:explain_draft"))
                .icon(IconName::Sparkle)
                .small()
                .ghost()
                .clicked()
            {
                ctrl.dispatch(UserAction::ExplainDraftComparison);
                state.modals.request(crate::views::modals::ModalId::CoachPanel);
            }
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
            )).selectable()
            .text_size(11.0)
            .mono();
            ui.text(format!(
                "{}: {} ({})",
                tr_ui(lang, "draft:cur_score"),
                fmt_opt(cmp.draft_score_lead),
                fmt_opt(cmp.delta_vs_actual)
            )).selectable()
            .text_size(11.0)
            .mono();
            if let Some(gtp) = &cmp.ai_best_gtp {
                ui.text(format!(
                    "{}: {gtp} ({})",
                    tr_ui(lang, "draft:ai_best"),
                    fmt_opt(cmp.delta_vs_ai)
                )).selectable()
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
            }).selectable()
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
                let pname_sub = ui
                    .text_input(&mut state.player_name_draft)
                    .w_fill()
                    .placeholder(tr_ui(lang, "player:name_hint"))
                    .submitted();
                if pname_sub || ui.button(tr_ui(lang, "save")).small().primary().clicked() {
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
                ui.text(shown).selectable().text_sm().truncate();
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
            ui.text(ctrl.player_rank_label(color)).selectable().text_sm().muted();
            ui.spacer();
            ui.text(format!(
                "{} {}",
                tr_ui(lang, "captures"),
                prisoners_of(ctrl, color)
            )).selectable()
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
            ui.text(clock_text).selectable()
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
fn stats_panel(ui: &mut Ui<'_>, ctrl: &mut AppController, shared_info: Option<&InfoViewModel>) {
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
                        ui.text(title.clone()).selectable().text_sm().font_semibold();
                    } else {
                        ui.text(title.clone()).selectable().text_sm().muted();
                    }
                    ui.row().gap(4).items_center().children(|ui| {
                        let cur_persp = ctrl.config.ui_state.winrate_perspective_current;
                        let persp_lbl = if cur_persp {
                            tr_ui(lang, "wr_persp:current")
                        } else {
                            tr_ui(lang, "wr_persp:black")
                        };
                        if ui
                            .button(persp_lbl)
                            .small()
                            .ghost()
                            .tooltip(tr_ui(lang, "wr_persp:tip"))
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::ToggleWinratePerspective);
                        }
                        if collapse_chevron(ui, open, &title) {
                            save_panel_state(ctrl, PANEL_STATS, !open, &[]);
                        }
                    });
                });
            if open
                && let Some(info) = shared_info
            {
                if ctrl.guess.active {
                    ui.text(tr_ui(lang, "guess:spoiler_hidden"))
                        .text_sm()
                        .muted();
                    return;
                }
                let ((lost_b, lost_w), (gain_b, gain_w)) = points_lost_summary(ctrl);
                let cur_persp = info.winrate_perspective_current;
                let next = info.next_player;
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.row().w_fill().gap(6).children(|ui| {
                        stat_card(
                            ui,
                            &tr_key(lang, "stats:winrate"),
                            &info
                                .winrate
                                .map(|w| {
                                    if cur_persp {
                                        let who = if next == kata_core::Color::Black {
                                            tr_key(lang, "short color B")
                                        } else {
                                            tr_key(lang, "short color W")
                                        };
                                        let display_wr = if next == kata_core::Color::White {
                                            1.0 - w
                                        } else {
                                            w
                                        };
                                        format!("{who} {:.1}%", display_wr * 100.0)
                                    } else {
                                        let side = if w >= 0.5 {
                                            tr_key(lang, "short color B")
                                        } else {
                                            tr_key(lang, "short color W")
                                        };
                                        format!(
                                            "{side} {:.1}%",
                                            (if w >= 0.5 { w } else { 1.0 - w }) * 100.0
                                        )
                                    }
                                })
                                .unwrap_or_else(|| "-".into()),
                        );
                        stat_card(
                            ui,
                            &tr_key(lang, "tab:score"),
                            &info
                                .score_lead
                                .map(|s| {
                                    if cur_persp {
                                        let who = if next == kata_core::Color::Black {
                                            tr_key(lang, "short color B")
                                        } else {
                                            tr_key(lang, "short color W")
                                        };
                                        format!("{who} {:+.1}", next.sign() * s)
                                    } else if s >= 0.0 {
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
fn tabbed_card(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    shared_info: Option<&InfoViewModel>,
    pinned: bool,
) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let open = panel_open(ctrl, PANEL_NOTES);
    let details = panel_option(ctrl, PANEL_NOTES, "info-details").unwrap_or(false);
    let card_style = if pinned {
        panel_card_style(&t).w_fill().h_fill().p(8).gap(6)
    } else {
        panel_card_style(&t).p(8).gap(6)
    };
    ui.container(card_style)
        .children(|ui| {
            let mut new_details = details;
            let mut tab = state.info_tab_index();
            let mut toggle_panel = false;
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                if open {
                    let (changed, seg_r) = ui
                        .row()
                        .gap(0)
                        .children_with_response(|ui| {
                            ui.segmented(&mut tab).small().children(|group| {
                                group.item(0, tr_key(lang, "tab:info"));
                                group.item(1, tr_ui(lang, "candidates"));
                                group.item(2, tr_ui(lang, "coach:tab"));
                                group.item(3, tr_ui(lang, "joseki:tab"));
                                group.item(4, tr_key(lang, "tab:notes"));
                                group.item(5, tr_ui(lang, "tab:moves"));
                            })
                        });
                    crate::views::onboarding::tip(ui, &seg_r, ctrl, "studio_tabs", "");
                    if changed {
                        state.set_info_tab_index(tab);
                        if tab == 2 {
                            ctrl.dispatch(UserAction::TriggerContextualOnboarding("ctx_coach"));
                        }
                    }
                    ui.spacer();
                } else {
                    ui.text(tr_key(lang, "closedlabel:info&notes")).selectable()
                        .text_sm()
                        .muted();
                    ui.spacer();
                }
                if collapse_chevron(ui, open, &tr_key(lang, "closedlabel:info&notes")) {
                    toggle_panel = true;
                }
            });
            if open {
                // Keep the active/locked PV control strip pinned right under the tabs so it is
                // immediately visible across tabs without scrolling.
                if let Some(total) = ctrl.animating_pv.as_ref().map(|p| p.len()) {
                    let pv_lbl = tr_ui(lang, "pv_col");
                    ui.container(
                        cpui::Style::row()
                            .w_fill()
                            .px(6)
                            .py(3)
                            .gap(4)
                            .items_center()
                            .bg(t.muted)
                            .border(1, t.border)
                            .rounded(t.radius_sm),
                    )
                    .children(|ui| {
                        let mut lock_btn = ui
                            .button(if ctrl.pv_locked {
                                tr_ui(lang, "pv:locked")
                            } else {
                                tr_ui(lang, "pv:lock")
                            })
                            .icon(if ctrl.pv_locked {
                                cpui::IconName::Lock
                            } else {
                                cpui::IconName::Unlock
                            })
                            .small();
                        lock_btn = if ctrl.pv_locked {
                            lock_btn.primary()
                        } else {
                            lock_btn.ghost()
                        };
                        if lock_btn.clicked() {
                            ctrl.dispatch(UserAction::TogglePvLock);
                        }
                        if ui
                            .button("‹")
                            .small()
                            .ghost()
                            .tooltip(format!("{pv_lbl} -1"))
                            .clicked()
                        {
                            ctrl.pv_step(false);
                        }
                        ui.text(format!("{}/{}", ctrl.pv_index + 1, total))
                            .selectable()
                            .text_sm()
                            .mono();
                        if ui
                            .button("›")
                            .small()
                            .ghost()
                            .tooltip(format!("{pv_lbl} +1"))
                            .clicked()
                        {
                            ctrl.pv_step(true);
                        }
                        ui.spacer();
                        if ui
                            .button(tr_ui(lang, "pv:commit_branch"))
                            .small()
                            .ghost()
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::PlayLockedPv);
                        }
                        if ui
                            .button("×")
                            .small()
                            .ghost()
                            .tooltip(tr_ui(lang, "close"))
                            .clicked()
                        {
                            ctrl.stop_pv_animation();
                        }
                    });
                }
                match tab {
                    1 => {
                        if let Some(info) = shared_info {
                            candidates_tab(ui, ctrl, state, info, pinned);
                        }
                    }
                    2 => {
                        if pinned {
                            ui.scroll().w_fill().h_fill().gap(4).children(|ui| {
                                coach_tab(ui, ctrl, state);
                            });
                        } else {
                            coach_tab(ui, ctrl, state);
                        }
                    }
                    3 => {
                        if pinned {
                            ui.scroll().w_fill().h_fill().gap(4).children(|ui| {
                                joseki_tab(ui, ctrl, state);
                            });
                        } else {
                            joseki_tab(ui, ctrl, state);
                        }
                    }
                    4 => {
                        if pinned {
                            ui.scroll().w_fill().h_fill().gap(4).children(|ui| {
                                note_tab(ui, ctrl, state);
                            });
                        } else {
                            note_tab(ui, ctrl, state);
                        }
                    }
                    5 => moves_tab(ui, ctrl, state, pinned),
                    _ => {
                        if let Some(info) = shared_info {
                            if pinned {
                                ui.scroll().w_fill().h_fill().gap(4).children(|ui| {
                                    info_tab(ui, ctrl, state, info, &mut new_details);
                                });
                            } else {
                                info_tab(ui, ctrl, state, info, &mut new_details);
                            }
                        }
                    }
                }
            }
            if new_details != details {
                save_panel_state(ctrl, PANEL_NOTES, open, &[("info-details", new_details)]);
            } else if toggle_panel {
                save_panel_state(ctrl, PANEL_NOTES, !open, &[("info-details", details)]);
            }
        });
}

fn info_tab(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    info: &InfoViewModel,
    details: &mut bool,
) {
    let lang = ctrl.config.general.parsed_lang();
    let detail_comment = info.detail_comment.clone();
    ui.column().gap(4).children(|ui| {
        ui.row().w_fill().justify_between().items_center().children(|ui| {
            ui.text(format!(
                "{} {} · {}",
                tr_ui(lang, "move_prefix"),
                info.move_number,
                if info.next_player == kata_core::Color::Black {
                    tr_ui(lang, "black_to_play")
                } else {
                    tr_ui(lang, "white_to_play")
                },
            )).selectable()
            .text_sm()
            .font_semibold();
            ui.row().gap(6).items_center().children(|ui| {
                ui.checkbox(details, tr_key(lang, "tab:info-details"));
                if !ctrl.guess.active
                    && ui
                        .button(tr_ui(lang, "coach:explain_btn_short"))
                        .icon(IconName::Sparkle)
                        .small()
                        .ghost()
                        .clicked()
                {
                    ctrl.dispatch(UserAction::ExplainCurrentMove);
                    state.modals.request(crate::views::modals::ModalId::CoachPanel);
                }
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
        });
        if ctrl.guess.active {
            ui.text(tr_ui(lang, "guess:spoiler_hidden"))
                .text_sm()
                .muted();
            return;
        }
        // M8-37: single click on an occupied stone surfaces that stone's
        // info here (upstream badukpan.py:196-219 fills the info panel).
        if let Some(coord) = state.board.stone_click {
            stone_info_block(ui, ctrl, lang, coord);
        }
        if !detail_comment.is_empty() {
            ui.text(detail_comment).selectable().text_sm().muted();
        } else {
            let cur_persp = info.winrate_perspective_current;
            let wr_label = if cur_persp {
                format!(
                    "{} ({})",
                    tr_key(lang, "stats:winrate"),
                    tr_ui(lang, "wr_persp:current")
                )
            } else {
                tr_ui(lang, "black_winrate")
            };
            let wr_val = info
                .winrate
                .map(|w| {
                    let display_w = if cur_persp && info.next_player == kata_core::Color::White {
                        1.0 - w
                    } else {
                        w
                    };
                    format!("{:.1}%", display_w * 100.0)
                })
                .unwrap_or_else(|| "-".into());
            let score_val = info
                .score_lead
                .map(|s| {
                    let display_s = if cur_persp {
                        info.next_player.sign() * s
                    } else {
                        s
                    };
                    format!("{display_s:+.1}")
                })
                .unwrap_or_else(|| "-".into());
            stat_card(ui, &tr_ui(lang, "score_lead"), &score_val);
            stat_card(ui, &wr_label, &wr_val);
        }
        // `format_comment_lang` already embeds `ai_thoughts` when
        // `detail_comment` is populated; only render it separately as fallback.
        if !*details && info.detail_comment.is_empty() && !info.ai_thoughts.is_empty() {
            crate::cpui_compat::section_title(ui, &tr_ui(lang, "ai_thoughts"));
            ui.text(info.ai_thoughts.clone()).selectable().text_sm().muted();
        }
        // Lightweight dual-engine cross-check comparison card (only shown when active).
        let cc_relevant = ctrl.cross_check.running
            || ctrl.cross_check.node_id == Some(ctrl.game.current)
            || ctrl.cross_check.error.is_some();
        if cc_relevant {
            let t = ui.theme();
            ui.container(
                cpui::Style::column()
                    .w_fill()
                    .p(8)
                    .gap(4)
                    .bg(t.muted)
                    .border(1, t.border)
                    .rounded(t.radius_sm),
            )
            .children(|ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.text(tr_ui(lang, "crosscheck:title"))
                        .text_size(11.5)
                        .font_semibold();
                    ui.text(ctrl.cross_check.profile_name.clone())
                        .text_size(11.0)
                        .muted()
                        .truncate();
                    ui.spacer();
                    if ui.button("×").small().ghost().clicked() {
                        ctrl.dispatch(UserAction::ClearCrossCheck);
                    }
                });
                if ctrl.cross_check.running {
                    ui.row().gap(6).items_center().children(|ui| {
                        ui.spinner();
                        ui.text(tr_ui(lang, "crosscheck:running"))
                            .text_size(11.0)
                            .muted();
                    });
                } else if let Some(err) = &ctrl.cross_check.error {
                    ui.text(err.clone())
                        .selectable()
                        .text_size(11.0)
                        .text_color(t.danger);
                } else {
                    let cur_persp = ctrl.config.ui_state.winrate_perspective_current;
                    let flip = cur_persp && ctrl.game.next_player() == kata_core::Color::White;
                    let side_tag = if flip {
                        tr_key(lang, "short color W")
                    } else {
                        tr_key(lang, "short color B")
                    };
                    if let (Some(wr), Some(sc)) =
                        (ctrl.cross_check.winrate, ctrl.cross_check.score_lead)
                    {
                        let disp_wr = if flip { 1.0 - wr } else { wr };
                        let disp_sc = if flip { -sc } else { sc };
                        ui.text(format!(
                            "{side_tag} {:.1}% · {disp_sc:+.1} · {}v",
                            disp_wr * 100.0,
                            ctrl.cross_check.visits
                        ))
                        .selectable()
                        .text_size(11.5)
                        .mono();
                    }
                    let top_line = ctrl
                        .cross_check
                        .top_moves
                        .iter()
                        .map(|m| {
                            let disp_wr = if flip { 1.0 - m.winrate } else { m.winrate };
                            format!("{} ({side_tag} {:.1}%)", m.move_gtp, disp_wr * 100.0)
                        })
                        .collect::<Vec<_>>()
                        .join("  ");
                    if !top_line.is_empty() {
                        ui.text(top_line)
                            .selectable()
                            .text_size(11.0)
                            .mono()
                            .muted();
                    }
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
            )).selectable()
            .text_sm()
            .font_semibold();
            ui.spacer();
            ui.text(format!("{} {}", tr_ui(lang, "move_prefix"), node.depth)).selectable()
                .text_sm()
                .muted();
        });
        if let Some(pl) = tree.points_lost(nid) {
            let (label, value) = if pl > 0.0 {
                (tr_key(lang, "stats:pointslost"), format!("{pl:.1}"))
            } else {
                (tr_key(lang, "stats:pointsgained"), format!("{:.1}", -pl))
            };
            ui.text(format!("{label} {value}")).selectable().text_sm().muted();
        }
        if !node.note.is_empty() {
            ui.text(node.note.clone()).selectable().text_sm().muted().truncate();
        }
    });
}

fn candidates_tab(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    info: &InfoViewModel,
    pinned: bool,
) {
    let lang = ctrl.config.general.parsed_lang();
    if ctrl.guess.active {
        state.board.table_hover_pv = None;
        ui.text(tr_ui(lang, "guess:spoiler_hidden"))
            .text_sm()
            .muted();
        return;
    }
    if info.candidates.is_empty() {
        state.board.table_hover_pv = None;
        ui.text(tr_ui(lang, "no_analysis_yet")).text_sm().muted();
        return;
    }
    let body = if pinned {
        ui.column().w_fill().h_fill().gap(4)
    } else {
        ui.column().w_fill().gap(4)
    };
    body.children(|ui| {
        ui.row().w_fill().items_center().justify_between().children(|ui| {
            ui.text(tr_key(lang, "stats:winrate"))
                .selectable()
                .text_size(11.0)
                .muted();
            let persp_lbl = if info.winrate_perspective_current {
                tr_ui(lang, "wr_persp:current")
            } else {
                tr_ui(lang, "wr_persp:black")
            };
            if ui
                .button(persp_lbl)
                .small()
                .ghost()
                .tooltip(tr_ui(lang, "wr_persp:tip"))
                .clicked()
            {
                ctrl.dispatch(UserAction::ToggleWinratePerspective);
            }
        });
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
        let resp = ui.key("candidates-table", |ui| {
            let mut table = ui.table(&columns, rows).row_height(20).selected(&mut selected);
            if pinned {
                table = table.h_fill();
            }
            table.show(|row, i| {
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
            })
        });
        let clicked = resp.activated().or(selected.filter(|_| resp.changed()));
        state.board.table_hover_pv = resp
            .hovered()
            .and_then(|idx| info.candidates.get(idx))
            .and_then(|cand| cand.coord);
        if let Some(index) = clicked
            && let Some(coord) = info.candidates.get(index).and_then(|c| c.coord)
        {
            ctrl.dispatch(UserAction::PlayIntersection(coord));
        } else {
            state.candidate_selected = selected;
        }
    });
}

fn edit_toolbox_card(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    use crate::actions::{EditTool, MoveNumberMode};
    use kata_core::{BoardTransform, SgfAnnotation};
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let active_tool = ctrl.edit.tool;

    ui.container(panel_card_style(&t).p(8).gap(6))
        .children(|ui| {
            // 1. Header row: badge | spacer | Undo | Redo | Game Info icon | Exit.
            ui.row().w_fill().gap(4).items_center().children(|ui| {
                badge_pill(
                    ui,
                    &tr_ui(lang, "edit:toolbox_title"),
                    t.accent,
                    t.foreground,
                );
                ui.spacer();
                if ui
                    .button("↺")
                    .small()
                    .ghost()
                    .disabled(!ctrl.edit.can_undo())
                    .tooltip(format!("{} (Ctrl+Z)", tr_ui(lang, "edit:undo")))
                    .clicked()
                {
                    ctrl.dispatch(UserAction::EditUndo);
                }
                if ui
                    .button("↻")
                    .small()
                    .ghost()
                    .disabled(!ctrl.edit.can_redo())
                    .tooltip(format!("{} (Ctrl+Y)", tr_ui(lang, "edit:redo")))
                    .clicked()
                {
                    ctrl.dispatch(UserAction::EditRedo);
                }
                if ui
                    .button("")
                    .icon(IconName::FileText)
                    .small()
                    .ghost()
                    .tooltip(tr_ui(lang, "game_info:menu"))
                    .clicked()
                {
                    state.modals.request(crate::views::modals::ModalId::GameInfo);
                }
                if ui
                    .button(tr_ui(lang, "edit:exit"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    ctrl.dispatch(UserAction::SetEditMode(false));
                }
            });

            // 2. Strict 3x3 nine-grid tool palette.
            let nine_grid = [
                (
                    EditTool::BlackStone,
                    format!("● {}", tr_ui(lang, "edit:tool_black")),
                    "1 / Space",
                ),
                (
                    EditTool::WhiteStone,
                    format!("○ {}", tr_ui(lang, "edit:tool_white")),
                    "2 / Space",
                ),
                (
                    EditTool::AutoMove,
                    format!("⇅ {}", tr_ui(lang, "edit:tool_auto")),
                    "3",
                ),
                (EditTool::Triangle, tr_ui(lang, "edit:tool_tr"), "TR"),
                (EditTool::Circle, tr_ui(lang, "edit:tool_cr"), "CR"),
                (EditTool::Square, tr_ui(lang, "edit:tool_sq"), "SQ"),
                (EditTool::Cross, tr_ui(lang, "edit:tool_ma"), "MA"),
                (EditTool::Label, tr_ui(lang, "edit:tool_lb"), "LB"),
                (
                    EditTool::Eraser,
                    format!("⌫ {}", tr_ui(lang, "edit:tool_eraser")),
                    "4",
                ),
            ];
            ui.container(Style::grid_cols(3).gap(5).w_fill())
                .children(|ui| {
                    for (tool, label, tip) in nine_grid {
                        ui.key(tip, |ui| {
                            let mut btn = ui.button(label).small().w_fill().tooltip(tip);
                            if tool == active_tool {
                                btn = btn.primary();
                            }
                            if btn.clicked() {
                                ctrl.dispatch(UserAction::SetEditTool(tool));
                            }
                        });
                    }
                });

            // 3. Strict 2-col property row: Label input | Next Player (`PL`).
            ui.container(Style::grid_cols(2).gap(6).w_fill())
                .children(|ui| {
                    ui.row().w_fill().gap(4).items_center().children(|ui| {
                        ui.text(tr_ui(lang, "edit:label_next"))
                            .text_size(11.0)
                            .muted();
                        let mut lbl = ctrl.edit.next_label.clone();
                        ui.text_input(&mut lbl).w_fill().mono();
                        if lbl != ctrl.edit.next_label {
                            ctrl.dispatch(UserAction::SetEditLabel(lbl));
                        }
                    });
                    ui.row().w_fill().gap(4).items_center().children(|ui| {
                        ui.text(tr_ui(lang, "edit:next_player"))
                            .text_size(11.0)
                            .muted();
                        ui.spacer();
                        let next_p = ctrl.game.next_player();
                        let mut pl_idx = usize::from(next_p == kata_core::Color::White);
                        let b_lbl = tr_key(lang, "short color B");
                        let w_lbl = tr_key(lang, "short color W");
                        let pl_changed = ui.segmented(&mut pl_idx).small().children(|g| {
                            g.item(0, b_lbl);
                            g.item(1, w_lbl);
                        });
                        if pl_changed {
                            let color = if pl_idx == 1 {
                                kata_core::Color::White
                            } else {
                                kata_core::Color::Black
                            };
                            ctrl.dispatch(UserAction::EditSetNextPlayer(color));
                        }
                    });
                });

            // Divider.
            ui.container(Style::row().w_fill().h(1).bg(t.border))
                .children(|_| {});

            // 4. Strict 3-col sub-tab strip.
            let active_tab = ctrl.edit.active_tab.min(2);
            let tabs = [
                (0usize, "edit:tab_annotate"),
                (1usize, "edit:tab_board"),
                (2usize, "edit:tab_export"),
            ];
            ui.container(Style::grid_cols(3).gap(4).w_fill())
                .children(|ui| {
                    for (idx, key) in tabs {
                        ui.key(key, |ui| {
                            let mut btn = ui.button(tr_ui(lang, key)).small().w_fill();
                            if active_tab == idx {
                                btn = btn.primary();
                            } else {
                                btn = btn.ghost();
                            }
                            if btn.clicked() {
                                ctrl.edit.active_tab = idx;
                            }
                        });
                    }
                });

            // 5. Tab body.
            match active_tab {
                0 => {
                    let cur_anns = ctrl.game.node_sgf_annotations(ctrl.game.current);
                    let ann_buttons = [
                        (SgfAnnotation::Brilliant, "edit:ann_brilliant", "TE[2]"),
                        (SgfAnnotation::Good, "edit:ann_good", "TE[1]"),
                        (SgfAnnotation::Interesting, "edit:ann_interesting", "IT[1]"),
                        (SgfAnnotation::Doubtful, "edit:ann_doubtful", "DO[1]"),
                        (SgfAnnotation::Mistake, "edit:ann_mistake", "BM[1]"),
                        (SgfAnnotation::Blunder, "edit:ann_blunder", "BM[2]"),
                        (SgfAnnotation::GoodForBlack, "edit:ann_gb", "GB[1]"),
                        (SgfAnnotation::GoodForWhite, "edit:ann_gw", "GW[1]"),
                        (SgfAnnotation::Even, "edit:ann_even", "DM[1]"),
                    ];
                    ui.container(Style::grid_cols(3).gap(4).w_fill())
                        .children(|ui| {
                            for (ann, key, tip) in ann_buttons {
                                ui.key(key, |ui| {
                                    let active = cur_anns.contains(&ann);
                                    let mut btn =
                                        ui.button(tr_ui(lang, key)).small().w_fill().tooltip(tip);
                                    if active {
                                        btn = btn.primary();
                                    }
                                    if btn.clicked() {
                                        ctrl.dispatch(UserAction::EditToggleAnnotation(ann));
                                    }
                                });
                            }
                        });

                    let show_mn = ctrl.show_move_numbers;
                    let mn_mode = ctrl.move_number_mode;
                    let has_mn_reset = ctrl
                        .game
                        .tree
                        .node(ctrl.game.current)
                        .properties
                        .contains_key("MN");
                    ui.container(Style::grid_cols(4).gap(4).w_fill())
                        .children(|ui| {
                            ui.key("mn_hide", |ui| {
                                let mut b = ui
                                    .button(tr_ui(lang, "edit:mn_hide"))
                                    .small()
                                    .w_fill()
                                    .tooltip(tr_ui(lang, "edit:mn_hide_tip"));
                                if !show_mn {
                                    b = b.primary();
                                }
                                if b.clicked() {
                                    ctrl.dispatch(UserAction::SetMoveNumberMode {
                                        show: false,
                                        mode: mn_mode,
                                    });
                                }
                            });
                            ui.key("mn_all", |ui| {
                                let mut b = ui
                                    .button(tr_ui(lang, "edit:mn_all"))
                                    .small()
                                    .w_fill()
                                    .tooltip(tr_ui(lang, "edit:mn_all_tip"));
                                if show_mn && mn_mode == MoveNumberMode::All {
                                    b = b.primary();
                                }
                                if b.clicked() {
                                    ctrl.dispatch(UserAction::SetMoveNumberMode {
                                        show: true,
                                        mode: MoveNumberMode::All,
                                    });
                                }
                            });
                            ui.key("mn_last10", |ui| {
                                let mut b = ui
                                    .button(tr_ui(lang, "edit:mn_last10"))
                                    .small()
                                    .w_fill()
                                    .tooltip(tr_ui(lang, "edit:mn_last10_tip"));
                                if show_mn && mn_mode == MoveNumberMode::Last(10) {
                                    b = b.primary();
                                }
                                if b.clicked() {
                                    ctrl.dispatch(UserAction::SetMoveNumberMode {
                                        show: true,
                                        mode: MoveNumberMode::Last(10),
                                    });
                                }
                            });
                            ui.key("mn_reset", |ui| {
                                let mut b = ui
                                    .button(tr_ui(lang, "edit:mn_reset"))
                                    .small()
                                    .w_fill()
                                    .tooltip("MN[1]");
                                if has_mn_reset {
                                    b = b.primary();
                                }
                                if b.clicked() {
                                    ctrl.dispatch(UserAction::EditToggleMoveNumberReset);
                                }
                            });
                        });
                }
                1 => {
                    let transforms = [
                        (BoardTransform::FlipHorizontal, "edit:flip_h", "edit:flip_h_tip"),
                        (BoardTransform::FlipVertical, "edit:flip_v", "edit:flip_v_tip"),
                        (BoardTransform::RotateCw90, "edit:rotate_cw", "edit:rotate_cw_tip"),
                        (BoardTransform::SwapColors, "edit:swap_colors", "edit:swap_colors_tip"),
                    ];
                    ui.container(Style::grid_cols(4).gap(4).w_fill())
                        .children(|ui| {
                            for (tr, key, tip_key) in transforms {
                                ui.key(key, |ui| {
                                    if ui
                                        .button(tr_ui(lang, key))
                                        .small()
                                        .w_fill()
                                        .tooltip(tr_ui(lang, tip_key))
                                        .clicked()
                                    {
                                        ctrl.dispatch(UserAction::EditTransformBoard(tr));
                                    }
                                });
                            }
                        });

                    let is_root = ctrl.game.current == ctrl.game.tree.root;
                    ui.container(Style::grid_cols(2).gap(4).w_fill())
                        .children(|ui| {
                            if ui
                                .button(tr_ui(lang, "edit:truncate_setup"))
                                .small()
                                .w_fill()
                                .disabled(is_root)
                                .tooltip(tr_ui(lang, "edit:truncate_setup_tip"))
                                .clicked()
                            {
                                state.modals.pending_confirm = Some(
                                    crate::views::modals::tree_zoom::ConfirmAction::TruncateToSetup,
                                );
                                state.modals.request(crate::views::modals::ModalId::Confirm);
                            }
                            if ui
                                .button(tr_ui(lang, "edit:clear_board"))
                                .icon(IconName::Trash)
                                .small()
                                .w_fill()
                                .tooltip(tr_ui(lang, "edit:clear_board_tip"))
                                .clicked()
                            {
                                if ctrl.game.tree.nodes.len() > 1
                                    || !ctrl.game.board.stones().is_empty()
                                {
                                    state.modals.pending_confirm = Some(
                                        crate::views::modals::tree_zoom::ConfirmAction::ClearBoardForEdit,
                                    );
                                    state.modals.request(crate::views::modals::ModalId::Confirm);
                                } else {
                                    ctrl.dispatch(UserAction::EditClearBoard);
                                }
                            }
                        });

                    ui.container(Style::grid_cols(2).gap(4).w_fill())
                        .children(|ui| {
                            if ui
                                .button(tr_ui(lang, "edit:clear_marks"))
                                .small()
                                .w_fill()
                                .clicked()
                            {
                                ctrl.dispatch(UserAction::EditClearAllMarks);
                            }
                            if ui
                                .button(tr_ui(lang, "edit:delete_branch"))
                                .small()
                                .w_fill()
                                .variant(cpui::ButtonVariant::Danger)
                                .disabled(is_root)
                                .clicked()
                            {
                                state.modals.pending_confirm = Some(
                                    crate::views::modals::tree_zoom::ConfirmAction::DeleteBranch {
                                        node: ctrl.game.current,
                                        subtree_count:
                                            crate::views::modals::tree_zoom::subtree_node_count(
                                                ctrl,
                                                ctrl.game.current,
                                            ),
                                    },
                                );
                                state.modals.request(crate::views::modals::ModalId::Confirm);
                            }
                        });
                }
                _ => {
                    let preview_open = ctrl.edit.show_sgf_preview;
                    let cached_sgf: Option<std::sync::Arc<str>> = preview_open.then(|| {
                        let cache_key = (
                            ctrl.game.game_gen,
                            ctrl.game.tree_gen,
                            ctrl.tree_analysis_rev,
                        );
                        match &state.sgf_preview_cache {
                            Some((k, s)) if *k == cache_key => s.clone(),
                            _ => {
                                let s: std::sync::Arc<str> =
                                    std::sync::Arc::from(ctrl.sgf_string());
                                state.sgf_preview_cache = Some((cache_key, s.clone()));
                                s
                            }
                        }
                    });
                    let has_roi = ctrl.game.region_of_interest.is_some();
                    ui.container(Style::grid_cols(4).gap(4).w_fill())
                        .children(|ui| {
                            ui.checkbox(
                                &mut ctrl.edit.export_move_numbers,
                                tr_ui(lang, "edit:exp_mn"),
                            );
                            ui.checkbox(
                                &mut ctrl.edit.export_coords,
                                tr_ui(lang, "edit:exp_coords"),
                            );
                            ui.checkbox(
                                &mut ctrl.edit.export_marks,
                                tr_ui(lang, "edit:exp_marks"),
                            );
                            ui.checkbox(
                                &mut ctrl.edit.export_crop_roi,
                                tr_ui(lang, "edit:exp_roi"),
                            )
                            .disabled(!has_roi);
                        });
                    ui.container(Style::grid_cols(2).gap(4).w_fill())
                        .children(|ui| {
                            if ui
                                .button(tr_ui(lang, "edit:export_png"))
                                .icon(IconName::Download)
                                .small()
                                .w_fill()
                                .clicked()
                            {
                                state.file.export_board_png_request = true;
                            }
                            if ui
                                .button(tr_ui(lang, "edit:copy_png"))
                                .icon(IconName::Copy)
                                .small()
                                .w_fill()
                                .clicked()
                            {
                                let theme = crate::theme::BoardTheme::from_config(
                                    &ctrl.config.ui_state.board_theme,
                                );
                                let (vm, roi) =
                                    crate::views::board::export::build_diagram_view_model(ctrl);
                                match crate::views::board::export::render_board_diagram_png(
                                    &vm, theme, roi,
                                ) {
                                    Ok((png_bytes, w, h)) => {
                                        if let Some(img) = cpui::ClipboardImage::from_png(png_bytes)
                                        {
                                            ui.copy_image(img);
                                            ctrl.set_status_bi(
                                                format!("已复制棋图（{w}×{h}）到剪贴板"),
                                                format!(
                                                    "Copied board diagram ({w}×{h}) to clipboard"
                                                ),
                                            );
                                        } else {
                                            ctrl.set_status_bi(
                                                "剪贴板图像编码失败",
                                                "Failed to prepare clipboard image",
                                            );
                                        }
                                    }
                                    Err(e) => {
                                        ctrl.set_status_bi(
                                            format!("生成棋图失败: {e}"),
                                            format!("Failed to render board diagram: {e}"),
                                        );
                                    }
                                }
                            }
                        });
                    ui.container(Style::grid_cols(2).gap(4).w_fill())
                        .children(|ui| {
                            if ui
                                .button(tr_ui(lang, "edit:save_dojo"))
                                .icon(IconName::PlusCircle)
                                .small()
                                .w_fill()
                                .primary()
                                .clicked()
                            {
                                state.modals.request(crate::views::modals::ModalId::SaveDojo);
                            }
                            if ui
                                .button(tr_ui(lang, "edit:sgf_save"))
                                .icon(IconName::Save)
                                .small()
                                .w_fill()
                                .clicked()
                            {
                                match ctrl.game.sgf_filename.clone() {
                                    Some(path) => ctrl.dispatch(UserAction::SaveSgf(path)),
                                    None => state.file.save_request = true,
                                }
                            }
                        });
                    ui.container(Style::grid_cols(2).gap(4).w_fill())
                        .children(|ui| {
                            if ui
                                .button(tr_ui(lang, "edit:sgf_copy"))
                                .icon(IconName::Copy)
                                .small()
                                .w_fill()
                                .clicked()
                            {
                                let sgf_str = ctrl.sgf_string();
                                ui.copy_text(sgf_str);
                                ctrl.set_status_pub(tr_ui(lang, "edit:sgf_copied"));
                            }
                            if ui
                                .button(tr_ui(lang, "edit:sgf_preview"))
                                .icon(if preview_open {
                                    IconName::ChevronUp
                                } else {
                                    IconName::ChevronDown
                                })
                                .small()
                                .w_fill()
                                .clicked()
                            {
                                ctrl.edit.show_sgf_preview = !preview_open;
                            }
                        });
                    let roi_hint = if ctrl.game.region_of_interest.is_some() {
                        tr_ui(lang, "edit:roi_crop_active")
                    } else {
                        tr_ui(lang, "edit:roi_export_hint")
                    };
                    ui.text(roi_hint).text_size(11.0).muted();
                    if let Some(ref sgf_text) = cached_sgf {
                        ui.container(
                            Style::column()
                                .w_fill()
                                .p(6)
                                .bg(t.muted)
                                .border(1, t.border)
                                .rounded(t.radius_sm),
                        )
                        .children(|ui| {
                            ui.scroll().both_axes().w_fill().max_h(120.0).children(|ui| {
                                ui.text(sgf_text.as_ref())
                                    .selectable()
                                    .text_size(11.0)
                                    .mono();
                            });
                        });
                    }
                }
            }

            // 6. Compact 1-line shortcut hint.
            ui.text(tr_ui(lang, "edit:manual_hint"))
                .text_size(10.5)
                .muted();
        });
}

fn sync_note_drafts(ctrl: &AppController, state: &mut AppUiState) {
    if state.note_game_gen != ctrl.game.game_gen
        || state.note_node != Some(ctrl.game.current)
        || state.note_history_rev != ctrl.edit.history_rev
    {
        state.note_game_gen = ctrl.game.game_gen;
        state.note_node = Some(ctrl.game.current);
        state.note_history_rev = ctrl.edit.history_rev;
        state.note_draft = ctrl.current_note();
        state.edit_node_name_draft = ctrl.game.node_name(ctrl.game.current).to_string();
    }
}

fn edit_note_card(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    sync_note_drafts(ctrl, state);
    let depth = ctrl.game.tree.node(ctrl.game.current).depth;
    let title = if depth == 0 {
        tr_ui(lang, "edit:root_note")
    } else {
        tr_ui(lang, "edit:note_card_title").replace("{n}", &depth.to_string())
    };
    ui.container(panel_card_style(&t).p(8).gap(6))
        .children(|ui| {
            ui.row().w_fill().gap(4).items_center().children(|ui| {
                badge_pill(ui, &title, t.warning, t.foreground);
                ui.spacer();
                if ui
                    .button(tr_ui(lang, "edit:prev_note"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    ctrl.dispatch(UserAction::JumpNote(-1));
                }
                if ui
                    .button(tr_ui(lang, "edit:next_note"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    ctrl.dispatch(UserAction::JumpNote(1));
                }
                if ctrl.records.active_name.is_some()
                    && ui
                        .button(tr_ui(lang, "note:save_inplace"))
                        .icon(IconName::Save)
                        .small()
                        .ghost()
                        .clicked()
                {
                    ctrl.dispatch(UserAction::SaveCommentAtCurrent(state.note_draft.clone()));
                }
            });
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.text(tr_ui(lang, "edit:node_name"))
                    .text_size(11.0)
                    .muted();
                ui.text_input(&mut state.edit_node_name_draft)
                    .w_fill()
                    .placeholder(tr_ui(lang, "edit:node_name_ph"));
            });
            ui.textarea(&mut state.note_draft)
                .w_fill()
                .h(72.0)
                .placeholder(tr_key(lang, "SGF Notes Hint"));
        });
    let cur_name = ctrl.game.node_name(ctrl.game.current);
    if state.edit_node_name_draft != cur_name {
        ctrl.dispatch(UserAction::EditSetNodeName(
            state.edit_node_name_draft.clone(),
        ));
    }
    if state.note_draft != ctrl.current_note() {
        ctrl.dispatch(UserAction::SetNote(state.note_draft.clone()));
    }
}
fn mini_eval_board_card(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    shared_info: Option<&InfoViewModel>,
) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let size = ctrl.game.tree.board_size;
    let stones: Vec<(kata_core::Coord, kata_core::Color)> = ctrl
        .game
        .board
        .stones()
        .into_iter()
        .filter_map(|m| Some((m.coords?, m.player)))
        .collect();
    let ownership = ctrl
        .game
        .tree
        .node(ctrl.game.current)
        .analysis
        .ownership
        .clone();
    let pv_moves: Vec<(kata_core::Coord, kata_core::Color, usize)> = ctrl
        .animating_pv
        .as_ref()
        .or_else(|| {
            shared_info
                .and_then(|i| i.candidates.first())
                .map(|c| &c.pv_moves)
        })
        .map(|pv| {
            pv.iter()
                .take(10)
                .enumerate()
                .filter_map(|(i, m)| Some((m.coords?, m.player, i + 1)))
                .collect()
        })
        .unwrap_or_default();
    let best_caption = shared_info.and_then(|i| {
        let c = i.candidates.first()?;
        Some(format!("{} · {} · {}", c.label, c.winrate, c.score))
    });

    ui.container(panel_card_style(&t).p(8).gap(6))
        .children(|ui| {
            ui.row().w_fill().items_center().justify_between().children(|ui| {
                ui.text(tr_ui(lang, "mini_eval:title"))
                    .selectable()
                    .text_sm()
                    .font_semibold();
                if ui
                    .button("×")
                    .small()
                    .ghost()
                    .clicked()
                {
                    ctrl.dispatch(UserAction::ToggleMiniEvalBoard);
                }
            });
            ui.row().w_fill().justify_center().children(|ui| {
                let side = 220u32;
                let fside = side as f32;
                let margin = 12.0f32;
                let rotation = ctrl.rotation % 4;
                let view = crate::board_geometry::rotated_size(size, rotation);
                let cols = view.x.max(2) as f32;
                let rows = view.y.max(2) as f32;
                let step_x = (fside - margin * 2.0) / (cols - 1.0);
                let step_y = (fside - margin * 2.0) / (rows - 1.0);
                let step = step_x.min(step_y);
                let grid_w = step * (cols - 1.0);
                let grid_h = step * (rows - 1.0);
                let ox = (fside - grid_w) * 0.5;
                let oy = (fside - grid_h) * 0.5;
                let board_theme =
                    crate::theme::BoardTheme::from_config(&ctrl.config.ui_state.board_theme);
                let flat_print = board_theme.is_flat_print();
                let board_bg = board_theme.board_base();
                let line_col = board_theme.grid_line();
                ui.canvas(side, side).pointer_events_none().paint(move |p| {
                    p.rounded(cpui::Rect::new(0.0, 0.0, fside, fside), 6.0, board_bg);
                    if flat_print {
                        p.line((0.5, 0.5), (fside - 0.5, 0.5), 1.0, cpui::Color::hex(0xCBD5E1));
                        p.line((0.5, fside - 0.5), (fside - 0.5, fside - 0.5), 1.0, cpui::Color::hex(0xCBD5E1));
                        p.line((0.5, 0.5), (0.5, fside - 0.5), 1.0, cpui::Color::hex(0xCBD5E1));
                        p.line((fside - 0.5, 0.5), (fside - 0.5, fside - 0.5), 1.0, cpui::Color::hex(0xCBD5E1));
                    }
                    // Ownership heatmap squares (safe row/col iteration + board rotation).
                    if let Some(ref own) = ownership {
                        let grid = kata_core::var_to_grid(own, size);
                        for (y, row) in grid.iter().enumerate() {
                            for (x, &v) in row.iter().enumerate() {
                                if v.abs() < 0.15 {
                                    continue;
                                }
                                let (gx, gy) = crate::board_geometry::rotated_grid_pos(
                                    kata_core::Coord::new(x as u8, y as u8),
                                    size,
                                    rotation,
                                );
                                let cx = ox + gx as f32 * step;
                                let cy = oy + gy as f32 * step;
                                let col = if v > 0.0 {
                                    cpui::Color::hex(0x111118).alpha((v * 0.55).min(0.65))
                                } else if flat_print {
                                    cpui::Color::hex(0xB8C0CE).alpha((-v * 0.72).min(0.72))
                                } else {
                                    cpui::Color::hex(0xFFFFFF).alpha((-v * 0.65).min(0.75))
                                };
                                p.rounded(
                                    cpui::Rect::new(cx - step * 0.48, cy - step * 0.48, step * 0.96, step * 0.96),
                                    1.0,
                                    col,
                                );
                            }
                        }
                    }
                    // Thin grid lines.
                    for i in 0..view.x {
                        let x = ox + i as f32 * step;
                        p.line((x, oy), (x, oy + grid_h), 0.7, line_col);
                    }
                    for j in 0..view.y {
                        let y = oy + j as f32 * step;
                        p.line((ox, y), (ox + grid_w, y), 0.7, line_col);
                    }
                    // Stones on the board.
                    let sr = (step * 0.46).max(2.0);
                    for &(coord, color) in &stones {
                        let (gx, gy) =
                            crate::board_geometry::rotated_grid_pos(coord, size, rotation);
                        let cx = ox + gx as f32 * step;
                        let cy = oy + gy as f32 * step;
                        let (fill, ring, ring_w) = if flat_print {
                            if color == kata_core::Color::Black {
                                (cpui::Color::hex(0x111111), cpui::Color::hex(0x111111), 0.8)
                            } else {
                                (cpui::Color::hex(0xFFFFFF), cpui::Color::hex(0x111111), 1.0)
                            }
                        } else if color == kata_core::Color::Black {
                            (cpui::Color::hex(0x18181B), cpui::Color::hex(0x334155), 0.7)
                        } else {
                            (cpui::Color::hex(0xF8FAFC), cpui::Color::hex(0x334155), 0.7)
                        };
                        p.rounded(cpui::Rect::new(cx - sr, cy - sr, sr * 2.0, sr * 2.0), sr, fill);
                        p.circle((cx, cy), sr, ring_w, ring);
                    }
                    // PV numbered stones 1..=10.
                    let font = cpui::Font::ui((step * 0.62).clamp(6.0, 10.0)).bold();
                    for &(coord, color, num) in &pv_moves {
                        let (gx, gy) =
                            crate::board_geometry::rotated_grid_pos(coord, size, rotation);
                        let cx = ox + gx as f32 * step;
                        let cy = oy + gy as f32 * step;
                        let (fill, ink) = if color == kata_core::Color::Black {
                            (cpui::Color::hex(0x0F766E), cpui::Color::hex(0xFFFFFF))
                        } else {
                            (cpui::Color::hex(0xFDE68A), cpui::Color::hex(0x111827))
                        };
                        p.rounded(cpui::Rect::new(cx - sr, cy - sr, sr * 2.0, sr * 2.0), sr, fill);
                        if flat_print {
                            p.circle((cx, cy), sr, 0.7, cpui::Color::hex(0x111111));
                        }
                        let txt = num.to_string();
                        let tw = p.measure(font, &txt);
                        p.text(font, (cx - tw * 0.5, cy - font.size * 0.55), &txt, ink);
                    }
                });
            });
            if let Some(cap) = best_caption {
                ui.text(cap).selectable().text_size(11.0).mono().muted();
            } else {
                ui.text(tr_ui(lang, "mini_eval:no_eval"))
                    .selectable()
                    .text_size(11.0)
                    .muted();
            }
        });
}

fn coach_tab(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    if ctrl.guess.active {
        ui.text(tr_ui(lang, "guess:spoiler_hidden"))
            .text_sm()
            .muted();
        return;
    }
    ui.column().w_fill().gap(6).children(|ui| {
        ui.flow().gap(4).children(|ui| {
            if ui
                .button(tr_ui(lang, "coach:explain_move"))
                .icon(IconName::Sparkle)
                .small()
                .primary()
                .tooltip(tr_ui(lang, "coach:explain_move_tip"))
                .clicked()
            {
                ctrl.dispatch(UserAction::ExplainCurrentMove);
            }
            if ui
                .button(tr_ui(lang, "coach:explain_picks"))
                .icon(IconName::MessageSquare)
                .small()
                .tooltip(tr_ui(lang, "coach:explain_picks_tip"))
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
                .tooltip(tr_ui(lang, "coach:batch_start_tip"))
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
                .tooltip(tr_ui(lang, "dojo:extract_mistake_tip"))
                .clicked()
            {
                ctrl.dispatch(UserAction::ExtractCurrentMistakeToDojo);
                state.modals.request(crate::views::modals::ModalId::Dojo);
            }
            if ui
                .button(tr_ui(lang, "coach:explain_summary"))
                .icon(IconName::FileText)
                .small()
                .tooltip(tr_ui(lang, "coach:explain_summary_tip"))
                .clicked()
            {
                ctrl.dispatch(UserAction::ExplainGameSummary);
                state.modals.request(crate::views::modals::ModalId::CoachPanel);
            }
            if !ctrl.coach.display_text.is_empty()
                && ui
                    .button(tr_ui(lang, "coach:copy_text"))
                    .icon(IconName::Copy)
                    .small()
                    .ghost()
                    .clicked()
            {
                ui.copy_text(&ctrl.coach.display_text);
                ctrl.set_status_pub(tr_ui(lang, "coach:copied"));
            }
            if ui
                .button(tr_ui(lang, "coach:expand_panel"))
                .icon(IconName::ZoomIn)
                .small()
                .ghost()
                .tooltip("F4")
                .clicked()
            {
                state.modals.request(crate::views::modals::ModalId::CoachPanel);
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

        if ctrl.coach.running {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.spinner();
                ui.text(tr_ui(lang, "coach:streaming")).selectable()
                    .text_sm()
                    .text_color(t.accent);
            });
        }

        if ctrl.coach.waiting_for_review_before_batch {
            ui.text(tr_ui(lang, "coach:waiting_review")).selectable()
                .text_sm()
                .text_color(t.warning);
        } else if let Some(b) = &ctrl.coach.batch {
            ui.text(
                tr_ui(lang, "coach:batch_progress")
                    .replace("{done}", &b.completed.to_string())
                    .replace("{total}", &b.total.to_string()),
            ).selectable()
            .text_sm()
            .mono()
            .text_color(t.accent);
        }
        if !ctrl.coach.title.is_empty() {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.text(ctrl.coach.title.clone()).selectable().text_sm().font_semibold();
                if let Some(grade) = ctrl.coach.verdict {
                    let color = match grade {
                        kata_ai::VerdictGrade::Great | kata_ai::VerdictGrade::Good => t.success,
                        kata_ai::VerdictGrade::Ok => t.muted_foreground,
                        kata_ai::VerdictGrade::Inaccuracy => t.warning,
                        kata_ai::VerdictGrade::Mistake | kata_ai::VerdictGrade::Blunder => t.danger,
                    };
                    badge_pill(ui, grade.label(lang), color, t.foreground);
                }
            });
        }
        if !ctrl.coach.verdict_text.is_empty() {
            ui.text(ctrl.coach.verdict_text.clone()).selectable().text_sm();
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
                ui.text(tr_ui(lang, "coach:facts_title")).selectable()
                    .text_size(11.0)
                    .font_semibold()
                    .muted();
                ui.text(format!(
                    "{}: {} ({})",
                    tr_ui(lang, "coach:facts_pos"),
                    facts.position_kind.label(lang),
                    facts.gtp
                )).selectable()
                .text_sm();
                ui.text(format!(
                    "{}: {}",
                    tr_ui(lang, "coach:facts_touch"),
                    facts.touch_facts.describe_zh()
                )).selectable()
                .text_sm();
                ui.text(format!(
                    "{}: {}",
                    tr_ui(lang, "coach:facts_corners"),
                    facts.corner_facts.describe_zh()
                )).selectable()
                .text_sm()
                .muted();
            });
        }
        if let Some(err) = ctrl.coach.last_error.clone() {
            ui.text(err).selectable().text_sm().text_color(t.danger);
        }
        ui.scroll().w_fill().max_h(160.0).children(|ui| {
            if !ctrl.coach.display_text.is_empty() {
                ui.text(ctrl.coach.display_text.clone()).selectable().text_sm();
            } else if ctrl.coach.title.is_empty() {
                ui.text(tr_ui(lang, "coach:empty_hint")).selectable().text_sm().muted();
            }
        });
    });
}

fn joseki_tab(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    ui.column().w_fill().gap(6).children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(tr_ui(lang, "joseki:matches_title")).selectable()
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
                .button(tr_ui(lang, "coach:explain_joseki"))
                .icon(IconName::MessageSquare)
                .small()
                .ghost()
                .clicked()
            {
                ctrl.dispatch(UserAction::ExplainJosekiContext);
                state.modals.request(crate::views::modals::ModalId::CoachPanel);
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
            ui.text(tr_ui(lang, "joseki:empty")).selectable().text_sm().muted();
            return;
        }
        ui.scroll().w_fill().max_h(180.0).gap(4).children(|ui| {
            for m in matches {
                ui.key(format!("st-jos-{:?}", m.quadrant), |ui| {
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
                            badge_pill(
                                ui,
                                &crate::i18n::joseki_quadrant_label(lang, m.quadrant),
                                t.accent,
                                t.foreground,
                            );
                            ui.text(m.family.clone()).selectable().text_sm().font_semibold().truncate();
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
                                    badge_pill(
                                        ui,
                                        &crate::i18n::joseki_category_label(lang, b.category),
                                        col,
                                        t.foreground,
                                    );
                                    ui.text(b.label.clone()).selectable().text_size(11.0).truncate();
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
                                        ui.text(format!("{delta:+.1}")).selectable()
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
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    // Sync the draft when the current node, game_gen, or edit history changes.
    sync_note_drafts(ctrl, state);
    let translated_text = ctrl.current_node_translated_comment().map(str::to_string);
    let has_tr = ctrl.active_translation_is_fresh();
    let view_mode = ctrl.records.translation_view_mode;
    let is_translating = ctrl.records.translating;

    let bookmarks = ctrl.bookmarked_nodes();
    let is_bookmarked = ctrl.is_node_bookmarked(ctrl.game.current);
    let has_notes_nav = !bookmarks.is_empty();

    ui.column().w_fill().gap(4).children(|ui| {
        // Stage 2: note jump & persistent bookmark toolbar (available outside edit mode).
        ui.row().w_fill().gap(4).items_center().children(|ui| {
            if ui
                .button(tr_ui(lang, "edit:prev_note"))
                .small()
                .ghost()
                .clicked()
            {
                ctrl.dispatch(UserAction::JumpNote(-1));
            }
            if ui
                .button(tr_ui(lang, "edit:next_note"))
                .small()
                .ghost()
                .clicked()
            {
                ctrl.dispatch(UserAction::JumpNote(1));
            }
            ui.spacer();
            let mut bm_btn = ui
                .button(tr_ui(lang, "bookmark:toggle"))
                .icon(IconName::Bookmark)
                .small();
            bm_btn = if is_bookmarked {
                bm_btn.variant(cpui::ButtonVariant::Secondary)
            } else {
                bm_btn.ghost()
            };
            if bm_btn.clicked() {
                ctrl.dispatch(UserAction::ToggleBookmark);
            }
            if has_notes_nav && !ctrl.guess.active {
                if ui
                    .button("‹")
                    .small()
                    .ghost()
                    .tooltip(tr_ui(lang, "bookmark:prev"))
                    .clicked()
                {
                    ctrl.dispatch(UserAction::JumpBookmark(-1));
                }
                if ui
                    .button("›")
                    .small()
                    .ghost()
                    .tooltip(tr_ui(lang, "bookmark:next"))
                    .clicked()
                {
                    ctrl.dispatch(UserAction::JumpBookmark(1));
                }
            }
        });
        if !bookmarks.is_empty() && !ctrl.guess.active {
            ui.flow().w_fill().gap(4).items_center().children(|ui| {
                for (nid, depth, lbl) in &bookmarks {
                    let active = *nid == ctrl.game.current;
                    let mut chip = ui.button(format!("#{depth} {lbl}")).small();
                    chip = if active {
                        chip.primary()
                    } else {
                        chip.variant(cpui::ButtonVariant::Secondary)
                    };
                    if chip.clicked() {
                        ctrl.dispatch(UserAction::JumpToNode(*nid));
                    }
                }
            });
        }
        // Translation toolbar: on-demand LLM translate / cancel + Original/Translated/Bilingual toggle + export.
        ui.row().w_fill().gap(4).items_center().children(|ui| {
            if is_translating {
                ui.spinner();
                ui.text(tr_ui(lang, "tr:translating")).text_sm().muted().truncate();
                ui.spacer();
                if ui.button(tr_ui(lang, "tr:cancel")).small().ghost().clicked() {
                    ctrl.dispatch(UserAction::CancelGameTranslation);
                }
            } else {
                if ui
                    .button(tr_ui(lang, "tr:translate_btn"))
                    .icon(IconName::Globe)
                    .small()
                    .ghost()
                    .tooltip(tr_ui(lang, "tr:translate_tip"))
                    .clicked()
                {
                    ctrl.dispatch(UserAction::TranslateCurrentGame);
                }
                if has_tr {
                    let mut mode_idx = match view_mode {
                        kata_db::TranslationViewMode::Original => 0usize,
                        kata_db::TranslationViewMode::Translated => 1usize,
                        kata_db::TranslationViewMode::Bilingual => 2usize,
                    };
                    let changed = ui.segmented(&mut mode_idx).small().children(|g| {
                        g.item(0, tr_ui(lang, "tr:mode_original"));
                        g.item(1, tr_ui(lang, "tr:mode_translated"));
                        g.item(2, tr_ui(lang, "tr:mode_bilingual"));
                    });
                    if changed {
                        let next = match mode_idx {
                            1 => kata_db::TranslationViewMode::Translated,
                            2 => kata_db::TranslationViewMode::Bilingual,
                            _ => kata_db::TranslationViewMode::Original,
                        };
                        ctrl.dispatch(UserAction::SetTranslationViewMode(next));
                    }
                    ui.spacer();
                    if ui
                        .button("")
                        .icon(IconName::Download)
                        .small()
                        .ghost()
                        .tooltip(tr_ui(lang, "tr:export_sgf"))
                        .clicked()
                    {
                        state.file.export_translated_sgf_request = true;
                    }
                }
            }
        });

        let show_tr_box = has_tr
            && matches!(
                view_mode,
                kata_db::TranslationViewMode::Translated | kata_db::TranslationViewMode::Bilingual
            )
            && translated_text.is_some();
        if let Some(tr_txt) = translated_text.as_deref()
            && show_tr_box
        {
            ui.container(
                cpui::Style::column()
                    .w_fill()
                    .p(6)
                    .bg(t.muted)
                    .border(1, t.accent.alpha(0.35))
                    .rounded(t.radius_sm),
            )
            .children(|ui| {
                ui.scroll().w_fill().max_h(140.0).children(|ui| {
                    ui.text(tr_txt).selectable().text_sm();
                });
            });
        }

        let hide_original = show_tr_box && view_mode == kata_db::TranslationViewMode::Translated;
        if !hide_original {
            ui.textarea(&mut state.note_draft)
                .h(if show_tr_box { 72.0 } else { 96.0 })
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
        }
    });
    // Auto-save on change (P1-10 ⑤). Clearing the note is a change too —
    // without the emptiness guard an emptied draft could never save.
    // Note: `state.note_draft` NEVER holds translated text.
    if state.note_draft != ctrl.current_note() {
        ctrl.dispatch(UserAction::SetNote(state.note_draft.clone()));
    }
}

fn moves_tab(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState, pinned: bool) {
    let lang = ctrl.config.general.parsed_lang();
    if ctrl.guess.active {
        ui.text(tr_ui(lang, "guess:spoiler_hidden"))
            .text_sm()
            .muted();
        return;
    }

    let outer = if pinned {
        ui.column().w_fill().h_fill().gap(4)
    } else {
        ui.column().w_fill().gap(4)
    };
    outer.children(|ui| {
        ui.row().w_fill().gap(4).items_center().children(|ui| {
            let submitted = ui
                .text_input(&mut state.move_list_filter)
                .small()
                .w_fill()
                .placeholder(tr_ui(lang, "moves:search_ph"))
                .submitted();
            if submitted {
                ui.request_repaint();
            }
            if !state.move_list_filter.is_empty()
                && ui.button("×").small().ghost().clicked()
            {
                state.move_list_filter.clear();
                ui.request_repaint();
            }
            let per_fig_lbl = tr_ui(lang, "moves:per_fig")
                .replace("{n}", &state.kifu_moves_per_fig.to_string());
            if ui
                .button(per_fig_lbl)
                .small()
                .ghost()
                .tooltip(tr_ui(lang, "moves:export_kifu_tip"))
                .clicked()
            {
                state.kifu_moves_per_fig = if state.kifu_moves_per_fig == 50 {
                    100
                } else {
                    50
                };
            }
            if ui
                .button(tr_ui(lang, "moves:export_kifu"))
                .icon(IconName::Download)
                .small()
                .ghost()
                .tooltip(tr_ui(lang, "moves:export_kifu_tip"))
                .clicked()
            {
                state.file.export_kifu_dir_request = true;
            }
        });

        let mut mode = state.move_list_mode;
        if ui.segmented(&mut mode).small().w_fill().children(|g| {
            g.item(0, tr_ui(lang, "moves:filter_all"));
            g.item(1, tr_ui(lang, "moves:filter_notes"));
            g.item(2, tr_ui(lang, "moves:filter_mistakes"));
            g.item(3, tr_ui(lang, "moves:filter_bookmarks"));
        }) {
            state.move_list_mode = mode;
        }

        let needle = state.move_list_filter.trim().to_ascii_lowercase();
        let anchor = if mode == 0 && needle.is_empty() {
            ctrl.game.current
        } else {
            ctrl.game.tree.root
        };
        let cache_key = (
            ctrl.game.game_gen,
            ctrl.tree_view_rev,
            ctrl.tree_analysis_rev,
            anchor,
            mode,
            needle.clone(),
            lang,
        );
        let rows: std::sync::Arc<Vec<crate::app::MoveListRow>> =
            if let Some((cached_key, cached)) = &state.move_list_cache
                && *cached_key == cache_key
            {
                std::sync::Arc::clone(cached)
            } else {
                let tree = &ctrl.game.tree;
                let candidates: Vec<kata_core::NodeId> = if mode == 0 && needle.is_empty() {
                    let mut path = tree.nodes_from_root(ctrl.game.current);
                    let mut tail = ctrl.game.current;
                    while let Some(&first) = tree.ordered_children(tail).first() {
                        path.push(first);
                        tail = first;
                    }
                    path
                } else {
                    let mut all = Vec::with_capacity(tree.nodes.len());
                    let mut stack = vec![tree.root];
                    while let Some(nid) = stack.pop() {
                        all.push(nid);
                        for &cid in tree.ordered_children(nid).iter().rev() {
                            stack.push(cid);
                        }
                    }
                    all
                };

                let mut built: Vec<crate::app::MoveListRow> = Vec::new();
                for nid in candidates {
                    let node = tree.node(nid);
                    let mv = node.primary_move();
                    let comment = if !node.note.trim().is_empty() {
                        node.note.trim().to_string()
                    } else {
                        node.get_property("N")
                            .map(str::trim)
                            .unwrap_or("")
                            .to_string()
                    };
                    let has_note = !comment.is_empty();
                    let bookmarked = node
                        .get_property(crate::controller::SGF_BOOKMARK_PROP)
                        .is_some_and(|v| !v.is_empty());
                    let pl = tree.points_lost(nid).filter(|&v| v >= 1.5);
                    match mode {
                        1 if !has_note => continue,
                        2 if pl.is_none() => continue,
                        3 if !bookmarked => continue,
                        _ => {}
                    }
                    let coord_lbl = mv
                        .map(|m| match m.coords {
                            Some(c) => crate::board_geometry::gtp_label(c),
                            None => tr_key(lang, "pass-button-text"),
                        })
                        .unwrap_or_else(|| tr_ui(lang, "moves:root"));
                    if !needle.is_empty() {
                        let hay = format!(
                            "#{} {} {}",
                            node.depth,
                            coord_lbl.to_ascii_lowercase(),
                            comment.to_ascii_lowercase()
                        );
                        if !hay.contains(&needle) {
                            continue;
                        }
                    }
                    let snippet = comment.lines().next().unwrap_or("").chars().take(24).collect();
                    built.push(crate::app::MoveListRow {
                        nid,
                        depth: node.depth,
                        color: mv.map(|m| m.player),
                        coord_lbl,
                        loss: pl,
                        bookmarked,
                        snippet,
                    });
                }
                let arc = std::sync::Arc::new(built);
                state.move_list_cache = Some((cache_key, std::sync::Arc::clone(&arc)));
                arc
            };

        if rows.is_empty() {
            ui.text(tr_ui(lang, "moves:empty")).text_sm().muted();
            return;
        }
        let cur = ctrl.game.current;
        let t = ui.theme();
        let col_move = tr_ui(lang, "move_col");
        let col_note = tr_ui(lang, "moves:filter_notes");
        let columns = [
            cpui::TableColumn::new("#").w(42.0),
            cpui::TableColumn::new(&col_move).w(66.0),
            cpui::TableColumn::new("Δ").w(46.0),
            cpui::TableColumn::new(&col_note),
        ];
        let mut selected = rows.iter().position(|r| r.nid == cur);
        let resp = ui.key("moves-table", |ui| {
            let mut table = ui.table(&columns, rows.len()).row_height(22).selected(&mut selected);
            table = if pinned {
                table.h_fill()
            } else {
                table.h(((rows.len() as f32) * 22.0 + 28.0).clamp(90.0, 190.0))
            };
            table.show(|trow, idx| {
                let row = &rows[idx];
                let stone_dot = match row.color {
                    Some(kata_core::Color::Black) => "●",
                    Some(kata_core::Color::White) => "○",
                    None => "·",
                };
                trow.text(format!("#{}", row.depth)).mono().muted();
                trow.text(format!("{stone_dot} {}", row.coord_lbl)).mono();
                if let Some(loss) = row.loss {
                    trow.text(format!("-{loss:.1}")).mono().text_color(t.danger);
                } else {
                    trow.text("").muted();
                }
                if row.bookmarked && !row.snippet.is_empty() {
                    trow.text(format!("★ {}", row.snippet)).truncate().muted();
                } else if row.bookmarked {
                    trow.text("★").text_color(cpui::Color::hex(0xD97706));
                } else {
                    trow.text(row.snippet.clone()).truncate().muted();
                }
            })
        });
        if let Some(idx) = resp.activated().or(selected.filter(|_| resp.changed()))
            && let Some(row) = rows.get(idx)
            && row.nid != cur
        {
            ctrl.dispatch(UserAction::JumpToNode(row.nid));
        }
    });
}

fn assessment_exam_panel(ui: &mut Ui<'_>, ctrl: &mut AppController) {
    let lang = ctrl.config.general.parsed_lang();
    let zh = matches!(lang, kata_core::Lang::ZhCn | kata_core::Lang::ZhTw);
    let t = ui.theme();
    let (cur_idx, total, est_lbl) = match ctrl.assessment.cat.as_ref() {
        Some(cat) => {
            let est = kata_core::format_go_rank(lang, cat.theta.rating);
            (cat.current_index(), cat.target_count.max(1), est)
        }
        None => (0, 1, String::new()),
    };
    ui.container(
        Style::column()
            .w_fill()
            .p(12)
            .gap(10)
            .bg(t.muted)
            .border(1, t.border)
            .rounded(t.radius_lg),
    )
    .children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(tr_ui(lang, "assess:exam_hud_title"))
                .text_sm()
                .font_semibold();
            ui.spacer();
            badge_pill(
                ui,
                &format!("{} / {total}", (cur_idx + 1).min(total)),
                t.accent,
                t.foreground,
            );
        });
        ui.progress((cur_idx as f64 / total as f64).clamp(0.0, 1.0))
            .w_fill();
        if !est_lbl.is_empty() {
            ui.text(format!("{} {est_lbl}", tr_ui(lang, "assess:current_est")))
                .text_sm()
                .mono()
                .muted();
        }
        if let Some(item) = ctrl.assessment.current_item.clone() {
            let kind_lbl = if item.is_choice() {
                tr_ui(lang, "assess:item_choice")
            } else {
                tr_ui(lang, "assess:item_dojo")
            };
            let diff_lbl = kata_core::format_go_rank(lang, kata_core::kyu_to_glicko_rating(
                item.difficulty_kyu(),
            ));
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                badge_pill(ui, &kind_lbl, t.success, t.foreground);
                badge_pill(ui, &diff_lbl, t.warning, t.foreground);
            });
            ui.text(item.title(zh))
                .selectable()
                .text_size(15.0)
                .font_semibold();
            let fb = item.feedback().to_string();
            if !fb.is_empty() {
                ui.container(
                    Style::column()
                        .w_fill()
                        .p(8)
                        .bg(t.surface)
                        .border(1, t.border)
                        .rounded(t.radius_sm),
                )
                .children(|ui| {
                    ui.text(fb).selectable().text_sm();
                });
            } else {
                ui.text(tr_ui(lang, "assess:exam_prompt_click"))
                    .text_sm()
                    .muted();
            }
            let finished = item.is_finished();
            ui.flow().w_fill().gap(6).items_center().children(|ui| {
                if finished {
                    if ui
                        .button(tr_ui(lang, "assess:next_item"))
                        .small()
                        .primary()
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::NextAssessmentItem);
                    }
                } else if ui
                    .button(tr_ui(lang, "assess:skip_item"))
                    .small()
                    .clicked()
                {
                    ctrl.dispatch(UserAction::SkipAssessmentItem);
                }
                if ui
                    .button(tr_ui(lang, "assess:exit_exam"))
                    .small()
                    .ghost()
                    .clicked()
                {
                    ctrl.dispatch(UserAction::ExitAssessmentExam);
                }
            });
        }
    });
}

fn assessment_placement_banner(ui: &mut Ui<'_>, ctrl: &mut AppController) {
    let lang = ctrl.config.general.parsed_lang();
    let t = ui.theme();
    let Some(s) = ctrl.assessment.placement.as_ref() else {
        return;
    };
    let ai_lbl = kata_core::format_go_rank(lang, kata_core::kyu_to_glicko_rating(s.current_ai_kyu));
    let round = s.current_round + 1;
    let total = s.total_games;
    ui.container(
        Style::column()
            .w_fill()
            .p(8)
            .gap(6)
            .bg(t.accent.alpha(0.10))
            .border(1, t.accent.alpha(0.45))
            .rounded(t.radius_sm),
    )
    .children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(format!(
                "{} {round}/{total} · {ai_lbl}",
                tr_ui(lang, "assess:placement_active_tag")
            ))
            .text_sm()
            .font_semibold()
            .truncate();
        });
        ui.flow().w_fill().gap(4).children(|ui| {
            if ui
                .button(tr_ui(lang, "assess:round_win"))
                .small()
                .primary()
                .clicked()
            {
                ctrl.dispatch(UserAction::FinishPlacementRound(Some(1.0)));
            }
            if ui
                .button(tr_ui(lang, "assess:round_draw"))
                .small()
                .clicked()
            {
                ctrl.dispatch(UserAction::FinishPlacementRound(Some(0.5)));
            }
            if ui
                .button(tr_ui(lang, "assess:round_loss"))
                .small()
                .clicked()
            {
                ctrl.dispatch(UserAction::FinishPlacementRound(Some(0.0)));
            }
            if ui
                .button(tr_ui(lang, "assess:end_placement"))
                .small()
                .ghost()
                .clicked()
            {
                ctrl.dispatch(UserAction::CancelPlacementMatch);
            }
        });
    });
}
