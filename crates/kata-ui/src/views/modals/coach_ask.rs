//! Dual Ask confirmation modals before full-game batch coaching (`DLG_BATCH_ASK_REVIEW`
//! & `DLG_BATCH_ASK_COACH`).

use cpui::Ui;
use kata_ai::RestartReason;

use crate::actions::UserAction;
use crate::controller::{AppController, BatchAskDialogPrompt};
use crate::i18n::tr_ui;

use super::{DLG_BATCH_ASK_COACH, DLG_BATCH_ASK_REVIEW};

pub fn batch_ask_review_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController) {
    let lang = ctrl.config.general.parsed_lang();
    let t = ui.theme();
    let missing = match &ctrl.coach.ask_prompt {
        Some(BatchAskDialogPrompt::NeedReviewFirst { missing_nodes }) => *missing_nodes,
        _ => 0,
    };
    ui.dialog(DLG_BATCH_ASK_REVIEW)
        .title(tr_ui(lang, "coach:ask_review_title"))
        .children(|ui| {
            ui.column().w_fill().gap(10).children(|ui| {
                let body = tr_ui(lang, "coach:ask_review_desc")
                    .replace("{n}", &missing.to_string());
                ui.text(body).selectable().text_sm();
                ui.text(tr_ui(lang, "coach:ask_review_hint")).selectable()
                    .text_size(11.0)
                    .text_color(t.muted_foreground);
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "cancel")).clicked() {
                        ctrl.coach.ask_prompt = None;
                        ui.close_dialog(DLG_BATCH_ASK_REVIEW);
                    }
                    if ui.button(tr_ui(lang, "coach:run_offline_now")).clicked() {
                        ctrl.dispatch(UserAction::ConfirmBatchReviewChoice {
                            run_review_first: false,
                        });
                        ui.close_dialog(DLG_BATCH_ASK_REVIEW);
                    }
                    if ui
                        .button(tr_ui(lang, "coach:run_review_first"))
                        .primary()
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::ConfirmBatchReviewChoice {
                            run_review_first: true,
                        });
                        ui.close_dialog(DLG_BATCH_ASK_REVIEW);
                    }
                });
            });
        });
}

pub fn batch_ask_coach_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController) {
    let lang = ctrl.config.general.parsed_lang();
    let t = ui.theme();
    let (completed, total, restart_reason) = match &ctrl.coach.ask_prompt {
        Some(BatchAskDialogPrompt::CoachResume {
            completed,
            total,
            restart_reason,
        }) => (*completed, *total, *restart_reason),
        _ => (0, 0, None),
    };
    let can_resume = restart_reason.is_none() && completed < total;
    ui.dialog(DLG_BATCH_ASK_COACH)
        .title(tr_ui(lang, "coach:ask_coach_title"))
        .children(|ui| {
            ui.column().w_fill().gap(10).children(|ui| {
                let desc = match restart_reason {
                    Some(RestartReason::PromptVersionOutdated) => {
                        tr_ui(lang, "coach:restart_prompt_outdated")
                    }
                    Some(RestartReason::MainlineMismatch) => {
                        tr_ui(lang, "coach:restart_mainline_mismatch")
                    }
                    None if completed >= total && total > 0 => {
                        tr_ui(lang, "coach:already_complete")
                            .replace("{total}", &total.to_string())
                    }
                    None => tr_ui(lang, "coach:resume_desc")
                        .replace("{done}", &completed.to_string())
                        .replace("{total}", &total.to_string()),
                };
                ui.text(desc).selectable().text_sm().text_color(if restart_reason.is_some() {
                    t.warning
                } else {
                    t.foreground
                });
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "cancel")).clicked() {
                        ctrl.coach.ask_prompt = None;
                        ui.close_dialog(DLG_BATCH_ASK_COACH);
                    }
                    if ui.button(tr_ui(lang, "coach:restart_from_zero")).clicked() {
                        ctrl.dispatch(UserAction::StartBatchCoach { resume: false });
                        ui.close_dialog(DLG_BATCH_ASK_COACH);
                    }
                    let resume_label = tr_ui(lang, "coach:resume_from")
                        .replace("{move}", &(completed + 1).to_string());
                    if ui
                        .button(resume_label)
                        .primary()
                        .disabled(!can_resume)
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::StartBatchCoach { resume: true });
                        ui.close_dialog(DLG_BATCH_ASK_COACH);
                    }
                });
            });
        });
}
