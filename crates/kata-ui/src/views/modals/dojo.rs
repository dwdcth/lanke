//! Tsumego/Tesuji/Endgame Dojo right sheet (`DLG_DOJO`, 760px wide).
//!
//! Uses a virtualized `ui.table` with deferred action collection + `ui.key`,
//! `ui.scroll()` wrapping the body, and a pinned close footer.

use cpui::{IconName, Style, TableColumn, Ui};
use kata_ai::DojoVerdict;
use kata_core::i18n::{FmtArg, tr_format};
use kata_core::{DojoTopic, Move, ReviewRating};

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::{badge_pill, table_badge_pill};
use crate::i18n::tr_ui;

use super::DLG_DOJO;

/// Unconditionally polled file-dialog keys for Dojo SGF import and library folder picker.
pub const FD_DOJO_IMPORT: &str = "dojo-import";
pub const FD_DOJO_DIR: &str = "dojo-dir";
pub const FD_DOJO_DB_IMPORT: &str = "dojo-db-import";

#[derive(Debug, Clone, Default)]
pub struct DojoDraft {
    pub topic_filter: usize,
    pub search_query: String,
    pub coord_input: String,
    pub coord_error: Option<String>,
    pub selected_row: Option<usize>,
    /// Cached filtered indices into `ctrl.dojo.problems` (avoids cloning 1,050+ SGF structs/frame).
    cached_filter_key: Option<(usize, usize, usize, String)>,
    cached_filtered_indices: Vec<usize>,
}

pub fn dojo_sheet(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    ui.sheet(DLG_DOJO)
        .side(cpui::Side::Right)
        .size(760.0)
        .title(tr_ui(lang, "dojo:title"))
        .children(|ui| {
            ui.column().w_fill().h_fill().gap(8).children(|ui| {
                // Source switcher: Local / Built-in vs Database (37k+ problems), pinned at top.
                let mut src_idx = usize::from(ctrl.dojo.use_db_source);
                let db_tab_lbl = tr_format(
                    lang,
                    "dojo:source_db",
                    &[("n", FmtArg::Int(ctrl.dojo.db_total_all as i64))],
                );
                let (src_changed, src_resp) = ui.row().w_fill().children_with_response(|ui| {
                    ui.segmented(&mut src_idx).small().w_fill().children(|g| {
                        g.item(0, tr_ui(lang, "dojo:source_local"));
                        g.item(1, db_tab_lbl);
                    })
                });
                crate::views::onboarding::anchor(state, "dojo_source", src_resp.rect());
                if src_changed {
                    state.modals.dojo.selected_row = None;
                    ctrl.dispatch(UserAction::SetDojoUseDb(src_idx == 1));
                }

                let (_, win_h) = ui.window_size();
                let mut extra_h: f32 = 0.0;
                if ctrl.dojo.board_mode {
                    extra_h += 28.0;
                }
                if ctrl.dojo.judging {
                    extra_h += 28.0;
                }
                if ctrl.dojo.last_error.is_some() {
                    extra_h += 24.0;
                }
                let use_flex = ctrl.dojo.active_problem.is_none()
                    && (win_h - 360.0 - extra_h) >= 200.0
                    && (!ctrl.dojo.use_db_source || ctrl.dojo.db_packs.len() <= 20);
                if use_flex {
                    ui.column().w_fill().h_fill().gap(8).children(|ui| {
                        dojo_sheet_body(ui, ctrl, state, lang, true);
                    });
                } else {
                    ui.scroll().w_fill().h_fill().gap(8).children(|ui| {
                        dojo_sheet_body(ui, ctrl, state, lang, false);
                    });
                }

                // Pinned close footer outside scroll.
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "close")).clicked() {
                        state.modals.dojo.coord_input.clear();
                        state.modals.dojo.coord_error = None;
                        state.modals.dojo.selected_row = None;
                        ui.close_dialog(DLG_DOJO);
                    }
                });
            });
        });
    if ui.dialog_dismissed(DLG_DOJO) {
        state.modals.dojo.coord_input.clear();
        state.modals.dojo.coord_error = None;
        state.modals.dojo.selected_row = None;
    }
}

