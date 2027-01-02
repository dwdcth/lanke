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

use cpui::{
    Color as CpuiColor, FillRule, Font, IconName, Painter, Path, Rect, StrokeStyle, Style, Ui,
};
use kata_ai::{ParamKind, ParamSpec};
use kata_core::{Color, Lang, TopMoveDisplay};
use kata_engine::download::{
    DEFAULT_MODEL_ID, DownloadPhase, DownloadProgress, MODEL_CATALOG, model_asset_by_id,
};

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::i18n::{tr, tr_key, tr_ui};

use super::{DLG_AI, DLG_ENGINE, DLG_TEACHER, ModalId};

// File-dialog keys for the engine path browsers.
pub const FD_KATAGO: &str = "eng-katago";
pub const FD_MODEL: &str = "eng-model";
pub const FD_HUMAN_MODEL: &str = "eng-human";
pub const FD_CONFIG: &str = "eng-config";

type PathProbeCache = Option<((String, Lang, bool), (String, bool))>;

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
    /// M5-41: local katago binaries found by `discover_local_binaries`
    /// (refreshed on dialog open, offered in a dropdown).
    pub katago_candidates: Vec<String>,
    /// M5-41: local model networks found by `discover_local_models`.
    pub model_candidates: Vec<String>,
    /// M9-24: General-tab settings mirrored from `config.general` +
    /// `ui_state.restoresize`.
    pub anim_pv_time: f64,
    pub anim_pv_moves: usize,
    pub restoresize: bool,
    pub load_fast_analysis: bool,
    pub load_sgf_rewind: bool,
    pub debug_level: i32,
    pub selected_profile_id: String,
    pub profile_name_draft: String,
    /// Cached filesystem probe results `(key_str, lang, dl_running) -> (label, found)`.
    cached_kg_status: PathProbeCache,
    cached_model_status: PathProbeCache,
    cached_human_status: PathProbeCache,
    cached_cfg_status: PathProbeCache,
    cached_sel_model_exists: Option<((String, bool), bool)>,
}

/// AI settings draft: selected strategy + param values keyed `"{strategy}/{param}"`.
#[derive(Debug, Clone, Default)]
pub struct AiDraft {
    pub selected: String,
    pub values: BTreeMap<String, serde_json::Value>,
    pub apply_to_ai_players: bool,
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
    pub top_move_displays: Vec<TopMoveDisplay>,
    /// M9-19: evaluation colour theme — 0 = `theme:normal`, 1 =
    /// `theme:red-green-colourblind` (the only two upstream themes,
    /// `gui/theme.py:85-101`; anything else is reset by `Config::migrate`).
    pub theme_index: usize,
    pub low_visits: u32,
    pub extra_precision: bool,
    pub show_move_numbers: bool,
    pub lock_ai: bool,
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
            top_move_displays: trainer.active_top_move_displays(),
            theme_index: usize::from(trainer.theme == "theme:red-green-colourblind"),
            low_visits: trainer.low_visits,
            extra_precision: trainer.extra_precision,
            show_move_numbers: trainer.show_move_numbers,
            lock_ai: trainer.lock_ai,
        }
    }
}

/// One-click KataGo downloader UI state (kept outside `EngineDraft` so
/// cancelling form edits never discards an active background download).
#[derive(Debug)]
pub struct DownloadUiState {
    pub running: bool,
    pub selected_katago_asset_id: String,
    pub selected_model_id: String,
    pub include_human_model: bool,
    pub force_overwrite_binary: bool,
    pub start_requested: bool,
    pub cancel_requested: bool,
    pub cancel_flag: Option<Arc<AtomicBool>>,
    pub progress: Option<DownloadProgress>,
    pub last_error: Option<String>,
    pub last_summary: Option<String>,
    /// M5-38: one-shot trigger + state of the "fetch official list"
    /// background `fetch_katagotraining_models("newest")` call.
    pub fetch_requested: bool,
    pub fetch_running: bool,
    /// Newest training-network names fetched from katagotraining.org,
    /// displayed for reference (the downloader itself only installs the
    /// built-in verified catalog).
    pub remote_models: Vec<String>,
}

