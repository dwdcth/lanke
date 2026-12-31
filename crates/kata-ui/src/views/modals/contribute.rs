//! M5-54/M9-25: KataGo distributed self-play contribution dialog (F9,
//! upstream `ContributePopup`, popups.py:908-920 + popups.kv:422-582).
//!
//! Credential red line: the password field is a native CPUI password input
//! (`.password()`, masked glyphs) and every status/error string rendered
//! here is generic — the password value is never formatted into any label
//! (mirrors the controller-side `scrub_password` defense).

use cpui::Ui;

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::i18n::{tr_key, tr_ui};
use crate::views::controls::open_external_url;

use super::DLG_CONTRIBUTE;

/// katagotraining.org account signup page (upstream `webbrowser` site map,
/// __main__.py:960-968, key "contribute:signup").
const SIGNUP_URL: &str = "http://katagotraining.org/accounts/signup/";

/// Draft state for the contribution form. The password lives here in clear
/// (it must round-trip to `ContributeConfig`), but is only ever shown
/// through the masked password input.
#[derive(Debug, Clone)]
pub struct ContributeDraft {
    pub username: String,
    pub password: String,
    pub maxgames: i64,
    pub ownership: bool,
    pub savesgf: bool,
    pub savepath: String,
    pub movespeed: f32,
    pub katago: String,
    pub config: String,
    /// Generic validation message (never contains the password).
    pub error: String,
}

impl Default for ContributeDraft {
    fn default() -> Self {
        Self {
            username: String::new(),
            password: String::new(),
            maxgames: 6,
            ownership: false,
            savesgf: false,
            savepath: "./dist_sgf/".into(),
            movespeed: 2.0,
            katago: String::new(),
            config: "lanke/KataGo/contribute_config.cfg".into(),
            error: String::new(),
        }
    }
}

/// Prefill the draft from the persisted config (dialog open path).
pub fn sync_from_config(ctrl: &AppController, state: &mut AppUiState) {
    let c = &ctrl.config.contribute;
    state.modals.contribute = ContributeDraft {
        username: c.username.clone(),
        password: c.password.clone(),
        maxgames: c.maxgames.clamp(1, 64) as i64,
        ownership: c.ownership,
        savesgf: c.savesgf,
        savepath: c.savepath.clone(),
        movespeed: c.movespeed.clamp(0.1, 60.0) as f32,
        katago: c.katago.clone(),
        config: c.config.clone(),
        error: String::new(),
    };
}

/// Commit the draft to the persisted config. Returns false when credential
/// validation fails (upstream `start_contributing` rejects an empty
/// username/password with a generic message).
fn commit_config(ctrl: &mut AppController, draft: &ContributeDraft) -> bool {
    if draft.username.trim().is_empty() || draft.password.is_empty() {
        return false;
    }
    let c = &mut ctrl.config.contribute;
    c.username = draft.username.trim().to_string();
    c.password = draft.password.clone();
    c.maxgames = draft.maxgames.clamp(1, 64) as u32;
    c.ownership = draft.ownership;
    c.savesgf = draft.savesgf;
    c.savepath = draft.savepath.clone();
    c.movespeed = draft.movespeed as f64;
    c.katago = draft.katago.trim().to_string();
    c.config = draft.config.trim().to_string();
    ctrl.persist_config();
    true
}

/// Label + free-text input row; renders a read-only value while the
/// contribute engine is attached (inputs cannot be disabled in CPUI 0.4.3).
fn text_row(
    ui: &mut Ui<'_>,
    label: &str,
    value: &mut String,
    locked: bool,
    placeholder: &str,
    mono: bool,
) -> bool {
    let mut submitted = false;
    ui.row().gap(8).w_fill().items_center().children(|ui| {
        ui.text(label).selectable().text_sm().w(118.0);
        if locked {
            let shown = if value.is_empty() {
                "-".to_string()
            } else {
                value.clone()
            };
            ui.text(shown).selectable().text_sm().mono().w_fill();
        } else {
            let mut buffer = value.clone();
            submitted = if mono {
                ui.text_input(&mut buffer)
                    .w_fill()
                    .mono()
                    .placeholder(placeholder)
                    .submitted()
            } else {
                ui.text_input(&mut buffer)
                    .w_fill()
                    .placeholder(placeholder)
                    .submitted()
            };
            *value = buffer;
        }
    });
    submitted
}

