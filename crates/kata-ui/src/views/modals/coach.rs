//! Coach & Diagnostics settings dialog (`DLG_COACH_SETTINGS`).
//!
//! Security & compliance invariants:
//! - `api_key_env` stores ONLY the environment-variable NAME (never a raw key).
//! - Non-loopback OpenAI-compatible URLs require HTTPS (enforced in `kata-engine`).
//! - Surfaces the `CC BY-NC 4.0（仅限非商业开源学习研究）` license notice for
//!   `LoGos-7B` (`dwdcth/LoGos-7B-Dynamic-GGUF`).
//! - Footer buttons (`关闭` / `保存`) are pinned OUTSIDE `ui.scroll().max_h(...)`.

use cpui::{IconName, Style, Ui};
use kata_core::{CoachApiMode, CoachBackend, CoachConfig};
use kata_engine::COACH_MODEL_CATALOG;

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::badge_pill;
use crate::i18n::tr_ui;

use super::DLG_COACH_SETTINGS;

/// File-dialog keys for the coach modal (polled unconditionally in `app.rs`).
pub const FD_LLAMA_SERVER: &str = "coach-llama-server";
pub const FD_COACH_MODEL: &str = "coach-model-gguf";

#[derive(Debug, Clone)]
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
    pub api_key_env: String,
    /// 0 = `/v1/chat/completions`, 1 = `/v1/completions` (exact LoGos prefill).
    pub api_endpoint_mode: usize,
    pub api_assistant_prefill: bool,
    pub allow_lan_http: bool,
    pub lazy_load: bool,
    pub prompt_lang: String,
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
        Self {
            backend,
            llama_server_path: cfg.llama_server_path.clone(),
            model_path: cfg.model_path.clone(),
            port: cfg.port.max(1024),
            temperature: cfg.temperature.clamp(0.0, 1.2),
            max_tokens: cfg.max_tokens.clamp(64, 4096),
            api_base_url: cfg.api_base_url.clone(),
            api_model: cfg.api_model.clone(),
            api_key_env: cfg.api_key_env.clone(),
            api_endpoint_mode,
            api_assistant_prefill: cfg.api_assistant_prefill,
            allow_lan_http: cfg.allow_lan_http,
            lazy_load: cfg.lazy_load,
            prompt_lang: if cfg.prompt_lang.trim().is_empty() {
                "zh-CN".into()
            } else {
                cfg.prompt_lang.clone()
            },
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
        cfg.api_key_env = self.api_key_env.trim().to_string();
        cfg.api_endpoint_mode = match self.api_endpoint_mode {
            1 => CoachApiMode::Completions,
            _ => CoachApiMode::ChatCompletions,
        };
        cfg.api_assistant_prefill = self.api_assistant_prefill;
        cfg.allow_lan_http = self.allow_lan_http;
        cfg.lazy_load = self.lazy_load;
        cfg.prompt_lang = self.prompt_lang.trim().to_string();
        cfg
    }
}

pub fn sync_from_config(ctrl: &AppController, state: &mut AppUiState) {
    state.modals.coach = CoachDraft::from_config(&ctrl.config.coach);
}