impl Default for DownloadUiState {
    fn default() -> Self {
        Self {
            running: false,
            selected_katago_asset_id: kata_engine::download::recommended_katago_asset()
                .map(|a| a.id.to_string())
                .unwrap_or_default(),
            selected_model_id: DEFAULT_MODEL_ID.to_string(),
            include_human_model: false,
            force_overwrite_binary: false,
            start_requested: false,
            cancel_requested: false,
            cancel_flag: None,
            progress: None,
            last_error: None,
            last_summary: None,
            fetch_requested: false,
            fetch_running: false,
            remote_models: Vec::new(),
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
/// `KATAGO`), bundle directories, `PATH`, Homebrew / MacPorts, and `~/.lanke`.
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
        if suffixes
            .iter()
            .any(|s| lower.ends_with(&s.to_ascii_lowercase()))
        {
            return Some(name.clone());
        }
    }
    None
}

/// Scan env overrides, `~/.lanke`, Homebrew share dirs, and bundle resources
/// for a model / config file matching `suffixes`.
fn detect_local_engine_file(
    env_vars: &[&str],
    suffixes: &[&str],
    exclude_substrings: &[&str],
) -> Option<String> {
    if let Some(p) = kata_engine::local::env_file_override(env_vars) {
        return Some(p.display().to_string());
    }
    let mut roots: Vec<std::path::PathBuf> = kata_engine::local::bundled_engine_dirs();
    roots.push(kata_engine::local::lanke_data_dir());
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
                detect_local_engine_file(&["KATAGO_MODEL"], &["bin.gz", "txt.gz"], &["human"])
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
            && let Some(found) = detect_local_engine_file(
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
            && let Some(found) = detect_local_engine_file(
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
        // M9-24: General tab mirrors config.general + ui_state.restoresize.
        let general = &ctrl.config.general;
        draft.anim_pv_time = general.anim_pv_time;
        draft.anim_pv_moves = general.anim_pv_moves;
        draft.restoresize = ctrl.config.ui_state.restoresize;
        draft.load_fast_analysis = general.load_fast_analysis;
        draft.load_sgf_rewind = general.load_sgf_rewind;
        draft.debug_level = general.debug_level;
        draft.selected_profile_id = engine.active_profile_id.clone();
        draft.profile_name_draft = engine
            .profiles
            .iter()
            .find(|p| p.id == engine.active_profile_id)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        // M5-41: refresh the local-asset dropdown candidates on every open.
        draft.katago_candidates = kata_engine::local::discover_local_binaries()
            .into_iter()
            .map(|a| a.path.display().to_string())
            .collect();
        draft.model_candidates = kata_engine::local::discover_local_models()
            .into_iter()
            .map(|a| a.path.display().to_string())
            .collect();
    }

    pub fn sync_ai(&mut self, ctrl: &AppController) {
        let metadata = ctrl.ai_registry.list_metadata();
        let active_ai: Vec<String> = [Color::Black, Color::White]
            .into_iter()
            .filter_map(|c| {
                let info = ctrl.game.player_info(c);
                info.is_ai().then(|| info.subtype.clone())
            })
            .collect();
        let has_key = |k: &str| metadata.iter().any(|m| m.key == k);
        // Priority matches upstream `ConfigAIPopup`: active non-default AI
        // player -> saved non-default strategy -> calibrated rank (`ai:p:rank`)
        // -> first registered strategy.
        self.ai.selected = active_ai
            .iter()
            .find(|s| s.as_str() != "ai:default" && has_key(s))
            .cloned()
            .or_else(|| {
                let saved = ctrl.config.ui_state.ai_strategy.as_str();
                (!saved.is_empty() && saved != "ai:default" && has_key(saved))
                    .then(|| saved.to_string())
            })
            .or_else(|| has_key("ai:p:rank").then(|| "ai:p:rank".to_string()))
            .or_else(|| metadata.first().map(|m| m.key.to_string()))
            .unwrap_or_default();
        self.ai.apply_to_ai_players = active_ai.len() == 1;
        // Always reload from persisted config so cancelling never leaves stale
        // edits behind when the dialog is reopened.
        self.ai.values.clear();
        for meta in &metadata {
            for param in &meta.params {
                let key = format!("{}/{}", meta.key, param.key);
                let saved = ctrl
                    .config
                    .ai
                    .strategies
                    .get(meta.key)
                    .and_then(|v| v.get(param.key))
                    .cloned();
                self.ai
                    .values
                    .insert(key, saved.unwrap_or_else(|| param.default.clone()));
            }
        }
    }

    pub fn sync_teacher(&mut self, ctrl: &AppController) {
        self.teacher = TeacherDraft::from_trainer(&ctrl.config.trainer);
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
        Ok(_) if path.trim().is_empty() => (tr_ui(lang, "auto"), true),
        Ok(_) => (tr_ui(lang, "found"), true),
        Err(_) => (tr_ui(lang, "missing"), false),
    }
}

fn file_path_status(path: &str, auto_resolve: impl Fn() -> String, lang: Lang) -> (String, bool) {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        let auto = auto_resolve();
        if !auto.trim().is_empty() && std::path::Path::new(&auto).is_file() {
            return (tr_ui(lang, "auto"), true);
        }
        return (tr_ui(lang, "missing"), false);
    }
    let resolved = kata_engine::local::resolve_resource(trimmed);
    if std::path::Path::new(&resolved).is_file() {
        (tr_ui(lang, "found"), true)
    } else {
        (tr_ui(lang, "missing"), false)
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
) -> bool {
    let t = ui.theme();
    let label_w = if lang.is_cjk() { 88.0 } else { 104.0 };
    let (status_label, ok) = status;
    let mut submitted = false;
    ui.row().gap(8).w_fill().items_center().children(|ui| {
        ui.text(label).selectable().text_sm().w(label_w);
        let mut buffer = value.clone();
        submitted = ui
            .text_input(&mut buffer)
            .w_fill()
            .mono()
            .placeholder(placeholder)
            .submitted();
        if ui.button(tr_ui(lang, "browse")).small().clicked() {
            ui.show_file_dialog(
                fd_key,
                cpui::FileDialog::open_file().title(tr_ui(lang, "select_file")),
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
    submitted
}

fn format_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

fn format_model_label(m: &kata_engine::download::ModelAsset, lang: Lang) -> String {
    if lang.is_cjk() {
        return m.label.to_string();
    }
    match m.id {
        "b10c384" => format!("b10c384 Fast (~{} MB, default)", m.size_mb),
        "b10c512" => format!("b10c512 Balanced (~{} MB, recommended)", m.size_mb),
        "b11c768" => format!("b11c768 Strong (~{} MB)", m.size_mb),
        "b18c384nbt" => format!("kata1-b18c384nbt Classic (~{} MB, direct)", m.size_mb),
        _ => m.id.to_string(),
    }
}

fn format_katago_asset_label(a: &kata_engine::download::KatagoAsset, lang: Lang) -> String {
    if lang.is_cjk() {
        return a.label.to_string();
    }
    match a.id {
        "macos-arm64-metal" => "macOS Apple Silicon (Metal + CoreML)".into(),
        "macos-x86_64-opencl" => "macOS Intel (OpenCL)".into(),
        "linux-x64-opencl" => "Linux x86_64 (OpenCL GPU, default)".into(),
        "linux-x64-cuda" => "Linux x86_64 (CUDA 12.8 NVIDIA)".into(),
        "linux-x64-trt" => "Linux x86_64 (TensorRT 10.9 NVIDIA)".into(),
        "linux-x64-opencl-bs50" => "Linux x86_64 (OpenCL GPU, board >= 30)".into(),
        "linux-x64-eigenavx2" => "Linux x86_64 (Eigen AVX2 CPU)".into(),
        "linux-x64-eigen" => "Linux x86_64 (Eigen CPU)".into(),
        "windows-x64-opencl" => "Windows x86_64 (OpenCL GPU, default)".into(),
        "windows-x64-cuda" => "Windows x86_64 (CUDA 12.8 NVIDIA)".into(),
        "windows-x64-trt" => "Windows x86_64 (TensorRT 10.9 NVIDIA)".into(),
        "windows-x64-directml" => "Windows x86_64 (DirectML GPU)".into(),
        "windows-x64-opencl-bs50" => "Windows x86_64 (OpenCL GPU, board >= 30)".into(),
        "windows-x64-eigenavx2" => "Windows x86_64 (Eigen AVX2 CPU)".into(),
        "windows-x64-eigen" => "Windows x86_64 (Eigen CPU)".into(),
        _ => a.id.to_string(),
    }
}

fn format_download_status(p: &DownloadProgress, lang: Lang) -> String {
    match p.phase {
        DownloadPhase::DetectingRegion => tr_ui(lang, "dl:detecting-region"),
        DownloadPhase::Downloading => {
            let size = match p.total {
                Some(total) if total > 0 => {
                    let pct = (p.downloaded as f64 * 100.0 / total as f64).min(100.0);
                    format!(
                        "{} / {} ({pct:.0}%)",
                        format_mb(p.downloaded),
                        format_mb(total)
                    )
                }
                _ => format_mb(p.downloaded),
            };
            let region = match p.is_cn_ip {
                Some(true) => tr_ui(lang, "dl:region-cn"),
                Some(false) => tr_ui(lang, "dl:region-intl"),
                None => String::new(),
            };
            let src = if p.mirror_label.is_empty() {
                String::new()
            } else if region.is_empty() {
                format!(" · {}", p.mirror_label)
            } else {
                format!(" · {region}/{}", p.mirror_label)
            };
            format!(
                "[{}/{}] {} · {size}{src}",
                p.step_index, p.step_total, p.item
            )
        }
        DownloadPhase::Extracting => {
            format!("[{}/{}] {}…", p.step_index, p.step_total, p.item)
        }
        DownloadPhase::WritingConfig => {
            format!("[{}/{}] {}…", p.step_index, p.step_total, p.item)
        }
        DownloadPhase::Completed => tr_ui(lang, "dl:completed"),
    }
}

fn engine_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    let lw = if lang.is_cjk() { 88.0 } else { 104.0 };
    ui.dialog(DLG_ENGINE)
        .title(tr_key(lang, "menu:settings"))
        .children(|ui| {
            let t = ui.theme();
            let draft = &mut state.modals.settings.engine;
            let dl = &mut state.modals.settings.download;
            // Cancelled drafts reload from config on re-open.
            let mut cancelled = false;
            let mut redetect = false;
            let mut confirm_delete_profile: Option<(String, String)> = None;
            ui.column().gap(8).w_fill().children(|ui| {
                // Multi-engine profiles bar (snapshot/switch/delete named presets).
                {
                    let mut profile_opts: Vec<(String, String)> =
                        vec![(String::new(), tr_ui(lang, "engine:profile_none"))];
                    for p in &ctrl.config.engine.profiles {
                        profile_opts.push((p.id.clone(), p.name.clone()));
                    }
                    let mut pending_switch: Option<String> = None;
                    let mut pending_save: Option<kata_core::EngineProfile> = None;
                    let mut pending_delete: Option<String> = None;
                    ui.container(
                        cpui::Style::column()
                            .w_fill()
                            .px(8)
                            .py(6)
                            .gap(6)
                            .bg(t.muted)
                            .border(1, t.border)
                            .rounded(t.radius_sm),
                    )
                    .children(|ui| {
                        ui.row().gap(6).w_fill().items_center().children(|ui| {
                            ui.text(tr_ui(lang, "engine:profiles_title"))
                                .selectable()
                                .text_size(11.0)
                                .font_semibold();
                            let mut sel = draft.selected_profile_id.clone();
                            ui.select(&mut sel, &profile_opts).w_fill();
                            if sel != draft.selected_profile_id {
                                draft.selected_profile_id = sel.clone();
                                if let Some(prof) =
                                    ctrl.config.engine.profiles.iter().find(|p| p.id == sel)
                                {
                                    draft.backend = match prof.backend.as_str() {
                                        "remote" => 1,
                                        "custom" => 2,
                                        _ => 0,
                                    };
                                    draft.katago = prof.katago.clone();
                                    draft.model = prof.model.clone();
                                    draft.human_model = prof.humanlike_model.clone();
                                    draft.config_path = prof.config.clone();
                                    draft.remote_url = prof.remote_url.clone();
                                    draft.altcommand = prof.altcommand.clone();
                                    draft.visits = prof.max_visits;
                                    draft.fast_visits = prof.fast_visits;
                                    draft.max_time = prof.max_time;
                                    draft.profile_name_draft = prof.name.clone();
                                }
                            }
                            if ui
                                .button(tr_ui(lang, "engine:profile_switch"))
                                .small()
                                .disabled(draft.selected_profile_id.is_empty())
                                .clicked()
                            {
                                pending_switch = Some(draft.selected_profile_id.clone());
                            }
                        });
                        ui.row().gap(6).w_fill().items_center().children(|ui| {
                            let name_sub = ui
                                .text_input(&mut draft.profile_name_draft)
                                .w_fill()
                                .placeholder(tr_ui(lang, "engine:profile_name_hint"))
                                .submitted();
                            let save_clicked = ui
                                .button(tr_ui(lang, "engine:profile_save"))
                                .small()
                                .primary()
                                .disabled(draft.profile_name_draft.trim().is_empty())
                                .clicked();
                            if (name_sub || save_clicked)
                                && !draft.profile_name_draft.trim().is_empty()
                            {
                                let backend = match draft.backend {
                                    1 => "remote".to_string(),
                                    2 => "custom".to_string(),
                                    // P2-12: General tab preserves currently configured backend.
                                    3 => {
                                        let cur = ctrl.config.engine.backend.trim();
                                        if cur.is_empty() {
                                            "local".to_string()
                                        } else {
                                            cur.to_string()
                                        }
                                    }
                                    _ => "local".to_string(),
                                };
                                pending_save = Some(kata_core::EngineProfile {
                                    id: String::new(),
                                    name: draft.profile_name_draft.trim().to_string(),
                                    backend,
                                    katago: draft.katago.clone(),
                                    model: draft.model.clone(),
                                    humanlike_model: draft.human_model.clone(),
                                    config: draft.config_path.clone(),
                                    remote_url: draft.remote_url.clone(),
                                    altcommand: draft.altcommand.clone(),
                                    max_visits: draft.visits,
                                    fast_visits: draft.fast_visits,
                                    max_time: draft.max_time,
                                });
                            }
                            if ui
                                .button(tr_ui(lang, "engine:profile_delete"))
                                .small()
                                .variant(cpui::ButtonVariant::Danger)
                                .disabled(draft.selected_profile_id.is_empty())
                                .clicked()
                            {
                                pending_delete = Some(draft.selected_profile_id.clone());
                            }
                        });
                    });
                    if let Some(prof) = pending_save {
                        let name = prof.name.clone();
                        ctrl.dispatch(UserAction::SaveEngineProfile {
                            name,
                            profile: Some(prof),
                        });
                    }
                    if let Some(id) = pending_switch {
                        ctrl.dispatch(UserAction::SwitchEngineProfile(id));
                    }
                    if let Some(id) = pending_delete {
                        let name = ctrl
                            .config
                            .engine
                            .profiles
                            .iter()
                            .find(|p| p.id == id)
                            .map(|p| p.name.clone())
                            .unwrap_or_else(|| id.clone());
                        confirm_delete_profile = Some((id, name));
                    }
                }
                let mut backend = draft.backend;
                let changed = ui.segmented(&mut backend).children(|group| {
                    group.item(0, tr_key(lang, "engine:tab:local"));
                    group.item(1, tr_key(lang, "engine:tab:remote"));
                    group.item(2, tr_key(lang, "engine:tab:custom"));
                    group.item(3, tr_ui(lang, "engine:tab-general"));
                });
                if changed {
                    draft.backend = backend;
                }
                let mut submit_save = false;
                match draft.backend {
                    1 => {
                        let mut url = draft.remote_url.clone();
                        ui.row().gap(8).w_fill().items_center().children(|ui| {
                            ui.text(tr_ui(lang, "remote_url")).selectable().text_sm().w(lw);
                            submit_save |= ui
                                .text_input(&mut url)
                                .w_fill()
                                .mono()
                                .placeholder("ws://…")
                                .submitted();
                        });
                        draft.remote_url = url;
                    }
                    2 => {
                        let mut cmd = draft.altcommand.clone();
                        ui.row().gap(8).w_fill().items_center().children(|ui| {
                            ui.text(tr_ui(lang, "custom_cmd")).selectable().text_sm().w(lw);
                            submit_save |= ui.text_input(&mut cmd).w_fill().mono().submitted();
                        });
                        draft.altcommand = cmd;
                    }
                    // M9-24: General settings (upstream popups.kv:320-361).
                    3 => {
                        let ds_supported = crate::desktop_shortcut::is_supported_platform();
                        let body_max_h = super::dialog_scroll_max_h(ui, 310.0, 260.0);
                        ui.scroll().w_fill().max_h(body_max_h).gap(8).children(|ui| {
                            ui.row().gap(8).w_fill().items_center().children(|ui| {
                                ui.text(tr_ui(lang, "anim_pv_time"))
                                    .selectable()
                                    .text_sm()
                                    .w(lw)
                                    .tooltip(tr_ui(lang, "settings:anim_pv_time_tip"));
                                let mut time = draft.anim_pv_time as f32;
                                ui.number_input(&mut time, 0.05..=10.0)
                                    .decimals(2)
                                    .w_fill()
                                    .tooltip(tr_ui(lang, "settings:anim_pv_time_tip"));
                                draft.anim_pv_time = time.max(0.02) as f64;
                            });
                            ui.row().gap(8).w_fill().items_center().children(|ui| {
                                ui.text(tr_ui(lang, "anim_pv_moves"))
                                    .selectable()
                                    .text_sm()
                                    .w(lw)
                                    .tooltip(tr_ui(lang, "settings:anim_pv_moves_tip"));
                                let mut moves = draft.anim_pv_moves as i64;
                                ui.number_input(&mut moves, 1..=500)
                                    .w_fill()
                                    .tooltip(tr_ui(lang, "settings:anim_pv_moves_tip"));
                                draft.anim_pv_moves = moves.clamp(1, 500) as usize;
                            });
                            let mut restoresize = draft.restoresize;
                            ui.switch(&mut restoresize, tr_ui(lang, "restore_size"));
                            draft.restoresize = restoresize;
                            let mut fast = draft.load_fast_analysis;
                            ui.switch(&mut fast, tr_ui(lang, "load_fast_analysis"))
                                .tooltip(tr_ui(lang, "settings:load_fast_tip"));
                            draft.load_fast_analysis = fast;
                            let mut rewind = draft.load_sgf_rewind;
                            ui.switch(&mut rewind, tr_ui(lang, "load_sgf_rewind"))
                                .tooltip(tr_ui(lang, "settings:load_rewind_tip"));
                            draft.load_sgf_rewind = rewind;
                            ui.row().gap(8).w_fill().items_center().children(|ui| {
                                ui.text(tr_ui(lang, "debug_level"))
                                    .selectable()
                                    .text_sm()
                                    .w(lw)
                                    .tooltip(tr_ui(lang, "settings:debug_level_tip"));
                                let mut level = draft.debug_level;
                                ui.slider(&mut level, 0..=3)
                                    .w_fill()
                                    .tooltip(tr_ui(lang, "settings:debug_level_tip"));
                                ui.text(format!("{level}")).selectable().text_sm().mono().w(16.0);
                                draft.debug_level = level;
                            });
                            // Territory overlay style (`ui_state.extra
                            // ["ownership_style"]`, view M8-16): applied live and
                            // persisted immediately, like the board-theme cycle.
                            let styles = [
                                (0usize, tr_ui(lang, "ui:ownership-blended")),
                                (1, tr_ui(lang, "ui:ownership-shaded")),
                                (2, tr_ui(lang, "ui:ownership-blocks")),
                                (3, tr_ui(lang, "ui:ownership-marks")),
                            ];
                            let current_style = match ctrl
                                .config
                                .ui_state
                                .extra
                                .get("ownership_style")
                                .and_then(|v| v.as_str())
                            {
                                Some("shaded") => 1,
                                Some("blocks") => 2,
                                Some("marks") => 3,
                                _ => 0,
                            };
                            ui.row().gap(8).w_fill().items_center().children(|ui| {
                                ui.text(tr_ui(lang, "ui:ownership-style"))
                                    .selectable()
                                    .text_sm()
                                    .w(lw)
                                    .tooltip(tr_ui(lang, "settings:ownership_style_tip"));
                                let mut style = current_style;
                                ui.select(&mut style, &styles)
                                    .w_fill()
                                    .tooltip(tr_ui(lang, "settings:ownership_style_tip"));
                                if style != current_style {
                                    let key = ["blended", "shaded", "blocks", "marks"][style];
                                    ctrl.config.ui_state.extra.insert(
                                        "ownership_style".to_string(),
                                        serde_json::Value::String(key.to_string()),
                                    );
                                    ctrl.persist_config();
                                    ctrl.bump_board();
                                }
                            });
                            // Board appearance theme selector (synced with main menu & top bar).
                            let current_board_theme = crate::theme::BoardTheme::from_config(
                                &ctrl.config.ui_state.board_theme,
                            );
                            let theme_opts: Vec<(usize, String)> = crate::theme::BOARD_THEMES
                                .iter()
                                .enumerate()
                                .map(|(idx, (_, theme))| (idx, tr_ui(lang, theme.i18n_key())))
                                .collect();
                            let current_theme_idx = crate::theme::BOARD_THEMES
                                .iter()
                                .position(|(_, theme)| *theme == current_board_theme)
                                .unwrap_or(0);
                            ui.row().gap(8).w_fill().items_center().children(|ui| {
                                ui.text(tr_ui(lang, "board_theme")).selectable().text_sm().w(lw);
                                let mut selected_theme = current_theme_idx;
                                ui.select(&mut selected_theme, &theme_opts).w_fill();
                                if selected_theme != current_theme_idx
                                    && let Some((_, next_theme)) =
                                        crate::theme::BOARD_THEMES.get(selected_theme)
                                {
                                    ctrl.config.ui_state.board_theme = next_theme.key().to_string();
                                    ctrl.persist_config();
                                    ctrl.bump_board();
                                }
                            });
                            // Language selector (moved from top bar into Settings).
                            let lang_opts: Vec<(usize, String)> = Lang::ALL
                                .iter()
                                .enumerate()
                                .map(|(idx, l)| (idx, l.native_name().to_string()))
                                .collect();
                            let current_lang_idx =
                                Lang::ALL.iter().position(|&l| l == lang).unwrap_or(0);
                            ui.row().gap(8).w_fill().items_center().children(|ui| {
                                ui.text(tr_key(lang, "menu:lang")).selectable().text_sm().w(lw);
                                let mut selected_lang = current_lang_idx;
                                ui.select(&mut selected_lang, &lang_opts).w_fill();
                                if selected_lang != current_lang_idx
                                    && let Some(&next_lang) = Lang::ALL.get(selected_lang)
                                {
                                    ctrl.config.general.lang = next_lang.code().to_string();
                                    ctrl.persist_config();
                                    ctrl.bump_board();
                                }
                            });
                            if ds_supported {
                                ui.separator();
                                let mut auto_sc =
                                    ctrl.config.ui_state.auto_create_desktop_shortcut;
                                ui.switch(&mut auto_sc, tr_ui(lang, "shortcut:auto_toggle"))
                                    .tooltip(tr_ui(lang, "shortcut:auto_tip"));
                                if auto_sc != ctrl.config.ui_state.auto_create_desktop_shortcut {
                                    ctrl.config.ui_state.auto_create_desktop_shortcut = auto_sc;
                                    ctrl.config.ui_state.desktop_shortcut_prompted = true;
                                    ctrl.persist_config();
                                }
                                let ds_running = state.modals.desktop_shortcut.running;
                                ui.row().gap(8).w_fill().items_center().children(|ui| {
                                    if ui
                                        .button(tr_ui(lang, "shortcut:create_now_btn"))
                                        .icon(cpui::IconName::ExternalLink)
                                        .small()
                                        .disabled(ds_running)
                                        .tooltip(tr_ui(lang, "shortcut:create_now_tip"))
                                        .clicked()
                                    {
                                        ctrl.config.ui_state.desktop_shortcut_prompted = true;
                                        ctrl.persist_config();
                                        state.modals.desktop_shortcut.last_error = None;
                                        state.modals.desktop_shortcut.last_summary = None;
                                        state.modals.desktop_shortcut.create_requested =
                                            Some(false);
                                    }
                                    if ds_running {
                                        ui.spinner();
                                        ui.text(tr_ui(lang, "shortcut:creating"))
                                            .text_size(11.0)
                                            .muted()
                                            .tooltip(tr_ui(lang, "shortcut:create_now_tip"));
                                    } else if let Some(err) =
                                        &state.modals.desktop_shortcut.last_error
                                    {
                                        ui.text(err.clone())
                                            .selectable()
                                            .text_size(11.0)
                                            .text_color(t.danger)
                                            .truncate();
                                    } else if let Some(msg) =
                                        &state.modals.desktop_shortcut.last_summary
                                    {
                                        ui.text(msg.clone())
                                            .selectable()
                                            .text_size(11.0)
                                            .text_color(t.success)
                                            .truncate();
                                    }
                                });
                                // Keep the explanation readable even while the action button is disabled.
                                ui.text(tr_ui(lang, "shortcut:create_now_tip"))
                                    .text_size(10.5)
                                    .muted();
                            }
                        });
                    }
                    _ => {
                        // The local tab packs 4 path rows, 2 candidate dropdowns,
                        // optional GPU accel tip, and the download card: cap the
                        // scroll body so the Save & Restart footer stays visible even at 640x560.
                        let body_max_h = super::dialog_scroll_max_h(ui, 290.0, 340.0);
                        ui.scroll().w_fill().max_h(body_max_h).gap(8).children(|ui| {
                            let kg_key = (draft.katago.clone(), lang, dl.running);
                            if draft.cached_kg_status.as_ref().map(|(k, _)| k) != Some(&kg_key) {
                                let res = katago_path_status(&draft.katago, lang);
                                draft.cached_kg_status = Some((kg_key, res));
                            }
                            let kg_status = draft
                                .cached_kg_status
                                .as_ref()
                                .map(|(_, v)| v.clone())
                                .unwrap_or_default();
                            submit_save |= path_row(
                                ui,
                                &tr_ui(lang, "katago_bin"),
                                &mut draft.katago,
                                FD_KATAGO,
                                &tr(lang, "留空自动识别", "Auto-detect"),
                                &kg_status,
                                lang,
                            );
                            let model_key = (draft.model.clone(), lang, dl.running);
                            if draft.cached_model_status.as_ref().map(|(k, _)| k)
                                != Some(&model_key)
                            {
                                let res = file_path_status(
                                    &draft.model,
                                    || kata_engine::local::resolve_default_model(""),
                                    lang,
                                );
                                draft.cached_model_status = Some((model_key, res));
                            }
                            let model_status = draft
                                .cached_model_status
                                .as_ref()
                                .map(|(_, v)| v.clone())
                                .unwrap_or_default();
                            submit_save |= path_row(
                                ui,
                                &tr_ui(lang, "model"),
                                &mut draft.model,
                                FD_MODEL,
                                &tr(lang, "权重 .bin.gz", "Weights .bin.gz"),
                                &model_status,
                                lang,
                            );
                            let human_key = (draft.human_model.clone(), lang, dl.running);
                            if draft.cached_human_status.as_ref().map(|(k, _)| k)
                                != Some(&human_key)
                            {
                                let res = file_path_status(
                                    &draft.human_model,
                                    || kata_engine::local::resolve_default_human_model(""),
                                    lang,
                                );
                                draft.cached_human_status = Some((human_key, res));
                            }
                            let human_status = draft
                                .cached_human_status
                                .as_ref()
                                .map(|(_, v)| v.clone())
                                .unwrap_or_default();
                            submit_save |= path_row(
                                ui,
                                &tr_ui(lang, "human_model"),
                                &mut draft.human_model,
                                FD_HUMAN_MODEL,
                                &tr(lang, "可选 .bin.gz", "Optional .bin.gz"),
                                &human_status,
                                lang,
                            );
                            let cfg_key = (draft.config_path.clone(), lang, dl.running);
                            if draft.cached_cfg_status.as_ref().map(|(k, _)| k) != Some(&cfg_key) {
                                let res = file_path_status(
                                    &draft.config_path,
                                    || kata_engine::local::resolve_default_config(""),
                                    lang,
                                );
                                draft.cached_cfg_status = Some((cfg_key, res));
                            }
                            let cfg_status = draft
                                .cached_cfg_status
                                .as_ref()
                                .map(|(_, v)| v.clone())
                                .unwrap_or_default();
                            submit_save |= path_row(
                                ui,
                                &tr_ui(lang, "config_file"),
                                &mut draft.config_path,
                                FD_CONFIG,
                                &tr(lang, "配置文件 (.cfg)", "analysis.cfg"),
                                &cfg_status,
                                lang,
                            );
                            // M5-41: dropdowns of locally discovered assets — picking
                            // one fills the matching input above (manual entry and
                            // the browse buttons stay available).
                            let katago_options: Vec<(String, String)> = draft
                                .katago_candidates
                                .iter()
                                .map(|p| (p.clone(), p.clone()))
                                .collect();
                            if !katago_options.is_empty() {
                                ui.row().gap(8).w_fill().items_center().children(|ui| {
                                    ui.text(tr_ui(lang, "engine:local-binaries")).selectable()
                                        .text_sm()
                                        .w(lw);
                                    let mut picked = draft.katago.clone();
                                    ui.select(&mut picked, &katago_options).w_fill();
                                    if picked != draft.katago && !picked.is_empty() {
                                        draft.katago = picked;
                                        draft.katago_autofilled = false;
                                    }
                                });
                            }
                            let model_options: Vec<(String, String)> = draft
                                .model_candidates
                                .iter()
                                .map(|p| (p.clone(), p.clone()))
                                .collect();
                            if !model_options.is_empty() {
                                ui.row().gap(8).w_fill().items_center().children(|ui| {
                                    ui.text(tr_ui(lang, "engine:local-models")).selectable().text_sm().w(lw);
                                    let mut picked = draft.model.clone();
                                    ui.select(&mut picked, &model_options).w_fill();
                                    if picked != draft.model && !picked.is_empty() {
                                        // Human SL models route into the human-model
                                        // field, playing networks into the main one.
                                        if picked.to_ascii_lowercase().contains("human") {
                                            draft.human_model = picked;
                                            draft.human_autofilled = false;
                                        } else {
                                            draft.model = picked;
                                            draft.model_autofilled = false;
                                        }
                                    }
                                });
                            }
                            let selected_asset = model_asset_by_id(&dl.selected_model_id)
                                .unwrap_or(&MODEL_CATALOG[0]);
                            let sel_key = (selected_asset.filename.to_string(), dl.running);
                            if draft.cached_sel_model_exists.as_ref().map(|(k, _)| k)
                                != Some(&sel_key)
                            {
                                let exists = kata_engine::local::lanke_data_dir()
                                    .join(selected_asset.filename)
                                    .is_file();
                                draft.cached_sel_model_exists = Some((sel_key, exists));
                            }
                            let selected_model_exists = draft
                                .cached_sel_model_exists
                                .as_ref()
                                .is_some_and(|(_, v)| *v);
                            let model_options: Vec<(String, String)> = MODEL_CATALOG
                                .iter()
                                .map(|m| (m.id.to_string(), format_model_label(m, lang)))
                                .collect();
                            let backend_assets = kata_engine::download::available_katago_assets();
                            let backend_options: Vec<(String, String)> = backend_assets
                                .iter()
                                .map(|a| (a.id.to_string(), format_katago_asset_label(a, lang)))
                                .collect();
                            let need_install =
                                !kg_status.1 || !model_status.1 || dl.force_overwrite_binary;
                            let cta_label = if need_install {
                                tr(lang, "一键下载并应用", "Download & apply")
                            } else if !selected_model_exists {
                                tr(lang, "下载所选模型", "Download model")
                            } else {
                                tr(lang, "检查/补全下载", "Verify / download")
                            };
                            // Stage 4: gentle non-intrusive tip when an NVIDIA discrete GPU is
                            // running OpenCL or Eigen CPU instead of CUDA/TensorRT.
                            if !ctrl.config.ui_state.dismiss_gpu_accel_tip
                                && let Some(rec) = kata_engine::recommend_gpu_upgrade(
                                    &state.detected_gpus,
                                    &state.katago_backend_banner,
                                )
                            {
                                let trt_id = rec.suggested_asset_id.replace("-cuda", "-trt");
                                let has_trt = backend_assets.iter().any(|a| a.id == trt_id);
                                ui.container(
                                    cpui::Style::column()
                                        .w_fill()
                                        .p(10)
                                        .gap(6)
                                        .bg(t.accent.alpha(0.10))
                                        .border(1, t.accent.alpha(0.45))
                                        .rounded(t.radius),
                                )
                                .children(|ui| {
                                    ui.text(
                                        tr_ui(lang, "gpu_tip:title")
                                            .replace("{gpu}", &rec.gpu_name),
                                    )
                                    .selectable()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(t.accent);
                                    ui.text(
                                        tr_ui(lang, "gpu_tip:desc")
                                            .replace("{backend}", &rec.current_backend),
                                    )
                                    .selectable()
                                    .text_size(11.5)
                                    .muted();
                                    ui.flow().gap(6).w_fill().children(|ui| {
                                        if ui
                                            .button(tr_ui(lang, "gpu_tip:select_cuda"))
                                            .small()
                                            .primary()
                                            .disabled(dl.running)
                                            .clicked()
                                        {
                                            dl.selected_katago_asset_id =
                                                rec.suggested_asset_id.to_string();
                                            dl.selected_model_id =
                                                rec.suggested_model_id.to_string();
                                            dl.force_overwrite_binary = true;
                                            dl.last_error = None;
                                            dl.last_summary = Some(
                                                tr_ui(lang, "gpu_tip:selected_msg")
                                                    .replace("{backend}", "CUDA 12.8"),
                                            );
                                        }
                                        if has_trt
                                            && ui
                                                .button(tr_ui(lang, "gpu_tip:select_trt"))
                                                .small()
                                                .disabled(dl.running)
                                                .clicked()
                                        {
                                            dl.selected_katago_asset_id = trt_id;
                                            dl.selected_model_id =
                                                rec.suggested_model_id.to_string();
                                            dl.force_overwrite_binary = true;
                                            dl.last_error = None;
                                            dl.last_summary = Some(
                                                tr_ui(lang, "gpu_tip:selected_msg")
                                                    .replace("{backend}", "TensorRT 10.9"),
                                            );
                                        }
                                        if ui
                                            .button(tr_ui(lang, "gpu_tip:dismiss"))
                                            .small()
                                            .ghost()
                                            .clicked()
                                        {
                                            ctrl.config.ui_state.dismiss_gpu_accel_tip = true;
                                            ctrl.persist_config();
                                        }
                                    });
                                });
                            }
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
                                    ui.text(tr_ui(lang, "engine_download")).selectable()
                                        .text_sm()
                                        .font_semibold();
                                    ui.spacer();
                                    // M5-38: refresh the newest training-network list
                                    // from katagotraining.org in the background.
                                    if dl.fetch_running {
                                        ui.text(tr_ui(lang, "engine:fetching")).selectable()
                                            .text_size(11.0)
                                            .muted();
                                    } else if ui
                                        .button(tr_ui(lang, "engine:fetch-list"))
                                        .small()
                                        .clicked()
                                    {
                                        dl.fetch_requested = true;
                                    }
                                    ui.text(tr_ui(lang, "dl:mirror-note")).selectable()
                                        .text_size(11.0)
                                        .muted()
                                        .tooltip(tr_ui(lang, "dl:mirror-tip"));
                                });
                                // M5-38: fetched network names, shown for reference
                                // (install stays on the verified built-in catalog).
                                if !dl.remote_models.is_empty() {
                                    let names = dl.remote_models.join(", ");
                                    ui.text(format!(
                                        "{}: {}",
                                        tr_ui(lang, "engine:remote-newest"),
                                        names
                                    )).selectable()
                                    .text_size(11.0)
                                    .muted()
                                    .truncate()
                                    .tooltip(&names);
                                }
                                if !backend_options.is_empty() {
                                    ui.row().gap(8).w_fill().items_center().children(|ui| {
                                        ui.text(tr_ui(lang, "engine:backend_label"))
                                            .selectable()
                                            .text_sm()
                                            .w(lw - 12.0);
                                        let mut picked = dl.selected_katago_asset_id.clone();
                                        ui.select(&mut picked, &backend_options)
                                            .w_fill()
                                            .disabled(dl.running);
                                        if picked != dl.selected_katago_asset_id {
                                            dl.selected_katago_asset_id = picked;
                                            dl.force_overwrite_binary = true;
                                        }
                                    });
                                }
                                // Label width `lw - 12` + 12px card padding = `lw`, aligning
                                // the dropdown cleanly with the form inputs above and below.
                                ui.row().gap(8).w_fill().items_center().children(|ui| {
                                    ui.text(tr_ui(lang, "main_model")).selectable().text_sm().w(lw - 12.0);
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
                                        tr_ui(lang, "include_human_model"),
                                    )
                                    .disabled(dl.running);
                                    dl.include_human_model = include_human;
                                    ui.spacer();
                                    if dl.running {
                                        if ui
                                            .button(tr_ui(lang, "cancel_download"))
                                            .small()
                                            .clicked()
                                        {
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
                                    ui.text(format_download_status(p, lang)).selectable()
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
                                    ui.text(err.clone()).selectable()
                                        .text_size(11.0)
                                        .text_color(t.danger)
                                        .truncate();
                                } else if let Some(summary) = &dl.last_summary {
                                    ui.text(summary.clone()).selectable()
                                        .text_size(11.0)
                                        .text_color(t.success)
                                        .truncate();
                                }
                            });
                        });
                    }
                }
                if draft.backend != 3 {
                    ui.separator();
                    ui.row().gap(8).w_fill().items_center().children(|ui| {
                        ui.text(tr_ui(lang, "max_visits"))
                            .selectable()
                            .text_sm()
                            .w(lw)
                            .tooltip(tr_ui(lang, "settings:max_visits_tip"));
                        let mut visits = draft.visits as i64;
                        ui.number_input(&mut visits, 1..=1_000_000)
                            .w_fill()
                            .tooltip(tr_ui(lang, "settings:max_visits_tip"));
                        draft.visits = visits.clamp(1, 1_000_000) as u32;
                    });
                    ui.row().gap(8).w_fill().items_center().children(|ui| {
                        ui.text(tr_ui(lang, "fast_visits"))
                            .selectable()
                            .text_sm()
                            .w(lw)
                            .tooltip(tr_ui(lang, "settings:fast_visits_tip"));
                        let mut fast = draft.fast_visits as i64;
                        ui.number_input(&mut fast, 1..=100_000)
                            .w_fill()
                            .tooltip(tr_ui(lang, "settings:fast_visits_tip"));
                        draft.fast_visits = fast.clamp(1, 100_000) as u32;
                    });
                    ui.row().gap(8).w_fill().items_center().children(|ui| {
                        ui.text(tr_ui(lang, "max_time_s"))
                            .selectable()
                            .text_sm()
                            .w(lw)
                            .tooltip(tr_ui(lang, "settings:max_time_tip"));
                        let mut max_time = draft.max_time as f32;
                        ui.number_input(&mut max_time, 1.0..=600.0)
                            .decimals(1)
                            .w_fill()
                            .tooltip(tr_ui(lang, "settings:max_time_tip"));
                        draft.max_time = max_time as f64;
                    });
                    ui.row().gap(8).w_fill().items_center().children(|ui| {
                        ui.text(tr_ui(lang, "wide_root_noise"))
                            .selectable()
                            .text_sm()
                            .w(lw)
                            .tooltip(tr_ui(lang, "settings:wide_root_noise_tip"));
                        let mut noise = draft.wide_root_noise as f32;
                        ui.number_input(&mut noise, 0.0..=1.0)
                            .decimals(3)
                            .w_fill()
                            .tooltip(tr_ui(lang, "settings:wide_root_noise_tip"));
                        draft.wide_root_noise = noise as f64;
                    });
                }
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    if ui
                        .button(tr_ui(lang, "auto_detect"))
                        .tooltip(tr_ui(lang, "engine:autodetect-tip"))
                        .clicked()
                    {
                        redetect = true;
                    }
                    ui.spacer();
                    if ui.button(tr_ui(lang, "cancel")).clicked() {
                        cancelled = true;
                        ui.close_dialog(DLG_ENGINE);
                    }
                    if submit_save
                        || ui
                            .button(tr_ui(lang, "save_and_restart"))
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
                            // General tab: keep whatever backend is configured.
                            3 => config.backend.clone(),
                            _ => "local".to_string(),
                        };
                        ctrl.dispatch(UserAction::UpdateEngineConfig(config));
                        // M9-24: General-tab fields persist into config.general /
                        // ui_state, and debug_level toggles the engine query log.
                        let general = &mut ctrl.config.general;
                        general.anim_pv_time = draft.anim_pv_time.max(0.02);
                        general.anim_pv_moves = draft.anim_pv_moves.clamp(1, 500);
                        general.load_fast_analysis = draft.load_fast_analysis;
                        general.load_sgf_rewind = draft.load_sgf_rewind;
                        general.debug_level = draft.debug_level.clamp(0, 3);
                        ctrl.config.ui_state.restoresize = draft.restoresize;
                        kata_engine::debug_log::set_engine_log_enabled(general.debug_level > 0);
                        ctrl.persist_config();
                        ui.close_dialog(DLG_ENGINE);
                    }
                });
            });
            if let Some((id, name)) = confirm_delete_profile {
                state.modals.pending_confirm = Some(
                    crate::views::modals::tree_zoom::ConfirmAction::DeleteEngineProfile {
                        id,
                        name,
                    },
                );
                state.modals.request(ModalId::Confirm);
            }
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
                    detect_local_engine_file(&["KATAGO_MODEL"], &["bin.gz", "txt.gz"], &["human"])
                    && d.model.trim().is_empty()
                {
                    d.model = found;
                    d.model_autofilled = true;
                }
                if let Some(found) = detect_local_engine_file(
                    &["KATAGO_HUMAN_MODEL"],
                    &["humanv0.bin.gz", "humanlike.bin.gz", "human_SL.bin"],
                    &[],
                ) && d.human_model.trim().is_empty()
                {
                    d.human_model = found;
                    d.human_autofilled = true;
                }
                if let Some(found) = detect_local_engine_file(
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
    if ui.dialog_dismissed(DLG_ENGINE) {
        state.modals.settings.engine = EngineDraft::default();
    }
}

fn localize_choice_label(lang: Lang, raw: &str) -> String {
    if let Some(num) = raw.strip_suffix('k')
        && num.parse::<u32>().is_ok()
    {
        return format!("{num}{}", kata_core::tr(lang, "strength:kyu"));
    }
    if let Some(num) = raw.strip_suffix('d')
        && num.parse::<u32>().is_ok()
    {
        return format!("{num}{}", kata_core::tr(lang, "strength:dan"));
    }
    if let Some(rest) = raw.strip_prefix("W+") {
        return format!("{}+{rest}", kata_core::tr(lang, "short color W"));
    }
    if let Some(rest) = raw.strip_prefix("B+") {
        return format!("{}+{rest}", kata_core::tr(lang, "short color B"));
    }
    raw.to_string()
}

fn ai_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    ui.dialog(DLG_AI)
        .title(tr_key(lang, "menu:aisettings"))
        .children(|ui| {
            // Build the strategy list from the registry metadata (dynamic!).
            let metadata = ctrl.ai_registry.list_metadata();
            let active_ai_colors: Vec<Color> = [Color::Black, Color::White]
                .into_iter()
                .filter(|&c| ctrl.game.player_info(c).is_ai())
                .collect();
            let has_human_model = !ctrl.config.engine.humanlike_model.trim().is_empty()
                || kata_engine::local::env_file_override(&["KATAGO_HUMAN_MODEL"]).is_some();
            let draft = &mut state.modals.settings.ai;
            if metadata.is_empty() {
                ui.text(tr_ui(lang, "no_tunable_params")).selectable().text_sm().muted();
                ui.row().gap(8).w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "close")).primary().clicked() {
                        ui.close_dialog(DLG_AI);
                    }
                });
                return;
            }
            let options: Vec<(String, String)> = metadata
                .iter()
                .map(|m| (m.key.to_string(), kata_core::tr(lang, m.key)))
                .collect();
            let lw = if lang.is_cjk() { 88.0 } else { 104.0 };
            let t = ui.theme();
            let body_max_h = super::dialog_scroll_max_h(ui, 560.0, 170.0);
            ui.column().gap(10).w_fill().max_h(body_max_h).children(|ui| {
                // Strategy selector row.
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_key(lang, "aistrategy")).selectable().text_sm().w(lw);
                    let mut selected = draft.selected.clone();
                    ui.select(&mut selected, &options).w_fill();
                    draft.selected = selected;
                });
                // Live estimated rank readout (+ missing human model badge).
                let selected_meta = metadata.iter().find(|m| m.key == draft.selected);
                let settings = ai_settings_of(ctrl, draft);
                let rank = ctrl
                    .ai_registry
                    .estimate_rank(&draft.selected, &settings)
                    .map(|r| kata_ai::format_rank_label(r, lang))
                    .unwrap_or_else(|| "-".to_string());
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(tr_key(lang, "estimated strength")).selectable().text_sm().w(lw);
                    crate::cpui_compat::badge_pill(ui, &rank, t.accent, t.foreground);
                    if selected_meta.is_some_and(|m| m.uses_human_model) && !has_human_model {
                        crate::cpui_compat::badge_pill(
                            ui,
                            &tr_ui(lang, "needs_human_model"),
                            cpui::Color::hex(0xD97706),
                            t.foreground,
                        );
                    }
                });
                // Localized strategy explanation card.
                let help_key = draft.selected.replacen("ai:", "aihelp:", 1);
                let help_text = kata_core::tr(lang, &help_key);
                if help_text != help_key {
                    ui.container(
                        cpui::Style::column()
                            .w_fill()
                            .p(10)
                            .bg(t.background)
                            .border(1, t.border)
                            .rounded(t.radius),
                    )
                    .children(|ui| {
                        ui.text(help_text).selectable().text_size(11.5).muted();
                    });
                }
                // Parameters card (key properties sorted first, scrollable > 4).
                if let Some(meta) = selected_meta {
                    let mut sorted_params: Vec<&ParamSpec> = meta.params.iter().collect();
                    sorted_params.sort_by_key(|p| !p.is_key_property);
                    ui.container(
                        cpui::Style::column()
                            .w_fill()
                            .p(12)
                            .gap(10)
                            .bg(t.background)
                            .border(1, t.border)
                            .rounded(t.radius_lg),
                    )
                    .children(|ui| {
                        ui.row().w_fill().items_center().children(|ui| {
                            ui.text(tr_ui(lang, "strength_params")).selectable()
                                .text_sm()
                                .font_semibold();
                            ui.spacer();
                            if sorted_params.is_empty() {
                                ui.text(tr_ui(lang, "no_tunable_params")).selectable()
                                    .text_size(11.0)
                                    .muted();
                            }
                        });
                        if sorted_params.is_empty() {
                            ui.text(tr_ui(lang, "empty_params_note")).selectable()
                                .text_size(11.5)
                                .muted();
                        } else {
                            ui.key(meta.key, |ui| {
                                if sorted_params.len() > 4 {
                                    ui.scroll().w_fill().h(220.0).gap(10).children(|ui| {
                                        for param in &sorted_params {
                                            ui.key(param.key, |ui| {
                                                param_row(ui, draft, meta.key, param, lang);
                                            });
                                        }
                                    });
                                } else {
                                    ui.column().gap(10).w_fill().children(|ui| {
                                        for param in &sorted_params {
                                            ui.key(param.key, |ui| {
                                                param_row(ui, draft, meta.key, param, lang);
                                            });
                                        }
                                    });
                                }
                            });
                        }
                    });
                }
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    if !active_ai_colors.is_empty() {
                        ui.checkbox(&mut draft.apply_to_ai_players, tr_ui(lang, "apply_to_ai"));
                    }
                    ui.spacer();
                    if ui.button(tr_ui(lang, "cancel")).clicked() {
                        ui.close_dialog(DLG_AI);
                    }
                    if ui
                        .button(tr_key(lang, "update ai settings"))
                        .primary()
                        .clicked()
                    {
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
                        if draft.apply_to_ai_players && !active_ai_colors.is_empty() {
                            for color in &active_ai_colors {
                                let info = ctrl.game.player_info_mut(*color);
                                info.subtype = draft.selected.clone();
                                info.calculated_rank = None;
                            }
                            ctrl.bump_board();
                        }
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
/// control must not reset int-valued params like `pda` / `kyu_rank`).
fn json_eq(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-9,
        _ => a == b,
    }
}

