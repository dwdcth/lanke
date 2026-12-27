use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::error::CoreError;
use crate::i18n::Lang;
use crate::types::{BoardSize, Ruleset};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineBackend {
    Local,
    Remote,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TopMoveDisplay {
    #[serde(rename = "top_move_score")]
    Score,
    #[serde(rename = "top_move_delta_score")]
    DeltaScore,
    #[serde(rename = "top_move_winrate")]
    Winrate,
    #[serde(rename = "top_move_delta_winrate")]
    DeltaWinrate,
    #[serde(rename = "top_move_visits")]
    Visits,
    #[serde(rename = "top_move_nothing")]
    Nothing,
}

impl Default for TopMoveDisplay {
    fn default() -> Self {
        Self::DeltaScore
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineConfig {
    #[serde(default)]
    pub backend: String,
    #[serde(default)]
    pub katago: String,
    #[serde(default)]
    pub altcommand: String,
    #[serde(default)]
    pub remote_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub humanlike_model: String,
    #[serde(default)]
    pub config: String,
    #[serde(default = "default_max_visits")]
    pub max_visits: u32,
    #[serde(default = "default_fast_visits")]
    pub fast_visits: u32,
    #[serde(default = "default_max_time")]
    pub max_time: f64,
    #[serde(default = "default_wide_root_noise")]
    pub wide_root_noise: f64,
    #[serde(rename = "_enable_ownership", default = "default_true")]
    pub enable_ownership: bool,
    #[serde(default = "default_true")]
    pub allow_recovery: bool,
    /// Forward-compatible preservation of unknown upstream KaTrain engine keys.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

const fn default_max_visits() -> u32 { 500 }
const fn default_fast_visits() -> u32 { 25 }
const fn default_max_time() -> f64 { 8.0 }
const fn default_wide_root_noise() -> f64 { 0.04 }
const fn default_true() -> bool { true }

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            backend: String::new(),
            katago: String::new(),
            altcommand: String::new(),
            remote_url: String::new(),
            model: String::new(),
            humanlike_model: String::new(),
            config: String::new(),
            max_visits: 500,
            fast_visits: 25,
            max_time: 8.0,
            wide_root_noise: 0.04,
            enable_ownership: true,
            allow_recovery: true,
            extra: BTreeMap::new(),
        }
    }
}

impl EngineConfig {
    pub fn resolve_backend(&self) -> EngineBackend {
        match self.backend.trim().to_ascii_lowercase().as_str() {
            "local" => EngineBackend::Local,
            "remote" => EngineBackend::Remote,
            "custom" => EngineBackend::Custom,
            _ => {
                if !self.remote_url.trim().is_empty() {
                    EngineBackend::Remote
                } else if !self.altcommand.trim().is_empty() {
                    EngineBackend::Custom
                } else {
                    EngineBackend::Local
                }
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneralConfig {
    #[serde(default = "default_sgf_load")]
    pub sgf_load: String,
    #[serde(default = "default_sgf_save")]
    pub sgf_save: String,
    #[serde(default = "default_anim_pv_time")]
    pub anim_pv_time: f64,
    #[serde(default = "default_anim_pv_moves")]
    pub anim_pv_moves: usize,
    #[serde(default)]
    pub debug_level: i32,
    #[serde(default = "default_lang")]
    pub lang: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub load_fast_analysis: bool,
    #[serde(default = "default_true")]
    pub load_sgf_rewind: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

fn default_sgf_load() -> String { "~/Downloads".into() }
fn default_sgf_save() -> String { "./sgfout".into() }
const fn default_anim_pv_time() -> f64 { 0.5 }
const fn default_anim_pv_moves() -> usize { 100 }
fn default_lang() -> String { "zh-CN".into() }
fn default_version() -> String { "1.20.0".into() }

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            sgf_load: default_sgf_load(),
            sgf_save: default_sgf_save(),
            anim_pv_time: default_anim_pv_time(),
            anim_pv_moves: default_anim_pv_moves(),
            debug_level: 0,
            lang: default_lang(),
            version: default_version(),
            load_fast_analysis: false,
            load_sgf_rewind: true,
            extra: BTreeMap::new(),
        }
    }
}

impl GeneralConfig {
    pub fn parsed_lang(&self) -> Lang {
        Lang::parse(&self.lang)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimerConfig {
    #[serde(default = "default_byo_length")]
    pub byo_length: u32,
    #[serde(default = "default_byo_periods")]
    pub byo_periods: u32,
    #[serde(default)]
    pub minimal_use: u32,
    #[serde(default)]
    pub main_time: u32,
    #[serde(default = "default_true")]
    pub sound: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

const fn default_byo_length() -> u32 { 30 }
const fn default_byo_periods() -> u32 { 5 }

impl Default for TimerConfig {
    fn default() -> Self {
        Self {
            byo_length: 30,
            byo_periods: 5,
            minimal_use: 0,
            main_time: 0,
            sound: true,
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameConfig {
    #[serde(default = "default_size_str")]
    pub size: String,
    #[serde(default = "default_komi")]
    pub komi: f64,
    #[serde(default)]
    pub handicap: u8,
    #[serde(default = "default_rules")]
    pub rules: String,
    #[serde(default)]
    pub clear_cache: bool,
    #[serde(default = "default_setup_move")]
    pub setup_move: usize,
    #[serde(default = "default_setup_adv")]
    pub setup_advantage: f64,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

fn default_size_str() -> String { "19".into() }
const fn default_komi() -> f64 { 6.5 }
fn default_rules() -> String { "japanese".into() }
const fn default_setup_move() -> usize { 100 }
const fn default_setup_adv() -> f64 { 20.0 }

impl Default for GameConfig {
    fn default() -> Self {
        Self {
            size: default_size_str(),
            komi: default_komi(),
            handicap: 0,
            rules: default_rules(),
            clear_cache: false,
            setup_move: default_setup_move(),
            setup_advantage: default_setup_adv(),
            extra: BTreeMap::new(),
        }
    }
}

impl GameConfig {
    pub fn board_size(&self) -> BoardSize {
        BoardSize::parse_sgf(&self.size).unwrap_or_default()
    }

    pub fn ruleset(&self) -> Ruleset {
        Ruleset::parse(&self.rules)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrainerConfig {
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_undo_prompts")]
    pub num_undo_prompts: Vec<f64>,
    #[serde(default = "default_eval_thresholds")]
    pub eval_thresholds: Vec<f64>,
    #[serde(default = "default_save_feedback")]
    pub save_feedback: Vec<bool>,
    #[serde(default = "default_show_dots")]
    pub show_dots: Vec<bool>,
    #[serde(default)]
    pub extra_precision: bool,
    #[serde(default)]
    pub save_analysis: bool,
    #[serde(default)]
    pub save_marks: bool,
    #[serde(default = "default_low_visits")]
    pub low_visits: u32,
    #[serde(default = "default_eval_show_last")]
    pub eval_on_show_last: usize,
    #[serde(default)]
    pub show_move_numbers: bool,
    #[serde(default)]
    pub top_moves_show: TopMoveDisplay,
    #[serde(default = "default_top_secondary")]
    pub top_moves_show_secondary: TopMoveDisplay,
    #[serde(default = "default_true")]
    pub eval_show_ai: bool,
    #[serde(default)]
    pub lock_ai: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

fn default_theme() -> String { "theme:normal".into() }
fn default_undo_prompts() -> Vec<f64> { vec![1.0, 1.0, 1.0, 0.5, 0.0, 0.0] }
fn default_eval_thresholds() -> Vec<f64> { vec![12.0, 6.0, 3.0, 1.5, 0.5, 0.0] }
fn default_save_feedback() -> Vec<bool> { vec![true, true, true, true, false, false] }
fn default_show_dots() -> Vec<bool> { vec![true, true, true, true, true, true] }
const fn default_low_visits() -> u32 { 25 }
const fn default_eval_show_last() -> usize { 3 }
const fn default_top_secondary() -> TopMoveDisplay { TopMoveDisplay::Visits }

impl Default for TrainerConfig {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            num_undo_prompts: default_undo_prompts(),
            eval_thresholds: default_eval_thresholds(),
            save_feedback: default_save_feedback(),
            show_dots: default_show_dots(),
            extra_precision: false,
            save_analysis: false,
            save_marks: false,
            low_visits: default_low_visits(),
            eval_on_show_last: default_eval_show_last(),
            show_move_numbers: false,
            top_moves_show: TopMoveDisplay::DeltaScore,
            top_moves_show_secondary: TopMoveDisplay::Visits,
            eval_show_ai: true,
            lock_ai: false,
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AiConfig {
    #[serde(flatten)]
    pub strategies: BTreeMap<String, serde_json::Value>,
}

impl AiConfig {
    pub fn settings_for(&self, strategy_key: &str) -> serde_json::Value {
        self.strategies
            .get(strategy_key)
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModeOverlays {
    pub show_children: bool,
    pub eval: bool,
    pub hints: bool,
    pub policy: bool,
    pub ownership: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiStateConfig {
    #[serde(default = "default_true")]
    pub restoresize: bool,
    #[serde(default)]
    pub size: Vec<u32>,
    #[serde(default)]
    pub dark_mode: bool,
    #[serde(default = "default_accent_seed")]
    pub accent_seed: u32,
    #[serde(default = "default_play_overlays")]
    pub play_overlays: ModeOverlays,
    #[serde(default = "default_analyze_overlays")]
    pub analyze_overlays: ModeOverlays,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

const fn default_accent_seed() -> u32 { 0x0D9488 }
fn default_play_overlays() -> ModeOverlays {
    ModeOverlays {
        show_children: true,
        eval: false,
        hints: false,
        policy: false,
        ownership: false,
    }
}
fn default_analyze_overlays() -> ModeOverlays {
    ModeOverlays {
        show_children: true,
        eval: true,
        hints: true,
        policy: false,
        ownership: true,
    }
}

impl Default for UiStateConfig {
    fn default() -> Self {
        Self {
            restoresize: true,
            size: Vec::new(),
            dark_mode: false,
            accent_seed: default_accent_seed(),
            play_overlays: default_play_overlays(),
            analyze_overlays: default_analyze_overlays(),
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub engine: EngineConfig,
    #[serde(default)]
    pub general: GeneralConfig,
    #[serde(default)]
    pub timer: TimerConfig,
    #[serde(default)]
    pub game: GameConfig,
    #[serde(default)]
    pub trainer: TrainerConfig,
    #[serde(default)]
    pub ai: AiConfig,
    #[serde(default)]
    pub ui_state: UiStateConfig,
    /// Preserve unknown top-level sections from upstream KaTrain config.json (e.g. `contribute`).
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Config {
    /// Migrate legacy upstream KaTrain config fields (e.g. `ui_state.play.analysis_controls`).
    pub fn migrate(&mut self) {}
    pub fn default_config_path() -> PathBuf {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".katrain")
            .join("config.json")
    }

    pub fn load_from(path: &Path) -> Result<Self, CoreError> {
        let content = std::fs::read_to_string(path)?;
        Ok(serde_json::from_str(&content)?)
    }

    pub fn save_to(&self, path: &Path) -> Result<(), CoreError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(path, json)?;
        Ok(())
    }
}