pub fn contribute_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    let locked = ctrl.contribute.gui_locked();
    ui.dialog(DLG_CONTRIBUTE)
        .title(tr_key(lang, "contribute settings title"))
        .children(|ui| {
            let t = ui.theme();
            // The full form (3 sections + live status) can exceed the dialog
            // height on small windows: scroll the body, keep the dialog frame.
            let mut submit_start = false;
            let body_max_h = super::dialog_scroll_max_h(ui, 460.0, 180.0);
            ui.scroll().w_fill().max_h(body_max_h).gap(10).children(|ui| {
                // --- KataGo binary / config overrides -------------------
                ui.text(tr_key(lang, "katago settings")).selectable()
                    .text_sm()
                    .font_semibold();
                submit_start |= text_row(
                    ui,
                    &tr_key(lang, "engine:katago"),
                    &mut state.modals.contribute.katago,
                    locked,
                    &tr_key(lang, "engine:katago:hint"),
                    true,
                );
                submit_start |= text_row(
                    ui,
                    &tr_key(lang, "engine:config"),
                    &mut state.modals.contribute.config,
                    locked,
                    "",
                    true,
                );
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_key(lang, "contribute:maxgames")).selectable()
                        .text_sm()
                        .w(118.0);
                    if locked {
                        ui.text(state.modals.contribute.maxgames.to_string()).selectable()
                            .text_sm();
                    } else {
                        let mut games = state.modals.contribute.maxgames;
                        ui.number_input(&mut games, 1..=64).w(90);
                        state.modals.contribute.maxgames = games.clamp(1, 64);
                    }
                    ui.text(tr_key(lang, "contribute:maxgames:hint")).selectable()
                        .text_sm()
                        .w_fill();
                });
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_key(lang, "contribute:ownership")).selectable()
                        .text_sm()
                        .w(118.0);
                    if locked {
                        ui.text(if state.modals.contribute.ownership {
                            "✓"
                        } else {
                            "—"
                        }).selectable()
                        .text_sm();
                    } else {
                        let mut ownership = state.modals.contribute.ownership;
                        ui.switch(&mut ownership, tr_key(lang, "contribute:ownership:hint"));
                        state.modals.contribute.ownership = ownership;
                    }
                });
                ui.separator();
                // --- Spectator settings ---------------------------------
                ui.text(tr_key(lang, "contribute:viewer settings")).selectable()
                    .text_sm()
                    .font_semibold();
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_key(lang, "contribute:savesgf")).selectable()
                        .text_sm()
                        .w(118.0);
                    if locked {
                        ui.text(if state.modals.contribute.savesgf {
                            "✓"
                        } else {
                            "—"
                        }).selectable()
                        .text_sm();
                    } else {
                        let mut saves = state.modals.contribute.savesgf;
                        ui.switch(&mut saves, tr_key(lang, "contribute:savesgf:hint"));
                        state.modals.contribute.savesgf = saves;
                    }
                });
                submit_start |= text_row(
                    ui,
                    &tr_ui(lang, "contrib:savepath"),
                    &mut state.modals.contribute.savepath,
                    locked,
                    "",
                    true,
                );
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_key(lang, "contribute:movespeed")).selectable()
                        .text_sm()
                        .w(118.0);
                    if locked {
                        ui.text(format!("{:.1}", state.modals.contribute.movespeed)).selectable()
                            .text_sm();
                    } else {
                        let mut speed = state.modals.contribute.movespeed;
                        ui.slider(&mut speed, 0.1..=10.0).step(0.1).w_fill();
                        state.modals.contribute.movespeed = speed;
                        ui.text(format!("{:.1}", state.modals.contribute.movespeed)).selectable()
                            .text_sm()
                            .w(32.0);
                    }
                });
                ui.separator();
                // --- Login ----------------------------------------------
                ui.text(tr_key(lang, "contribute:login")).selectable()
                    .text_sm()
                    .font_semibold();
                submit_start |= text_row(
                    ui,
                    &tr_key(lang, "contribute:username"),
                    &mut state.modals.contribute.username,
                    locked,
                    "",
                    false,
                );
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_key(lang, "contribute:password")).selectable()
                        .text_sm()
                        .w(118.0);
                    if locked {
                        // Fixed-length mask: never render the stored secret,
                        // not even its length.
                        ui.text(if state.modals.contribute.password.is_empty() {
                            "-".to_string()
                        } else {
                            "••••••".to_string()
                        }).selectable()
                        .text_sm()
                        .w_fill();
                    } else {
                        let mut buffer = state.modals.contribute.password.clone();
                        submit_start |= ui
                            .text_input(&mut buffer)
                            .w_fill()
                            .password()
                            .revealable()
                            .submitted();
                        state.modals.contribute.password = buffer;
                    }
                    if ui
                        .button(tr_key(lang, "contribute:register"))
                        .small()
                        .clicked()
                    {
                        open_external_url(SIGNUP_URL);
                    }
                });
                ui.text(tr_key(lang, "contribute:passwordwarning")).selectable()
                    .text_sm()
                    .text_color(t.danger);
                if !state.modals.contribute.error.is_empty() {
                    ui.text(state.modals.contribute.error.clone()).selectable()
                        .text_sm()
                        .text_color(t.danger);
                }
                ui.separator();
                // --- Live status ----------------------------------------
                // The engine string carries a trailing newline; trim it so
                // the label does not reserve an empty extra line.
                let status_line = ctrl
                    .contribute_status()
                    .map(|status| status.trim().to_string())
                    .unwrap_or_else(|| tr_ui(lang, "contrib:not_running"));
                ui.text(format!(
                    "{}: {}",
                    tr_ui(lang, "contrib:status"),
                    status_line
                )).selectable()
                .text_sm();
                if locked {
                    ui.text(tr_ui(lang, "contrib:locked")).selectable()
                        .text_sm()
                        .text_color(t.muted_foreground);
                }
            });
            ui.separator();
            // --- Buttons (pinned below scroll so actions stay visible) ---
            ui.row().gap(8).w_fill().justify_end().children(|ui| {
                let start_clicked = ui
                    .button(tr_key(lang, "contribute:start"))
                    .primary()
                    .disabled(locked)
                    .clicked();
                if !locked && (submit_start || start_clicked) {
                    state.modals.contribute.error.clear();
                    let draft = state.modals.contribute.clone();
                    if commit_config(ctrl, &draft) {
                        ctrl.dispatch(UserAction::StartContribute);
                    } else {
                        // Generic message only — never echoes credentials.
                        state.modals.contribute.error = tr_ui(lang, "contrib:need_credentials");
                    }
                }
                let paused = ctrl
                    .contribute
                    .engine
                    .as_ref()
                    .is_some_and(|e| e.is_paused());
                let pause_label = if paused {
                    tr_ui(lang, "contrib:resume")
                } else {
                    tr_ui(lang, "contrib:pause")
                };
                if ui.button(pause_label).disabled(!locked).clicked() {
                    ctrl.dispatch(UserAction::ToggleContributePause);
                }
                if ui
                    .button(tr_ui(lang, "contrib:stop"))
                    .disabled(!locked)
                    .clicked()
                {
                    ctrl.dispatch(UserAction::StopContribute);
                }
                if ui.button(tr_ui(lang, "close")).clicked() {
                    ui.close_dialog(DLG_CONTRIBUTE);
                }
            });
        });
}
