//! The three settings dialogs: Engine (local / remote / custom with path
//! browsing + status badges + auto-detection), AI (rendered dynamically from
//! `AiRegistry::list_metadata()` ParamSpecs with a live rank estimate) and
//! Teacher (evaluation thresholds, undo prompts, per-tier dot/feedback
//! checkboxes).
//!
//! Layout contract (P0-4): outer columns `.w_fill()` (dialog panel = 512px),
//! rows with fill-width inputs `.w_fill().items_center()`, footers
//! `.w_fill().gap(8).justify_end()`.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use cpui::Ui;
use kata_ai::{ParamKind, ParamSpec};
use kata_core::{Lang, TopMoveDisplay};
use kata_engine::download::{
    DEFAULT_MODEL_ID, DownloadPhase, DownloadProgress, MODEL_CATALOG, model_asset_by_id,
};

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::i18n::tr;

use super::{DLG_AI, DLG_ENGINE, DLG_TEACHER, ModalId};

// File-dialog keys for the engine path browsers.
pub const FD_KATAGO: &str = "eng-katago";
pub const FD_MODEL: &str = "eng-model";
pub const FD_HUMAN_MODEL: &str = "eng-human";
pub const FD_CONFIG: &str = "eng-config";

/// Engine settings draft (with one-shot autofill guards).
#[derive(Debug, Clone, Default)]
pub struct EngineDraft {
    pub backend: usize,
    pub katago: String,
    pub model: String,
    pub human_model: String,
    pub config_path: String,
    pub remote_url: String,
    pub altcommand: String,
    pub visits: u32,
    pub fast_visits: u32,
    pub max_time: f64,
    pub wide_root_noise: f64,
    /// Set once a default was autofilled so re-opening never clobbers edits.
    pub katago_autofilled: bool,
    pub model_autofilled: bool,
    pub human_autofilled: bool,
    pub config_autofilled: bool,
}

/// AI settings draft: selected strategy + param values keyed `"{strategy}/{param}"`.
#[derive(Debug, Clone, Default)]
pub struct AiDraft {
    pub selected: String,
    pub values: BTreeMap<String, serde_json::Value>,
}

/// Teacher settings draft.
#[derive(Debug, Clone)]
pub struct TeacherDraft {
    pub thresholds: Vec<f64>,
    pub undo_prompts: Vec<f64>,
    pub save_feedback: Vec<bool>,
    pub show_dots: Vec<bool>,
    pub eval_show_last: usize,
    pub eval_show_ai: bool,
    pub save_analysis: bool,
    pub save_marks: bool,
    pub top_moves_show: usize,
    pub top_moves_show_secondary: usize,
}

impl Default for TeacherDraft {
    fn default() -> Self {
        let trainer = kata_core::TrainerConfig::default();
        Self::from_trainer(&trainer)
    }
}

impl TeacherDraft {
    fn from_trainer(trainer: &kata_core::TrainerConfig) -> Self {
        Self {
            thresholds: trainer.eval_thresholds.clone(),
            undo_prompts: trainer.num_undo_prompts.clone(),
            save_feedback: trainer.save_feedback.clone(),
            show_dots: trainer.show_dots.clone(),
            eval_show_last: trainer.eval_on_show_last,
            eval_show_ai: trainer.eval_show_ai,
            save_analysis: trainer.save_analysis,
            save_marks: trainer.save_marks,
            top_moves_show: 1,
            top_moves_show_secondary: 4,
        }
    }
}

/// One-click KataGo downloader UI state (kept outside `EngineDraft` so
/// cancelling form edits never discards an active background download).
#[derive(Debug)]
pub struct DownloadUiState {
    pub running: bool,
    pub selected_model_id: String,
    pub include_human_model: bool,
    pub start_requested: bool,
    pub cancel_requested: bool,
    pub cancel_flag: Option<Arc<AtomicBool>>,
    pub progress: Option<DownloadProgress>,
    pub last_error: Option<String>,
    pub last_summary: Option<String>,
}

impl Default for DownloadUiState {
    fn default() -> Self {
        Self {
            running: false,
            selected_model_id: DEFAULT_MODEL_ID.to_string(),
            include_human_model: false,
            start_requested: false,
            cancel_requested: false,
            cancel_flag: None,
            progress: None,
            last_error: None,
            last_summary: None,
        }
    }
}

#[derive(Default)]
pub struct SettingsDrafts {
    pub engine: EngineDraft,
    pub ai: AiDraft,
    pub teacher: TeacherDraft,
    pub download: DownloadUiState,
}

/// Auto-detect a local KataGo binary via env vars (`KATAGO_PATH`, `KATAGO_BIN`,
/// `KATAGO`), bundle directories, `PATH`, Homebrew / MacPorts, and `~/.katrain`.
fn detect_katago() -> Option<String> {
    kata_engine::local::find_katago("")
        .ok()
        .map(|p| p.display().to_string())
}

