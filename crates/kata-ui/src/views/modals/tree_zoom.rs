//! Enlarged MoveTree sheet (`DLG_TREE_ZOOM`, 820px wide) and generic destructive
//! confirmation dialog (`DLG_CONFIRM`).

use std::path::PathBuf;

use cpui::{Sizing, Ui};
use kata_core::NodeId;

use crate::actions::{NewGameParams, UserAction};
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::i18n::{tr_key, tr_ui};
use crate::views::movetree::{hit_scaled, layout_scaled, paint_tree_scaled};

use super::{DLG_CONFIRM, DLG_TREE_ZOOM, ModalId};

const ZOOM_STONE: f32 = 30.0;
const ZOOM_STEP_X: f32 = 38.0;
const ZOOM_STEP_Y: f32 = 34.0;
const ZOOM_PAD: f32 = 26.0;

#[derive(Debug, Clone)]
pub enum ConfirmAction {
    DeleteBranch {
        node: NodeId,
        subtree_count: usize,
    },
    NewGameWithMoves {
        params: NewGameParams,
        engine_profile_id: Option<String>,
        ai_strategy_settings: Option<(String, serde_json::Value)>,
    },
    LoadSgfWithMoves {
        path: PathBuf,
        fast_analysis: bool,
        rewind: bool,
    },
    DeleteEngineProfile {
        id: String,
        name: String,
    },
    ClearBoardForEdit,
    TruncateToSetup,
    Resign,
}

pub fn subtree_node_count(ctrl: &AppController, root: NodeId) -> usize {
    let mut stack = vec![root];
    let mut count = 0usize;
    while let Some(nid) = stack.pop() {
        if nid.0 >= ctrl.game.tree.nodes.len() {
            continue;
        }
        count += 1;
        for &cid in &ctrl.game.tree.node(nid).children {
            stack.push(cid);
        }
    }
    count
}

