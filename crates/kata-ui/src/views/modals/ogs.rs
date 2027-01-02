//! Optional OGS read-only spectator & active-game anti-cheat lock sheet (`DLG_OGS`, 680px wide).
//!
//! Security boundary: NEVER renders a plaintext bearer-token input — only the
//! environment variable name (`token_env`) is configured here.

use cpui::{IconName, Style, Ui};
use kata_core::{Color as GoColor, OgsConfig};

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::badge_pill;
use crate::i18n::tr_ui;

use super::DLG_OGS;

#[derive(Debug, Clone)]
pub struct OgsDraft {
    pub game_id_text: String,
    pub enabled: bool,
    pub base_url: String,
    pub client_id: String,
    pub token_env: String,
    pub enforce_disable_analysis: bool,
}

impl Default for OgsDraft {
    fn default() -> Self {
        Self {
            game_id_text: String::new(),
            enabled: false,
            base_url: "https://online-go.com".into(),
            client_id: String::new(),
            token_env: String::new(),
            enforce_disable_analysis: true,
        }
    }
}

pub fn sync_from_config(ctrl: &AppController, state: &mut AppUiState) {
    let cfg = &ctrl.config.ogs;
    state.modals.ogs.enabled = cfg.enabled;
    state.modals.ogs.base_url = cfg.base_url.clone();
    state.modals.ogs.client_id = cfg.client_id.clone();
    state.modals.ogs.token_env = cfg.token_env.clone();
    state.modals.ogs.enforce_disable_analysis = cfg.enforce_disable_analysis;
}

