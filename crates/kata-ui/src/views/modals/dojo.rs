//! Tsumego/Tesuji/Endgame Dojo right sheet (`DLG_DOJO`, 760px wide).
//!
//! Uses a virtualized `ui.table` with deferred action collection + `ui.key`,
//! `ui.scroll()` wrapping the body, and a pinned close footer.

use cpui::{IconName, Style, TableColumn, Ui};
use kata_ai::DojoVerdict;
use kata_core::{DojoTopic, Move, ReviewRating};

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::badge_pill;
use crate::i18n::tr_ui;

use super::DLG_DOJO;

/// Unconditionally polled file-dialog keys for Dojo SGF import and library folder picker.
pub const FD_DOJO_IMPORT: &str = "dojo-import";
pub const FD_DOJO_DIR: &str = "dojo-dir";

#[derive(Debug, Clone, Default)]
pub struct DojoDraft {
    pub topic_filter: usize,
    pub coord_input: String,
}

pub fn dojo_sheet(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    let t = ui.theme();
    ui.sheet(DLG_DOJO)
        .side(cpui::Side::Right)
        .size(760.0)
        .title(tr_ui(lang, "dojo:title"))
        .children(|ui| {
            ui.column().w_fill().h_fill().gap(10).children(|ui| {
                ui.scroll().w_fill().h_fill().gap(10).children(|ui| {
                    // Toolbar: badges + import / folder / board mode / extract / refresh (flows cleanly at 760px).
                    let lesson_total = ctrl
                        .dojo
                        .problems
                        .iter()
                        .filter(|p| p.topic == DojoTopic::Classroom)
                        .count();
                    let lesson_done = ctrl
                        .dojo
                        .problems
                        .iter()
                        .filter(|p| p.topic == DojoTopic::Classroom && p.srs.reps > 0)
                        .count();
                    let dir_tip = ctrl.dojo_library().root.display().to_string();
                    ui.flow().w_fill().gap(6).items_center().children(|ui| {
                        let due_text = tr_ui(lang, "dojo:due_badge")
                            .replace("{n}", &ctrl.dojo.due_count.to_string());
                        badge_pill(
                            ui,
                            &due_text,
                            if ctrl.dojo.due_count > 0 {
                                t.warning
                            } else {
                                t.success
                            },
                            t.foreground,
                        );
                        if lesson_total > 0 {
                            let prog = tr_ui(lang, "dojo:classroom_progress")
                                .replace("{done}", &lesson_done.to_string())
                                .replace("{total}", &lesson_total.to_string());
                            badge_pill(
                                ui,
                                &prog,
                                if lesson_done == lesson_total {
                                    t.success
                                } else {
                                    t.accent
                                },
                                t.foreground,
                            );
                        }
                        if ui
                            .button(tr_ui(lang, "dojo:import_pack"))
                            .icon(IconName::FolderOpen)
                            .small()
                            .clicked()
                        {
                            state.file.dojo_import_request = true;
                        }
                        if ui
                            .button(tr_ui(lang, "dojo:change_dir"))
                            .icon(IconName::ArrowLeftRight)
                            .small()
                            .tooltip(&dir_tip)
                            .clicked()
                        {
                            state.file.dojo_dir_request = true;
                        }
                        if ui
                            .button(tr_ui(
                                lang,
                                if ctrl.dojo.board_mode {
                                    "dojo:board_mode_exit"
                                } else {
                                    "dojo:board_mode_enter"
                                },
                            ))
                            .icon(IconName::Move)
                            .small()
                            .clicked()
                        {
                            let entering = !ctrl.dojo.board_mode;
                            ctrl.dispatch(UserAction::SetDojoBoardMode(entering));
                            if entering && ctrl.dojo.board_mode {
                                ui.close_dialog(DLG_DOJO);
                            }
                        }
                        if ui
                            .button(tr_ui(lang, "dojo:extract_mistake"))
                            .icon(IconName::PlusCircle)
                            .small()
                            .primary()
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::ExtractCurrentMistakeToDojo);
                        }
                        if ui
                            .button(tr_ui(lang, "dojo:review_today"))
                            .icon(IconName::Play)
                            .small()
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::StartDueDojoReview);
                            if ctrl.dojo.board_mode {
                                ui.close_dialog(DLG_DOJO);
                            }
                        }
                        if ui
                            .button(tr_ui(lang, "dojo:extract_all"))
                            .icon(IconName::Download)
                            .small()
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::ExtractAllMistakesToDojo);
                        }
                        if ui
                            .button(tr_ui(lang, "dojo:guided_9x9"))
                            .icon(IconName::Sparkle)
                            .small()
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::StartGuidedTeachingGame {
                                board_size: 9,
                                kyu_rank: 15.0,
                            });
                            ui.close_dialog(DLG_DOJO);
                        }
                        if ui
                            .button(tr_ui(lang, "records:refresh"))
                            .icon(IconName::Refresh)
                            .small()
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::RefreshDojo);
                        }
                    });

                    // One-click offline loaders for embedded public-domain classical packs (1,050 positions).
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
                        ui.text(tr_ui(lang, "dojo:classic_packs_title"))
                            .text_size(11.0)
                            .font_semibold()
                            .muted();
                        ui.flow().w_fill().gap(6).items_center().children(|ui| {
                            for pack in kata_core::BUILTIN_CLASSIC_PACKS {
                                let loaded = ctrl
                                    .dojo
                                    .problems
                                    .iter()
                                    .any(|p| p.id == format!("{}-001", pack.id));
                                ui.key(format!("dojo-pack-{}", pack.id), |ui| {
                                    let btn = ui
                                        .button(if loaded {
                                            format!("✓ {}", pack.title_zh)
                                        } else {
                                            pack.title_zh.to_string()
                                        })
                                        .small()
                                        .tooltip(pack.subtitle_zh);
                                    if btn.clicked() {
                                        ctrl.dispatch(UserAction::LoadBuiltinClassicPack(
                                            pack.id.to_string(),
                                        ));
                                    }
                                });
                            }
                        });
                    });

                    let mut filter = state.modals.dojo.topic_filter;
                    let changed = ui.segmented(&mut filter).small().w_fill().children(|g| {
                        g.item(0, tr_ui(lang, "dojo:filter_all"));
                        g.item(1, DojoTopic::Classroom.label_zh());
                        g.item(2, DojoTopic::LifeDeath.label_zh());
                        g.item(3, DojoTopic::Tesuji.label_zh());
                        g.item(4, DojoTopic::Endgame.label_zh());
                        g.item(5, DojoTopic::Ko.label_zh());
                        g.item(6, DojoTopic::FromMistake.label_zh());
                    });
                    if changed {
                        state.modals.dojo.topic_filter = filter;
                    }

                    if ctrl.dojo.board_mode {
                        badge_pill(
                            ui,
                            &tr_ui(lang, "dojo:board_mode_banner"),
                            t.accent,
                            t.foreground,
                        );
                    }
                    if ctrl.dojo.judging {
                        badge_pill(
                            ui,
                            &tr_ui(lang, "dojo:judging"),
                            t.warning,
                            t.foreground,
                        );
                    }
                    if let Some(err) = ctrl.dojo.last_error.clone() {
                        ui.text(err).text_sm().text_color(t.danger);
                    }

                    let mut filtered: Vec<kata_core::DojoProblem> = ctrl
                        .dojo
                        .problems
                        .iter()
                        .filter(|p| match state.modals.dojo.topic_filter {
                            1 => p.topic == DojoTopic::Classroom,
                            2 => p.topic == DojoTopic::LifeDeath,
                            3 => p.topic == DojoTopic::Tesuji,
                            4 => p.topic == DojoTopic::Endgame,
                            5 => p.topic == DojoTopic::Ko,
                            6 => p.topic == DojoTopic::FromMistake,
                            _ => true,
                        })
                        .cloned()
                        .collect();
                    if state.modals.dojo.topic_filter == 1 {
                        filtered.sort_by(|a, b| a.id.cmp(&b.id));
                    }

                    let mut pending_open: Option<String> = None;
                    let col_title = tr_ui(lang, "dojo:col_title");
                    let col_topic = tr_ui(lang, "dojo:col_topic");
                    let col_rank = tr_ui(lang, "dojo:col_rank");
                    let col_status = tr_ui(lang, "dojo:col_status");
                    let col_ops = tr_ui(lang, "records:col_ops");
                    let mastered_label = tr_ui(lang, "dojo:status_mastered");
                    let pending_label = tr_ui(lang, "dojo:status_due");
                    let columns = [
                        TableColumn::new(&col_title),
                        TableColumn::new(&col_topic).w(96.0),
                        TableColumn::new(&col_rank).w(58.0),
                        TableColumn::new(&col_status).w(76.0),
                        TableColumn::new(&col_ops).w(72.0),
                    ];
                    let row_h = 34.0;
                    let table_h = ((filtered.len() as f32) * row_h + 36.0).clamp(150.0, 320.0);
                    let open_label = tr_ui(lang, "records:open");
                    let active_id = ctrl.dojo.active_problem.as_ref().map(|p| p.id.clone());

                    ui.table(&columns, filtered.len())
                        .h(table_h)
                        .row_height(row_h)
                        .show(|row, idx| {
                            let p = &filtered[idx];
                            let is_active = active_id.as_deref() == Some(p.id.as_str());
                            row.cell(|ui| {
                                ui.key(format!("dojo-t-{}", p.id), |ui| {
                                    let txt = ui.text(p.title.clone()).text_sm().truncate();
                                    if is_active {
                                        txt.text_color(t.accent).font_semibold();
                                    }
                                });
                            });
                            row.cell(|ui| {
                                badge_pill(ui, p.topic.label_zh(), t.accent, t.foreground);
                            });
                            row.text(p.rank_label.clone()).text_sm().mono();
                            row.cell(|ui| {
                                if p.srs.reps > 0 {
                                    badge_pill(ui, &mastered_label, t.success, t.foreground);
                                } else {
                                    badge_pill(ui, &pending_label, t.warning, t.foreground);
                                }
                            });
                            row.cell(|ui| {
                                ui.key(format!("dojo-o-{}", p.id), |ui| {
                                    if ui.button(&open_label).small().clicked() {
                                        pending_open = Some(p.id.clone());
                                    }
                                });
                            });
                        });

                    if let Some(id) = pending_open {
                        ctrl.dispatch(UserAction::OpenDojoProblem(id));
                        ctrl.dispatch(UserAction::SetDojoBoardMode(true));
                        ui.close_dialog(DLG_DOJO);
                    }

                    // Active problem solver panel.
                    if let Some(prob) = ctrl.dojo.active_problem.clone() {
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
                                ui.text(prob.title.clone()).text_sm().font_semibold();
                                badge_pill(ui, prob.topic.label_zh(), t.accent, t.foreground);
                                ui.spacer();
                                ui.text(format!(
                                    "{}×{} · {} {} · EF {:.2}",
                                    prob.board_size.x,
                                    prob.board_size.y,
                                    tr_ui(lang, "dojo:first"),
                                    if prob.first_player == kata_core::Color::Black {
                                        tr_ui(lang, "dojo:color_black")
                                    } else {
                                        tr_ui(lang, "dojo:color_white")
                                    },
                                    prob.srs.ease_factor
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

                            // Candidate move buttons from the solution tree root/current node.
                            if let Some(tree) = &ctrl.dojo.active_tree {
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
                                    ui.flow().gap(6).children(|ui| {
                                        ui.text(tr_ui(lang, "dojo:try_moves"))
                                            .text_sm()
                                            .muted();
                                        for (coord, gtp) in next_moves {
                                            ui.key(format!("dojo-mv-{gtp}"), |ui| {
                                                if ui.button(gtp).small().clicked() {
                                                    ctrl.dispatch(UserAction::PlayDojoMove(coord));
                                                }
                                            });
                                        }
                                    });
                                }
                            }

                            ui.row().w_fill().gap(6).items_center().children(|ui| {
                                ui.text_input(&mut state.modals.dojo.coord_input)
                                    .w(120.0)
                                    .mono()
                                    .placeholder(tr_ui(lang, "dojo:move_placeholder"));
                                if ui.button(tr_ui(lang, "dojo:submit_move")).small().clicked() {
                                    let raw = state.modals.dojo.coord_input.trim().to_string();
                                    if let Ok(mv) = Move::from_gtp(&raw, prob.first_player)
                                        && let Some(coord) = mv.coords
                                    {
                                        ctrl.dispatch(UserAction::PlayDojoMove(coord));
                                    }
                                }
                                if ui
                                    .button(tr_ui(lang, "dojo:reset"))
                                    .icon(IconName::RotateCcw)
                                    .small()
                                    .ghost()
                                    .clicked()
                                {
                                    ctrl.dispatch(UserAction::ResetDojoProblem);
                                }
                                if !ctrl.dojo.board_mode
                                    && ui
                                        .button(tr_ui(lang, "dojo:board_mode_enter"))
                                        .icon(IconName::Move)
                                        .small()
                                        .primary()
                                        .clicked()
                                {
                                    ctrl.dispatch(UserAction::SetDojoBoardMode(true));
                                    if ctrl.dojo.board_mode {
                                        ui.close_dialog(DLG_DOJO);
                                    }
                                }
                            });

                            if let Some(verdict) = ctrl.dojo.last_verdict.clone() {
                                let (badge, col, note) = match verdict {
                                    DojoVerdict::Solved { note_zh } => {
                                        (tr_ui(lang, "dojo:verdict_solved"), t.success, note_zh)
                                    }
                                    DojoVerdict::Continue { note_zh, .. } => {
                                        (tr_ui(lang, "dojo:verdict_continue"), t.accent, note_zh)
                                    }
                                    DojoVerdict::Ko { note_zh, .. } => {
                                        (tr_ui(lang, "dojo:verdict_ko"), t.warning, note_zh)
                                    }
                                    DojoVerdict::Failed { note_zh, .. } => {
                                        (tr_ui(lang, "dojo:verdict_failed"), t.danger, note_zh)
                                    }
                                };
                                ui.row().w_fill().gap(6).items_center().children(|ui| {
                                    badge_pill(ui, &badge, col, t.foreground);
                                    ui.text(note).text_sm();
                                });
                            }

                            // SM-2 rating bar.
                            ui.row().w_fill().gap(6).items_center().children(|ui| {
                                ui.text(tr_ui(lang, "dojo:srs_rate")).text_sm().muted();
                                for rating in [
                                    ReviewRating::Again,
                                    ReviewRating::Hard,
                                    ReviewRating::Good,
                                    ReviewRating::Easy,
                                ] {
                                    ui.key(format!("dojo-rate-{}", rating.label_zh()), |ui| {
                                        if ui.button(rating.label_zh()).small().clicked() {
                                            ctrl.dispatch(UserAction::RateDojoProblem(rating));
                                        }
                                    });
                                }
                            });
                        });
                    }
                });

                // Pinned close footer outside scroll.
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "close")).clicked() {
                        ui.close_dialog(DLG_DOJO);
                    }
                });
            });
        });
}
