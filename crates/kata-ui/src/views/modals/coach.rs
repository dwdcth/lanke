//! Coach & Diagnostics settings dialog (`DLG_COACH_SETTINGS`) and dedicated
//! AI Go Coach slide-out workspace (`DLG_COACH_PANEL`).
//!
//! Security & compliance invariants:
//! - Direct `api_key` input is masked via `.password().revealable()`, masked
//!   in `Debug`, persisted with `0o600` permissions on Unix, and scrubbed in
//!   logs/errors. Env-var mode (`api_key_env`) remains supported.
//! - Non-loopback OpenAI-compatible URLs require HTTPS (enforced in `kata-engine`).
//! - Surfaces the `CC BY-NC 4.0（仅限非商业开源学习研究）` license notice for
//!   `LoGos-7B` (`dwdcth/LoGos-7B-Dynamic-GGUF`).
//! - Footer buttons (`关闭` / `保存`) are pinned OUTSIDE `ui.scroll().max_h(...)`.

use cpui::{IconName, Style, Ui};
use kata_ai::resolve_prompt_profile;
use kata_core::{CoachApiMode, CoachAudienceLevel, CoachBackend, CoachConfig, CoachPromptProfile};
use kata_engine::COACH_MODEL_CATALOG;

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::badge_pill;
use crate::i18n::tr_ui;

use super::{DLG_COACH_PANEL, DLG_COACH_SETTINGS, ModalId};

/// File-dialog keys for the coach modal (polled unconditionally in `app.rs`).
pub const FD_LLAMA_SERVER: &str = "coach-llama-server";
pub const FD_COACH_MODEL: &str = "coach-model-gguf";

#[derive(Clone)]
pub struct CoachDraft {
    /// 0 = Disabled, 1 = OpenAiCompat (recommended), 2 = LocalLlama (managed fallback).
    pub backend: usize,
    pub llama_server_path: String,
    pub model_path: String,
    pub port: u16,
    pub temperature: f64,
    pub max_tokens: u32,
    pub api_base_url: String,
    pub api_model: String,
    /// 0 = Direct API key, 1 = Environment variable name.
    pub api_key_mode: usize,
    pub api_key: String,
    pub api_key_env: String,
    /// 0 = `/v1/chat/completions`, 1 = `/v1/completions` (exact LoGos prefill).
    pub api_endpoint_mode: usize,
    pub api_assistant_prefill: bool,
    pub allow_lan_http: bool,
    pub lazy_load: bool,
    pub prompt_lang: String,
    /// 0 = Auto, 1 = GeneralLlm, 2 = LogosCompact.
    pub prompt_profile: usize,
    /// 0 = Beginner, 1 = Intermediate, 2 = Advanced.
    pub audience_level: usize,
}

impl std::fmt::Debug for CoachDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoachDraft")
            .field("backend", &self.backend)
            .field("llama_server_path", &self.llama_server_path)
            .field("model_path", &self.model_path)
            .field("port", &self.port)
            .field("temperature", &self.temperature)
            .field("max_tokens", &self.max_tokens)
            .field("api_base_url", &self.api_base_url)
            .field("api_model", &self.api_model)
            .field("api_key_mode", &self.api_key_mode)
            .field("api_key", &if self.api_key.is_empty() { "" } else { "***" })
            .field("api_key_env", &self.api_key_env)
            .field("api_endpoint_mode", &self.api_endpoint_mode)
            .field("api_assistant_prefill", &self.api_assistant_prefill)
            .field("allow_lan_http", &self.allow_lan_http)
            .field("lazy_load", &self.lazy_load)
            .field("prompt_lang", &self.prompt_lang)
            .field("prompt_profile", &self.prompt_profile)
            .field("audience_level", &self.audience_level)
            .finish()
    }
}

impl Default for CoachDraft {
    fn default() -> Self {
        Self::from_config(&CoachConfig::default())
    }
}

