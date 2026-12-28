//! Upstream-Source: katrain/core/base_katrain.py + katrain/config.json
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TopMoveDisplay {
    #[serde(rename = "top_move_score")]
    Score,
    #[default]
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

const fn default_max_visits() -> u32 {
    500
}
const fn default_fast_visits() -> u32 {
    25
}
const fn default_max_time() -> f64 {
    8.0
}
const fn default_wide_root_noise() -> f64 {
    0.04
}
const fn default_true() -> bool {
    true
}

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
    #[serde(default = "default_true")]
    pub stone_sound: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

fn default_sgf_load() -> String {
    "~/Downloads".into()
}
fn default_sgf_save() -> String {
    "./sgfout".into()
}
const fn default_anim_pv_time() -> f64 {
    0.5
}
const fn default_anim_pv_moves() -> usize {
    100
}
fn default_lang() -> String {
    "zh-CN".into()
}
fn default_version() -> String {
    "1.20.0".into()
}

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
            stone_sound: true,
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

const fn default_byo_length() -> u32 {
    30
}
const fn default_byo_periods() -> u32 {
    5
}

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

fn default_size_str() -> String {
    "19".into()
}
const fn default_komi() -> f64 {
    6.5
}
fn default_rules() -> String {
    "japanese".into()
}
const fn default_setup_move() -> usize {
    100
}
const fn default_setup_adv() -> f64 {
    20.0
}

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

fn default_theme() -> String {
    "theme:normal".into()
}
fn default_undo_prompts() -> Vec<f64> {
    vec![1.0, 1.0, 1.0, 0.5, 0.0, 0.0]
}
fn default_eval_thresholds() -> Vec<f64> {
    vec![12.0, 6.0, 3.0, 1.5, 0.5, 0.0]
}
fn default_save_feedback() -> Vec<bool> {
    vec![true, true, true, true, false, false]
}
fn default_show_dots() -> Vec<bool> {
    vec![true, true, true, true, true, true]
}
const fn default_low_visits() -> u32 {
    25
}
const fn default_eval_show_last() -> usize {
    3
}
const fn default_top_secondary() -> TopMoveDisplay {
    TopMoveDisplay::Visits
}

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    #[serde(default = "default_ai_strategy")]
    pub ai_strategy: String,
    #[serde(default = "default_play_overlays")]
    pub play_overlays: ModeOverlays,
    #[serde(default = "default_analyze_overlays")]
    pub analyze_overlays: ModeOverlays,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

const fn default_accent_seed() -> u32 {
    0x0F766E
}
fn default_ai_strategy() -> String {
    "ai:default".into()
}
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
            ai_strategy: default_ai_strategy(),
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
    /// Migrate legacy upstream KaTrain config fields:
    /// - `ui_state.play.analysis_controls` / `ui_state.analyze.analysis_controls`
    ///   (kept in `extra` by serde) populate `play_overlays`/`analyze_overlays`;
    /// - default settings are filled in for all AI strategies.
    pub fn migrate(&mut self) {
        migrate_mode_overlays(
            &mut self.ui_state.extra,
            "play",
            &mut self.ui_state.play_overlays,
        );
        migrate_mode_overlays(
            &mut self.ui_state.extra,
            "analyze",
            &mut self.ui_state.analyze_overlays,
        );
        for (key, defaults) in ai_strategy_defaults() {
            self.ai
                .strategies
                .entry(key.to_string())
                .or_insert_with(|| defaults.clone());
        }
    }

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
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(path, json)?;
        Ok(())
    }
}

fn migrate_mode_overlays(
    extra: &mut BTreeMap<String, serde_json::Value>,
    mode_key: &str,
    overlays: &mut ModeOverlays,
) {
    let Some(serde_json::Value::Object(mode)) = extra.get_mut(mode_key) else {
        return;
    };
    let Some(serde_json::Value::Object(controls)) = mode.get_mut("analysis_controls") else {
        return;
    };
    let get_bool = |key: &str| controls.get(key).and_then(|v| v.as_bool());
    if let Some(v) = get_bool("show_children") {
        overlays.show_children = v;
    }
    if let Some(v) = get_bool("eval") {
        overlays.eval = v;
    }
    if let Some(v) = get_bool("hints") {
        overlays.hints = v;
    }
    if let Some(v) = get_bool("policy") {
        overlays.policy = v;
    }
    if let Some(v) = get_bool("ownership") {
        overlays.ownership = v;
    }
    // remove the migrated section so a later save + restart never re-applies
    // the legacy values over the user's newer toggles
    mode.remove("analysis_controls");
    if mode.is_empty() {
        extra.remove(mode_key);
    }
}