/// Pick the first sorted filename matching `suffixes` without containing any
/// case-insensitive substring from `exclude_substrings`.
fn pick_matching_filename(
    names: &mut [String],
    suffixes: &[&str],
    exclude_substrings: &[&str],
) -> Option<String> {
    names.sort();
    for name in names.iter() {
        let lower = name.to_ascii_lowercase();
        if exclude_substrings
            .iter()
            .any(|ex| lower.contains(&ex.to_ascii_lowercase()))
        {
            continue;
        }
        if suffixes.iter().any(|s| lower.ends_with(&s.to_ascii_lowercase())) {
            return Some(name.clone());
        }
    }
    None
}

/// Scan env overrides, `~/.katrain`, Homebrew share dirs, and bundle resources
/// for a model / config file matching `suffixes`.
fn detect_katrain_file(
    env_vars: &[&str],
    suffixes: &[&str],
    exclude_substrings: &[&str],
) -> Option<String> {
    if let Some(p) = kata_engine::local::env_file_override(env_vars) {
        return Some(p.display().to_string());
    }
    let mut roots: Vec<std::path::PathBuf> = vec![kata_engine::local::katrain_data_dir()];
    if cfg!(target_os = "macos") {
        roots.push(std::path::PathBuf::from("/opt/homebrew/share/katago"));
        roots.push(std::path::PathBuf::from("/usr/local/share/katago"));
    } else if cfg!(unix) {
        roots.push(std::path::PathBuf::from("/usr/local/share/katago"));
        roots.push(std::path::PathBuf::from("/usr/share/katago"));
    }
    roots.extend(kata_engine::local::resource_search_dirs());

    for root in roots {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|e| e.file_name().to_str().map(str::to_string))
            .collect();
        if let Some(name) = pick_matching_filename(&mut names, suffixes, exclude_substrings) {
            return Some(root.join(name).display().to_string());
        }
    }
    None
}

impl SettingsDrafts {
    pub fn sync_engine(&mut self, ctrl: &AppController) {
        let engine = &ctrl.config.engine;
        let draft = &mut self.engine;
        draft.backend = match engine.resolve_backend() {
            kata_core::EngineBackend::Local => 0,
            kata_core::EngineBackend::Remote => 1,
            kata_core::EngineBackend::Custom => 2,
        };
        // One-shot auto-detection: only fill fields that are still empty, and
        // only mark `*_autofilled` when something non-empty was found, so a
        // cancelled draft never resets a working config (P1-11).
        if draft.katago.is_empty() && !draft.katago_autofilled {
            let found = if engine.katago.is_empty() {
                detect_katago()
            } else {
                Some(engine.katago.clone())
            };
            if let Some(found) = found.filter(|f| !f.trim().is_empty()) {
                draft.katago = found;
                draft.katago_autofilled = true;
            }
        }
        if draft.model.is_empty()
            && !draft.model_autofilled
            && engine.model.is_empty()
            && let Some(found) =
                detect_katrain_file(&["KATAGO_MODEL"], &["bin.gz", "txt.gz"], &["human"])
        {
            draft.model = found;
            draft.model_autofilled = true;
        }
        if draft.model.is_empty() && !draft.model_autofilled {
            draft.model = engine.model.clone();
            draft.model_autofilled = !engine.model.is_empty();
        }
        if draft.human_model.is_empty()
            && !draft.human_autofilled
            && engine.humanlike_model.is_empty()
            && let Some(found) = detect_katrain_file(
                &["KATAGO_HUMAN_MODEL"],
                &["humanv0.bin.gz", "humanlike.bin.gz", "human_SL.bin"],
                &[],
            )
        {
            draft.human_model = found;
            draft.human_autofilled = true;
        }
        if draft.human_model.is_empty() && !draft.human_autofilled {
            draft.human_model = engine.humanlike_model.clone();
            draft.human_autofilled = !engine.humanlike_model.is_empty();
        }
        if draft.config_path.is_empty()
            && !draft.config_autofilled
            && engine.config.is_empty()
            && let Some(found) = detect_katrain_file(
                &["KATAGO_CONFIG"],
                &["analysis.cfg", "analysis_config.cfg"],
                &[],
            )
        {
            draft.config_path = found;
            draft.config_autofilled = true;
        }
        if draft.config_path.is_empty() && !draft.config_autofilled {
            draft.config_path = engine.config.clone();
            draft.config_autofilled = !engine.config.is_empty();
        }
        draft.remote_url = engine.remote_url.clone();
        draft.altcommand = engine.altcommand.clone();
        draft.visits = engine.max_visits;
        draft.fast_visits = engine.fast_visits;
        draft.max_time = engine.max_time;
        draft.wide_root_noise = engine.wide_root_noise;
    }

    pub fn sync_ai(&mut self, ctrl: &AppController) {
        let metadata = ctrl.ai_registry.list_metadata();
        if self.ai.selected.is_empty() || !metadata.iter().any(|m| m.key == self.ai.selected) {
            self.ai.selected = metadata
                .first()
                .map(|m| m.key.to_string())
                .unwrap_or_default();
        }
        for meta in &metadata {
            for param in &meta.params {
                let key = format!("{}/{}", meta.key, param.key);
                // Load the user's saved override first (P0-4), else default.
                let saved = ctrl
                    .config
                    .ai
                    .strategies
                    .get(meta.key)
                    .and_then(|v| v.get(param.key))
                    .cloned();
                self.ai
                    .values
                    .entry(key)
                    .or_insert_with(|| saved.unwrap_or_else(|| param.default.clone()));
            }
        }
    }