fn param_row(ui: &mut Ui<'_>, draft: &mut AiDraft, strategy: &str, param: &ParamSpec, lang: Lang) {
    render_ai_param_row(ui, &mut draft.values, strategy, param, lang);
}

pub(super) fn render_ai_param_row(
    ui: &mut Ui<'_>,
    values: &mut BTreeMap<String, serde_json::Value>,
    strategy: &str,
    param: &ParamSpec,
    lang: Lang,
) {
    let key = format!("{strategy}/{}", param.key);
    let label = kata_core::tr(lang, param.label_key);
    match &param.kind {
        ParamKind::Bool => {
            let mut value = values
                .get(&key)
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            ui.switch(&mut value, &label);
            values.insert(key, serde_json::json!(value));
        }
        ParamKind::Float { min, max, step } => {
            let mut value = values
                .get(&key)
                .and_then(|v| v.as_f64())
                .unwrap_or(param.default.as_f64().unwrap_or(*min))
                as f32;
            let range_tip = format!("{min:.2}–{max:.2}");
            ui.row().gap(8).w_fill().items_center().children(|ui| {
                ui.text(label).selectable().text_sm().w(116.0).tooltip(range_tip);
                ui.slider(&mut value, (*min as f32)..=(*max as f32))
                    .step(*step as f32)
                    .w_fill();
                ui.row().w(64.0).justify_end().children(|ui| {
                    ui.text(format!("{value:.2}")).selectable().text_sm().mono();
                });
            });
            values.insert(key, serde_json::json!(value as f64));
        }
        ParamKind::Int { min, max, step } => {
            let mut value = values
                .get(&key)
                .and_then(|v| v.as_f64())
                .unwrap_or_else(|| param.default.as_f64().unwrap_or(*min as f64))
                as i64;
            let mut slider_val = value as f32;
            let range_tip = format!("{min}–{max}");
            ui.row().gap(8).w_fill().items_center().children(|ui| {
                ui.text(label).selectable().text_sm().w(116.0).tooltip(range_tip);
                ui.slider(&mut slider_val, (*min as f32)..=(*max as f32))
                    .step((*step).max(1) as f32)
                    .w_fill();
                value = (slider_val.round() as i64).clamp(*min, *max);
                ui.row().w(64.0).justify_end().children(|ui| {
                    ui.text(format!("{value}")).selectable().text_sm().mono();
                });
            });
            values.insert(key, serde_json::json!(value));
        }
        ParamKind::Choice(options) => {
            let current = values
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
            if options.len() >= 2 {
                let mut slider_val = index as f32;
                let max_idx = (options.len() - 1) as f32;
                let mut selection = index;
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(label).selectable().text_sm().w(116.0);
                    ui.slider(&mut slider_val, 0.0..=max_idx).step(1.0).w_fill();
                    selection = (slider_val.round() as usize).min(options.len() - 1);
                    let readout = localize_choice_label(lang, &options[selection].1);
                    ui.row().w(64.0).justify_end().children(|ui| {
                        ui.text(readout).selectable().text_sm().mono();
                    });
                });
                if let Some(v) = option_values.get(selection) {
                    values.insert(key, v.clone());
                }
            } else {
                let readout = options
                    .first()
                    .map(|(_, l)| localize_choice_label(lang, l))
                    .unwrap_or_default();
                ui.row().gap(8).w_fill().items_center().children(|ui| {
                    ui.text(label).selectable().text_sm().w(116.0);
                    ui.spacer();
                    ui.text(readout).selectable().text_sm().mono();
                });
                if let Some(v) = option_values.first() {
                    values.insert(key, v.clone());
                }
            }
        }
    }
}

