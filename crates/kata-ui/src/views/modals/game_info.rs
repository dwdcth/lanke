//! Full SGF game metadata editor dialog (`PB/BR/PW/WR/GN/EV/DT/PC/RE/KM`).

use cpui::{Style, Ui};

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::i18n::tr_ui;

use super::DLG_GAME_INFO;

#[derive(Debug, Clone, Default)]
pub struct GameInfoDraft {
    pub black_name: String,
    pub black_rank: String,
    pub white_name: String,
    pub white_rank: String,
    pub game_name: String,
    pub event: String,
    pub date: String,
    pub place: String,
    pub result: String,
    pub komi_text: String,
    pub error: Option<String>,
}

pub fn sync_from_game(ctrl: &AppController, state: &mut AppUiState) {
    let root = ctrl.game.tree.node(ctrl.game.tree.root);
    let get = |k: &str| {
        root.get_property(k)
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };
    let black_name = {
        let pb = get("PB");
        if pb.is_empty() {
            ctrl.game.player_info(kata_core::Color::Black).name.clone()
        } else {
            pb
        }
    };
    let white_name = {
        let pw = get("PW");
        if pw.is_empty() {
            ctrl.game.player_info(kata_core::Color::White).name.clone()
        } else {
            pw
        }
    };
    state.modals.game_info = GameInfoDraft {
        black_name,
        black_rank: get("BR"),
        white_name,
        white_rank: get("WR"),
        game_name: get("GN"),
        event: get("EV"),
        date: get("DT"),
        place: get("PC"),
        result: get("RE"),
        komi_text: format!("{}", ctrl.game.tree.komi),
        error: None,
    };
}

pub fn game_info_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    ui.dialog(DLG_GAME_INFO)
        .title(tr_ui(lang, "game_info:title"))
        .children(|ui| {
            let t = ui.theme();
            ui.column().w_fill().gap(8).children(|ui| {
                let mut submit_save = false;
                let body_max_h = super::dialog_scroll_max_h(ui, 440.0, 180.0);
                ui.scroll().w_fill().max_h(body_max_h).gap(8).children(|ui| {
                    let draft = &mut state.modals.game_info;
                    ui.container(Style::grid_cols(2).gap(8).w_fill())
                        .children(|ui| {
                            submit_save |= labeled_input(ui, &tr_ui(lang, "game_info:black"), &mut draft.black_name);
                            submit_save |= labeled_input(
                                ui,
                                &tr_ui(lang, "game_info:black_rank"),
                                &mut draft.black_rank,
                            );
                        });
                    ui.container(Style::grid_cols(2).gap(8).w_fill())
                        .children(|ui| {
                            submit_save |= labeled_input(ui, &tr_ui(lang, "game_info:white"), &mut draft.white_name);
                            submit_save |= labeled_input(
                                ui,
                                &tr_ui(lang, "game_info:white_rank"),
                                &mut draft.white_rank,
                            );
                        });
                    submit_save |= labeled_input(ui, &tr_ui(lang, "game_info:name"), &mut draft.game_name);
                    submit_save |= labeled_input(ui, &tr_ui(lang, "game_info:event"), &mut draft.event);
                    ui.container(Style::grid_cols(2).gap(8).w_fill())
                        .children(|ui| {
                            submit_save |= labeled_input(ui, &tr_ui(lang, "game_info:date"), &mut draft.date);
                            submit_save |= labeled_input(ui, &tr_ui(lang, "game_info:place"), &mut draft.place);
                        });
                    ui.container(Style::grid_cols(2).gap(8).w_fill())
                        .children(|ui| {
                            ui.column().w_fill().gap(2).children(|ui| {
                                ui.text(tr_ui(lang, "game_info:result"))
                                    .selectable()
                                    .text_size(11.0)
                                    .muted();
                                submit_save |= ui
                                    .text_input(&mut draft.result)
                                    .w_fill()
                                    .placeholder("B+R / W+2.5")
                                    .submitted();
                            });
                            submit_save |= labeled_input(ui, &tr_ui(lang, "game_info:komi"), &mut draft.komi_text);
                        });
                    ui.text(tr_ui(lang, "game_info:komi_hint"))
                        .selectable()
                        .text_size(11.0)
                        .muted();
                    if let Some(err) = draft.error.clone() {
                        ui.container(
                            Style::row()
                                .w_fill()
                                .px(8)
                                .py(6)
                                .bg(t.danger.alpha(0.12))
                                .border(1, t.danger.alpha(0.45))
                                .rounded(t.radius_sm),
                        )
                        .children(|ui| {
                            ui.text(err).selectable().text_sm().text_color(t.danger);
                        });
                    }
                });

                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "cancel")).clicked() {
                        state.modals.game_info.error = None;
                        ui.close_dialog(DLG_GAME_INFO);
                    }
                    if submit_save || ui.button(tr_ui(lang, "save")).primary().clicked() {
                        let parsed = state.modals.game_info.komi_text.trim().parse::<f64>();
                        match parsed {
                            Ok(komi) if komi.is_finite() && (-100.0..=100.0).contains(&komi) => {
                                let d = state.modals.game_info.clone();
                                state.modals.game_info.error = None;
                                ctrl.dispatch(UserAction::UpdateGameMetadata(
                                    kata_core::GameMetadataUpdate {
                                        black_name: d.black_name,
                                        black_rank: d.black_rank,
                                        white_name: d.white_name,
                                        white_rank: d.white_rank,
                                        game_name: d.game_name,
                                        event: d.event,
                                        date: d.date,
                                        place: d.place,
                                        result: d.result,
                                        komi,
                                    },
                                ));
                                ui.close_dialog(DLG_GAME_INFO);
                            }
                            _ => {
                                state.modals.game_info.error =
                                    Some(tr_ui(lang, "game_info:komi_invalid"));
                            }
                        }
                    }
                });
            });
        });
}

fn labeled_input(ui: &mut Ui<'_>, label: &str, value: &mut String) -> bool {
    let mut submitted = false;
    ui.column().w_fill().gap(2).children(|ui| {
        ui.text(label).selectable().text_size(11.0).muted();
        submitted = ui.text_input(value).w_fill().submitted();
    });
    submitted
}
