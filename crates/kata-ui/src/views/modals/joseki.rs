//! Joseki Dictionary & Drill right sheet (`DLG_JOSEKI`, 700px wide).

use cpui::{IconName, Style, TableColumn, Ui};
use kata_core::{JosekiCategory, Move};

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::{badge_pill, table_badge_pill};
use crate::i18n::tr_ui;

use super::DLG_JOSEKI;

/// Unconditionally polled file-dialog key for importing external joseki SGFs.
pub const FD_JOSEKI_IMPORT: &str = "joseki-import";

#[derive(Debug, Clone, Default)]
pub struct JosekiDraft {
    pub selected_family: String,
    pub search_query: String,
    pub cached_catalog_key: Option<(usize, kata_core::BoardSize)>,
    pub cached_catalog: Vec<kata_core::JosekiOpeningEntry>,
    pub selected_row: Option<usize>,
}

pub fn joseki_sheet(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    let t = ui.theme();
    ui.sheet(DLG_JOSEKI)
        .side(cpui::Side::Right)
        .size(700.0)
        .title(tr_ui(lang, "joseki:title"))
        .children(|ui| {
            ui.column().w_fill().h_fill().gap(10).children(|ui| {
                ui.scroll().w_fill().h_fill().gap(10).children(|ui| {
                    // Toolbar: import SGF + refresh.
                    let (_, tb_resp) = ui.row().w_fill().gap(6).items_center().children_with_response(|ui| {
                        ui.text(format!(
                            "{}: {}",
                            tr_ui(lang, "joseki:entries"),
                            ctrl.joseki.index.entry_count()
                        )).selectable()
                        .text_sm()
                        .mono()
                        .muted();
                        ui.spacer();
                        if ui
                            .button(tr_ui(lang, "joseki:download_kjd"))
                            .icon(IconName::Download)
                            .small()
                            .primary()
                            .disabled(ctrl.joseki.downloading_pack)
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::DownloadJosekiPack("kogo-joseki".into()));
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
                            .button(tr_ui(lang, "coach:explain_joseki"))
                            .icon(IconName::MessageSquare)
                            .small()
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::ExplainJosekiContext);
                            ui.close_dialog(DLG_JOSEKI);
                            state.modals.request(super::ModalId::CoachPanel);
                        }
                        if ui
                            .button(tr_ui(lang, "joseki:import"))
                            .icon(IconName::FolderOpen)
                            .small()
                            .clicked()
                        {
                            state.file.joseki_import_request = true;
                        }
                        if ui
                            .button(tr_ui(lang, "records:refresh"))
                            .icon(IconName::Refresh)
                            .small()
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::RefreshJoseki);
                        }
                    });
                    crate::views::onboarding::anchor(state, "joseki_toolbar", tb_resp.rect());

                    // Attribution & non-commercial resource pack notice (KJD / CC0).
                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(8)
                            .gap(4)
                            .bg(t.muted)
                            .border(1, t.border)
                            .rounded(t.radius),
                    )
                    .children(|ui| {
                        ui.text(tr_ui(lang, "joseki:packs_title")).selectable()
                            .text_sm()
                            .font_semibold();
                        for (idx, pack) in ctrl.joseki.index.packs.iter().enumerate() {
                            ui.key(format!("joseki-pack-{idx}-{}", pack.name), |ui| {
                                ui.row().w_fill().gap(6).items_center().children(|ui| {
                                    ui.text(pack.name.clone()).selectable().text_sm().font_medium();
                                    ui.spacer();
                                    ui.text(pack.license.clone()).selectable()
                                        .text_size(11.0)
                                        .muted()
                                        .truncate();
                                });
                            });
                        }
                        ui.text(tr_ui(lang, "joseki:kjd_notice")).selectable()
                            .text_size(11.0)
                            .text_color(t.warning);
                    });

                    if let Some(status) = ctrl.joseki.pack_status.clone() {
                        ui.text(status).selectable().text_sm().text_color(t.accent);
                    }
                    if let Some(err) = ctrl.joseki.last_error.clone() {
                        ui.text(err).selectable().text_sm().text_color(t.danger);
                    }

                    // Drill controls.
                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(8)
                            .gap(6)
                            .bg(t.muted)
                            .border(1, t.border)
                            .rounded(t.radius),
                    )
                    .children(|ui| {
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            ui.text(tr_ui(lang, "joseki:drill_title")).selectable()
                                .text_sm()
                                .font_semibold();
                            ui.spacer();
                            let families = ctrl.joseki.index.families();
                            if !families.is_empty() {
                                let mut opts: Vec<(String, String)> =
                                    vec![(String::new(), tr_ui(lang, "joseki:drill_any"))];
                                for f in families {
                                    opts.push((f.clone(), f));
                                }
                                ui.select(&mut state.modals.joseki.selected_family, &opts)
                                    .w(180.0);
                            }
                            if ctrl.joseki.drill.is_some() {
                                if ui
                                    .button(tr_ui(lang, "joseki:drill_stop"))
                                    .small()
                                    .tooltip(tr_ui(lang, "joseki:drill_tip"))
                                    .clicked()
                                {
                                    ctrl.dispatch(UserAction::StopJosekiDrill);
                                }
                            } else if ui
                                .button(tr_ui(lang, "joseki:drill_start"))
                                .small()
                                .primary()
                                .tooltip(tr_ui(lang, "joseki:drill_tip"))
                                .clicked()
                            {
                                let fam = state.modals.joseki.selected_family.trim().to_string();
                                ctrl.dispatch(UserAction::StartJosekiDrill(
                                    (!fam.is_empty()).then_some(fam),
                                ));
                                ui.close_dialog(DLG_JOSEKI);
                            }
                        });
                        if let Some(drill) = &ctrl.joseki.drill {
                            ui.text(format!(
                                "{}: {} / {} · {}: {}",
                                tr_ui(lang, "joseki:drill_progress"),
                                drill.step_index,
                                drill.sequence.len(),
                                tr_ui(lang, "joseki:drill_mistakes"),
                                drill.mistakes
                            )).selectable()
                            .text_sm()
                            .mono();
                        }
                        if !ctrl.joseki.drill_feedback.is_empty() {
                            ui.text(ctrl.joseki.drill_feedback.clone()).selectable().text_sm();
                        }
                    });

                    // Browsable catalog of built-in & loaded opening patterns (cached by entry count + board size).
                    let cat_key = (ctrl.joseki.index.entry_count(), ctrl.game.tree.board_size);
                    if state.modals.joseki.cached_catalog_key != Some(cat_key) {
                        state.modals.joseki.cached_catalog =
                            ctrl.joseki.index.opening_catalog(ctrl.game.tree.board_size);
                        state.modals.joseki.cached_catalog_key = Some(cat_key);
                    }
                    let all_catalog = state.modals.joseki.cached_catalog.clone();
                    if !all_catalog.is_empty() {
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            ui.text(tr_ui(lang, "joseki:catalog_title"))
                                .selectable()
                                .text_sm()
                                .font_semibold();
                            ui.spacer();
                            if ui
                                .text_input(&mut state.modals.joseki.search_query)
                                .w(200.0)
                                .placeholder(tr_ui(lang, "joseki:filter_placeholder"))
                                .changed()
                            {
                                state.modals.joseki.selected_row = None;
                            }
                        });
                        let q = state.modals.joseki.search_query.trim().to_lowercase();
                        let catalog: Vec<kata_core::JosekiOpeningEntry> = all_catalog
                            .into_iter()
                            .filter(|e| {
                                q.is_empty()
                                    || e.family.to_lowercase().contains(&q)
                                    || e.label.to_lowercase().contains(&q)
                            })
                            .collect();
                        let col_name = tr_ui(lang, "joseki:col_name");
                        let col_cat = tr_ui(lang, "joseki:col_cat");
                        let col_branches = tr_ui(lang, "joseki:col_branches");
                        let col_ops = tr_ui(lang, "records:col_ops");
                        let open_label = tr_ui(lang, "records:open");
                        let drill_label = tr_ui(lang, "joseki:drill_btn");
                        let columns = [
                            TableColumn::new("").w(30.0),
                            TableColumn::new(&col_name),
                            TableColumn::new(&col_cat).w(84.0),
                            TableColumn::new(&col_branches).w(68.0),
                            TableColumn::new(&col_ops).w(130.0),
                        ];
                        let row_h = 34.0;
                        let table_h = ((catalog.len() as f32) * row_h + 36.0).clamp(150.0, 280.0);
                        let mut pending_explore: Option<kata_core::JosekiOpeningEntry> = None;
                        let mut pending_drill: Option<String> = None;
                        let mut pending_toggle_key: Option<(String, bool)> = None;
                        let sel_keys = &ctrl.joseki.selected_catalog_keys;
                        let mut selected = state
                            .modals
                            .joseki
                            .selected_row
                            .filter(|&i| i < catalog.len());
                        let table_resp = ui
                            .table(&columns, catalog.len())
                            .h(table_h)
                            .row_height(row_h)
                            .selected(&mut selected)
                            .show(|row, idx| {
                                let entry = &catalog[idx];
                                let ekey = crate::controller::joseki_catalog_key(entry);
                                let title = if entry.label.is_empty() || entry.label == entry.family
                                {
                                    entry.family.clone()
                                } else {
                                    format!("{} · {}", entry.family, entry.label)
                                };
                                let badge_col = match entry.category {
                                    JosekiCategory::Standard => t.success,
                                    JosekiCategory::AiModern => t.accent,
                                    JosekiCategory::Variation => t.warning,
                                    JosekiCategory::Trick => t.danger,
                                };
                                row.cell(|ui| {
                                    let is_checked = sel_keys.contains(&ekey);
                                    let mut checked = is_checked;
                                    ui.key(format!("jos-chk-{ekey}"), |ui| {
                                        ui.checkbox(&mut checked, "");
                                    });
                                    if checked != is_checked {
                                        pending_toggle_key = Some((ekey, checked));
                                    }
                                });
                                row.cell(|ui| {
                                    ui.key(format!("jos-cat-n-{idx}"), |ui| {
                                        ui.text(title).text_sm().truncate();
                                    });
                                });
                                row.cell(|ui| {
                                    table_badge_pill(
                                        ui,
                                        &crate::i18n::joseki_category_label(lang, entry.category),
                                        badge_col,
                                        t.foreground,
                                    );
                                });
                                row.text(entry.continuation_count.to_string())
                                    .text_sm()
                                    .mono();
                                row.cell(|ui| {
                                    ui.key(format!("jos-cat-o-{idx}"), |ui| {
                                        ui.row().gap(4).items_center().children(|ui| {
                                            if ui
                                                .button(&open_label)
                                                .small()
                                                .primary()
                                                .tooltip(tr_ui(lang, "joseki:open_tip"))
                                                .clicked()
                                            {
                                                pending_explore = Some(entry.clone());
                                            }
                                            if ui
                                                .button(&drill_label)
                                                .small()
                                                .tooltip(tr_ui(lang, "joseki:row_drill_tip"))
                                                .clicked()
                                            {
                                                pending_drill = Some(entry.family.clone());
                                            }
                                        });
                                    });
                                });
                            });
                        state.modals.joseki.selected_row = selected;
                        let toggled_key = pending_toggle_key.is_some();
                        if let Some((k, sel)) = pending_toggle_key {
                            ctrl.dispatch(UserAction::SelectJosekiCatalogKeys {
                                keys: vec![k],
                                selected: sel,
                            });
                        }
                        if pending_explore.is_none()
                            && pending_drill.is_none()
                            && !toggled_key
                            && let Some(idx) = table_resp.activated()
                            && let Some(entry) = catalog.get(idx)
                        {
                            pending_explore = Some(entry.clone());
                        }
                        let j_sel = ctrl.joseki.selected_catalog_keys.len();
                        ui.flow().w_fill().gap(4).items_center().children(|ui| {
                            ui.text(kata_core::i18n::tr_format(
                                lang,
                                "batch:selected_items",
                                &[("count", kata_core::i18n::FmtArg::Int(j_sel as i64))],
                            ))
                            .text_size(11.5)
                            .mono()
                            .muted();
                            if ui.button(tr_ui(lang, "batch:add_visible")).small().ghost().clicked() {
                                let keys: Vec<String> = catalog
                                    .iter()
                                    .map(crate::controller::joseki_catalog_key)
                                    .collect();
                                ctrl.dispatch(UserAction::SelectJosekiCatalogKeys {
                                    keys,
                                    selected: true,
                                });
                            }
                            if j_sel > 0 && ui.button(tr_ui(lang, "batch:clear")).small().ghost().clicked() {
                                ctrl.dispatch(UserAction::ClearJosekiCatalogSelection);
                            }
                            ui.spacer();
                            if ui
                                .button(kata_core::i18n::tr_format(
                                    lang,
                                    "batch:export_zip_n",
                                    &[("count", kata_core::i18n::FmtArg::Int(j_sel as i64))],
                                ))
                                .icon(IconName::Download)
                                .small()
                                .disabled(j_sel == 0)
                                .clicked()
                            {
                                let keys: Vec<String> = ctrl.joseki.selected_catalog_keys.iter().cloned().collect();
                                state.file.batch_export_zip_request = Some((
                                    crate::app::BatchExportKind::JosekiCatalog(keys),
                                    format!("lanke_joseki_{j_sel}.zip"),
                                ));
                            }
                            if ui
                                .button(tr_ui(lang, "batch:export_folder"))
                                .icon(IconName::FolderOpen)
                                .small()
                                .disabled(j_sel == 0)
                                .clicked()
                            {
                                let keys: Vec<String> = ctrl.joseki.selected_catalog_keys.iter().cloned().collect();
                                state.file.batch_export_dir_request = Some(crate::app::BatchExportKind::JosekiCatalog(keys));
                            }
                        });
                        if let Some(entry) = pending_explore {
                            ctrl.dispatch(UserAction::ExploreJosekiOpening {
                                family: entry.family,
                                label: entry.label,
                                moves: entry.setup_moves,
                            });
                            ui.close_dialog(DLG_JOSEKI);
                        }
                        if let Some(fam) = pending_drill {
                            ctrl.dispatch(UserAction::StartJosekiDrill(Some(fam)));
                            ui.close_dialog(DLG_JOSEKI);
                        }
                    }

                    // Live matched corners & branches.
                    ui.text(tr_ui(lang, "joseki:matches_title")).selectable()
                        .text_sm()
                        .font_semibold();
                    let matches = ctrl.joseki.matches.clone();
                    if matches.is_empty() {
                        ui.text(tr_ui(lang, "joseki:empty")).selectable().text_sm().muted();
                    } else {
                        for m in matches {
                            ui.key(format!("jos-q-{:?}", m.quadrant), |ui| {
                                ui.container(
                                    Style::column()
                                        .w_fill()
                                        .p(8)
                                        .gap(6)
                                        .bg(t.surface)
                                        .border(1, t.border)
                                        .rounded(t.radius),
                                )
                                .children(|ui| {
                                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                                        badge_pill(
                                            ui,
                                            &crate::i18n::joseki_quadrant_label(lang, m.quadrant),
                                            t.accent,
                                            t.foreground,
                                        );
                                        ui.text(m.family.clone()).selectable()
                                            .text_sm()
                                            .font_semibold()
                                            .truncate();
                                    });
                                    if !m.comment.is_empty() {
                                        ui.text(m.comment.clone()).selectable().text_sm().muted().truncate();
                                    }
                                    for (bi, b) in m.branches.iter().enumerate() {
                                        let Some(coord) = b.board_coord else {
                                            continue;
                                        };
                                        let gtp = Move::play(b.color, coord.x, coord.y).to_gtp();
                                        let badge_col = match b.category {
                                            JosekiCategory::Standard => t.success,
                                            JosekiCategory::AiModern => t.accent,
                                            JosekiCategory::Variation => t.warning,
                                            JosekiCategory::Trick => t.danger,
                                        };
                                        ui.key(format!("jos-b-{}-{bi}", gtp), |ui| {
                                            ui.row()
                                                .w_fill()
                                                .gap(6)
                                                .items_center()
                                                .children(|ui| {
                                                    if ui
                                                        .button(gtp.clone())
                                                        .small()
                                                        .clicked()
                                                    {
                                                        ctrl.dispatch(
                                                            UserAction::PlayJosekiBranch(coord),
                                                        );
                                                        state.set_info_tab_index(3);
                                                        ui.close_dialog(DLG_JOSEKI);
                                                    }
                                                    badge_pill(
                                                        ui,
                                                        &crate::i18n::joseki_category_label(
                                                            lang, b.category,
                                                        ),
                                                        badge_col,
                                                        t.foreground,
                                                    );
                                                    ui.text(b.label.clone()).selectable()
                                                        .text_sm()
                                                        .truncate();
                                                    if ctrl.config.joseki.show_ai_delta
                                                        && let Some(&delta) =
                                                            ctrl.joseki.live_deltas.get(&coord)
                                                    {
                                                        ui.spacer();
                                                        let dcol = if delta >= -0.5 {
                                                            t.success
                                                        } else if delta >= -2.0 {
                                                            t.warning
                                                        } else {
                                                            t.danger
                                                        };
                                                        ui.text(format!("AI {delta:+.1}")).selectable()
                                                            .text_sm()
                                                            .mono()
                                                            .text_color(dcol);
                                                    } else if let Some(lead) = b.cached_score_lead {
                                                        ui.spacer();
                                                        ui.text(format!("{lead:+.1}")).selectable()
                                                            .text_sm()
                                                            .mono()
                                                            .muted();
                                                    }
                                                });
                                        });
                                    }
                                });
                            });
                        }
                    }
                });

                // Pinned footer outside scroll.
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "close")).clicked() {
                        ui.close_dialog(DLG_JOSEKI);
                    }
                });
            });
        });
}