    pub fn sync_teacher(&mut self, ctrl: &AppController) {
        self.teacher = TeacherDraft::from_trainer(&ctrl.config.trainer);
        // Keep the top-move display selections in sync with config.
        self.teacher.top_moves_show = top_move_index(ctrl.config.trainer.top_moves_show);
        self.teacher.top_moves_show_secondary =
            top_move_index(ctrl.config.trainer.top_moves_show_secondary);
    }
}

fn top_move_index(display: TopMoveDisplay) -> usize {
    match display {
        TopMoveDisplay::Score => 0,
        TopMoveDisplay::DeltaScore => 1,
        TopMoveDisplay::Winrate => 2,
        TopMoveDisplay::DeltaWinrate => 3,
        TopMoveDisplay::Visits => 4,
        TopMoveDisplay::Nothing => 5,
    }
}

fn index_top_move(index: usize) -> TopMoveDisplay {
    match index {
        0 => TopMoveDisplay::Score,
        2 => TopMoveDisplay::Winrate,
        3 => TopMoveDisplay::DeltaWinrate,
        4 => TopMoveDisplay::Visits,
        5 => TopMoveDisplay::Nothing,
        _ => TopMoveDisplay::DeltaScore,
    }
}

/// Render the three settings dialogs.
pub fn declare(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    if state.modals.consume_open(ModalId::Engine) {
        state.modals.settings.sync_engine(ctrl);
        ui.open_dialog(DLG_ENGINE);
    }
    if state.modals.consume_open(ModalId::Ai) {
        state.modals.settings.sync_ai(ctrl);
        ui.open_dialog(DLG_AI);
    }
    if state.modals.consume_open(ModalId::Teacher) {
        state.modals.settings.sync_teacher(ctrl);
        ui.open_dialog(DLG_TEACHER);
    }
    engine_dialog(ui, ctrl, state);
    ai_dialog(ui, ctrl, state);
    teacher_dialog(ui, ctrl, state);
}

fn katago_path_status(path: &str, lang: Lang) -> (String, bool) {
    match kata_engine::local::find_katago(path) {
        Ok(_) if path.trim().is_empty() => (tr(lang, "自动识别", "Auto"), true),
        Ok(_) => (tr(lang, "已识别", "Found"), true),
        Err(_) => (tr(lang, "未找到", "Missing"), false),
    }
}

fn file_path_status(path: &str, env_vars: &[&str], lang: Lang) -> (String, bool) {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        if kata_engine::local::env_file_override(env_vars).is_some() {
            return (tr(lang, "自动识别", "Auto"), true);
        }
        return (tr(lang, "未设置", "Unset"), false);
    }
    let resolved = kata_engine::local::resolve_resource(trimmed);
    if std::path::Path::new(&resolved).is_file() {
        (tr(lang, "已识别", "Found"), true)
    } else {
        (tr(lang, "未找到", "Missing"), false)
    }
}

fn path_row(
    ui: &mut Ui<'_>,
    label: &str,
    value: &mut String,
    fd_key: &str,
    placeholder: &str,
    status: &(String, bool),
    lang: Lang,
) {
    let t = ui.theme();
    let label_w = if matches!(lang, Lang::ZhCn) { 88.0 } else { 104.0 };
    let (status_label, ok) = status;
    ui.row().gap(8).w_fill().items_center().children(|ui| {
        ui.text(label).text_sm().w(label_w);
        let mut buffer = value.clone();
        ui.text_input(&mut buffer)
            .w_fill()
            .mono()
            .placeholder(placeholder);
        if ui.button(tr(lang, "浏览…", "Browse…")).small().clicked() {
            ui.show_file_dialog(
                fd_key,
                cpui::FileDialog::open_file().title(tr(lang, "选择文件", "Select file")),
            );
        }
        let (dot, fg) = if *ok {
            (t.success, t.foreground)
        } else {
            (t.danger, t.foreground)
        };
        crate::cpui_compat::badge_pill(ui, status_label, dot, fg);
        *value = buffer;
    });
}

fn format_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

fn format_download_status(p: &DownloadProgress) -> String {
    match p.phase {
        DownloadPhase::DetectingRegion => "正在检测网络区域以选择最佳下载源…".to_string(),
        DownloadPhase::Downloading => {
            let size = match p.total {
                Some(total) if total > 0 => {
                    let pct = (p.downloaded as f64 * 100.0 / total as f64).min(100.0);
                    format!("{} / {} ({pct:.0}%)", format_mb(p.downloaded), format_mb(total))
                }
                _ => format_mb(p.downloaded),
            };
            let region = match p.is_cn_ip {
                Some(true) => "国内",
                Some(false) => "海外",
                None => "",
            };
            let src = if p.mirror_label.is_empty() {
                String::new()
            } else if region.is_empty() {
                format!(" · {}", p.mirror_label)
            } else {
                format!(" · {region}/{}", p.mirror_label)
            };
            format!("[{}/{}] {} · {size}{src}", p.step_index, p.step_total, p.item)
        }
        DownloadPhase::Extracting => {
            format!("[{}/{}] {}…", p.step_index, p.step_total, p.item)
        }
        DownloadPhase::WritingConfig => {
            format!("[{}/{}] {}…", p.step_index, p.step_total, p.item)
        }
        DownloadPhase::Completed => "安装完成".to_string(),
    }
}