pub fn ogs_sheet(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    let t = ui.theme();
    ui.sheet(DLG_OGS)
        .side(cpui::Side::Right)
        .size(680.0)
        .title(tr_ui(lang, "ogs:title"))
        .children(|ui| {
            ui.column().w_fill().h_fill().gap(10).children(|ui| {
                ui.scroll().w_fill().h_fill().gap(10).children(|ui| {
                    // Anti-cheat kernel lock status banner.
                    let locked = ctrl.is_ogs_analysis_blocked();
                    let (_, hdr_resp) = ui.container(
                        Style::column()
                            .w_fill()
                            .p(10)
                            .gap(6)
                            .bg(if locked {
                                t.danger.alpha(0.14)
                            } else {
                                t.muted
                            })
                            .border(1, if locked { t.danger } else { t.border })
                            .rounded(t.radius),
                    )
                    .children_with_response(|ui| {
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            badge_pill(
                                ui,
                                &tr_ui(
                                    lang,
                                    if locked {
                                        "ogs:lock_active"
                                    } else {
                                        "ogs:lock_standby"
                                    },
                                ),
                                if locked { t.danger } else { t.success },
                                t.foreground,
                            );
                            ui.text(tr_ui(lang, "ogs:anticheat_title")).selectable()
                                .text_sm()
                                .font_semibold();
                        });
                        ui.text(tr_ui(lang, "ogs:anticheat_desc")).selectable()
                            .text_size(11.0)
                            .muted();
                        if let Some(active) = ctrl.ogs.active_game.clone() {
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                ui.text(format!(
                                    "#{}: vs {}",
                                    active.game_id, active.opponent_name
                                )).selectable()
                                .text_sm()
                                .mono();
                                ui.spacer();
                                if ui
                                    .button(tr_ui(lang, "ogs:leave_active"))
                                    .small()
                                    .primary()
                                    .clicked()
                                {
                                    ctrl.dispatch(UserAction::LeaveOgsActiveGame);
                                }
                            });
                        }
                    });
                    crate::views::onboarding::anchor(state, "ogs_header", hdr_resp.rect());

                    // OAuth2 PKCE login & active correspondence games list.
                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(10)
                            .gap(6)
                            .bg(t.surface)
                            .border(1, t.border)
                            .rounded(t.radius),
                    )
                    .children(|ui| {
                        let has_mem_tok = ctrl.ogs.session_token().is_some();
                        let has_env_tok = !ctrl.config.ogs.token_env.trim().is_empty();
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            ui.text(tr_ui(lang, "ogs:oauth_title")).selectable()
                                .text_sm()
                                .font_semibold();
                            badge_pill(
                                ui,
                                &tr_ui(
                                    lang,
                                    if has_mem_tok {
                                        "ogs:auth_memory"
                                    } else if has_env_tok {
                                        "ogs:auth_env"
                                    } else {
                                        "ogs:auth_none"
                                    },
                                ),
                                if has_mem_tok || has_env_tok {
                                    t.success
                                } else {
                                    t.muted_foreground
                                },
                                t.foreground,
                            );
                            ui.spacer();
                            if ctrl.ogs.oauth_in_progress {
                                if ui.button(tr_ui(lang, "ogs:oauth_cancel")).small().clicked() {
                                    ctrl.dispatch(UserAction::CancelOgsOAuthLogin);
                                }
                            } else if ui
                                .button(tr_ui(lang, "ogs:oauth_login"))
                                .icon(IconName::ExternalLink)
                                .small()
                                .primary()
                                .clicked()
                            {
                                ctrl.dispatch(UserAction::StartOgsOAuthLogin);
                            }
                            if ui
                                .button(tr_ui(lang, "ogs:fetch_active"))
                                .icon(IconName::Refresh)
                                .small()
                                .disabled(ctrl.ogs.loading || !ctrl.has_ogs_auth())
                                .clicked()
                            {
                                ctrl.dispatch(UserAction::FetchOgsActiveGames);
                            }
                        });
                        let active_list = ctrl.ogs.active_games.clone();
                        if !active_list.is_empty() {
                            for g in active_list {
                                ui.key(format!("ogs-act-{}", g.id), |ui| {
                                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                                        ui.text(format!(
                                            "#{} {} vs {} ({}×{})",
                                            g.id, g.black_player, g.white_player, g.width, g.height
                                        )).selectable()
                                        .text_sm()
                                        .mono()
                                        .truncate();
                                        ui.spacer();
                                        if ui
                                            .button(tr_ui(lang, "black_player"))
                                            .small()
                                            .disabled(locked)
                                            .clicked()
                                        {
                                            ctrl.dispatch(UserAction::EnterOgsActiveGame {
                                                game_id: g.id,
                                                player_color: GoColor::Black,
                                                opponent_name: g.white_player.clone(),
                                            });
                                        }
                                        if ui
                                            .button(tr_ui(lang, "white_player"))
                                            .small()
                                            .disabled(locked)
                                            .clicked()
                                        {
                                            ctrl.dispatch(UserAction::EnterOgsActiveGame {
                                                game_id: g.id,
                                                player_color: GoColor::White,
                                                opponent_name: g.black_player.clone(),
                                            });
                                        }
                                    });
                                });
                            }
                        }
                    });

                    // Read-only spectator fetch.
                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(10)
                            .gap(6)
                            .bg(t.surface)
                            .border(1, t.border)
                            .rounded(t.radius),
                    )
                    .children(|ui| {
                        ui.text(tr_ui(lang, "ogs:spectator_title")).selectable()
                            .text_sm()
                            .font_semibold();
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            let id_sub = ui
                                .text_input(&mut state.modals.ogs.game_id_text)
                                .w(180.0)
                                .mono()
                                .placeholder(tr_ui(lang, "ogs:game_id_placeholder"))
                                .submitted();
                            let parsed_id = state.modals.ogs.game_id_text.trim().parse::<u64>().ok();
                            let fetch_clicked = ui
                                .button(tr_ui(lang, "ogs:fetch_spectator"))
                                .icon(IconName::Download)
                                .small()
                                .primary()
                                .disabled(ctrl.ogs.loading || parsed_id.is_none())
                                .clicked();
                            if (id_sub || fetch_clicked)
                                && !ctrl.ogs.loading
                                && let Some(id) = parsed_id
                            {
                                ctrl.dispatch(UserAction::FetchOgsSpectatorGame(id));
                            }
                            if ui
                                .button(tr_ui(lang, "ogs:enter_active"))
                                .small()
                                .disabled(parsed_id.is_none() || locked)
                                .clicked()
                                && let Some(id) = parsed_id
                            {
                                ctrl.dispatch(UserAction::EnterOgsActiveGame {
                                    game_id: id,
                                    player_color: GoColor::Black,
                                    opponent_name: format!("OGS #{id}"),
                                });
                            }
                        });
                        if ctrl.ogs.loading {
                            ui.text(tr_ui(lang, "ogs:loading")).selectable().text_sm().muted();
                        }
                        if let Some(summary) = ctrl.ogs.last_summary.clone() {
                            ui.text(summary).selectable().text_sm().mono();
                        }
                        if let Some(err) = ctrl.ogs.error.clone() {
                            ui.text(err).selectable().text_sm().text_color(t.danger);
                        }
                    });

                    // Connection settings (env var name only, NEVER plaintext token).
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
                        ui.text(tr_ui(lang, "ogs:config_title")).selectable()
                            .text_sm()
                            .font_semibold();
                        let mut enabled = state.modals.ogs.enabled;
                        ui.switch(&mut enabled, tr_ui(lang, "ogs:enabled"));
                        state.modals.ogs.enabled = enabled;
                        let mut submit_cfg = false;
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            ui.text(tr_ui(lang, "ogs:base_url")).selectable().text_sm().w(120.0);
                            submit_cfg |= ui
                                .text_input(&mut state.modals.ogs.base_url)
                                .w_fill()
                                .mono()
                                .submitted();
                        });
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            ui.text(tr_ui(lang, "ogs:client_id")).selectable().text_sm().w(120.0);
                            submit_cfg |= ui
                                .text_input(&mut state.modals.ogs.client_id)
                                .w_fill()
                                .mono()
                                .submitted();
                        });
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            ui.text(tr_ui(lang, "ogs:token_env")).selectable().text_sm().w(120.0);
                            submit_cfg |= ui
                                .text_input(&mut state.modals.ogs.token_env)
                                .w_fill()
                                .mono()
                                .placeholder("OGS_ACCESS_TOKEN")
                                .submitted();
                        });
                        ui.row().w_fill().justify_end().children(|ui| {
                            if submit_cfg || ui.button(tr_ui(lang, "save")).small().clicked() {
                                let d = &state.modals.ogs;
                                ctrl.dispatch(UserAction::UpdateOgsConfig(OgsConfig {
                                    enabled: d.enabled,
                                    base_url: d.base_url.trim().to_string(),
                                    client_id: d.client_id.trim().to_string(),
                                    token_env: d.token_env.trim().to_string(),
                                    enforce_disable_analysis: true,
                                    extra: ctrl.config.ogs.extra.clone(),
                                }));
                            }
                        });
                    });
                });

                // Pinned footer.
                ui.row().w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "close")).primary().clicked() {
                        ui.close_dialog(DLG_OGS);
                    }
                });
            });
        });
}