/// Default AI strategy settings, mirroring the `ai` section of upstream
/// KaTrain's `config.json` (plus an empty entry for `ai:settle`).
fn ai_strategy_defaults() -> Vec<(&'static str, serde_json::Value)> {
    vec![
        ("ai:default", serde_json::json!({})),
        ("ai:antimirror", serde_json::json!({})),
        (
            "ai:handicap",
            serde_json::json!({"automatic": true, "pda": 0}),
        ),
        ("ai:jigo", serde_json::json!({"target_score": 0.5})),
        ("ai:scoreloss", serde_json::json!({"strength": 0.2})),
        ("ai:policy", serde_json::json!({"opening_moves": 22.0})),
        (
            "ai:simple",
            serde_json::json!({
                "max_points_lost": 1.75,
                "settled_weight": 1.0,
                "opponent_fac": 0.5,
                "min_visits": 3,
                "attach_penalty": 1,
                "tenuki_penalty": 0.5
            }),
        ),
        ("ai:settle", serde_json::json!({"pick_override": 0.95, "stddev": 1.5, "pick_n": 5, "pick_frac": 0.3, "attach_penalty": 1.0, "tenuki_penalty": 0.5, "settled_weight": 1.0, "opponent_fac": 0.5, "max_points_lost": 1.75, "min_visits": 3})),
        (
            "ai:p:weighted",
            serde_json::json!({"weaken_fac": 1.25, "pick_override": 1.0, "lower_bound": 0.001}),
        ),
        (
            "ai:p:pick",
            serde_json::json!({"pick_override": 0.95, "pick_n": 5, "pick_frac": 0.35}),
        ),
        (
            "ai:p:local",
            serde_json::json!({"pick_override": 0.95, "stddev": 1.5, "pick_n": 15, "pick_frac": 0.0, "endgame": 0.5}),
        ),
        (
            "ai:p:tenuki",
            serde_json::json!({"pick_override": 0.85, "stddev": 7.5, "pick_n": 5, "pick_frac": 0.4, "endgame": 0.45}),
        ),
        (
            "ai:p:influence",
            serde_json::json!({"pick_override": 0.95, "pick_n": 5, "pick_frac": 0.3, "threshold": 3.5, "line_weight": 10, "endgame": 0.4}),
        ),
        (
            "ai:p:territory",
            serde_json::json!({"pick_override": 0.95, "pick_n": 5, "pick_frac": 0.3, "threshold": 3.5, "line_weight": 2, "endgame": 0.4}),
        ),
        ("ai:p:rank", serde_json::json!({"kyu_rank": 4})),
        (
            "ai:human",
            serde_json::json!({"human_kyu_rank": 8, "modern_style": false}),
        ),
        ("ai:pro", serde_json::json!({"pro_year": 1914})),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("kata-core-config-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const UPSTREAM_CONFIG: &str = r#"{
        "engine": {
            "backend": "",
            "katago": "",
            "altcommand": "",
            "remote_url": "",
            "model": "katrain/models/b10c384h6nbttflrs.bin.gz",
            "humanlike_model": "",
            "config": "katrain/KataGo/analysis_config.cfg",
            "max_visits": 500,
            "fast_visits": 25,
            "max_time": 8.0,
            "wide_root_noise": 0.04,
            "_enable_ownership": true
        },
        "contribute": {"katago": "", "maxgames": 6, "username": "someone"},
        "general": {"sgf_load": "~/Downloads", "sgf_save": "./sgfout", "lang": "en"},
        "timer": {"byo_length": 30, "byo_periods": 5},
        "game": {"size": "19", "komi": 6.5, "handicap": 0, "rules": "japanese"},
        "trainer": {"eval_thresholds": [12, 6, 3, 1.5, 0.5, 0]},
        "ai": {"ai:default": {}, "ai:p:rank": {"kyu_rank": 7.5}},
        "ui_state": {
            "restoresize": true,
            "size": [],
            "play": {
                "analysis_controls": {"show_children": true, "eval": false, "hints": false, "policy": false, "ownership": false},
                "panels": {"graph_panel": ["open", {"score": true}]}
            },
            "analyze": {
                "analysis_controls": {"show_children": true, "eval": true, "hints": true, "policy": false, "ownership": true},
                "panels": {}
            }
        }
    }"#;

    #[test]
    fn migrate_upstream_config() {
        let mut config: Config = serde_json::from_str(UPSTREAM_CONFIG).unwrap();
        // unknown top-level sections survive
        assert!(config.extra.contains_key("contribute"));
        assert_eq!(config.engine.max_visits, 500);
        assert_eq!(config.general.parsed_lang(), Lang::En);
        assert_eq!(config.game.board_size(), BoardSize::square(19));
        // before migrate: upstream ui_state overlays live in extra
        assert!(config.ui_state.extra.contains_key("play"));
        config.migrate();
        // analysis_controls migrated into typed overlays
        assert!(!config.ui_state.play_overlays.eval);
        assert!(!config.ui_state.play_overlays.hints);
        assert!(config.ui_state.analyze_overlays.eval);
        assert!(config.ui_state.analyze_overlays.ownership);
        assert!(!config.ui_state.analyze_overlays.policy);
        // panels stay in extra (lossless)
        assert!(config.ui_state.extra.contains_key("play"));
        // all 17 ai strategies present
        for key in [
            "ai:default",
            "ai:handicap",
            "ai:simple",
            "ai:settle",
            "ai:jigo",
            "ai:antimirror",
            "ai:scoreloss",
            "ai:policy",
            "ai:p:weighted",
            "ai:p:pick",
            "ai:p:local",
            "ai:p:tenuki",
            "ai:p:influence",
            "ai:p:territory",
            "ai:p:rank",
            "ai:human",
            "ai:pro",
        ] {
            assert!(
                config.ai.strategies.contains_key(key),
                "missing default for {key}"
            );
        }
        // user setting kept, missing ones filled with upstream defaults
        assert_eq!(config.ai.settings_for("ai:p:rank")["kyu_rank"], 7.5);
        assert_eq!(config.ai.settings_for("ai:handicap")["automatic"], true);
        assert_eq!(config.ai.settings_for("ai:p:local")["stddev"], 1.5);
        assert_eq!(config.ai.settings_for("ai:human")["human_kyu_rank"], 8);
    }

    #[test]
    fn migrate_is_idempotent_and_default_config_parses() {
        let mut config = Config::default();
        config.migrate();
        let snapshot = serde_json::to_string(&config).unwrap();
        config.migrate();
        assert_eq!(snapshot, serde_json::to_string(&config).unwrap());
        assert_eq!(config.ai.strategies.len(), 17);
    }

    #[test]
    fn save_and_load_roundtrip_in_temp_dir() {
        let dir = unique_temp_dir("roundtrip");
        let path = dir.join("config.json");
        let mut config: Config = serde_json::from_str(UPSTREAM_CONFIG).unwrap();
        config.migrate();
        config.save_to(&path).unwrap();
        let mut reloaded = Config::load_from(&path).unwrap();
        assert_eq!(reloaded.engine.model, config.engine.model);
        assert_eq!(
            reloaded.ui_state.analyze_overlays,
            config.ui_state.analyze_overlays
        );
        reloaded.migrate();
        assert_eq!(reloaded.ai.strategies.len(), config.ai.strategies.len());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn backend_resolution() {
        let mut cfg = EngineConfig::default();
        assert_eq!(cfg.resolve_backend(), EngineBackend::Local);
        cfg.remote_url = "ws://example.com".into();
        assert_eq!(cfg.resolve_backend(), EngineBackend::Remote);
        cfg.backend = "custom".into();
        assert_eq!(cfg.resolve_backend(), EngineBackend::Custom);
    }

    #[test]
    fn top_move_display_serde() {
        let v: TopMoveDisplay = serde_json::from_str("\"top_move_delta_score\"").unwrap();
        assert_eq!(v, TopMoveDisplay::DeltaScore);
        let s = serde_json::to_string(&TopMoveDisplay::Visits).unwrap();
        assert_eq!(s, "\"top_move_visits\"");
    }
}