fn engine_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    let lw = if matches!(lang, Lang::ZhCn) { 88.0 } else { 104.0 };
    ui.dialog(DLG_ENGINE)
        .title(tr(lang, "引擎设置", "Engine settings"))
        .children(|ui| {
        let t = ui.theme();
        let draft = &mut state.modals.settings.engine;
        let dl = &mut state.modals.settings.download;
        // Cancelled drafts reload from config on re-open.
        let mut cancelled = false;
        let mut redetect = false;
        ui.column().gap(8).w_fill().children(|ui| {
            let mut backend = draft.backend;
            let changed = ui.segmented(&mut backend).children(|group| {
                group.item(0, tr(lang, "本地 KataGo", "Local KataGo"));
                group.item(1, tr(lang, "远程连接", "Remote WS"));
                group.item(2, tr(lang, "自定义命令", "Custom"));
            });
            if changed {
                draft.backend = backend;
            }
            match draft.backend {
                1 => {
                    let mut url = draft.remote_url.clone();
                    ui.row().gap(8).w_fill().items_center().children(|ui| {
                        ui.text(tr(lang, "地址", "URL")).text_sm().w(lw);
                        ui.text_input(&mut url)
                            .w_fill()
                            .mono()
                            .placeholder("ws://…");
                    });
                    draft.remote_url = url;
                }
                2 => {
                    let mut cmd = draft.altcommand.clone();
                    ui.row().gap(8).w_fill().items_center().children(|ui| {
                        ui.text(tr(lang, "命令", "Command")).text_sm().w(lw);
                        ui.text_input(&mut cmd).w_fill().mono();
                    });
                    draft.altcommand = cmd;
                }
                _ => {
                    let kg_status = katago_path_status(&draft.katago, lang);
                    path_row(
                        ui,
                        &tr(lang, "引擎程序", "KataGo"),
                        &mut draft.katago,
                        FD_KATAGO,
                        &tr(lang, "留空自动识别", "Auto-detect"),
                        &kg_status,
                        lang,
                    );
                    let model_status = file_path_status(&draft.model, &["KATAGO_MODEL"], lang);
                    path_row(
                        ui,
                        &tr(lang, "模型", "Model"),
                        &mut draft.model,
                        FD_MODEL,
                        &tr(lang, "权重 .bin.gz", "Weights .bin.gz"),
                        &model_status,
                        lang,
                    );
                    let human_status =
                        file_path_status(&draft.human_model, &["KATAGO_HUMAN_MODEL"], lang);
                    path_row(
                        ui,
                        &tr(lang, "人类模型", "Human model"),
                        &mut draft.human_model,
                        FD_HUMAN_MODEL,
                        &tr(lang, "可选 .bin.gz", "Optional .bin.gz"),
                        &human_status,
                        lang,
                    );
                    let cfg_status = file_path_status(&draft.config_path, &["KATAGO_CONFIG"], lang);
                    path_row(
                        ui,
                        &tr(lang, "配置文件", "Config"),
                        &mut draft.config_path,
                        FD_CONFIG,
                        &tr(lang, "配置文件 (.cfg)", "analysis.cfg"),
                        &cfg_status,
                        lang,
                    );
                    let selected_asset =
                        model_asset_by_id(&dl.selected_model_id).unwrap_or(&MODEL_CATALOG[0]);
                    let selected_model_exists = kata_engine::local::katrain_data_dir()
                        .join(selected_asset.filename)
                        .is_file();
                    let model_options: Vec<(String, String)> = MODEL_CATALOG
                        .iter()
                        .map(|m| (m.id.to_string(), m.label.to_string()))
                        .collect();
                    let need_install = !kg_status.1 || !model_status.1;
                    let cta_label = if need_install {
                        tr(lang, "一键下载并应用", "Download & apply")
                    } else if !selected_model_exists {
                        tr(lang, "下载所选模型", "Download model")
                    } else {
                        tr(lang, "检查/补全下载", "Verify / download")
                    };
                    // Subtle spacing between path fields and the download card.
                    ui.container(cpui::Style::row().w_fill().h(2.0))
                        .children(|_| {});
                    ui.container(
                        cpui::Style::column()
                            .w_fill()
                            .p(12)
                            .gap(8)
                            .bg(t.background)
                            .border(1, t.border)
                            .rounded(t.radius_lg),
                    )
                    .children(|ui| {
                        ui.row().gap(8).w_fill().items_center().children(|ui| {
                            ui.text(tr(lang, "模型与引擎下载", "Engine & model download"))
                                .text_sm()
                                .font_semibold();
                            ui.spacer();
                            ui.text(tr(lang, "国内自动加速 · ~/.katrain", "Auto mirror · ~/.katrain"))
                                .text_size(11.0)
                                .muted()
                                .tooltip(
                                    "自动检测国内 IP 并优先走 GitHub 镜像 (gh-proxy.com / ghproxy.net)；可通过 KATAGO_GITHUB_MIRROR 覆盖",
                                );
                        });
                        // Label width `lw - 12` + 12px card padding = `lw`, aligning
                        // the dropdown cleanly with the form inputs above and below.
                        ui.row().gap(8).w_fill().items_center().children(|ui| {
                            ui.text(tr(lang, "主模型", "Model")).text_sm().w(lw - 12.0);
                            let mut selected = dl.selected_model_id.clone();
                            ui.select(&mut selected, &model_options)
                                .w_fill()
                                .disabled(dl.running);
                            dl.selected_model_id = selected;
                        });
                        ui.row().gap(8).w_fill().items_center().children(|ui| {
                            ui.container(cpui::Style::row().w(lw - 12.0))
                                .children(|_| {});
                            let mut include_human = dl.include_human_model;
                            ui.checkbox(
                                &mut include_human,
                                tr(lang, "含人类模型 (b18)", "Include human model (b18)"),
                            )
                            .disabled(dl.running);
                            dl.include_human_model = include_human;
                            ui.spacer();
                            if dl.running {
                                if ui.button(tr(lang, "取消下载", "Cancel")).small().clicked() {
                                    dl.cancel_requested = true;
                                }
                            } else if need_install || !selected_model_exists {
                                if ui.button(&cta_label).primary().small().clicked() {
                                    dl.start_requested = true;
                                }
                            } else if ui.button(&cta_label).small().clicked() {
                                dl.start_requested = true;
                            }
                        });
                        if let Some(p) = &dl.progress {
                            ui.text(format_download_status(p))
                                .text_size(11.0)
                                .muted()
                                .truncate();
                            let frac = match p.phase {
                                DownloadPhase::Downloading => p
                                    .total
                                    .filter(|&tot| tot > 0)
                                    .map(|tot| p.downloaded as f64 / tot as f64),
                                DownloadPhase::Completed => Some(1.0),
                                _ => None,
                            };
                            ui.progress(frac);
                        } else if let Some(err) = &dl.last_error {
                            ui.text(err.clone())
                                .text_size(11.0)
                                .text_color(t.danger)
                                .truncate();
                        } else if let Some(summary) = &dl.last_summary {
                            ui.text(summary.clone())
                                .text_size(11.0)
                                .text_color(t.success)
                                .truncate();
                        }
                    });
                }
            }
            ui.separator();
            ui.row().gap(8).w_fill().items_center().children(|ui| {
                ui.text(tr(lang, "分析计算量", "Max visits")).text_sm().w(lw);
                let mut visits = draft.visits as i64;
                ui.number_input(&mut visits, 1..=1_000_000).w_fill();
                draft.visits = visits.clamp(1, 1_000_000) as u32;
            });
            ui.row().gap(8).w_fill().items_center().children(|ui| {
                ui.text(tr(lang, "快速计算量", "Fast visits")).text_sm().w(lw);
                let mut fast = draft.fast_visits as i64;
                ui.number_input(&mut fast, 1..=100_000).w_fill();
                draft.fast_visits = fast.clamp(1, 100_000) as u32;
            });
            ui.row().gap(8).w_fill().items_center().children(|ui| {
                ui.text(tr(lang, "最大用时(秒)", "Max time (s)")).text_sm().w(lw);
                let mut max_time = draft.max_time as f32;
                ui.number_input(&mut max_time, 1.0..=600.0)
                    .decimals(1)
                    .w_fill();
                draft.max_time = max_time as f64;
            });
            ui.row().gap(8).w_fill().items_center().children(|ui| {
                ui.text(tr(lang, "宽根噪声", "Wide root noise")).text_sm().w(lw);
                let mut noise = draft.wide_root_noise as f32;
                ui.number_input(&mut noise, 0.0..=1.0).decimals(3).w_fill();
                draft.wide_root_noise = noise as f64;
            });
            ui.row().gap(8).w_fill().items_center().children(|ui| {
                if ui
                    .button(tr(lang, "自动识别", "Auto-detect"))
                    .tooltip("扫描 PATH、Homebrew、~/.katrain 及环境变量 KATAGO_PATH / KATAGO_MODEL / KATAGO_HUMAN_MODEL / KATAGO_CONFIG")
                    .clicked()
                {
                    redetect = true;
                }
                ui.spacer();
                if ui.button(tr(lang, "取消", "Cancel")).clicked() {
                    cancelled = true;
                    ui.close_dialog(DLG_ENGINE);
                }
                if ui
                    .button(tr(lang, "保存并重启", "Save & restart"))
                    .primary()
                    .clicked()
                {
                    let draft = draft.clone();
                    let mut config = kata_core::EngineConfig {
                        max_visits: draft.visits,
                        fast_visits: draft.fast_visits,
                        max_time: draft.max_time,
                        wide_root_noise: draft.wide_root_noise,
                        ..ctrl.config.engine.clone()
                    };
                    config.katago = draft.katago.clone();
                    config.model = draft.model.clone();
                    config.humanlike_model = draft.human_model.clone();
                    config.config = draft.config_path.clone();
                    config.remote_url = draft.remote_url.clone();
                    config.altcommand = draft.altcommand.clone();
                    config.backend = match draft.backend {
                        1 => "remote".to_string(),
                        2 => "custom".to_string(),
                        _ => "local".to_string(),
                    };
                    ctrl.dispatch(UserAction::UpdateEngineConfig(config));
                    ui.close_dialog(DLG_ENGINE);
                }
            });
        });
        // Reset a cancelled draft so re-opening reloads from config +
        // auto-detection instead of showing the abandoned edits (P1-11).
        if cancelled {
            state.modals.settings.engine = EngineDraft::default();
        } else if redetect {
            let d = &mut state.modals.settings.engine;
            if d.katago.trim().is_empty() {
                d.katago_autofilled = false;
            }
            if d.model.trim().is_empty() {
                d.model_autofilled = false;
            }
            if d.human_model.trim().is_empty() {
                d.human_autofilled = false;
            }
            if d.config_path.trim().is_empty() {
                d.config_autofilled = false;
            }
            if let Some(found) = detect_katago()
                && d.katago.trim().is_empty()
            {
                d.katago = found;
                d.katago_autofilled = true;
            }
            if let Some(found) =
                detect_katrain_file(&["KATAGO_MODEL"], &["bin.gz", "txt.gz"], &["human"])
                && d.model.trim().is_empty()
            {
                d.model = found;
                d.model_autofilled = true;
            }
            if let Some(found) = detect_katrain_file(
                &["KATAGO_HUMAN_MODEL"],
                &["humanv0.bin.gz", "humanlike.bin.gz", "human_SL.bin"],
                &[],
            ) && d.human_model.trim().is_empty()
            {
                d.human_model = found;
                d.human_autofilled = true;
            }
            if let Some(found) = detect_katrain_file(
                &["KATAGO_CONFIG"],
                &["analysis.cfg", "analysis_config.cfg"],
                &[],
            ) && d.config_path.trim().is_empty()
            {
                d.config_path = found;
                d.config_autofilled = true;
            }
        }
    });
}