impl CoachDraft {
    pub fn from_config(cfg: &CoachConfig) -> Self {
        let backend = match cfg.backend {
            CoachBackend::Disabled => 0,
            CoachBackend::OpenAiCompat => 1,
            CoachBackend::LocalLlama => 2,
        };
        let api_endpoint_mode = match cfg.api_endpoint_mode {
            CoachApiMode::ChatCompletions => 0,
            CoachApiMode::Completions => 1,
        };
        let prompt_profile = match cfg.prompt_profile {
            CoachPromptProfile::Auto => 0,
            CoachPromptProfile::GeneralLlm => 1,
            CoachPromptProfile::LogosCompact => 2,
        };
        let audience_level = match cfg.audience_level {
            CoachAudienceLevel::Beginner => 0,
            CoachAudienceLevel::Intermediate => 1,
            CoachAudienceLevel::Advanced => 2,
        };
        let (api_key_mode, api_key, api_key_env) = if !cfg.api_key.trim().is_empty() {
            (0, cfg.api_key.clone(), String::new())
        } else if !cfg.api_key_env.trim().is_empty() {
            let trimmed = cfg.api_key_env.trim();
            if kata_engine::is_valid_env_var_name(trimmed) {
                (1, String::new(), trimmed.to_string())
            } else {
                // Auto-migrate a raw API key accidentally saved into api_key_env.
                (0, trimmed.to_string(), String::new())
            }
        } else {
            (0, String::new(), String::new())
        };
        Self {
            backend,
            llama_server_path: cfg.llama_server_path.clone(),
            model_path: cfg.model_path.clone(),
            port: cfg.port.max(1024),
            temperature: cfg.temperature.clamp(0.0, 1.2),
            max_tokens: cfg.max_tokens.clamp(64, 4096),
            api_base_url: cfg.api_base_url.clone(),
            api_model: cfg.api_model.clone(),
            api_key_mode,
            api_key,
            api_key_env,
            api_endpoint_mode,
            api_assistant_prefill: cfg.api_assistant_prefill,
            allow_lan_http: cfg.allow_lan_http,
            lazy_load: cfg.lazy_load,
            prompt_lang: if cfg.prompt_lang.trim().is_empty() {
                "zh-CN".into()
            } else {
                cfg.prompt_lang.clone()
            },
            prompt_profile,
            audience_level,
        }
    }

    fn to_config(&self, base: &CoachConfig) -> CoachConfig {
        let mut cfg = base.clone();
        cfg.backend = match self.backend {
            1 => CoachBackend::OpenAiCompat,
            2 => CoachBackend::LocalLlama,
            _ => CoachBackend::Disabled,
        };
        cfg.llama_server_path = self.llama_server_path.trim().to_string();
        cfg.model_path = self.model_path.trim().to_string();
        cfg.port = self.port.max(1024);
        cfg.temperature = self.temperature.clamp(0.0, 1.2);
        cfg.max_tokens = self.max_tokens.clamp(64, 4096);
        cfg.api_base_url = self.api_base_url.trim().to_string();
        cfg.api_model = self.api_model.trim().to_string();
        if self.api_key_mode == 0 {
            cfg.api_key = self.api_key.trim().to_string();
            cfg.api_key_env.clear();
        } else {
            cfg.api_key.clear();
            cfg.api_key_env = self.api_key_env.trim().to_string();
        }
        cfg.api_endpoint_mode = match self.api_endpoint_mode {
            1 => CoachApiMode::Completions,
            _ => CoachApiMode::ChatCompletions,
        };
        cfg.api_assistant_prefill = self.api_assistant_prefill;
        cfg.allow_lan_http = self.allow_lan_http;
        cfg.lazy_load = self.lazy_load;
        cfg.prompt_lang = self.prompt_lang.trim().to_string();
        cfg.prompt_profile = match self.prompt_profile {
            1 => CoachPromptProfile::GeneralLlm,
            2 => CoachPromptProfile::LogosCompact,
            _ => CoachPromptProfile::Auto,
        };
        cfg.audience_level = match self.audience_level {
            0 => CoachAudienceLevel::Beginner,
            2 => CoachAudienceLevel::Advanced,
            _ => CoachAudienceLevel::Intermediate,
        };
        cfg
    }
}

pub fn sync_from_config(ctrl: &mut AppController, state: &mut AppUiState) {
    state.modals.coach = CoachDraft::from_config(&ctrl.config.coach);
    ctrl.coach.probe_status = None;
    ctrl.coach.probe_is_error = false;
}