fn teacher_dialog(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    ui.dialog(DLG_TEACHER)
        .title(tr_key(lang, "menu:teachsettings"))
        .children(|ui| {
            let draft = &mut state.modals.settings.teacher;
            ui.column().gap(10).w_fill().children(|ui| {
                let body_max_h = super::dialog_scroll_max_h(ui, 480.0, 175.0);
                ui.scroll().w_fill().max_h(body_max_h).pr(10).gap(6).children(|ui| {
                    ui.text(tr_ui(lang, "eval_thresholds_hdr")).selectable()
                        .text_sm()
                        .font_semibold();
                    // Compact single-row per tier keyed by index so all 6 tiers +
                    // extra controls fit cleanly without clipping the footer.
                    let len = draft.thresholds.len();
                    for i in 0..len {
                        ui.key(i, |ui| {
                            ui.row().gap(6).w_fill().items_center().children(|ui| {
                                ui.text(format!("{}{}", tr_ui(lang, "tier"), i + 1)).selectable()
                                    .text_sm()
                                    .w(34.0);
                                let mut value = draft.thresholds[i] as f32;
                                ui.slider(&mut value, 0.0..=20.0).step(0.5).w_fill();
                                draft.thresholds[i] = value as f64;
                                ui.text(format!("{value:>4.1}")).selectable().text_sm().mono().w(34.0);
                                let mut prompts =
                                    draft.undo_prompts.get(i).copied().unwrap_or(0.0) as f32;
                                ui.number_input(&mut prompts, 0.0..=3.0).decimals(1).w(68);
                                if i < draft.undo_prompts.len() {
                                    draft.undo_prompts[i] = prompts as f64;
                                }
                                let mut dots = draft.show_dots.get(i).copied().unwrap_or(true);
                                ui.checkbox(&mut dots, tr_ui(lang, "dot_short"));
                                if i < draft.show_dots.len() {
                                    draft.show_dots[i] = dots;
                                }
                                let mut feedback =
                                    draft.save_feedback.get(i).copied().unwrap_or(true);
                                ui.checkbox(&mut feedback, tr_ui(lang, "feedback_short"));
                                if i < draft.save_feedback.len() {
                                    draft.save_feedback[i] = feedback;
                                }
                            });
                        });
                    }
                    ui.separator();
                    ui.row().gap(8).w_fill().items_center().children(|ui| {
                        ui.text(tr_ui(lang, "show_last_n")).selectable().text_sm().w(148.0);
                        let mut last = draft.eval_show_last as i64;
                        ui.number_input(&mut last, 1..=100).w_fill();
                        draft.eval_show_last = last.clamp(1, 100) as usize;
                    });
                    let mut show_ai = draft.eval_show_ai;
                    ui.switch(&mut show_ai, tr_ui(lang, "eval_show_ai"));
                    draft.eval_show_ai = show_ai;
                    let displays = [
                        (TopMoveDisplay::Winrate, top_move_display_label(lang, TopMoveDisplay::Winrate)),
                        (TopMoveDisplay::Score, top_move_display_label(lang, TopMoveDisplay::Score)),
                        (
                            TopMoveDisplay::DeltaScore,
                            top_move_display_label(lang, TopMoveDisplay::DeltaScore),
                        ),
                        (
                            TopMoveDisplay::DeltaWinrate,
                            top_move_display_label(lang, TopMoveDisplay::DeltaWinrate),
                        ),
                        (TopMoveDisplay::Visits, top_move_display_label(lang, TopMoveDisplay::Visits)),
                    ];
                    ui.column().w_fill().gap(6).children(|ui| {
                        let section_tip = tr_ui(lang, "top_move:section_tip");
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            ui.text(tr_ui(lang, "top_move:label"))
                                .selectable()
                                .text_sm()
                                .font_medium()
                                .tooltip(section_tip.as_str());
                            ui.text(
                                tr_ui(lang, "top_move:max3_hint")
                                    .replace("{count}", &draft.top_move_displays.len().to_string()),
                            )
                            .selectable()
                            .text_sm()
                            .muted()
                            .tooltip(section_tip.as_str());
                        });
                        ui.flow().w_fill().gap(10).children(|ui| {
                            let at_limit = draft.top_move_displays.len() >= 3;
                            for (metric, label) in &displays {
                                ui.key(*metric, |ui| {
                                    let was_checked = draft.top_move_displays.contains(metric);
                                    let mut checked = was_checked;
                                    let mut tip = top_move_display_tip(lang, *metric);
                                    if !was_checked && at_limit {
                                        tip.push_str(&tr_ui(lang, "top_move:tip_limit_suffix"));
                                    }
                                    ui.checkbox(&mut checked, label.as_str())
                                        .tooltip(tip.as_str());
                                    if checked != was_checked {
                                        toggle_top_move_display(
                                            &mut draft.top_move_displays,
                                            *metric,
                                            checked,
                                        );
                                    }
                                });
                            }
                        });
                        render_top_move_order_panel(ui, lang, &mut draft.top_move_displays);
                    });
                    ui.row().gap(12).w_fill().items_center().children(|ui| {
                        let mut save_analysis = draft.save_analysis;
                        ui.checkbox(&mut save_analysis, tr_ui(lang, "save_analysis"));
                        draft.save_analysis = save_analysis;
                        let mut save_marks = draft.save_marks;
                        ui.checkbox(&mut save_marks, tr_ui(lang, "save_marks"));
                        draft.save_marks = save_marks;
                    });
                    // M9-19: evaluation colour theme + remaining trainer
                    // toggles (upstream popups.kv teacher settings).
                    ui.separator();
                    let themes = [
                        (0usize, tr_ui(lang, "teacher:theme-default")),
                        (1, tr_ui(lang, "teacher:theme-colourblind")),
                    ];
                    ui.row().gap(8).w_fill().items_center().children(|ui| {
                        ui.text(tr_ui(lang, "teacher:theme")).selectable().text_sm().w(120.0);
                        let mut theme = draft.theme_index;
                        ui.select(&mut theme, &themes).w_fill();
                        draft.theme_index = theme;
                    });
                    ui.row().gap(8).w_fill().items_center().children(|ui| {
                        ui.text(tr_ui(lang, "teacher:low_visits")).selectable()
                            .text_sm()
                            .w(120.0);
                        let mut low = draft.low_visits as i64;
                        ui.number_input(&mut low, 0..=10_000).w_fill();
                        draft.low_visits = low.clamp(0, 10_000) as u32;
                    });
                    let mut extra_precision = draft.extra_precision;
                    ui.switch(&mut extra_precision, tr_ui(lang, "teacher:extra_precision"));
                    draft.extra_precision = extra_precision;
                    let mut show_move_numbers = draft.show_move_numbers;
                    ui.switch(
                        &mut show_move_numbers,
                        tr_ui(lang, "teacher:show_move_numbers"),
                    );
                    draft.show_move_numbers = show_move_numbers;
                    let mut lock_ai = draft.lock_ai;
                    ui.switch(&mut lock_ai, tr_ui(lang, "teacher:lock_ai"));
                    draft.lock_ai = lock_ai;
                });
                ui.row().gap(8).w_fill().justify_end().children(|ui| {
                    if ui.button(tr_ui(lang, "cancel")).clicked() {
                        ui.close_dialog(DLG_TEACHER);
                    }
                    if ui.button(tr_ui(lang, "save")).primary().clicked() {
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
                        trainer.set_top_move_displays(&draft.top_move_displays);
                        // M9-19: only the two upstream theme strings are legal
                        // (`Config::migrate` resets anything else).
                        trainer.theme = if draft.theme_index == 1 {
                            "theme:red-green-colourblind".to_string()
                        } else {
                            "theme:normal".to_string()
                        };
                        trainer.low_visits = draft.low_visits;
                        trainer.extra_precision = draft.extra_precision;
                        trainer.show_move_numbers = draft.show_move_numbers;
                        trainer.lock_ai = draft.lock_ai;
                        ctrl.show_move_numbers = draft.show_move_numbers;
                        ctrl.persist_config();
                        ctrl.bump_board();
                        ui.close_dialog(DLG_TEACHER);
                    }
                });
            });
        });
}