pub fn tree_zoom_sheet(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    ui.sheet(DLG_TREE_ZOOM)
        .side(cpui::Side::Right)
        .size(820.0)
        .title(tr_ui(lang, "tree:zoom_title"))
        .children(|ui| {
            ui.column().w_fill().h_fill().gap(10).children(|ui| {
                let anns = state.annotations_for(ctrl);
                let vm = state.tree.view_model_for(ctrl, &anns);
                let rows = vm.max_row + 1;
                let content_h = (ZOOM_PAD * 2.0 + rows as f32 * ZOOM_STEP_Y).max(260.0);
                let content_w = (ZOOM_PAD * 2.0 + vm.max_depth as f32 * ZOOM_STEP_X + ZOOM_STONE)
                    .max(760.0);

                let (_, hdr_resp) = ui.row().w_fill().gap(8).items_center().children_with_response(|ui| {
                    ui.text(tr_ui(lang, "tree:zoom_hint")).selectable().text_sm().muted();
                });
                crate::views::onboarding::anchor(state, "tree_zoom_header", hdr_resp.rect());

                let dots = std::sync::Arc::new(layout_scaled(
                    &vm,
                    ZOOM_PAD,
                    ZOOM_STEP_X,
                    ZOOM_STEP_Y,
                    ZOOM_STONE,
                ));
                let (_, canvas_resp) = ui
                    .scroll()
                    .both_axes()
                    .w_fill()
                    .h_fill()
                    .children_with_response(|ui| {
                        let vm_paint = std::sync::Arc::clone(&vm);
                        let dots_paint = std::sync::Arc::clone(&dots);
                        ui.canvas(Sizing::Fixed(content_w), content_h as u32)
                            .track_pointer()
                            .paint(move |p| {
                                paint_tree_scaled(&vm_paint, &dots_paint, ZOOM_STONE, p);
                            });
                    });

                if canvas_resp.clicked()
                    && let Some((px, py)) = ui.pointer()
                {
                    let rect = canvas_resp.rect();
                    let ox = ui.scroll_offset_x(&canvas_resp);
                    let oy = ui.scroll_offset(&canvas_resp);
                    if let Some(dot) = hit_scaled(&dots, px - rect.x + ox, py - rect.y + oy)
                        && dot.node != ctrl.game.current
                    {
                        ctrl.dispatch(UserAction::JumpToNode(dot.node));
                    }
                }
                if canvas_resp.secondary_clicked()
                    && let Some((px, py)) = ui.pointer()
                {
                    let rect = canvas_resp.rect();
                    let ox = ui.scroll_offset_x(&canvas_resp);
                    let oy = ui.scroll_offset(&canvas_resp);
                    state.tree.set_menu_node(
                        hit_scaled(&dots, px - rect.x + ox, py - rect.y + oy).map(|d| d.node),
                    );
                }
                if let Some(node) = state.tree.menu_node() {
                    ui.context_menu(&canvas_resp).children(|ui| {
                        if ui
                            .menu_item(format!("{} (PageUp)", tr_key(lang, "Make Main Branch")))
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::MakeMainline(node));
                            state.tree.set_menu_node(None);
                        }
                        if ui
                            .menu_item(format!(
                                "{} (C)",
                                tr_key(lang, "Toggle Collapse Branch")
                            ))
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::ToggleCollapseBranch(node));
                            state.tree.set_menu_node(None);
                        }
                        if ui.menu_item(tr_key(lang, "Prune Branch")).clicked() {
                            ctrl.dispatch(UserAction::PruneBranch(node));
                            state.tree.set_menu_node(None);
                        }
                        if ui
                            .menu_item(format!("{} (Ctrl+Del)", tr_key(lang, "Delete Node")))
                            .danger()
                            .clicked()
                        {
                            let count = subtree_node_count(ctrl, node);
                            state.modals.pending_confirm = Some(ConfirmAction::DeleteBranch {
                                node,
                                subtree_count: count,
                            });
                            state.modals.request(ModalId::Confirm);
                            state.tree.set_menu_node(None);
                        }
                        if ctrl.last_deleted_branch.is_some()
                            && ui
                                .menu_item(format!(
                                    "{} (Ctrl+Shift+Z)",
                                    tr_ui(lang, "tree:undo_delete")
                                ))
                                .clicked()
                        {
                            ctrl.dispatch(UserAction::UndoDeleteBranch);
                            state.tree.set_menu_node(None);
                        }
                    });
                }

                let view_w = canvas_resp.rect().w;
                let view_h = canvas_resp.rect().h;
                if view_w > 1.0
                    && state.tree.zoom_last_scrolled() != Some(vm.current)
                    && let Some(dot) = layout_scaled(&vm, ZOOM_PAD, ZOOM_STEP_X, ZOOM_STEP_Y, ZOOM_STONE)
                        .into_iter()
                        .find(|d| d.node == vm.current)
                {
                    state.tree.set_zoom_last_scrolled(Some(vm.current));
                    ui.set_scroll_offset_x(&canvas_resp, (dot.x - view_w * 0.65).max(0.0));
                    if view_h > 1.0 {
                        ui.set_scroll_offset(&canvas_resp, (dot.y - view_h * 0.5).max(0.0));
                    }
                }

                // Pinned footer outside scroll.
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "close")).primary().clicked() {
                        ui.close_dialog(DLG_TREE_ZOOM);
                    }
                });
            });
        });
}