fn dojo_sheet_body(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    lang: kata_core::Lang,
    flex_table: bool,
) {
    let t = ui.theme();
    let (_, win_h) = ui.window_size();
                    if ctrl.dojo.use_db_source {
                        let is_importing = ctrl.records.db_importing;
                        // Database Dojo browser (paginated 50/page, pack pills, topic filter, AI judge badge).
                        ui.flow().w_fill().gap(6).items_center().children(|ui| {
                            if ui
                                .button(tr_ui(lang, "dojo:db_import_zip"))
                                .icon(IconName::FolderOpen)
                                .small()
                                .primary()
                                .disabled(is_importing)
                                .tooltip(tr_ui(lang, "dojo:db_import_tip"))
                                .clicked()
                            {
                                state.file.dojo_db_import_request = true;
                            }
                            if ui
                                .button(tr_ui(lang, "dojo:review_today"))
                                .icon(IconName::Play)
                                .small()
                                .disabled(is_importing)
                                .tooltip(tr_ui(lang, "dojo:review_today_tip"))
                                .clicked()
                            {
                                ctrl.dispatch(UserAction::StartDueDbDojoReview);
                                if ctrl.dojo.db_total_matching > 0
                                    || !ctrl.dojo.db_page_items.is_empty()
                                {
                                    ui.close_dialog(DLG_DOJO);
                                }
                            }
                            if ui
                                .button(tr_ui(lang, "records:refresh"))
                                .icon(IconName::Refresh)
                                .small()
                                .tooltip(tr_ui(lang, "records:refresh_tip"))
                                .clicked()
                            {
                                ctrl.dispatch(UserAction::RefreshDojo);
                            }
                        });

                        if is_importing {
                            ui.row()
                                .w_fill()
                                .px(8)
                                .py(6)
                                .gap(8)
                                .items_center()
                                .bg(t.muted)
                                .border(1, t.border)
                                .rounded(t.radius_sm)
                                .children(|ui| {
                                    ui.spinner();
                                    ui.text(tr_ui(lang, "records:db_importing"))
                                        .text_sm()
                                        .muted();
                                });
                        }

                        // Pack pills.
                        let cur_pack = ctrl.dojo.db_selected_pack;
                        let cur_topic = ctrl.dojo.db_topic_filter;
                        let packs = ctrl.dojo.db_packs.clone();
                        let mut next_pack: Option<Option<u32>> = None;
                        ui.flow().w_fill().gap(4).items_center().children(|ui| {
                            if ui
                                .button(tr_ui(lang, "dojo:db_packs_all"))
                                .small()
                                .variant(if cur_pack.is_none() {
                                    cpui::ButtonVariant::Primary
                                } else {
                                    cpui::ButtonVariant::Ghost
                                })
                                .clicked()
                            {
                                next_pack = Some(None);
                            }
                            for pm in &packs {
                                let is_on = cur_pack == Some(pm.id);
                                ui.key(format!("dojo-db-pk-{}", pm.id), |ui| {
                                    if ui
                                        .button(format!("{} ({})", pm.name, pm.problem_count))
                                        .small()
                                        .variant(if is_on {
                                            cpui::ButtonVariant::Primary
                                        } else {
                                            cpui::ButtonVariant::Ghost
                                        })
                                        .clicked()
                                    {
                                        next_pack = Some(Some(pm.id));
                                    }
                                });
                            }
                        });
                        if let Some(pk) = next_pack {
                            state.modals.dojo.selected_row = None;
                            ctrl.dispatch(UserAction::SetDojoDbFilter {
                                pack_id: pk,
                                topic: cur_topic,
                                page: 0,
                            });
                        }

                        // Topic filter.
                        let mut topic_idx = match cur_topic {
                            Some(DojoTopic::LifeDeath) => 1usize,
                            Some(DojoTopic::Tesuji) => 2,
                            Some(DojoTopic::Endgame) => 3,
                            Some(DojoTopic::Ko) => 4,
                            _ => 0,
                        };
                        let (topic_changed, topic_resp) = ui.row().w_fill().children_with_response(|ui| {
                            ui.segmented(&mut topic_idx).small().w_fill().children(|g| {
                                g.item(0, tr_ui(lang, "dojo:filter_all"));
                                g.item(1, DojoTopic::LifeDeath.label(lang));
                                g.item(2, DojoTopic::Tesuji.label(lang));
                                g.item(3, DojoTopic::Endgame.label(lang));
                                g.item(4, DojoTopic::Ko.label(lang));
                            })
                        });
                        crate::views::onboarding::anchor(state, "dojo_filters", topic_resp.rect());
                        if topic_changed {
                            let next_topic = match topic_idx {
                                1 => Some(DojoTopic::LifeDeath),
                                2 => Some(DojoTopic::Tesuji),
                                3 => Some(DojoTopic::Endgame),
                                4 => Some(DojoTopic::Ko),
                                _ => None,
                            };
                            state.modals.dojo.selected_row = None;
                            ctrl.dispatch(UserAction::SetDojoDbFilter {
                                pack_id: cur_pack,
                                topic: next_topic,
                                page: 0,
                            });
                        }

                        if let Some(err) = ctrl.dojo.last_error.clone() {
                            ui.text(err).selectable().text_sm().text_color(t.danger);
                        }

                        let items = &ctrl.dojo.db_page_items;
                        if items.is_empty() {
                            let empty_style = if flex_table {
                                Style::column().w_fill().h_fill().min_h(140.0)
                            } else {
                                Style::column().w_fill().h(140)
                            };
                            ui.container(
                                empty_style
                                    .items_center()
                                    .justify_center()
                                    .bg(t.muted)
                                    .border(1, t.border)
                                    .rounded(t.radius),
                            )
                            .children(|ui| {
                                ui.text(tr_ui(lang, "dojo:db_empty")).text_sm().muted();
                            });
                        } else {
                            let col_title = tr_ui(lang, "dojo:col_title");
                            let col_topic = tr_ui(lang, "dojo:col_topic");
                            let col_rank = tr_ui(lang, "dojo:col_rank");
                            let col_status = tr_ui(lang, "dojo:col_status");
                            let col_ops = tr_ui(lang, "records:col_ops");
                            let mastered_label = tr_ui(lang, "dojo:status_mastered");
                            let pending_label = tr_ui(lang, "dojo:status_due");
                            let ai_badge = tr_ui(lang, "dojo:db_ai_judge");
                            let open_label = tr_ui(lang, "records:open");
                            let columns = [
                                TableColumn::new("").w(30.0),
                                TableColumn::new(&col_title),
                                TableColumn::new(&col_topic).w(84.0),
                                TableColumn::new(&col_rank).w(50.0),
                                TableColumn::new(&col_status).w(152.0),
                                TableColumn::new(&col_ops).w(64.0),
                            ];
                            let row_h = 34.0;
                            let active_did = ctrl.dojo.active_db_dojo_id;
                            let mut pending_open_db: Option<u64> = None;
                            let mut pending_toggle_db: Option<(u64, bool)> = None;
                            let db_sel_set = &ctrl.dojo.selected_db_dojo_ids;
                            let db_page_ids: Vec<u64> = items.iter().map(|it| it.dojo_id).collect();
                            let mut selected = state
                                .modals
                                .dojo
                                .selected_row
                                .filter(|&i| i < items.len());
                            let tbl = ui
                                .table(&columns, items.len())
                                .row_height(row_h)
                                .selected(&mut selected);
                            let tbl = if flex_table {
                                tbl.h_fill()
                            } else {
                                let max_h = (win_h - 460.0).clamp(180.0, 360.0);
                                let table_h = ((items.len() as f32) * row_h + 36.0).clamp(150.0, max_h);
                                tbl.h(table_h)
                            };
                            let table_resp = tbl
                                .show(|row, idx| {
                                    let it = &items[idx];
                                    let p = &it.problem;
                                    let is_active = active_did == Some(it.dojo_id);
                                    row.cell(|ui| {
                                        let is_checked = db_sel_set.contains(&it.dojo_id);
                                        let mut checked = is_checked;
                                        ui.key(format!("ddb-chk-{}", it.dojo_id), |ui| {
                                            ui.checkbox(&mut checked, "");
                                        });
                                        if checked != is_checked {
                                            pending_toggle_db = Some((it.dojo_id, checked));
                                        }
                                    });
                                    row.cell(|ui| {
                                        ui.key(format!("ddb-t-{}", it.dojo_id), |ui| {
                                            let txt = ui.text(p.title.clone()).text_sm().truncate();
                                            if is_active {
                                                txt.text_color(t.accent).font_semibold();
                                            }
                                        });
                                    });
                                    row.cell(|ui| {
                                        table_badge_pill(ui, p.topic.label(lang), t.accent, t.foreground);
                                    });
                                    row.text(p.rank_label.clone()).text_sm().mono();
                                    row.cell(|ui| {
                                        ui.row().gap(3).items_center().children(|ui| {
                                            if p.srs.reps > 0 {
                                                table_badge_pill(ui, &mastered_label, t.success, t.foreground);
                                            } else {
                                                table_badge_pill(ui, &pending_label, t.warning, t.foreground);
                                            }
                                            if it.ai_judge_only {
                                                table_badge_pill(ui, &ai_badge, t.accent, t.foreground);
                                            }
                                        });
                                    });
                                    row.cell(|ui| {
                                        ui.key(format!("ddb-o-{}", it.dojo_id), |ui| {
                                            if ui
                                                .button(&open_label)
                                                .small()
                                                .tooltip(tr_ui(lang, "dojo:open_tip"))
                                                .clicked()
                                            {
                                                pending_open_db = Some(it.dojo_id);
                                            }
                                        });
                                    });
                                });
                            state.modals.dojo.selected_row = selected;
                            if pending_open_db.is_none()
                                && pending_toggle_db.is_none()
                                && let Some(idx) = table_resp.activated()
                                && let Some(it) = items.get(idx)
                            {
                                pending_open_db = Some(it.dojo_id);
                            }
                            if let Some((did, sel)) = pending_toggle_db {
                                ctrl.dispatch(UserAction::SelectDbDojoIds {
                                    ids: vec![did],
                                    selected: sel,
                                });
                            }
                            if let Some(did) = pending_open_db {
                                ctrl.dispatch(UserAction::OpenDbDojoProblem(did));
                                ctrl.dispatch(UserAction::SetDojoBoardMode(true));
                                ui.close_dialog(DLG_DOJO);
                            }
                            let dd_sel = ctrl.dojo.selected_db_dojo_ids.len();
                            ui.flow().w_fill().gap(4).items_center().children(|ui| {
                                ui.text(tr_format(
                                    lang,
                                    "batch:selected_problems",
                                    &[("count", FmtArg::Int(dd_sel as i64))],
                                ))
                                .text_size(11.5)
                                .mono()
                                .muted();
                                if ui.button(tr_ui(lang, "batch:select_page")).small().ghost().clicked() {
                                    ctrl.dispatch(UserAction::SelectDbDojoIds {
                                        ids: db_page_ids.clone(),
                                        selected: true,
                                    });
                                }
                                if ui.button(tr_ui(lang, "batch:add_filtered")).small().ghost().clicked() {
                                    ctrl.dispatch(UserAction::SelectAllFilteredDbDojo);
                                }
                                if dd_sel > 0 {
                                    if ui.button(tr_ui(lang, "batch:unselect_page")).small().ghost().clicked() {
                                        ctrl.dispatch(UserAction::SelectDbDojoIds {
                                            ids: db_page_ids.clone(),
                                            selected: false,
                                        });
                                    }
                                    if ui.button(tr_ui(lang, "batch:clear")).small().ghost().clicked() {
                                        ctrl.dispatch(UserAction::ClearDbDojoSelection);
                                    }
                                }
                                ui.spacer();
                                if ui
                                    .button(tr_format(
                                        lang,
                                        "batch:export_zip_n",
                                        &[("count", FmtArg::Int(dd_sel as i64))],
                                    ))
                                    .icon(IconName::Download)
                                    .small()
                                    .variant(if dd_sel > 0 { cpui::ButtonVariant::Primary } else { cpui::ButtonVariant::Secondary })
                                    .disabled(dd_sel == 0)
                                    .clicked()
                                {
                                    let ids: Vec<u64> = ctrl.dojo.selected_db_dojo_ids.iter().copied().collect();
                                    state.file.batch_export_zip_request = Some((
                                        crate::app::BatchExportKind::DbDojo(ids),
                                        format!("lanke_dojo_db_{dd_sel}.zip"),
                                    ));
                                }
                                if ui
                                    .button(tr_ui(lang, "batch:export_folder"))
                                    .icon(IconName::FolderOpen)
                                    .small()
                                    .disabled(dd_sel == 0)
                                    .clicked()
                                {
                                    let ids: Vec<u64> = ctrl.dojo.selected_db_dojo_ids.iter().copied().collect();
                                    state.file.batch_export_dir_request = Some(crate::app::BatchExportKind::DbDojo(ids));
                                }
                            });

                            // Pagination footer.
                            let total = ctrl.dojo.db_total_matching;
                            let pages = total.div_ceil(50).max(1);
                            let page = ctrl.dojo.db_page.min(pages - 1);
                            let info = tr_format(
                                lang,
                                "dojo:db_page_info",
                                &[
                                    ("page", FmtArg::Int((page + 1) as i64)),
                                    ("pages", FmtArg::Int(pages as i64)),
                                    ("total", FmtArg::Int(total as i64)),
                                ],
                            );
                            ui.row().w_fill().gap(6).items_center().justify_center().children(|ui| {
                                if ui
                                    .button("«")
                                    .small()
                                    .ghost()
                                    .disabled(page == 0)
                                    .tooltip(tr_ui(lang, "records:page_first"))
                                    .clicked()
                                {
                                    state.modals.dojo.selected_row = None;
                                    ctrl.dispatch(UserAction::SetDojoDbFilter {
                                        pack_id: cur_pack,
                                        topic: cur_topic,
                                        page: 0,
                                    });
                                }
                                if ui
                                    .button("‹")
                                    .small()
                                    .ghost()
                                    .disabled(page == 0)
                                    .tooltip(tr_ui(lang, "records:page_prev"))
                                    .clicked()
                                {
                                    state.modals.dojo.selected_row = None;
                                    ctrl.dispatch(UserAction::SetDojoDbFilter {
                                        pack_id: cur_pack,
                                        topic: cur_topic,
                                        page: page.saturating_sub(1),
                                    });
                                }
                                ui.text(info).text_sm().mono().muted();
                                if ui
                                    .button("›")
                                    .small()
                                    .ghost()
                                    .disabled(page + 1 >= pages)
                                    .tooltip(tr_ui(lang, "records:page_next"))
                                    .clicked()
                                {
                                    state.modals.dojo.selected_row = None;
                                    ctrl.dispatch(UserAction::SetDojoDbFilter {
                                        pack_id: cur_pack,
                                        topic: cur_topic,
                                        page: page + 1,
                                    });
                                }
                                if ui
                                    .button("»")
                                    .small()
                                    .ghost()
                                    .disabled(page + 1 >= pages)
                                    .tooltip(tr_ui(lang, "records:page_last"))
                                    .clicked()
                                {
                                    state.modals.dojo.selected_row = None;
                                    ctrl.dispatch(UserAction::SetDojoDbFilter {
                                        pack_id: cur_pack,
                                        topic: cur_topic,
                                        page: pages.saturating_sub(1),
                                    });
                                }
                            });
                        }
                    } else {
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
                            if entering
                                && (ctrl.dojo.active_problem.is_some()
                                    || !ctrl.dojo.problems.is_empty()
                                    || !ctrl.dojo.db_page_items.is_empty())
                            {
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
                            if !ctrl.dojo.problems.is_empty() {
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
                        ui.text_input(&mut state.modals.dojo.search_query)
                            .w(150.0)
                            .placeholder(tr_ui(lang, "dojo:filter_placeholder"));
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
                        ui.text(tr_ui(lang, "dojo:classic_packs_title")).selectable()
                            .text_size(11.0)
                            .font_semibold()
                            .muted();
                        ui.flow().w_fill().gap(6).items_center().children(|ui| {
                            for pack in kata_core::BUILTIN_CLASSIC_PACKS {
                                let prefix = pack.id;
                                let loaded = ctrl.dojo.problems.iter().any(|p| {
                                    p.id.len() == prefix.len() + 4
                                        && p.id.starts_with(prefix)
                                        && p.id.ends_with("-001")
                                });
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
                    let (changed, filter_resp) = ui.row().w_fill().children_with_response(|ui| {
                        ui.segmented(&mut filter).small().w_fill().children(|g| {
                            g.item(0, tr_ui(lang, "dojo:filter_all"));
                            g.item(1, DojoTopic::Classroom.label(lang));
                            g.item(2, DojoTopic::LifeDeath.label(lang));
                            g.item(3, DojoTopic::Tesuji.label(lang));
                            g.item(4, DojoTopic::Endgame.label(lang));
                            g.item(5, DojoTopic::Ko.label(lang));
                            g.item(6, DojoTopic::FromMistake.label(lang));
                        })
                    });
                    crate::views::onboarding::anchor(state, "dojo_filters", filter_resp.rect());
                    if changed {
                        state.modals.dojo.topic_filter = filter;
                        state.modals.dojo.selected_row = None;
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
                        ui.text(err).selectable().text_sm().text_color(t.danger);
                    }

                    let dq = state.modals.dojo.search_query.trim().to_lowercase();
                    let filter_key = (
                        ctrl.dojo.problems.len(),
                        ctrl.dojo.due_count,
                        state.modals.dojo.topic_filter,
                        dq.clone(),
                    );
                    if state.modals.dojo.cached_filter_key.as_ref() != Some(&filter_key) {
                        let mut idxs: Vec<usize> = ctrl
                            .dojo
                            .problems
                            .iter()
                            .enumerate()
                            .filter_map(|(i, p)| {
                                let topic_ok = match state.modals.dojo.topic_filter {
                                    1 => p.topic == DojoTopic::Classroom,
                                    2 => p.topic == DojoTopic::LifeDeath,
                                    3 => p.topic == DojoTopic::Tesuji,
                                    4 => p.topic == DojoTopic::Endgame,
                                    5 => p.topic == DojoTopic::Ko,
                                    6 => p.topic == DojoTopic::FromMistake,
                                    _ => true,
                                };
                                let text_ok = dq.is_empty()
                                    || p.title.to_lowercase().contains(&dq)
                                    || p.id.to_lowercase().contains(&dq)
                                    || p.rank_label.to_lowercase().contains(&dq);
                                (topic_ok && text_ok).then_some(i)
                            })
                            .collect();
                        if state.modals.dojo.topic_filter == 1 {
                            idxs.sort_by(|&a, &b| {
                                ctrl.dojo.problems[a].id.cmp(&ctrl.dojo.problems[b].id)
                            });
                        }
                        state.modals.dojo.cached_filtered_indices = idxs;
                        state.modals.dojo.cached_filter_key = Some(filter_key);
                        state.modals.dojo.selected_row = None;
                    }
                    let filtered_len = state.modals.dojo.cached_filtered_indices.len();

                    let mut pending_open: Option<String> = None;
                    let mut pending_toggle_local: Option<(String, bool)> = None;
                    let local_sel_set = &ctrl.dojo.selected_dojo_ids;
                    let col_title = tr_ui(lang, "dojo:col_title");
                    let col_topic = tr_ui(lang, "dojo:col_topic");
                    let col_rank = tr_ui(lang, "dojo:col_rank");
                    let col_status = tr_ui(lang, "dojo:col_status");
                    let col_ops = tr_ui(lang, "records:col_ops");
                    let mastered_label = tr_ui(lang, "dojo:status_mastered");
                    let pending_label = tr_ui(lang, "dojo:status_due");
                    let columns = [
                        TableColumn::new("").w(30.0),
                        TableColumn::new(&col_title),
                        TableColumn::new(&col_topic).w(96.0),
                        TableColumn::new(&col_rank).w(58.0),
                        TableColumn::new(&col_status).w(76.0),
                        TableColumn::new(&col_ops).w(72.0),
                    ];
                    let row_h = 34.0;
                    let open_label = tr_ui(lang, "records:open");
                    let active_id = ctrl.dojo.active_problem.as_ref().map(|p| p.id.clone());

                    let mut selected = state
                        .modals
                        .dojo
                        .selected_row
                        .filter(|&i| i < filtered_len);
                    let tbl = ui
                        .table(&columns, filtered_len)
                        .row_height(row_h)
                        .selected(&mut selected);
                    let tbl = if flex_table {
                        tbl.h_fill()
                    } else {
                        let max_h = (win_h - 460.0).clamp(180.0, 360.0);
                        let table_h = ((filtered_len as f32) * row_h + 36.0).clamp(150.0, max_h);
                        tbl.h(table_h)
                    };
                    let filtered_indices = &state.modals.dojo.cached_filtered_indices;
                    let table_resp = tbl
                        .show(|row, idx| {
                            let p = &ctrl.dojo.problems[filtered_indices[idx]];
                            let is_active = active_id.as_deref() == Some(p.id.as_str());
                            row.cell(|ui| {
                                let is_checked = local_sel_set.contains(&p.id);
                                let mut checked = is_checked;
                                ui.key(format!("dojo-chk-{}", p.id), |ui| {
                                    ui.checkbox(&mut checked, "");
                                });
                                if checked != is_checked {
                                    pending_toggle_local = Some((p.id.clone(), checked));
                                }
                            });
                            row.cell(|ui| {
                                ui.key(format!("dojo-t-{}", p.id), |ui| {
                                    let txt = ui.text(p.title.clone()).text_sm().truncate();
                                    if is_active {
                                        txt.text_color(t.accent).font_semibold();
                                    }
                                });
                            });
                            row.cell(|ui| {
                                table_badge_pill(ui, p.topic.label(lang), t.accent, t.foreground);
                            });
                            row.text(p.rank_label.clone()).text_sm().mono();
                            row.cell(|ui| {
                                if p.srs.reps > 0 {
                                    table_badge_pill(ui, &mastered_label, t.success, t.foreground);
                                } else {
                                    table_badge_pill(ui, &pending_label, t.warning, t.foreground);
                                }
                            });
                            row.cell(|ui| {
                                ui.key(format!("dojo-o-{}", p.id), |ui| {
                                    if ui
                                        .button(&open_label)
                                        .small()
                                        .tooltip(tr_ui(lang, "dojo:open_tip"))
                                        .clicked()
                                    {
                                        pending_open = Some(p.id.clone());
                                    }
                                });
                            });
                        });
                    state.modals.dojo.selected_row = selected;
                    let toggled_local = pending_toggle_local.is_some();
                    if let Some((id, sel)) = pending_toggle_local {
                        ctrl.dispatch(UserAction::SelectDojoProblemIds {
                            ids: vec![id],
                            selected: sel,
                        });
                    }
                    if pending_open.is_none()
                        && !toggled_local
                        && let Some(idx) = table_resp.activated()
                        && let Some(&pi) = state.modals.dojo.cached_filtered_indices.get(idx)
                        && let Some(p) = ctrl.dojo.problems.get(pi)
                    {
                        pending_open = Some(p.id.clone());
                    }
                    let ld_sel = ctrl.dojo.selected_dojo_ids.len();
                    ui.flow().w_fill().gap(4).items_center().children(|ui| {
                        ui.text(tr_format(
                            lang,
                            "batch:selected_problems",
                            &[("count", FmtArg::Int(ld_sel as i64))],
                        ))
                        .text_size(11.5)
                        .mono()
                        .muted();
                        if ui.button(tr_ui(lang, "batch:add_visible")).small().ghost().clicked() {
                            let ids: Vec<String> = state
                                .modals
                                .dojo
                                .cached_filtered_indices
                                .iter()
                                .map(|&i| ctrl.dojo.problems[i].id.clone())
                                .collect();
                            ctrl.dispatch(UserAction::SelectDojoProblemIds {
                                ids,
                                selected: true,
                            });
                        }
                        if ld_sel > 0 {
                            if ui.button(tr_ui(lang, "batch:unselect_visible")).small().ghost().clicked() {
                                let ids: Vec<String> = state
                                    .modals
                                    .dojo
                                    .cached_filtered_indices
                                    .iter()
                                    .map(|&i| ctrl.dojo.problems[i].id.clone())
                                    .collect();
                                ctrl.dispatch(UserAction::SelectDojoProblemIds {
                                    ids,
                                    selected: false,
                                });
                            }
                            if ui.button(tr_ui(lang, "batch:clear")).small().ghost().clicked() {
                                ctrl.dispatch(UserAction::ClearDojoProblemSelection);
                            }
                        }
                        ui.spacer();
                        if ui
                            .button(tr_format(
                                lang,
                                "batch:export_zip_n",
                                &[("count", FmtArg::Int(ld_sel as i64))],
                            ))
                            .icon(IconName::Download)
                            .small()
                            .variant(if ld_sel > 0 { cpui::ButtonVariant::Primary } else { cpui::ButtonVariant::Secondary })
                            .disabled(ld_sel == 0)
                            .clicked()
                        {
                            let ids: Vec<String> = ctrl.dojo.selected_dojo_ids.iter().cloned().collect();
                            state.file.batch_export_zip_request = Some((
                                crate::app::BatchExportKind::LocalDojo(ids),
                                format!("lanke_dojo_{ld_sel}.zip"),
                            ));
                        }
                        if ui
                            .button(tr_ui(lang, "batch:export_folder"))
                            .icon(IconName::FolderOpen)
                            .small()
                            .disabled(ld_sel == 0)
                            .clicked()
                        {
                            let ids: Vec<String> = ctrl.dojo.selected_dojo_ids.iter().cloned().collect();
                            state.file.batch_export_dir_request = Some(crate::app::BatchExportKind::LocalDojo(ids));
                        }
                    });

                    if let Some(id) = pending_open {
                        ctrl.dispatch(UserAction::OpenDojoProblem(id));
                        ctrl.dispatch(UserAction::SetDojoBoardMode(true));
                        ui.close_dialog(DLG_DOJO);
                    }
                    }

                    // Active problem solver panel (borrow to avoid cloning solution-tree SGF every frame).
                    let active_summary = ctrl.dojo.active_problem.as_ref().map(|p| {
                        (
                            p.id.clone(),
                            p.title.clone(),
                            p.topic,
                            p.board_size,
                            p.first_player,
                            p.srs.ease_factor,
                            p.source_note.clone(),
                            p.lesson_brief.clone(),
                        )
                    });
                    if let Some((
                        prob_id,
                        prob_title,
                        prob_topic,
                        prob_board_size,
                        prob_first_player,
                        prob_ef,
                        prob_source_note,
                        prob_lesson_brief,
                    )) = active_summary
                    {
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
                                ui.text(prob_title).selectable().text_sm().font_semibold();
                                badge_pill(ui, prob_topic.label(lang), t.accent, t.foreground);
                                ui.spacer();
                                ui.text(format!(
                                    "{}×{} · {} {} · EF {:.2}",
                                    prob_board_size.x,
                                    prob_board_size.y,
                                    tr_ui(lang, "dojo:first"),
                                    if prob_first_player == kata_core::Color::Black {
                                        tr_ui(lang, "dojo:color_black")
                                    } else {
                                        tr_ui(lang, "dojo:color_white")
                                    },
                                    prob_ef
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

                            // Five-state hint toggle matching the main-board solver (prevents half-spoiling).
                            let hint_open =
                                state.dojo_hint_problem.as_deref() == Some(prob_id.as_str());
                            if hint_open && let Some(hint) = ctrl.dojo_hint_view() {
                                ui.container(
                                    Style::column()
                                        .w_fill()
                                        .p(8)
                                        .gap(4)
                                        .bg(t.surface)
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
                                                    ui.key(format!("dojo-mv-{gtp}"), |ui| {
                                                        if ui.button(gtp).small().clicked() {
                                                            ctrl.dispatch(
                                                                UserAction::PlayDojoMove(coord),
                                                            );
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
                                                _ => "dojo:hint_failed_leaf",
                                            };
                                            ui.text(tr_ui(lang, summary_key))
                                                .selectable()
                                                .text_sm()
                                                .muted();
                                            for br in hint.reference_branches {
                                                let (bk, bc) = match br.kind {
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
                                                ui.key(format!("dojo-ref-{}", br.gtp), |ui| {
                                                    ui.column().w_fill().gap(2).children(|ui| {
                                                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                                                            badge_pill(ui, &tr_ui(lang, bk), bc, t.foreground);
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
                                                            ui.text(br.note)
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

                            ui.row().w_fill().gap(6).items_center().children(|ui| {
                                let prev_coord = state.modals.dojo.coord_input.clone();
                                let coord_sub = ui
                                    .text_input(&mut state.modals.dojo.coord_input)
                                    .w(120.0)
                                    .mono()
                                    .placeholder(tr_ui(lang, "dojo:move_placeholder"))
                                    .submitted();
                                if state.modals.dojo.coord_input != prev_coord {
                                    state.modals.dojo.coord_error = None;
                                }
                                if coord_sub
                                    || ui.button(tr_ui(lang, "dojo:submit_move")).small().clicked()
                                {
                                    let raw = state.modals.dojo.coord_input.trim().to_string();
                                    if let Ok(mv) = Move::from_gtp(&raw, prob_first_player)
                                        && let Some(coord) = mv.coords
                                    {
                                        state.modals.dojo.coord_input.clear();
                                        state.modals.dojo.coord_error = None;
                                        ctrl.dispatch(UserAction::PlayDojoMove(coord));
                                    } else if !raw.is_empty() {
                                        state.modals.dojo.coord_error = Some(crate::i18n::tr_bi(
                                            lang,
                                            &format!("无效坐标：{raw}（示例：D4）"),
                                            &format!("Invalid coordinate: {raw} (e.g. D4)"),
                                        ));
                                    }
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
                                        Some(prob_id.clone())
                                    };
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
                                if ui
                                    .button(tr_ui(lang, "coach:explain_dojo"))
                                    .icon(IconName::Sparkle)
                                    .small()
                                    .clicked()
                                {
                                    ctrl.dispatch(UserAction::ExplainDojoProblem);
                                    ui.close_dialog(DLG_DOJO);
                                    state.modals.request(super::ModalId::CoachPanel);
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
                                    ui.close_dialog(DLG_DOJO);
                                }
                            });
                            if let Some(err) = state.modals.dojo.coord_error.clone() {
                                ui.text(err).selectable().text_size(11.0).text_color(t.danger);
                            }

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
                                    ui.text(note).selectable().text_sm();
                                });
                            }

                            // SM-2 rating bar.
                            ui.row().w_fill().gap(6).items_center().children(|ui| {
                                ui.text(tr_ui(lang, "dojo:srs_rate")).selectable().text_sm().muted();
                                for rating in [
                                    ReviewRating::Again,
                                    ReviewRating::Hard,
                                    ReviewRating::Good,
                                    ReviewRating::Easy,
                                ] {
                                    ui.key(format!("dojo-rate-{rating:?}"), |ui| {
                                        if ui
                                            .button(rating.label(lang))
                                            .small()
                                            .disabled(ctrl.dojo.rated_this_attempt)
                                            .clicked()
                                        {
                                            ctrl.dispatch(UserAction::RateDojoProblem(rating));
                                        }
                                    });
                                }
                            });
                        });
                    }
}