fn toggle_top_move_display(
    displays: &mut Vec<TopMoveDisplay>,
    metric: TopMoveDisplay,
    checked: bool,
) {
    if checked {
        if !displays.contains(&metric) {
            if displays.len() >= 3 {
                displays.truncate(2);
            }
            displays.push(metric);
        }
    } else {
        displays.retain(|m| *m != metric);
    }
}

fn top_move_display_label(lang: Lang, metric: TopMoveDisplay) -> String {
    match metric {
        TopMoveDisplay::Winrate => tr_key(lang, "top_move_winrate"),
        TopMoveDisplay::Score => tr_key(lang, "top_move_score"),
        TopMoveDisplay::DeltaScore => tr_key(lang, "top_move_delta_score"),
        TopMoveDisplay::DeltaWinrate => tr_key(lang, "top_move_delta_winrate"),
        TopMoveDisplay::Visits => tr_key(lang, "top_move_visits"),
        TopMoveDisplay::Nothing => tr_key(lang, "top_move_nothing"),
    }
}

fn top_move_display_tip(lang: Lang, metric: TopMoveDisplay) -> String {
    match metric {
        TopMoveDisplay::Winrate => tr_ui(lang, "top_move:tip_winrate"),
        TopMoveDisplay::Score => tr_ui(lang, "top_move:tip_score"),
        TopMoveDisplay::DeltaScore => tr_ui(lang, "top_move:tip_delta_score"),
        TopMoveDisplay::DeltaWinrate => tr_ui(lang, "top_move:tip_delta_winrate"),
        TopMoveDisplay::Visits => tr_ui(lang, "top_move:tip_visits"),
        TopMoveDisplay::Nothing => tr_ui(lang, "top_move:section_tip"),
    }
}