fn localize_choice_label(lang: Lang, raw: &str) -> String {
    if !matches!(lang, Lang::ZhCn) {
        return raw.to_string();
    }
    if let Some(num) = raw.strip_suffix('k')
        && num.parse::<u32>().is_ok()
    {
        return format!("{num}级");
    }
    if let Some(num) = raw.strip_suffix('d')
        && num.parse::<u32>().is_ok()
    {
        return format!("{num}段");
    }
    if let Some(rest) = raw.strip_prefix("W+") {
        return format!("白+{rest}");
    }
    if let Some(rest) = raw.strip_prefix("B+") {
        return format!("黑+{rest}");
    }
    raw.to_string()
}

fn ai_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    ui.dialog(DLG_AI)
        .title(tr(lang, "AI 设置", "AI settings"))
        .children(|ui| {
            // Build the strategy list from the registry metadata (dynamic!).
            let metadata = ctrl.ai_registry.list_metadata();
            let draft = &mut state.modals.settings.ai;
            if metadata.is_empty() {
                ui.text(tr(
                    lang,
                    "（当前构建未注册任何 AI 策略）",
                    "(No AI strategies registered)",
                ))
                .text_sm()
                .muted();
                ui.row().gap(8).w_fill().justify_end().children(|ui| {
                    if ui.button(tr(lang, "关闭", "Close")).primary().clicked() {
                        ui.close_dialog(DLG_AI);
                    }
                });
                return;
            }
            let options: Vec<(String, String)> = metadata
                .iter()
                .map(|m| (m.key.to_string(), kata_core::tr(lang, m.key)))
                .collect();
            let t = ui.theme();
            ui.column().gap(10).w_fill().max_h(560.0).children(|ui| {
                let mut selected = draft.selected.clone();
                ui.select(&mut selected, &options).w_fill();
                draft.selected = selected;
                // Localized strategy explanation card.
                let help_key = draft.selected.replacen("ai:", "aihelp:", 1);
                let help_text = kata_core::tr(lang, &help_key);
                if help_text != help_key {
                    ui.container(
                        cpui::Style::column()
                            .w_fill()
                            .p(8)
                            .bg(t.background)
                            .border(1, t.border)
                            .rounded(t.radius),
                    )
                    .children(|ui| {
                        ui.text(help_text).text_size(11.0).muted();
                    });
                }
                // Live estimated rank readout.
                let settings = ai_settings_of(ctrl, draft);
                let rank = ctrl
                    .ai_registry
                    .estimate_rank(&draft.selected, &settings)
                    .map(|r| kata_ai::format_rank_label(r, lang))
                    .unwrap_or_else(|| "-".to_string());
                crate::cpui_compat::badge_pill(
                    ui,
                    &format!("{} {rank}", tr(lang, "估计棋力", "Est. rank")),
                    t.accent,
                    t.foreground,
                );
                // Render the selected strategy's params (scroll when > 4 params).
                if let Some(meta) = metadata.iter().find(|m| m.key == draft.selected) {
                    ui.key(meta.key, |ui| {
                        if meta.params.len() > 4 {
                            ui.scroll().w_fill().h(260.0).gap(8).children(|ui| {
                                for param in &meta.params {
                                    param_row(ui, draft, meta.key, param, lang);
                                }
                            });
                        } else {
                            ui.column().gap(8).w_fill().children(|ui| {
                                for param in &meta.params {
                                    param_row(ui, draft, meta.key, param, lang);
                                }
                            });
                        }
                    });
                }
                ui.row().gap(8).w_fill().justify_end().children(|ui| {
                    if ui.button(tr(lang, "关闭", "Close")).clicked() {
                        ui.close_dialog(DLG_AI);
                    }
                    if ui.button(tr(lang, "保存", "Save")).primary().clicked() {
                        // Write values back into config.ai.strategies + remember default.
                        for meta in &metadata {
                            let mut map = serde_json::Map::new();
                            for param in &meta.params {
                                let key = format!("{}/{}", meta.key, param.key);
                                if let Some(v) = draft.values.get(&key) {
                                    map.insert(param.key.to_string(), v.clone());
                                }
                            }
                            ctrl.config
                                .ai
                                .strategies
                                .insert(meta.key.to_string(), serde_json::Value::Object(map));
                        }
                        ctrl.config.ui_state.ai_strategy = draft.selected.clone();
                        ctrl.persist_config();
                        ui.close_dialog(DLG_AI);
                    }
                });
            });
        });
}