pub fn coach_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    let t = ui.theme();
    ui.dialog(DLG_COACH_SETTINGS)
        .title(tr_ui(lang, "coach:settings_title"))
        .children(|ui| {
            ui.column().w_fill().gap(8).children(|ui| {
                // Scrollable body — footer stays pinned outside this scroll.
                let mut submit_save = false;
                let body_max_h = super::dialog_scroll_max_h(ui, 560.0, 170.0);
                ui.scroll().w_fill().max_h(body_max_h).gap(6).children(|ui| {
                    // Backend selector: OpenAI-compatible recommended first, LocalLlama fallback.
                    let mut backend = state.modals.coach.backend;
                    let changed = ui.segmented(&mut backend).w_fill().children(|g| {
                        g.item(0, tr_ui(lang, "coach:backend_disabled"));
                        g.item(1, tr_ui(lang, "coach:backend_openai"));
                        g.item(2, tr_ui(lang, "coach:backend_local"));
                    });
                    if changed {
                        state.modals.coach.backend = backend;
                        ctrl.coach.probe_status = None;
                        ctrl.coach.probe_is_error = false;
                    }

                    match state.modals.coach.backend {
                        0 => {
                            ui.container(
                                Style::column()
                                    .w_fill()
                                    .p(10)
                                    .gap(4)
                                    .bg(t.muted)
                                    .border(1, t.border)
                                    .rounded(t.radius),
                            )
                            .children(|ui| {
                                ui.text(tr_ui(lang, "coach:disabled_hint")).selectable().text_sm().muted();
                            });
                        }
                        1 => {
                            // Standard OpenAI-compatible endpoint (decoupled deployment).
                            ui.row().w_fill().gap(6).items_center().children(|ui| {
                                ui.text(tr_ui(lang, "coach:api_base_url")).selectable()
                                    .text_sm()
                                    .w(96.0);
                                submit_save |= ui
                                    .text_input(&mut state.modals.coach.api_base_url)
                                    .w_fill()
                                    .mono()
                                    .placeholder("http://127.0.0.1:8080/v1")
                                    .submitted();
                            });
                            let mut ep_mode = state.modals.coach.api_endpoint_mode;
                            let ep_changed = ui.segmented(&mut ep_mode).small().w_fill().children(|g| {
                                g.item(0, tr_ui(lang, "coach:endpoint_chat"));
                                g.item(1, tr_ui(lang, "coach:endpoint_completions"));
                            });
                            if ep_changed {
                                state.modals.coach.api_endpoint_mode = ep_mode;
                            }
                            if state.modals.coach.api_endpoint_mode == 0 {
                                ui.switch(
                                    &mut state.modals.coach.api_assistant_prefill,
                                    tr_ui(lang, "coach:assistant_prefill"),
                                );
                                if state.modals.coach.api_assistant_prefill
                                    && state
                                        .modals
                                        .coach
                                        .api_base_url
                                        .to_ascii_lowercase()
                                        .contains("api.openai.com")
                                {
                                    ui.text(tr_ui(lang, "coach:prefill_openai_warn")).selectable()
                                        .text_sm()
                                        .text_color(t.warning);
                                }
                            }
                            ui.switch(
                                &mut state.modals.coach.allow_lan_http,
                                tr_ui(lang, "coach:allow_lan_http"),
                            );
                            // Key auth mode & input appear BEFORE the model probe button
                            // so users fill credentials before clicking "Test / Fetch models".
                            ui.key("coach-key-mode", |ui| {
                                let prev_key_mode = state.modals.coach.api_key_mode;
                                let mut key_mode = prev_key_mode;
                                if ui.segmented(&mut key_mode).small().w_fill().children(|g| {
                                    g.item(0, tr_ui(lang, "coach:key_mode_direct"));
                                    g.item(1, tr_ui(lang, "coach:key_mode_env"));
                                }) {
                                    if prev_key_mode == 1 && key_mode == 0 {
                                        let env_trimmed =
                                            state.modals.coach.api_key_env.trim().to_string();
                                        if state.modals.coach.api_key.trim().is_empty()
                                            && !env_trimmed.is_empty()
                                            && !kata_core::is_valid_env_var_name(&env_trimmed)
                                        {
                                            state.modals.coach.api_key = env_trimmed;
                                            state.modals.coach.api_key_env.clear();
                                        }
                                    }
                                    state.modals.coach.api_key_mode = key_mode;
                                    ctrl.coach.probe_status = None;
                                    ctrl.coach.probe_is_error = false;
                                }
                            });
                            if state.modals.coach.api_key_mode == 0 {
                                ui.key("coach-key-direct", |ui| {
                                    let has_key = !state.modals.coach.api_key.trim().is_empty();
                                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                                        ui.text(tr_ui(lang, "coach:api_key")).selectable()
                                            .text_sm()
                                            .w(96.0);
                                        submit_save |= ui
                                            .text_input(&mut state.modals.coach.api_key)
                                            .w_fill()
                                            .mono()
                                            .password()
                                            .revealable()
                                            .placeholder("sk-... / wk-...")
                                            .submitted();
                                        let (badge_label, badge_color) = if has_key {
                                            (tr_ui(lang, "coach:key_set"), t.success)
                                        } else {
                                            (tr_ui(lang, "coach:auth_optional"), t.muted_foreground)
                                        };
                                        badge_pill(ui, &badge_label, badge_color, t.foreground);
                                    });
                                    ui.text(tr_ui(lang, "coach:api_key_direct_hint")).selectable()
                                        .text_sm()
                                        .muted();
                                });
                            } else {
                                ui.key("coach-key-env", |ui| {
                                    let env_name = state.modals.coach.api_key_env.trim().to_string();
                                    let env_valid = env_name.is_empty()
                                        || kata_core::is_valid_env_var_name(&env_name);
                                    let env_set = !env_name.is_empty()
                                        && env_valid
                                        && std::env::var_os(&env_name).is_some();
                                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                                        ui.text(tr_ui(lang, "coach:api_key_env")).selectable()
                                            .text_sm()
                                            .w(96.0);
                                        submit_save |= ui
                                            .text_input(&mut state.modals.coach.api_key_env)
                                            .w_fill()
                                            .mono()
                                            .placeholder("KATA_COACH_API_KEY")
                                            .submitted();
                                        let (badge_label, badge_color) = if env_name.is_empty() {
                                            (tr_ui(lang, "coach:auth_optional"), t.muted_foreground)
                                        } else if env_set {
                                            (tr_ui(lang, "coach:env_ok"), t.success)
                                        } else {
                                            (tr_ui(lang, "coach:env_missing"), t.warning)
                                        };
                                        badge_pill(ui, &badge_label, badge_color, t.foreground);
                                    });
                                    if !env_valid {
                                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                                            ui.text(tr_ui(lang, "coach:invalid_env_inline")).selectable()
                                                .text_sm()
                                                .text_color(t.warning)
                                                .w_fill();
                                            if ui
                                                .button(tr_ui(lang, "coach:move_to_api_key"))
                                                .small()
                                                .primary()
                                                .clicked()
                                            {
                                                state.modals.coach.api_key = env_name.clone();
                                                state.modals.coach.api_key_env.clear();
                                                state.modals.coach.api_key_mode = 0;
                                                ctrl.coach.probe_status = None;
                                                ctrl.coach.probe_is_error = false;
                                            }
                                        });
                                    }
                                    ui.text(tr_ui(lang, "coach:api_key_hint")).selectable().text_sm().muted();
                                });
                            }
                            ui.row().w_fill().gap(6).items_center().children(|ui| {
                                ui.text(tr_ui(lang, "coach:api_model")).selectable()
                                    .text_sm()
                                    .w(96.0);
                                submit_save |= ui
                                    .text_input(&mut state.modals.coach.api_model)
                                    .w_fill()
                                    .mono()
                                    .placeholder("LoGos-7B")
                                    .submitted();
                                let probe_label = if ctrl.coach.probe_running {
                                    tr_ui(lang, "coach:probing")
                                } else {
                                    tr_ui(lang, "coach:probe_models")
                                };
                                if ui
                                    .button(probe_label)
                                    .icon(IconName::Refresh)
                                    .small()
                                    .disabled(ctrl.coach.probe_running)
                                    .clicked()
                                {
                                    ctrl.coach.probe_requested =
                                        Some(state.modals.coach.to_config(&ctrl.config.coach));
                                }
                            });
                            if !ctrl.coach.discovered_models.is_empty() {
                                let models = ctrl.coach.discovered_models.clone();
                                ui.flow().gap(4).children(|ui| {
                                    for mid in models.into_iter().take(8) {
                                        ui.key(format!("coach-mod-{mid}"), |ui| {
                                            if ui.button(mid.clone()).small().ghost().clicked() {
                                                state.modals.coach.api_model = mid;
                                            }
                                        });
                                    }
                                });
                            }
                            if let Some(status) = ctrl.coach.probe_status.clone() {
                                let status_color = if ctrl.coach.probe_is_error {
                                    t.danger
                                } else if ctrl.coach.probe_running {
                                    t.accent
                                } else {
                                    t.success
                                };
                                ui.text(status).selectable().text_sm().text_color(status_color);
                            }
                        }
                        _ => {
                            // Local managed llama-server fallback (one-click launch).
                            ui.row().w_fill().gap(6).items_center().children(|ui| {
                                ui.text(tr_ui(lang, "coach:llama_server")).selectable()
                                    .text_sm()
                                    .w(96.0);
                                submit_save |= ui
                                    .text_input(&mut state.modals.coach.llama_server_path)
                                    .w_fill()
                                    .mono()
                                    .placeholder("llama-server")
                                    .submitted();
                                if ui.button(tr_ui(lang, "browse")).small().clicked() {
                                    state.file.llama_server_request = true;
                                }
                            });
                            ui.row().w_fill().gap(6).items_center().children(|ui| {
                                ui.text(tr_ui(lang, "coach:model_path")).selectable()
                                    .text_sm()
                                    .w(96.0);
                                submit_save |= ui
                                    .text_input(&mut state.modals.coach.model_path)
                                    .w_fill()
                                    .mono()
                                    .placeholder("LoGos-7B-Dyn-4.8bpw.gguf")
                                    .submitted();
                                if ui.button(tr_ui(lang, "browse")).small().clicked() {
                                    state.file.coach_model_request = true;
                                }
                            });
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                ui.text(tr_ui(lang, "coach:port")).selectable().text_sm().w(96.0);
                                let mut port = state.modals.coach.port as i64;
                                ui.number_input(&mut port, 1024..=65535).w(120);
                                state.modals.coach.port = port.clamp(1024, 65535) as u16;
                            });
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                ui.switch(
                                    &mut state.modals.coach.lazy_load,
                                    tr_ui(lang, "coach:lazy_load"),
                                );
                                ui.spacer();
                                let launch_label = if ctrl.coach.probe_running {
                                    tr_ui(lang, "coach:probing")
                                } else {
                                    tr_ui(lang, "coach:launch_local")
                                };
                                if ui
                                    .button(launch_label)
                                    .icon(IconName::Play)
                                    .small()
                                    .primary()
                                    .disabled(ctrl.coach.probe_running)
                                    .clicked()
                                {
                                    ctrl.coach.probe_requested =
                                        Some(state.modals.coach.to_config(&ctrl.config.coach));
                                }
                            });
                            if let Some(status) = ctrl.coach.probe_status.clone() {
                                ui.text(status).selectable().text_sm().text_color(t.accent);
                            }

                            // Recommended LoGos-7B catalog & non-commercial notice.
                            ui.container(
                                Style::column()
                                    .w_fill()
                                    .p(6)
                                    .gap(3)
                                    .bg(t.muted)
                                    .border(1, t.border)
                                    .rounded(t.radius),
                            )
                            .children(|ui| {
                                ui.row().w_fill().items_center().gap(6).children(|ui| {
                                    ui.text(tr_ui(lang, "coach:catalog_title")).selectable()
                                        .text_sm()
                                        .font_semibold();
                                    ui.spacer();
                                    badge_pill(ui, "CC BY-NC 4.0", t.warning, t.foreground);
                                });
                                ui.text(tr_ui(lang, "coach:license_notice")).selectable()
                                    .text_sm()
                                    .text_color(t.warning);
                                for entry in COACH_MODEL_CATALOG {
                                    ui.key(entry.id, |ui| {
                                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                                            ui.text(entry.label).selectable().text_sm().truncate();
                                            ui.spacer();
                                            ui.text(format!("~{} MB", entry.size_mb)).selectable()
                                                .text_sm()
                                                .mono()
                                                .muted();
                                            if ui
                                                .button("")
                                                .icon(IconName::Copy)
                                                .small()
                                                .ghost()
                                                .tooltip(entry.url)
                                                .clicked()
                                            {
                                                ui.copy_text(entry.url);
                                            }
                                        });
                                    });
                                }
                            });
                        }
                    }

                    ui.separator();

                    // Shared generation parameters (consistent slider + fixed-width mono readout).
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text(tr_ui(lang, "coach:temperature")).selectable()
                            .text_sm()
                            .w(96.0);
                        let mut temp = state.modals.coach.temperature as f32;
                        ui.slider(&mut temp, 0.0..=1.2).w_fill();
                        state.modals.coach.temperature = temp.clamp(0.0, 1.2) as f64;
                        ui.text(format!("{:.2}", state.modals.coach.temperature)).selectable()
                            .text_sm()
                            .mono()
                            .w(48.0);
                    });
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text(tr_ui(lang, "coach:max_tokens")).selectable()
                            .text_sm()
                            .w(96.0);
                        let mut tokens = state.modals.coach.max_tokens as f32;
                        ui.slider(&mut tokens, 128.0..=2048.0).w_fill();
                        state.modals.coach.max_tokens = tokens.round().clamp(128.0, 2048.0) as u32;
                        ui.text(format!("{}", state.modals.coach.max_tokens)).selectable()
                            .text_sm()
                            .mono()
                            .w(48.0);
                    });
                    let lang_opts = [
                        ("zh-CN".to_string(), "简体中文".to_string()),
                        ("zh-TW".to_string(), "繁體中文".to_string()),
                        ("en".to_string(), "English".to_string()),
                        ("ja".to_string(), "日本語".to_string()),
                    ];
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text(tr_ui(lang, "coach:prompt_lang")).selectable()
                            .text_sm()
                            .w(96.0);
                        ui.select(&mut state.modals.coach.prompt_lang, &lang_opts)
                            .w_fill();
                    });
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text(tr_ui(lang, "coach:prompt_profile")).selectable()
                            .text_sm()
                            .w(96.0);
                        let mut prof = state.modals.coach.prompt_profile;
                        if ui.segmented(&mut prof).small().w_fill().children(|g| {
                            g.item(0, tr_ui(lang, "coach:profile_auto"));
                            g.item(1, tr_ui(lang, "coach:profile_general"));
                            g.item(2, tr_ui(lang, "coach:profile_logos"));
                        }) {
                            state.modals.coach.prompt_profile = prof;
                        }
                    });
                    let eff_profile =
                        resolve_prompt_profile(&state.modals.coach.to_config(&ctrl.config.coach));
                    if eff_profile == CoachPromptProfile::GeneralLlm {
                        ui.text(tr_ui(lang, "coach:profile_general_hint")).selectable()
                            .text_sm()
                            .muted();
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            ui.text(tr_ui(lang, "coach:audience_level")).selectable()
                                .text_sm()
                                .w(96.0);
                            let mut aud = state.modals.coach.audience_level;
                            if ui.segmented(&mut aud).small().w_fill().children(|g| {
                                g.item(0, tr_ui(lang, "coach:audience_beginner"));
                                g.item(1, tr_ui(lang, "coach:audience_intermediate"));
                                g.item(2, tr_ui(lang, "coach:audience_advanced"));
                            }) {
                                state.modals.coach.audience_level = aud;
                            }
                        });
                    }

                    ui.separator();

                    // Diagnostics (GPU / KataGo / llama-server).
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text(tr_ui(lang, "diag:title")).selectable()
                            .text_sm()
                            .font_semibold();
                        ui.spacer();
                        let label = if ctrl.coach.compat_running {
                            tr_ui(lang, "diag:running")
                        } else {
                            tr_ui(lang, "diag:run")
                        };
                        if ui
                            .button(label)
                            .icon(IconName::Cpu)
                            .small()
                            .disabled(ctrl.coach.compat_running)
                            .clicked()
                        {
                            ctrl.coach.compat_requested = true;
                        }
                    });
                    if !ctrl.coach.compat_lines.is_empty() {
                        ui.container(
                            Style::column()
                                .w_fill()
                                .p(8)
                                .gap(2)
                                .bg(t.muted)
                                .border(1, t.border)
                                .rounded(t.radius_sm),
                        )
                        .children(|ui| {
                            for (i, line) in ctrl.coach.compat_lines.iter().enumerate() {
                                ui.key(format!("diag-{i}"), |ui| {
                                    ui.text(line.clone()).selectable().text_sm().mono();
                                });
                            }
                        });
                    }

                    // Manual release check.
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text(tr_ui(lang, "update:title")).selectable()
                            .text_sm()
                            .font_semibold();
                        ui.spacer();
                        let label = if ctrl.coach.update_running {
                            tr_ui(lang, "update:checking")
                        } else {
                            tr_ui(lang, "update:check")
                        };
                        if ui
                            .button(label)
                            .icon(IconName::Refresh)
                            .small()
                            .disabled(ctrl.coach.update_running)
                            .clicked()
                        {
                            ctrl.coach.update_requested = true;
                        }
                    });
                    if let Some(status) = ctrl.coach.update_status.clone() {
                        ui.text(status).selectable().text_sm().muted();
                    }
                });

                // Pinned footer outside scroll.
                ui.separator();
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "close")).clicked() {
                        sync_from_config(ctrl, state);
                        ui.close_dialog(DLG_COACH_SETTINGS);
                    }
                    if submit_save || ui.button(tr_ui(lang, "save")).primary().clicked() {
                        let next = state.modals.coach.to_config(&ctrl.config.coach);
                        let open_panel = next.backend != CoachBackend::Disabled;
                        ctrl.dispatch(UserAction::UpdateCoachConfig(next));
                        ui.close_dialog(DLG_COACH_SETTINGS);
                        if open_panel {
                            state.set_info_tab_index(2);
                            state.modals.request(ModalId::CoachPanel);
                        }
                    }
                });
            });
        });
    if ui.dialog_dismissed(DLG_COACH_SETTINGS) {
        state.modals.coach.api_key.clear();
    }
}