pub fn confirm_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    let t = ui.theme();
    let action = state.modals.pending_confirm.clone();
    let (title, body, confirm_label, is_danger) = match &action {
        Some(ConfirmAction::DeleteBranch { subtree_count, .. }) => (
            tr_ui(lang, "confirm:delete_title"),
            tr_ui(lang, "confirm:delete_desc").replace("{n}", &subtree_count.to_string()),
            tr_ui(lang, "confirm:delete_ok"),
            true,
        ),
        Some(ConfirmAction::NewGameWithMoves { .. }) => (
            tr_ui(lang, "confirm:new_game_title"),
            tr_ui(lang, "confirm:new_game_desc"),
            tr_ui(lang, "start_game"),
            false,
        ),
        Some(ConfirmAction::LoadSgfWithMoves { .. }) => (
            tr_ui(lang, "confirm:load_sgf_title"),
            tr_ui(lang, "confirm:load_sgf_desc"),
            tr_ui(lang, "confirm:proceed"),
            false,
        ),
        Some(ConfirmAction::DeleteEngineProfile { name, .. }) => (
            tr_ui(lang, "engine:profile_delete"),
            crate::i18n::tr_bi(
                lang,
                &format!("确定要删除引擎方案「{name}」吗？"),
                &format!("Delete engine profile \"{name}\"?"),
            ),
            tr_ui(lang, "confirm:delete_ok"),
            true,
        ),
        Some(ConfirmAction::ClearBoardForEdit) => (
            tr_ui(lang, "confirm:clear_board_title"),
            tr_ui(lang, "confirm:clear_board_desc"),
            tr_ui(lang, "edit:clear_board"),
            true,
        ),
        Some(ConfirmAction::TruncateToSetup) => (
            tr_ui(lang, "confirm:truncate_title"),
            tr_ui(lang, "confirm:truncate_desc"),
            tr_ui(lang, "edit:truncate_setup"),
            true,
        ),
        Some(ConfirmAction::Resign) => (
            tr_ui(lang, "confirm:resign_title"),
            tr_ui(lang, "confirm:resign_desc"),
            tr_ui(lang, "confirm:resign_ok"),
            true,
        ),
        None => (
            tr_ui(lang, "confirm:title"),
            String::new(),
            tr_ui(lang, "confirm:proceed"),
            false,
        ),
    };
    ui.dialog(DLG_CONFIRM).title(title).children(|ui| {
        ui.column().w_fill().gap(10).children(|ui| {
            ui.text(body).selectable()
                .text_sm()
                .text_color(if is_danger { t.danger } else { t.foreground });
            ui.row().w_fill().gap(8).justify_end().children(|ui| {
                if ui.button(tr_ui(lang, "cancel")).clicked() {
                    state.modals.pending_confirm = None;
                    ui.close_dialog(DLG_CONFIRM);
                }
                let btn = ui.button(confirm_label);
                let clicked = if is_danger {
                    btn.variant(cpui::ButtonVariant::Danger).clicked()
                } else {
                    btn.primary().clicked()
                };
                if clicked {
                    if let Some(pending) = state.modals.pending_confirm.take() {
                        match pending {
                            ConfirmAction::DeleteBranch { node, .. } => {
                                ctrl.dispatch(UserAction::DeleteBranch(node));
                            }
                            ConfirmAction::NewGameWithMoves {
                                params,
                                engine_profile_id,
                                ai_strategy_settings,
                            } => {
                                super::dispatch_new_game_with_setup(
                                    ctrl,
                                    params,
                                    engine_profile_id,
                                    ai_strategy_settings,
                                );
                            }
                            ConfirmAction::LoadSgfWithMoves {
                                path,
                                fast_analysis,
                                rewind,
                            } => {
                                ctrl.dispatch(UserAction::LoadSgfFileWithOptions {
                                    path,
                                    fast_analysis,
                                    rewind,
                                });
                            }
                            ConfirmAction::DeleteEngineProfile { id, .. } => {
                                if state.modals.settings.engine.selected_profile_id == id {
                                    state.modals.settings.engine.selected_profile_id.clear();
                                    state.modals.settings.engine.profile_name_draft.clear();
                                }
                                ctrl.dispatch(UserAction::DeleteEngineProfile(id));
                            }
                            ConfirmAction::ClearBoardForEdit => {
                                ctrl.dispatch(UserAction::EditClearBoard);
                            }
                            ConfirmAction::TruncateToSetup => {
                                ctrl.dispatch(UserAction::EditTruncateToSetup);
                            }
                            ConfirmAction::Resign => {
                                ctrl.dispatch(UserAction::Resign);
                            }
                        }
                    }
                    ui.close_dialog(DLG_CONFIRM);
                }
            });
        });
    });
}