fn ai_settings_of(ctrl: &AppController, draft: &AiDraft) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    let prefix = format!("{}/", draft.selected);
    for (key, value) in &draft.values {
        if let Some(param) = key.strip_prefix(&prefix) {
            map.insert(param.to_string(), value.clone());
        }
    }
    let _ = ctrl;
    serde_json::Value::Object(map)
}

/// JSON equality that treats `2` and `2.0` as equal (P0-4: the Choice
/// dropdown must not reset int-valued params like `pda` / `kyu_rank`).
fn json_eq(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-9,
        _ => a == b,
    }
}

fn param_row(
    ui: &mut Ui<'_>,
    draft: &mut AiDraft,
    strategy: &str,
    param: &ParamSpec,
    lang: Lang,
) {
    let key = format!("{strategy}/{}", param.key);
    let label = kata_core::tr(lang, param.label_key);
    match &param.kind {
        ParamKind::Bool => {
            let mut value = draft
                .values
                .get(&key)
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            ui.switch(&mut value, &label);
            draft.values.insert(key, serde_json::json!(value));
        }
        ParamKind::Float { min, max, step } => {
            let mut value = draft
                .values
                .get(&key)
                .and_then(|v| v.as_f64())
                .unwrap_or(param.default.as_f64().unwrap_or(*min))
                as f32;
            ui.row().gap(8).w_fill().items_center().children(|ui| {
                ui.text(format!("{label} ({min:.1}-{max:.1})"))
                    .text_sm()
                    .w(180.0);
                ui.slider(&mut value, (*min as f32)..=(*max as f32))
                    .step(*step as f32)
                    .w_fill();
                ui.text(format!("{value:.2}")).text_sm().w(52.0);
            });
            draft.values.insert(key, serde_json::json!(value as f64));
        }
        ParamKind::Int { min, max, step } => {
            let mut value = draft
                .values
                .get(&key)
                .and_then(|v| v.as_f64())
                .unwrap_or_else(|| param.default.as_f64().unwrap_or(*min as f64))
                as i64;
            ui.row().gap(8).w_fill().items_center().children(|ui| {
                ui.text(label).text_sm().w(180.0);
                ui.number_input(&mut value, (*min)..=(*max))
                    .step(*step)
                    .w_fill();
            });
            draft.values.insert(key, serde_json::json!(value));
        }
        ParamKind::Choice(options) => {
            let current = draft
                .values
                .get(&key)
                .cloned()
                .unwrap_or_else(|| param.default.clone());
            let option_values: Vec<serde_json::Value> =
                options.iter().map(|(v, _)| v.clone()).collect();
            // Numeric-normalized comparison so ints/floats never reset.
            let index = option_values
                .iter()
                .position(|v| json_eq(v, &current))
                .unwrap_or(0);
            let mut selection = index;
            let pairs: Vec<(usize, String)> = options
                .iter()
                .enumerate()
                .map(|(i, (_, label))| (i, localize_choice_label(lang, label)))
                .collect();
            ui.row().gap(8).w_fill().items_center().children(|ui| {
                ui.text(label).text_sm().w(180.0);
                ui.select(&mut selection, &pairs).w_fill();
            });
            if let Some(v) = option_values.get(selection) {
                draft.values.insert(key, v.clone());
            }
        }
    }
}