/// Dedicated spacious right slide-out AI Go Coach workspace (`DLG_COACH_PANEL`).
pub fn coach_panel_sheet(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    let t = ui.theme();
    ui.sheet(DLG_COACH_PANEL)
        .side(cpui::Side::Right)
        .size(560.0)
        .title(tr_ui(lang, "coach:panel_title"))
        .children(|ui| {
            ui.column().w_fill().h_fill().gap(10).children(|ui| {
                // Header status bar: active backend/model + profile badge + settings button.
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    let (backend_label, backend_color) = match ctrl.config.coach.backend {
                        CoachBackend::OpenAiCompat => {
                            let model = ctrl.config.coach.api_model.trim();
                            let label = if model.is_empty() {
                                "OpenAI".to_string()
                            } else {
                                format!("OpenAI · {model}")
                            };
                            (label, t.success)
                        }
                        CoachBackend::LocalLlama => ("Local · llama-server".to_string(), t.accent),
                        CoachBackend::Disabled => (
                            tr_ui(lang, "coach:backend_badge_disabled"),
                            t.muted_foreground,
                        ),
                    };
                    badge_pill(ui, &backend_label, backend_color, t.foreground);
                    if ctrl.config.coach.backend != CoachBackend::Disabled {
                        let prof_label = match resolve_prompt_profile(&ctrl.config.coach) {
                            CoachPromptProfile::GeneralLlm => "GeneralLlm",
                            _ => "LoGos",
                        };
                        badge_pill(ui, prof_label, t.accent, t.foreground);
                    }
                    ui.spacer();
                    if ui
                        .button(tr_ui(lang, "settings"))
                        .icon(IconName::Settings)
                        .small()
                        .clicked()
                    {
                        ui.close_dialog(DLG_COACH_PANEL);
                        state.modals.request(ModalId::CoachSettings);
                    }
                });

                // Action strip.
                ui.flow().gap(6).children(|ui| {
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
                    if ctrl.dojo.active_problem.is_some()
                        && ui
                            .button(tr_ui(lang, "coach:explain_dojo"))
                            .icon(IconName::Sparkle)
                            .small()
                            .clicked()
                    {
                        ctrl.dispatch(UserAction::ExplainDojoProblem);
                    }
                    if (ctrl.joseki.explore_mode
                        || ctrl.joseki.drill.is_some()
                        || !ctrl.joseki.matches.is_empty())
                        && ui
                            .button(tr_ui(lang, "coach:explain_joseki"))
                            .icon(IconName::Bookmark)
                            .small()
                            .clicked()
                    {
                        ctrl.dispatch(UserAction::ExplainJosekiContext);
                    }
                    if ctrl.game.is_in_draft()
                        && ui
                            .button(tr_ui(lang, "coach:explain_draft"))
                            .icon(IconName::Flask)
                            .small()
                            .clicked()
                    {
                        ctrl.dispatch(UserAction::ExplainDraftComparison);
                    }
                    if ui
                        .button(tr_ui(lang, "coach:explain_summary"))
                        .icon(IconName::FileText)
                        .small()
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::ExplainGameSummary);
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
                    if !ctrl.coach.display_text.is_empty()
                        && ui
                            .button(tr_ui(lang, "coach:copy_text"))
                            .icon(IconName::Copy)
                            .small()
                            .clicked()
                    {
                        ui.copy_text(&ctrl.coach.display_text);
                        ctrl.set_status_pub(tr_ui(lang, "coach:copied"));
                    }
                    if ui
                        .button(tr_ui(lang, "dojo:extract_mistake"))
                        .icon(IconName::PlusCircle)
                        .small()
                        .clicked()
                    {
                        ui.close_dialog(DLG_COACH_PANEL);
                        ctrl.dispatch(UserAction::ExtractCurrentMistakeToDojo);
                        state.modals.request(ModalId::Dojo);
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
                        ui.text(ctrl.coach.title.clone()).selectable().font_semibold();
                        if let Some(grade) = ctrl.coach.verdict {
                            let color = match grade {
                                kata_ai::VerdictGrade::Great | kata_ai::VerdictGrade::Good => {
                                    t.success
                                }
                                kata_ai::VerdictGrade::Ok => t.muted_foreground,
                                kata_ai::VerdictGrade::Inaccuracy => t.warning,
                                kata_ai::VerdictGrade::Mistake | kata_ai::VerdictGrade::Blunder => {
                                    t.danger
                                }
                            };
                            badge_pill(ui, grade.label(lang), color, t.foreground);
                        }
                    });
                }
                if !ctrl.coach.verdict_text.is_empty() {
                    ui.text(ctrl.coach.verdict_text.clone()).selectable().text_sm();
                }
                if let Some(err) = ctrl.coach.last_error.clone() {
                    ui.container(
                        Style::column()
                            .w_fill()
                            .p(10)
                            .gap(2)
                            .bg(t.danger.alpha(0.10))
                            .border(1, t.danger.alpha(0.45))
                            .rounded(t.radius_sm),
                    )
                    .children(|ui| {
                        ui.text(err).selectable().text_sm().text_color(t.danger);
                    });
                }

                ui.separator();

                // Spacious scrollable commentary & geometric facts area.
                ui.scroll().w_fill().h_fill().gap(8).children(|ui| {
                    if !ctrl.coach.display_text.is_empty() {
                        ui.container(
                            Style::column()
                                .w_fill()
                                .p(12)
                                .gap(6)
                                .bg(t.surface)
                                .border(1, t.border)
                                .rounded(t.radius),
                        )
                        .children(|ui| {
                            ui.text(ctrl.coach.display_text.clone()).selectable().text_sm();
                        });
                    }
                    if let Some(facts) = ctrl.coach.facts.clone() {
                        ui.container(
                            Style::column()
                                .w_fill()
                                .p(10)
                                .gap(4)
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
                    if ctrl.coach.display_text.is_empty() && ctrl.coach.title.is_empty() {
                        ui.container(
                            Style::column()
                                .w_fill()
                                .p(16)
                                .gap(6)
                                .bg(t.muted)
                                .border(1, t.border)
                                .rounded(t.radius),
                        )
                        .children(|ui| {
                            ui.text(tr_ui(lang, "coach:panel_empty_hint")).selectable()
                                .text_sm()
                                .muted();
                        });
                    }
                });
            });
        });
}