fn top_move_sample_text(metric: TopMoveDisplay) -> &'static str {
    match metric {
        TopMoveDisplay::Winrate => "62.5%",
        TopMoveDisplay::Score => "+1.8",
        TopMoveDisplay::DeltaScore => "-0.2",
        TopMoveDisplay::DeltaWinrate => "-0.4%",
        TopMoveDisplay::Visits => "380",
        TopMoveDisplay::Nothing => "",
    }
}

pub(crate) fn render_top_move_order_panel(
    ui: &mut Ui<'_>,
    lang: Lang,
    displays: &mut Vec<TopMoveDisplay>,
) {
    let t = ui.theme();
    let card_style = Style::row()
        .w_fill()
        .gap(10)
        .p(8)
        .items_center()
        .bg(t.muted)
        .border(1, t.border)
        .rounded(t.radius);
    let accent = t.accent;
    let accent_soft = t.accent.alpha(0.14);
    let surface = t.surface;
    let border = t.border;
    let muted_fg = t.muted_foreground;
    let radius_sm = t.radius_sm;
    let remove_label = tr_ui(lang, "top_move:remove");
    let preview_label = tr_ui(lang, "top_move:preview");
    let empty_hint = tr_ui(lang, "top_move:empty_hint");

    ui.container(card_style).children(|ui| {
        ui.column().w_fill().gap(4).children(|ui| {
            if displays.is_empty() {
                let (_, empty_resp) = ui
                    .container(
                        Style::row()
                            .w_fill()
                            .min_h(64)
                            .items_center()
                            .justify_center(),
                    )
                    .children_with_response(|ui| {
                        ui.text(empty_hint).text_sm().muted();
                    });
                ui.tooltip(&empty_resp, tr_ui(lang, "top_move:section_tip"));
            } else {
                let order_snapshot: Vec<TopMoveDisplay> = displays.clone();
                let mut pending_remove: Option<TopMoveDisplay> = None;
                ui.reorderable(displays.as_mut_slice(), |m| *m)
                    .w_fill()
                    .gap(4)
                    .show(|ui, metric, resp| {
                        let slot = order_snapshot
                            .iter()
                            .position(|m| m == metric)
                            .map(|i| i + 1)
                            .unwrap_or(1);
                        let label = top_move_display_label(lang, *metric);
                        let border_col = if resp.hovered() || resp.pressed() {
                            accent
                        } else {
                            border
                        };
                        let row_style = Style::row()
                            .w_fill()
                            .h(30)
                            .px(8)
                            .gap(6)
                            .items_center()
                            .bg(surface)
                            .border(1, border_col)
                            .rounded(radius_sm);
                        ui.container(row_style).children(|ui| {
                            ui.icon(IconName::GripVertical)
                                .size(14)
                                .text_color(muted_fg);
                            ui.container(
                                Style::row()
                                    .w(18)
                                    .h(18)
                                    .items_center()
                                    .justify_center()
                                    .bg(accent_soft)
                                    .rounded(9.0),
                            )
                            .children(|ui| {
                                ui.text(format!("{slot}"))
                                    .text_size(11.0)
                                    .font_bold()
                                    .text_color(accent);
                            });
                            ui.text(label.as_str())
                                .text_sm()
                                .font_medium()
                                .truncate();
                            ui.spacer();
                            if ui
                                .button(remove_label.as_str())
                                .icon(IconName::Close)
                                .icon_only()
                                .ghost()
                                .small()
                                .tooltip(remove_label.as_str())
                                .clicked()
                            {
                                pending_remove = Some(*metric);
                            }
                        });
                        if !ui.is_dragging() {
                            let row_tip = tr_ui(lang, "top_move:drag_row_tip")
                                .replace("{slot}", &slot.to_string())
                                .replace("{name}", &label);
                            ui.tooltip(resp, row_tip);
                        }
                    });
                if let Some(rm) = pending_remove {
                    displays.retain(|m| *m != rm);
                }
            }
        });
        let preview_items: Vec<TopMoveDisplay> = displays.clone();
        let preview_tip = if displays.is_empty() {
            tr_ui(lang, "top_move:preview_tip_empty")
        } else {
            let order = displays
                .iter()
                .map(|&m| top_move_display_label(lang, m))
                .collect::<Vec<_>>()
                .join(" / ");
            tr_ui(lang, "top_move:preview_tip").replace("{order}", &order)
        };
        let (_, preview_resp) = ui
            .container(Style::column().w(76.0).items_center().gap(3))
            .children_with_response(|ui| {
                ui.canvas(64.0, 64.0)
                    .pointer_events_none()
                    .paint(move |p| paint_top_move_preview(p, &preview_items));
                ui.text(preview_label).text_size(11.0).muted();
            });
        ui.tooltip(&preview_resp, preview_tip);
    });
}