fn teacher_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    ui.dialog(DLG_TEACHER)
        .title(tr(lang, "教学设置", "Teacher settings"))
        .children(|ui| {
        let draft = &mut state.modals.settings.teacher;
        ui.column().gap(10).w_fill().children(|ui| {
            ui.scroll().w_fill().h(410.0).gap(8).children(|ui| {
                ui.text("评价阈值（损失目数 / 撤销次数 / 点 / 评语）")
                    .text_sm()
                    .font_semibold();
                // Compact single-row per tier keyed by index so all 6 tiers +
                // extra controls fit cleanly without clipping the footer.
                let len = draft.thresholds.len();
                for i in 0..len {
                    ui.key(i, |ui| {
                        ui.row().gap(6).w_fill().items_center().children(|ui| {
                            ui.text(format!("档{}", i + 1)).text_sm().w(34.0);
                            let mut value = draft.thresholds[i] as f32;
                            ui.slider(&mut value, 0.0..=20.0).step(0.5).w_fill();
                            draft.thresholds[i] = value as f64;
                            ui.text(format!("{value:>4.1}")).text_sm().mono().w(34.0);
                            let mut prompts =
                                draft.undo_prompts.get(i).copied().unwrap_or(0.0) as f32;
                            ui.number_input(&mut prompts, 0.0..=3.0)
                                .decimals(1)
                                .w(68);
                            if i < draft.undo_prompts.len() {
                                draft.undo_prompts[i] = prompts as f64;
                            }
                            let mut dots = draft.show_dots.get(i).copied().unwrap_or(true);
                            ui.checkbox(&mut dots, "点");
                            if i < draft.show_dots.len() {
                                draft.show_dots[i] = dots;
                            }
                            let mut feedback =
                                draft.save_feedback.get(i).copied().unwrap_or(true);
                            ui.checkbox(&mut feedback, "评");
                            if i < draft.save_feedback.len() {
                                draft.save_feedback[i] = feedback;
                            }
                        });
                    });
                }
                ui.separator();
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text("显示最近 N 手评价").text_sm().w(140.0);
                    let mut last = draft.eval_show_last as i64;
                    ui.number_input(&mut last, 1..=100).w_fill();
                    draft.eval_show_last = last.clamp(1, 100) as usize;
                });
                let mut show_ai = draft.eval_show_ai;
                ui.switch(&mut show_ai, "评价 AI 着法");
                draft.eval_show_ai = show_ai;
                let displays = [
                    (0usize, tr(lang, "目数", "Score")),
                    (1, tr(lang, "目数差", "Score loss")),
                    (2, tr(lang, "胜率", "Win rate")),
                    (3, tr(lang, "胜率差", "Win rate loss")),
                    (4, tr(lang, "计算量", "Visits")),
                    (5, tr(lang, "无", "None")),
                ];
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text("着法主显示").text_sm().w(100.0);
                    let mut primary = draft.top_moves_show;
                    ui.select(&mut primary, &displays).w_fill();
                    draft.top_moves_show = primary;
                });
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text("着法副显示").text_sm().w(100.0);
                    let mut secondary = draft.top_moves_show_secondary;
                    ui.select(&mut secondary, &displays).w_fill();
                    draft.top_moves_show_secondary = secondary;
                });
                ui.row().gap(12).w_fill().items_center().children(|ui| {
                    let mut save_analysis = draft.save_analysis;
                    ui.checkbox(&mut save_analysis, "保存分析数据");
                    draft.save_analysis = save_analysis;
                    let mut save_marks = draft.save_marks;
                    ui.checkbox(&mut save_marks, "保存标记");
                    draft.save_marks = save_marks;
                });
            });
            ui.row().gap(8).w_fill().justify_end().children(|ui| {
                if ui.button("取消").clicked() {
                    ui.close_dialog(DLG_TEACHER);
                }
                if ui.button("保存").primary().clicked() {
                    let draft = draft.clone();
                    let trainer = &mut ctrl.config.trainer;
                    trainer.eval_thresholds = draft.thresholds.clone();
                    trainer.num_undo_prompts = draft.undo_prompts.clone();
                    trainer.show_dots = draft.show_dots.clone();
                    trainer.save_feedback = draft.save_feedback.clone();
                    trainer.eval_on_show_last = draft.eval_show_last;
                    trainer.eval_show_ai = draft.eval_show_ai;
                    trainer.save_analysis = draft.save_analysis;
                    trainer.save_marks = draft.save_marks;
                    trainer.top_moves_show = index_top_move(draft.top_moves_show);
                    trainer.top_moves_show_secondary =
                        index_top_move(draft.top_moves_show_secondary);
                    ctrl.persist_config();
                    ctrl.bump_board();
                    ui.close_dialog(DLG_TEACHER);
                }
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::pick_matching_filename;

    #[test]
    fn main_model_detection_skips_human_model() {
        let mut names = vec![
            "b18c384nbt-humanv0.bin.gz".to_string(),
            "b10c512h8nbt3tflrs-fson-silu-rsnh.bin.gz".to_string(),
        ];
        assert_eq!(
            pick_matching_filename(&mut names, &["bin.gz", "txt.gz"], &["human"]),
            Some("b10c512h8nbt3tflrs-fson-silu-rsnh.bin.gz".to_string())
        );
        assert_eq!(
            pick_matching_filename(
                &mut names,
                &["humanv0.bin.gz", "humanlike.bin.gz", "human_SL.bin"],
                &[]
            ),
            Some("b18c384nbt-humanv0.bin.gz".to_string())
        );
        let mut only_human = vec!["b18c384nbt-humanv0.bin.gz".to_string()];
        assert_eq!(
            pick_matching_filename(&mut only_human, &["bin.gz", "txt.gz"], &["human"]),
            None
        );
    }
}