pub fn coach_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    let t = ui.theme();
    ui.dialog(DLG_COACH_SETTINGS)
        .title(tr_ui(lang, "coach:settings_title"))
        .children(|ui| {
            ui.column().w_fill().gap(8).children(|ui| {
                // Scrollable body — footer stays pinned outside this scroll.
                ui.scroll().w_fill().max_h(560.0).gap(6).children(|ui| {
                    // Backend selector: OpenAI-compatible recommended first, LocalLlama fallback.
                    let mut backend = state.modals.coach.backend;
                    let changed = ui.segmented(&mut backend).w_fill().children(|g| {
                        g.item(0, tr_ui(lang, "coach:backend_disabled"));
                        g.item(1, tr_ui(lang, "coach:backend_openai"));
                        g.item(2, tr_ui(lang, "coach:backend_local"));
                    });
                    if changed {
                        state.modals.coach.backend = backend;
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
                                ui.text(tr_ui(lang, "coach:disabled_hint")).text_sm().muted();
                            });
                        }
                        1 => {
                            // Standard OpenAI-compatible endpoint (decoupled deployment).
                            ui.row().w_fill().gap(6).items_center().children(|ui| {
                                ui.text(tr_ui(lang, "coach:api_base_url"))
                                    .text_sm()
                                    .w(96.0);
                                ui.text_input(&mut state.modals.coach.api_base_url)
                                    .w_fill()
                                    .mono()
                                    .placeholder("http://127.0.0.1:8080/v1");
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
                                    ui.text("提示：continue_final_message 为 vLLM/SGLang 扩展，官方 api.openai.com 会返回 400")
                                        .text_sm()
                                        .text_color(t.warning);
                                }
                            }
                            ui.switch(
                                &mut state.modals.coach.allow_lan_http,
                                tr_ui(lang, "coach:allow_lan_http"),
                            );
                            ui.row().w_fill().gap(6).items_center().children(|ui| {
                                ui.text(tr_ui(lang, "coach:api_model"))
                                    .text_sm()
                                    .w(96.0);
                                ui.text_input(&mut state.modals.coach.api_model)
                                    .w_fill()
                                    .mono()
                                    .placeholder("LoGos-7B");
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
                            let env_name = state.modals.coach.api_key_env.trim().to_string();
                            let env_set =
                                !env_name.is_empty() && std::env::var_os(&env_name).is_some();
                            ui.row().w_fill().gap(6).items_center().children(|ui| {
                                ui.text(tr_ui(lang, "coach:api_key_env"))
                                    .text_sm()
                                    .w(96.0);
                                ui.text_input(&mut state.modals.coach.api_key_env)
                                    .w_fill()
                                    .mono()
                                    .placeholder("KATA_COACH_API_KEY");
                                let (badge_label, badge_color) = if env_name.is_empty() {
                                    (tr_ui(lang, "coach:auth_optional"), t.muted_foreground)
                                } else if env_set {
                                    (tr_ui(lang, "coach:env_ok"), t.success)
                                } else {
                                    (tr_ui(lang, "coach:env_missing"), t.warning)
                                };
                                badge_pill(ui, &badge_label, badge_color, t.foreground);
                            });
                            ui.text(tr_ui(lang, "coach:api_key_hint")).text_sm().muted();
                            if let Some(status) = ctrl.coach.probe_status.clone() {
                                ui.text(status).text_sm().text_color(t.accent);
                            }
                        }
                        _ => {
                            // Local managed llama-server fallback (one-click launch).
                            ui.row().w_fill().gap(6).items_center().children(|ui| {
                                ui.text(tr_ui(lang, "coach:llama_server"))
                                    .text_sm()
                                    .w(96.0);
                                ui.text_input(&mut state.modals.coach.llama_server_path)
                                    .w_fill()
                                    .mono()
                                    .placeholder("llama-server");
                                if ui.button(tr_ui(lang, "browse")).small().clicked() {
                                    state.file.llama_server_request = true;
                                }
                            });
                            ui.row().w_fill().gap(6).items_center().children(|ui| {
                                ui.text(tr_ui(lang, "coach:model_path"))
                                    .text_sm()
                                    .w(96.0);
                                ui.text_input(&mut state.modals.coach.model_path)
                                    .w_fill()
                                    .mono()
                                    .placeholder("LoGos-7B-Dyn-4.8bpw.gguf");
                                if ui.button(tr_ui(lang, "browse")).small().clicked() {
                                    state.file.coach_model_request = true;
                                }
                            });
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                ui.text(tr_ui(lang, "coach:port")).text_sm().w(96.0);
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
                                ui.text(status).text_sm().text_color(t.accent);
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
                                    ui.text(tr_ui(lang, "coach:catalog_title"))
                                        .text_sm()
                                        .font_semibold();
                                    ui.spacer();
                                    badge_pill(ui, "CC BY-NC 4.0", t.warning, t.foreground);
                                });
                                ui.text(tr_ui(lang, "coach:license_notice"))
                                    .text_sm()
                                    .text_color(t.warning);
                                for entry in COACH_MODEL_CATALOG {
                                    ui.key(entry.id, |ui| {
                                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                                            ui.text(entry.label).text_sm().truncate();
                                            ui.spacer();
                                            ui.text(format!("~{} MB", entry.size_mb))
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
                        ui.text(tr_ui(lang, "coach:temperature"))
                            .text_sm()
                            .w(96.0);
                        let mut temp = state.modals.coach.temperature as f32;
                        ui.slider(&mut temp, 0.0..=1.2).w_fill();
                        state.modals.coach.temperature = temp.clamp(0.0, 1.2) as f64;
                        ui.text(format!("{:.2}", state.modals.coach.temperature))
                            .text_sm()
                            .mono()
                            .w(48.0);
                    });
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text(tr_ui(lang, "coach:max_tokens"))
                            .text_sm()
                            .w(96.0);
                        let mut tokens = state.modals.coach.max_tokens as f32;
                        ui.slider(&mut tokens, 128.0..=2048.0).w_fill();
                        state.modals.coach.max_tokens = tokens.round().clamp(128.0, 2048.0) as u32;
                        ui.text(format!("{}", state.modals.coach.max_tokens))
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
                        ui.text(tr_ui(lang, "coach:prompt_lang"))
                            .text_sm()
                            .w(96.0);
                        ui.select(&mut state.modals.coach.prompt_lang, &lang_opts)
                            .w_fill();
                    });

                    ui.separator();

                    // Diagnostics (GPU / KataGo / llama-server).
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text(tr_ui(lang, "diag:title"))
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
                                    ui.text(line.clone()).text_sm().mono();
                                });
                            }
                        });
                    }

                    // Manual release check.
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text(tr_ui(lang, "update:title"))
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
                        ui.text(status).text_sm().muted();
                    }
                });

                // Pinned footer outside scroll.
                ui.separator();
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "close")).clicked() {
                        sync_from_config(ctrl, state);
                        ui.close_dialog(DLG_COACH_SETTINGS);
                    }
                    if ui.button(tr_ui(lang, "save")).primary().clicked() {
                        let next = state.modals.coach.to_config(&ctrl.config.coach);
                        ctrl.dispatch(UserAction::UpdateCoachConfig(next));
                        ui.close_dialog(DLG_COACH_SETTINGS);
                    }
                });
            });
        });
}