fn fit_preview_line(
    p: &Painter<'_>,
    mut font: Font,
    text: &str,
    radius: f32,
    dy: f32,
) -> (Font, f32) {
    let max_w = 2.0 * (radius * radius - dy * dy).max(0.0).sqrt() * 0.92;
    let w = p.measure(font, text);
    if max_w > 0.0 && w > max_w {
        font.size = (font.size * (max_w / w)).max(6.2);
        (font, p.measure(font, text))
    } else {
        (font, w)
    }
}

fn paint_top_move_preview(p: &mut Painter<'_>, displays: &[TopMoveDisplay]) {
    let cx = 32.0;
    let cy = 32.0;
    let r = 24.0;
    // Warm wood square + thin intersection cross so the preview mirrors the board.
    p.rounded(
        Rect::new(0.0, 0.0, 64.0, 64.0),
        8.0,
        CpuiColor::hex(0xC8A165).alpha(0.28),
    );
    let grid = CpuiColor::hex(0x5A3F20).alpha(0.35);
    p.line((0.0, cy), (64.0, cy), 1.0, grid);
    p.line((cx, 0.0), (cx, 64.0), 1.0, grid);

    let green = CpuiColor::hex(0x16A34A);
    let mut disc = Path::new();
    disc.arc((cx, cy), r, 0.0, std::f32::consts::TAU);
    p.fill_path(&disc, FillRule::NonZero, green.alpha(0.86));

    let mut outer = Path::new();
    outer.arc((cx, cy), r + 2.2, 0.0, std::f32::consts::TAU);
    let dashes = [3.5, 2.5];
    p.stroke_path(&outer, StrokeStyle::new(1.5).dash(&dashes, 0.0), green);
    p.circle((cx, cy), r - 1.2, 1.0, green);

    let lines: Vec<&str> = displays
        .iter()
        .map(|&m| top_move_sample_text(m))
        .filter(|s| !s.is_empty())
        .collect();
    let white = CpuiColor::hex(0xFFFFFF);
    let mut draw_line = |base: Font, text: &str, dy: f32, alpha: f32| {
        let (font, w) = fit_preview_line(p, base, text, r, dy);
        p.text(
            font,
            (cx - w / 2.0, cy + dy - font.size * 0.60),
            text,
            white.alpha(alpha),
        );
    };
    match lines.as_slice() {
        [] => {}
        [l0] => {
            draw_line(Font::ui(13.5).bold(), l0, 0.0, 1.0);
        }
        [l0, l1] => {
            draw_line(Font::ui(12.5).bold(), l0, -7.0, 1.0);
            draw_line(Font::ui(10.5), l1, 8.5, 0.88);
        }
        [l0, l1, l2, ..] => {
            draw_line(Font::ui(10.8).bold(), l0, -12.0, 1.0);
            draw_line(Font::ui(10.0), l1, 0.5, 0.92);
            draw_line(Font::ui(9.2), l2, 12.5, 0.84);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{SettingsDrafts, localize_choice_label, pick_matching_filename};
    use crate::controller::AppController;
    use kata_core::{Color, Config, Lang, PlayerType};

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

    #[test]
    fn sync_ai_defaults_to_calibrated_rank_and_reloads_on_reopen() {
        let ctrl = AppController::new(Config::default());
        let mut drafts = SettingsDrafts::default();
        drafts.sync_ai(&ctrl);
        assert_eq!(drafts.ai.selected, "ai:p:rank");
        assert!(!drafts.ai.apply_to_ai_players);
        assert_eq!(
            drafts.ai.values.get("ai:p:rank/kyu_rank"),
            Some(&serde_json::json!(4))
        );

        // Simulate cancelled edit followed by reopening the dialog.
        drafts
            .ai
            .values
            .insert("ai:p:rank/kyu_rank".to_string(), serde_json::json!(12));
        drafts.ai.selected = "ai:policy".to_string();
        drafts.sync_ai(&ctrl);
        assert_eq!(drafts.ai.selected, "ai:p:rank");
        assert_eq!(
            drafts.ai.values.get("ai:p:rank/kyu_rank"),
            Some(&serde_json::json!(4))
        );

        // Active non-default AI player takes priority and auto-checks apply.
        let mut ctrl_ai = AppController::new(Config::default());
        let white = ctrl_ai.game.player_info_mut(Color::White);
        white.player_type = PlayerType::Ai;
        white.subtype = "ai:simple".to_string();
        drafts.sync_ai(&ctrl_ai);
        assert_eq!(drafts.ai.selected, "ai:simple");
        assert!(drafts.ai.apply_to_ai_players);
    }

    #[test]
    fn localize_choice_label_formats_ranks_and_pda() {
        assert_eq!(localize_choice_label(Lang::ZhCn, "4k"), "4级");
        assert_eq!(localize_choice_label(Lang::ZhCn, "3d"), "3段");
        assert_eq!(localize_choice_label(Lang::ZhCn, "W+1.5"), "白+1.5");
        assert_eq!(localize_choice_label(Lang::ZhCn, "B+0.0"), "黑+0.0");
        assert_eq!(localize_choice_label(Lang::ZhTw, "4k"), "4級");
        assert_eq!(localize_choice_label(Lang::Jp, "4k"), "4級");
        assert_eq!(localize_choice_label(Lang::Jp, "3d"), "3段");
        assert_eq!(localize_choice_label(Lang::Ko, "4k"), "4급");
        assert_eq!(localize_choice_label(Lang::Ko, "3d"), "3단");
        assert_eq!(localize_choice_label(Lang::De, "4k"), "4k");
        assert_eq!(localize_choice_label(Lang::De, "W+1.5"), "W+1.5");
        assert_eq!(localize_choice_label(Lang::En, "4k"), "4k");
    }

    struct OrderPanelApp {
        displays: Vec<super::TopMoveDisplay>,
    }

    impl cpui::App for OrderPanelApp {
        fn ui(&mut self, ui: &mut cpui::Ui<'_>) {
            super::render_top_move_order_panel(ui, Lang::ZhCn, &mut self.displays);
        }
    }

    #[test]
    fn top_move_order_panel_supports_drag_reorder_and_remove() {
        use super::TopMoveDisplay as T;
        let base = std::time::Instant::now();
        let dt = |ms: u64| base + std::time::Duration::from_millis(ms);

        // 1. Drag row 0 (Winrate) down past row 2 (Visits) -> [Score, Visits, Winrate].
        {
            let mut app = OrderPanelApp {
                displays: vec![T::Winrate, T::Score, T::Visits],
            };
            let mut target = cpui::Offscreen::new(460.0, 160.0, 1.0).expect("offscreen");
            let mut ctx = cpui::Context::new(crate::theme::build_theme(false, 0x0D9488));
            ctx.input.time = Some(dt(0));
            for i in 0..2u64 {
                ctx.input.time = Some(dt(i * 16));
                ctx.frame(&mut target, &mut app);
            }

            // Press on row 0 center (y ≈ 24).
            ctx.input.time = Some(dt(40));
            ctx.input.pointer = Some((140.0, 24.0));
            ctx.input.pressed = true;
            ctx.input.down = true;
            ctx.input.released = false;
            ctx.frame(&mut target, &mut app);

            // Drag smoothly past row 2 center (y ≈ 92) so CPUI swaps through rows 1 & 2.
            ctx.input.pressed = false;
            for (step, y) in [32.0, 50.0, 68.0, 86.0, 100.0].into_iter().enumerate() {
                ctx.input.time = Some(dt(60 + step as u64 * 40));
                ctx.input.pointer = Some((140.0, y));
                ctx.frame(&mut target, &mut app);
            }

            // Release to drop.
            ctx.input.time = Some(dt(300));
            ctx.input.down = false;
            ctx.input.released = true;
            ctx.frame(&mut target, &mut app);
            ctx.input.released = false;
            ctx.input.time = Some(dt(340));
            ctx.frame(&mut target, &mut app);

            assert_eq!(app.displays, vec![T::Score, T::Visits, T::Winrate]);
        }

        // 2. Click remove [×] on row 1 (middle row) -> remaining custom order preserved.
        {
            let mut app = OrderPanelApp {
                displays: vec![T::Visits, T::Score, T::Winrate],
            };
            let mut target = cpui::Offscreen::new(460.0, 160.0, 1.0).expect("offscreen");
            let mut ctx = cpui::Context::new(crate::theme::build_theme(false, 0x0D9488));
            for i in 0..2u64 {
                ctx.input.time = Some(dt(i * 16));
                ctx.frame(&mut target, &mut app);
            }

            // Hover, press, release on row 1's right-side close button (x ≈ 344, y ≈ 58).
            ctx.input.time = Some(dt(40));
            ctx.input.pointer = Some((344.0, 58.0));
            ctx.frame(&mut target, &mut app);

            ctx.input.time = Some(dt(60));
            ctx.input.pressed = true;
            ctx.input.down = true;
            ctx.frame(&mut target, &mut app);

            ctx.input.time = Some(dt(90));
            ctx.input.pressed = false;
            ctx.input.down = false;
            ctx.input.released = true;
            ctx.frame(&mut target, &mut app);

            ctx.input.released = false;
            ctx.input.time = Some(dt(110));
            ctx.frame(&mut target, &mut app);

            assert_eq!(app.displays, vec![T::Visits, T::Winrate]);
        }
    }

    #[test]
    fn toggle_top_move_display_replaces_last_when_full() {
        use super::{TopMoveDisplay as T, toggle_top_move_display};
        let mut displays = Vec::new();
        toggle_top_move_display(&mut displays, T::Score, true);
        toggle_top_move_display(&mut displays, T::Winrate, true);
        toggle_top_move_display(&mut displays, T::Visits, true);
        assert_eq!(displays, vec![T::Score, T::Winrate, T::Visits]);

        // Checking an already-selected metric is a no-op.
        toggle_top_move_display(&mut displays, T::Winrate, true);
        assert_eq!(displays, vec![T::Score, T::Winrate, T::Visits]);

        // Checking a 4th metric replaces slot 3 while keeping slots 1 & 2 intact.
        toggle_top_move_display(&mut displays, T::DeltaScore, true);
        assert_eq!(displays, vec![T::Score, T::Winrate, T::DeltaScore]);

        // Checking another metric replaces the new slot 3.
        toggle_top_move_display(&mut displays, T::DeltaWinrate, true);
        assert_eq!(displays, vec![T::Score, T::Winrate, T::DeltaWinrate]);

        // Unchecking removes only that metric and preserves relative order.
        toggle_top_move_display(&mut displays, T::Winrate, false);
        assert_eq!(displays, vec![T::Score, T::DeltaWinrate]);
    }
}
