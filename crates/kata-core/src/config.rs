//! Application configuration schema and migration.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum TopMoveDisplay {
    #[serde(rename = "top_move_score")]
    Score,
    #[serde(rename = "top_move_delta_score")]
    DeltaScore,
    #[default]
    #[serde(rename = "top_move_winrate")]
    Winrate,
    #[serde(rename = "top_move_delta_winrate")]
    DeltaWinrate,
    #[serde(rename = "top_move_visits")]
    Visits,
    #[serde(rename = "top_move_nothing")]
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub backend: String,
    #[serde(default)]
    pub katago: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub humanlike_model: String,
    #[serde(default)]
    pub config: String,
    #[serde(default)]
    pub remote_url: String,
    #[serde(default)]
    pub altcommand: String,
    #[serde(default = "default_max_visits")]
    pub max_visits: u32,
    #[serde(default = "default_fast_visits")]
    pub fast_visits: u32,
    #[serde(default = "default_max_time")]
    pub max_time: f64,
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
    /// Start the engine process lazily on first query instead of at app
    /// startup (RapaceGo-style zero-VRAM boot).
    #[serde(default = "default_true")]
    pub lazy_start: bool,
    /// Fraction of `max_visits` a cached analysis must reach before it counts
    /// as settled (`evalSettled` guard: low-visit results must not overwrite
    /// higher-visit ones).
    #[serde(default = "default_settled_visit_ratio")]
    pub settled_visit_ratio: f64,
    #[serde(default)]
    pub active_profile_id: String,
    #[serde(default)]
    pub profiles: Vec<EngineProfile>,
    /// Forward-compatible preservation of unknown engine keys.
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
const fn default_settled_visit_ratio() -> f64 {
    0.9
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
            lazy_start: true,
            settled_visit_ratio: default_settled_visit_ratio(),
            active_profile_id: String::new(),
            profiles: Vec::new(),
            extra: BTreeMap::new(),
        }
    }
}

impl EngineConfig {
    pub fn snapshot_profile(&self, id: String, name: String) -> EngineProfile {
        EngineProfile {
            id,
            name,
            backend: self.backend.clone(),
            katago: self.katago.clone(),
            model: self.model.clone(),
            humanlike_model: self.humanlike_model.clone(),
            config: self.config.clone(),
            remote_url: self.remote_url.clone(),
            altcommand: self.altcommand.clone(),
            max_visits: self.max_visits,
            fast_visits: self.fast_visits,
            max_time: self.max_time,
        }
    }

    pub fn apply_profile(&mut self, profile: &EngineProfile) {
        self.backend = profile.backend.clone();
        self.katago = profile.katago.clone();
        self.model = profile.model.clone();
        self.humanlike_model = profile.humanlike_model.clone();
        self.config = profile.config.clone();
        self.remote_url = profile.remote_url.clone();
        self.altcommand = profile.altcommand.clone();
        self.max_visits = profile.max_visits;
        self.fast_visits = profile.fast_visits;
        self.max_time = profile.max_time;
    }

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
    #[serde(default)]
    pub load_sgf_rewind: bool,
    /// Internal one-time migration marker: legacy configs lacking this flag
    /// had `load_sgf_rewind: true` by default; `Config::migrate()` flips them
    /// once to `false` without ever overriding users who later re-enable it.
    #[serde(default)]
    pub load_sgf_rewind_v2: bool,
    #[serde(default = "default_true")]
    pub stone_sound: bool,
    /// Wall-clock ms of the last manual update check (0 = never checked).
    #[serde(default)]
    pub last_update_check_ms: u64,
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
            load_sgf_rewind: false,
            load_sgf_rewind_v2: true,
            stone_sound: true,
            last_update_check_ms: 0,
            extra: BTreeMap::new(),
        }
    }
}

/// Which backend serves the natural-language Go coach (`CoachConfig`).
/// Default is `Disabled` — nothing is ever auto-started without the user
/// opting in (zero hidden local LLM processes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CoachBackend {
    LocalLlama,
    OpenAiCompat,
    #[default]
    Disabled,
}

/// Endpoint style for [`CoachBackend::OpenAiCompat`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoachApiMode {
    /// Standard `/v1/chat/completions` (default; works with OpenAI/DeepSeek/Qwen/Ollama/vLLM).
    #[default]
    ChatCompletions,
    /// Standard `/v1/completions` (exact deterministic prefill & KV prefix cache for LoGos-7B).
    Completions,
}

/// Prompt style profile for the natural-language Go coach.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CoachPromptProfile {
    /// Automatically pick `LogosCompact` for local `llama-server`, `/v1/completions`,
    /// or model names containing `logos`; pick `GeneralLlm` otherwise.
    #[default]
    Auto,
    /// Structured KataGo-anchored prompt tailored for general-purpose LLMs
    /// (DeepSeek / Claude / GPT / Qwen / Gemini / local 14B-32B+).
    GeneralLlm,
    /// Compact v10 prefill prompt tailored for Go-specialized `LoGos-7B`.
    LogosCompact,
}

impl CoachPromptProfile {
    /// Resolve `Auto` to a concrete prompt profile based on backend, endpoint mode, and model name.
    pub fn resolve(self, backend: CoachBackend, api_mode: CoachApiMode, api_model: &str) -> Self {
        match self {
            Self::Auto => {
                if backend == CoachBackend::LocalLlama
                    || api_mode == CoachApiMode::Completions
                    || api_model.to_ascii_lowercase().contains("logos")
                {
                    Self::LogosCompact
                } else {
                    Self::GeneralLlm
                }
            }
            explicit => explicit,
        }
    }
}

/// Target student level for general-purpose LLM Go commentary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CoachAudienceLevel {
    /// Plain, accessible explanations for beginners (~15k-10k).
    Beginner,
    /// Balanced shape/direction/variation commentary for intermediate players (~9k-1d).
    #[default]
    Intermediate,
    /// Concise, deep positional and variation analysis for strong players (2d+).
    Advanced,
}

/// Coach (natural-language move explanation) settings. `api_key_env` stores
/// ONLY the name of the environment variable holding the API key — a raw key
/// must never be persisted here. `Debug` is hand-written so any future secret
/// field has a single, auditable place to mask.
#[derive(Clone, Serialize, Deserialize)]
pub struct CoachConfig {
    #[serde(default)]
    pub backend: CoachBackend,
    #[serde(default)]
    pub llama_server_path: String,
    #[serde(default)]
    pub model_path: String,
    #[serde(default = "default_coach_port")]
    pub port: u16,
    #[serde(default = "default_coach_temperature")]
    pub temperature: f64,
    #[serde(default = "default_coach_max_tokens")]
    pub max_tokens: u32,
    #[serde(default)]
    pub api_base_url: String,
    #[serde(default)]
    pub api_model: String,
    /// Name of the environment variable that holds the API key at runtime
    /// (e.g. `KATA_COACH_API_KEY`). Never the key itself.
    #[serde(default)]
    pub api_key_env: String,
    /// Optional API key stored directly in the local config file (written with
    /// `0o600` permissions on Unix and masked in `Debug` / logs / errors).
    #[serde(default)]
    pub api_key: String,
    /// Standard endpoint mode (`/v1/chat/completions` vs `/v1/completions`).
    #[serde(default)]
    pub api_endpoint_mode: CoachApiMode,
    /// Optional assistant-message prefill extension for `/v1/chat/completions`
    /// (`continue_final_message: true, add_generation_prompt: false`, vLLM/SGLang).
    #[serde(default)]
    pub api_assistant_prefill: bool,
    /// Allow plain `http://` to RFC1918 private LAN IPs (e.g. Mac -> local GPU box).
    /// Public domains and public IPs always require `https://`.
    #[serde(default)]
    pub allow_lan_http: bool,
    #[serde(default = "default_true")]
    pub lazy_load: bool,
    #[serde(default = "default_coach_prompt_lang")]
    pub prompt_lang: String,
    /// Prompt profile (`auto` / `general-llm` / `logos-compact`).
    #[serde(default)]
    pub prompt_profile: CoachPromptProfile,
    /// Target explanation depth for `GeneralLlm` commentary.
    #[serde(default)]
    pub audience_level: CoachAudienceLevel,
    /// Forward-compatible preservation of unknown coach config keys.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl std::fmt::Debug for CoachConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // `api_key_env` holds an env-var NAME; `api_key` holds a secret and
        // is always masked as "***" when non-empty.
        f.debug_struct("CoachConfig")
            .field("backend", &self.backend)
            .field("llama_server_path", &self.llama_server_path)
            .field("model_path", &self.model_path)
            .field("port", &self.port)
            .field("temperature", &self.temperature)
            .field("max_tokens", &self.max_tokens)
            .field("api_base_url", &self.api_base_url)
            .field("api_model", &self.api_model)
            .field("api_key_env", &self.api_key_env)
            .field("api_key", &if self.api_key.is_empty() { "" } else { "***" })
            .field("api_endpoint_mode", &self.api_endpoint_mode)
            .field("api_assistant_prefill", &self.api_assistant_prefill)
            .field("allow_lan_http", &self.allow_lan_http)
            .field("lazy_load", &self.lazy_load)
            .field("prompt_lang", &self.prompt_lang)
            .field("prompt_profile", &self.prompt_profile)
            .field("audience_level", &self.audience_level)
            .field("extra", &self.extra)
            .finish()
    }
}

const fn default_coach_port() -> u16 {
    8137
}
const fn default_coach_temperature() -> f64 {
    0.35
}
const fn default_coach_max_tokens() -> u32 {
    512
}
fn default_coach_prompt_lang() -> String {
    "zh-CN".into()
}

impl Default for CoachConfig {
    fn default() -> Self {
        Self {
            backend: CoachBackend::Disabled,
            llama_server_path: String::new(),
            model_path: String::new(),
            port: default_coach_port(),
            temperature: default_coach_temperature(),
            max_tokens: default_coach_max_tokens(),
            api_base_url: String::new(),
            api_model: String::new(),
            api_key_env: String::new(),
            api_key: String::new(),
            api_endpoint_mode: CoachApiMode::ChatCompletions,
            api_assistant_prefill: false,
            allow_lan_http: false,
            lazy_load: true,
            prompt_lang: default_coach_prompt_lang(),
            prompt_profile: CoachPromptProfile::default(),
            audience_level: CoachAudienceLevel::default(),
            extra: BTreeMap::new(),
        }
    }
}

/// Local game-record library settings (sidecar review/coach files live next
/// to the `.sgf` records inside `dir`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RecordsConfig {
    /// Library root directory; empty string means "use the caller's default"
    /// (the app resolves it to its data dir).
    #[serde(default)]
    pub dir: String,
    #[serde(default)]
    pub tighten_comments: bool,
    /// Custom external `fjall` game/dojo database directory; empty string means
    /// use the default app data dir (`<data_dir>/db`).
    #[serde(default)]
    pub db_dir: String,
    /// Recently opened external `fjall` database directories (MRU, max 5).
    #[serde(default)]
    pub recent_db_dirs: Vec<String>,
    /// Forward-compatible preservation of unknown records config keys.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// Joseki dictionary & drill settings (Phase B).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JosekiConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub active_pack_paths: Vec<String>,
    #[serde(default = "default_true")]
    pub show_ai_delta: bool,
    #[serde(default = "default_joseki_window")]
    pub corner_window_size: u8,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

const fn default_joseki_window() -> u8 {
    9
}

impl Default for JosekiConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            active_pack_paths: Vec::new(),
            show_ai_delta: true,
            corner_window_size: default_joseki_window(),
            extra: BTreeMap::new(),
        }
    }
}

/// Tsumego/Tesuji/Endgame Dojo settings (Phase B).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DojoConfig {
    #[serde(default)]
    pub dir: String,
    #[serde(default = "default_dojo_daily_new")]
    pub daily_new_limit: u32,
    #[serde(default = "default_dojo_judge_visits")]
    pub default_judge_visits: u32,
    #[serde(default = "default_dojo_extract_loss")]
    pub auto_extract_blunder_loss: f64,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

const fn default_dojo_daily_new() -> u32 {
    20
}
const fn default_dojo_judge_visits() -> u32 {
    200
}
const fn default_dojo_extract_loss() -> f64 {
    5.0
}

impl Default for DojoConfig {
    fn default() -> Self {
        Self {
            dir: String::new(),
            daily_new_limit: default_dojo_daily_new(),
            default_judge_visits: default_dojo_judge_visits(),
            auto_extract_blunder_loss: default_dojo_extract_loss(),
            extra: BTreeMap::new(),
        }
    }
}

/// Glicko-2 rating, campaign progress, and growth history settings (Phase C).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RatingConfig {
    #[serde(default = "default_rating_player_name")]
    pub player_name: String,
    #[serde(default)]
    pub rating_file: String,
    #[serde(default = "default_true")]
    pub track_game_history: bool,
    #[serde(default = "default_campaign_id")]
    pub default_campaign_id: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

fn default_rating_player_name() -> String {
    "棋手".into()
}
fn default_campaign_id() -> String {
    "handicap_ladder".into()
}

impl Default for RatingConfig {
    fn default() -> Self {
        Self {
            player_name: default_rating_player_name(),
            rating_file: String::new(),
            track_game_history: true,
            default_campaign_id: default_campaign_id(),
            extra: BTreeMap::new(),
        }
    }
}

/// Optional OGS integration settings (Phase C). Never stores plaintext tokens —
/// only the name of the environment variable holding the bearer token.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OgsConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_ogs_base_url")]
    pub base_url: String,
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub token_env: String,
    #[serde(default = "default_true")]
    pub enforce_disable_analysis: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

fn default_ogs_base_url() -> String {
    "https://online-go.com".into()
}

impl Default for OgsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: default_ogs_base_url(),
            client_id: String::new(),
            token_env: String::new(),
            enforce_disable_analysis: true,
            extra: BTreeMap::new(),
        }
    }
}

impl GeneralConfig {
    pub fn parsed_lang(&self) -> Lang {
        Lang::parse(&self.lang)
    }
}

/// Contribute section. `Debug` is hand-written so the account password never
/// reaches logs or panic messages (printed as `"***"`).
#[derive(Clone, Serialize, Deserialize)]
pub struct ContributeConfig {
    #[serde(default)]
    pub katago: String,
    #[serde(default = "default_contribute_config")]
    pub config: String,
    #[serde(default)]
    pub ownership: bool,
    #[serde(default = "default_contribute_maxgames")]
    pub maxgames: u32,
    #[serde(default = "default_contribute_movespeed")]
    pub movespeed: f64,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default = "default_contribute_savepath")]
    pub savepath: String,
    #[serde(default)]
    pub savesgf: bool,
    /// Forward-compatible preservation of unknown upstream `contribute` keys.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl std::fmt::Debug for ContributeConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContributeConfig")
            .field("katago", &self.katago)
            .field("config", &self.config)
            .field("ownership", &self.ownership)
            .field("maxgames", &self.maxgames)
            .field("movespeed", &self.movespeed)
            .field("username", &self.username)
            .field("password", &"***")
            .field("savepath", &self.savepath)
            .field("savesgf", &self.savesgf)
            .field("extra", &self.extra)
            .finish()
    }
}

fn default_contribute_config() -> String {
    "lanke/KataGo/contribute_config.cfg".into()
}
const fn default_contribute_maxgames() -> u32 {
    6
}
const fn default_contribute_movespeed() -> f64 {
    2.0
}
fn default_contribute_savepath() -> String {
    "./dist_sgf/".into()
}

impl Default for ContributeConfig {
    fn default() -> Self {
        Self {
            katago: String::new(),
            config: default_contribute_config(),
            ownership: false,
            maxgames: default_contribute_maxgames(),
            movespeed: default_contribute_movespeed(),
            username: String::new(),
            password: String::new(),
            savepath: default_contribute_savepath(),
            savesgf: false,
            extra: BTreeMap::new(),
        }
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
    7.5
}
fn default_rules() -> String {
    "chinese".into()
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
    #[serde(default = "default_top_tertiary")]
    pub top_moves_show_tertiary: TopMoveDisplay,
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
const fn default_top_tertiary() -> TopMoveDisplay {
    TopMoveDisplay::Nothing
}

impl TrainerConfig {
    pub const TOP_MOVE_METRIC_ORDER: [TopMoveDisplay; 5] = [
        TopMoveDisplay::Winrate,
        TopMoveDisplay::Score,
        TopMoveDisplay::DeltaScore,
        TopMoveDisplay::DeltaWinrate,
        TopMoveDisplay::Visits,
    ];

    /// Deduplicated non-`Nothing` candidate-bubble metrics in display order (0..=3).
    pub fn active_top_move_displays(&self) -> Vec<TopMoveDisplay> {
        let mut out = Vec::with_capacity(3);
        for d in [
            self.top_moves_show,
            self.top_moves_show_secondary,
            self.top_moves_show_tertiary,
        ] {
            if d != TopMoveDisplay::Nothing && !out.contains(&d) {
                out.push(d);
            }
        }
        out
    }

    /// Persist up to 3 deduplicated non-`Nothing` candidate-bubble metrics,
    /// padding unused slots with `TopMoveDisplay::Nothing`.
    pub fn set_top_move_displays(&mut self, items: &[TopMoveDisplay]) {
        let mut clean = Vec::with_capacity(3);
        for &d in items {
            if d != TopMoveDisplay::Nothing && !clean.contains(&d) {
                clean.push(d);
                if clean.len() == 3 {
                    break;
                }
            }
        }
        self.top_moves_show = clean.first().copied().unwrap_or(TopMoveDisplay::Nothing);
        self.top_moves_show_secondary = clean.get(1).copied().unwrap_or(TopMoveDisplay::Nothing);
        self.top_moves_show_tertiary = clean.get(2).copied().unwrap_or(TopMoveDisplay::Nothing);
    }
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
            top_moves_show: TopMoveDisplay::Winrate,
            top_moves_show_secondary: TopMoveDisplay::Visits,
            top_moves_show_tertiary: TopMoveDisplay::Nothing,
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
    /// Board visual theme ("theme:dark", "theme:slate", "theme:book", ...). Lives here, not
    /// in `trainer.theme` (which upstream reserves for the UI colourblind
    /// theme); migrated out of `trainer.theme` by [`Config::migrate`].
    #[serde(default)]
    pub board_theme: String,
    /// When `false` (default), candidate & info winrates use Black perspective;
    /// when `true`, they use the current player to move's perspective.
    #[serde(default)]
    pub winrate_perspective_current: bool,
    /// Toggle optional collapsible mini evaluation board in Studio panel.
    #[serde(default)]
    pub show_mini_eval_board: bool,
    /// Whether the user has completed or skipped the interactive onboarding tour.
    #[serde(default)]
    pub onboarding_completed: bool,
    /// Last completed/skipped onboarding guide version (bump JSON version to re-show).
    #[serde(default)]
    pub onboarding_version: u32,
    /// Sorted, deduplicated contextual onboarding topic IDs already completed or skipped.
    #[serde(default)]
    pub onboarding_seen_topics: Vec<String>,
    /// Preferred move-number display mode (`""` / `"all"` or `"last10"`).
    #[serde(default)]
    pub move_number_mode: String,
    /// On Linux/Windows, automatically create/refresh desktop & app-menu shortcuts on startup.
    #[serde(default)]
    pub auto_create_desktop_shortcut: bool,
    /// Whether the one-time first-launch desktop shortcut prompt has been shown.
    #[serde(default)]
    pub desktop_shortcut_prompted: bool,
    /// Max candidate bubbles shown on board (`0` = default 10; `1`/`3`/`5` = capped).
    #[serde(default)]
    pub candidate_max_count: usize,
    /// Optional point-loss filter for candidate moves beyond #1 (`0.0` = disabled).
    #[serde(default)]
    pub candidate_max_point_loss: f64,
    /// Optional winrate-loss filter (0..1) for candidate moves beyond #1 (`0.0` = disabled).
    #[serde(default)]
    pub candidate_max_winrate_loss: f64,
    /// User dismissed the NVIDIA GPU acceleration upgrade tip in Engine Settings.
    #[serde(default)]
    pub dismiss_gpu_accel_tip: bool,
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
            board_theme: String::new(),
            winrate_perspective_current: false,
            show_mini_eval_board: false,
            onboarding_completed: false,
            onboarding_version: 0,
            onboarding_seen_topics: Vec::new(),
            move_number_mode: String::new(),
            auto_create_desktop_shortcut: false,
            desktop_shortcut_prompted: false,
            candidate_max_count: 0,
            candidate_max_point_loss: 0.0,
            candidate_max_winrate_loss: 0.0,
            dismiss_gpu_accel_tip: false,
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub engine: EngineConfig,
    #[serde(default)]
    pub contribute: ContributeConfig,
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
    pub coach: CoachConfig,
    #[serde(default)]
    pub records: RecordsConfig,
    #[serde(default)]
    pub joseki: JosekiConfig,
    #[serde(default)]
    pub dojo: DojoConfig,
    #[serde(default)]
    pub rating: RatingConfig,
    #[serde(default)]
    pub ogs: OgsConfig,
    #[serde(default)]
    pub ui_state: UiStateConfig,
    /// User-customized keyboard shortcut overrides (`action_id -> "shift-d"` / `""` to unbind).
    #[serde(default)]
    pub shortcuts: BTreeMap<String, String>,
    /// Preserve unknown top-level sections in config.json.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// Check whether `name` looks like a valid POSIX/Windows environment variable
/// identifier (`[A-Za-z_][A-Za-z0-9_]*`). Used to avoid treating a pasted raw
/// API key as an env-var name or echoing it back in errors.
pub fn is_valid_env_var_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

impl Config {
    /// Migrate legacy config fields:
    /// - `ui_state.play.analysis_controls` / `ui_state.analyze.analysis_controls`
    ///   (kept in `extra` by serde) populate `play_overlays`/`analyze_overlays`;
    /// - board visual themes squatting in `trainer.theme` (only the two UI
    ///   themes `theme:normal` / `theme:red-green-colourblind` are legal
    ///   there upstream) move to `ui_state.board_theme`;
    /// - default settings are filled in for all AI strategies.
    pub fn migrate(&mut self) {
        const UPSTREAM_UI_THEMES: &[&str] = &["theme:normal", "theme:red-green-colourblind"];
        // only move a squatting board theme when the target is still empty and
        // the source actually carries one — never clobber an existing
        // board_theme (e.g. with an empty trainer.theme)
        if self.ui_state.board_theme.is_empty()
            && !self.trainer.theme.is_empty()
            && !UPSTREAM_UI_THEMES.contains(&self.trainer.theme.as_str())
        {
            self.ui_state.board_theme = self.trainer.theme.clone();
            self.trainer.theme = "theme:normal".to_string();
        }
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
        if !self.general.load_sgf_rewind_v2 {
            self.general.load_sgf_rewind = false;
            self.general.load_sgf_rewind_v2 = true;
        }
        // Auto-migrate a raw API key accidentally persisted in `api_key_env`.
        if self.coach.api_key.trim().is_empty() {
            let env_trimmed = self.coach.api_key_env.trim();
            if !env_trimmed.is_empty() && !is_valid_env_var_name(env_trimmed) {
                self.coach.api_key = env_trimmed.to_string();
                self.coach.api_key_env.clear();
            }
        }
    }

    pub fn default_data_dir() -> PathBuf {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".lanke")
    }

    pub fn default_config_path() -> PathBuf {
        Self::default_data_dir().join("config.json")
    }

    pub fn load_from(path: &Path) -> Result<Self, CoreError> {
        let content = std::fs::read_to_string(path)?;
        Ok(serde_json::from_str(&content)?)
    }

    pub fn save_to(&self, path: &Path) -> Result<(), CoreError> {
        let json = serde_json::to_string_pretty(self)?;
        crate::sgf::patch::write_file_atomic_mode(path, json.as_bytes(), Some(0o600))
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
/// Default AI strategy settings (including an empty entry for `ai:settle`).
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
        (
            "ai:settle",
            serde_json::json!({"pick_override": 0.95, "stddev": 1.5, "pick_n": 5, "pick_frac": 0.3, "attach_penalty": 1.0, "tenuki_penalty": 0.5, "settled_weight": 1.0, "opponent_fac": 0.5, "max_points_lost": 1.75, "min_visits": 3}),
        ),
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

/// Truncate long arrays in a JSON dump for logging (port of
/// `json_truncate_arrays`, utils.py:79-89): object lists are recursed into
/// element-wise, any other list longer than `max_len` collapses to a
/// one-element `"{len} x {type}"` summary. Upstream adds no ellipsis marker,
/// so neither does this port.
pub fn json_truncate_arrays(val: &serde_json::Value, max_len: usize) -> serde_json::Value {
    match val {
        serde_json::Value::Array(items) => {
            if items.first().is_some_and(serde_json::Value::is_object) {
                serde_json::Value::Array(
                    items
                        .iter()
                        .map(|item| json_truncate_arrays(item, max_len))
                        .collect(),
                )
            } else if items.len() > max_len {
                let summary = format!("{} x {}", items.len(), python_type_name(&items[0]));
                serde_json::Value::Array(vec![serde_json::Value::String(summary)])
            } else {
                val.clone()
            }
        }
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), json_truncate_arrays(v, max_len)))
                .collect(),
        ),
        _ => val.clone(),
    }
}

/// Python `type(x).__name__` for the JSON value kinds, as used by the
/// truncation summary above.
fn python_type_name(v: &serde_json::Value) -> &'static str {
    match v {
        serde_json::Value::Null => "NoneType",
        serde_json::Value::Bool(_) => "bool",
        serde_json::Value::Number(n) if n.is_i64() || n.is_u64() => "int",
        serde_json::Value::Number(_) => "float",
        serde_json::Value::String(_) => "str",
        serde_json::Value::Array(_) => "list",
        serde_json::Value::Object(_) => "dict",
    }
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
            "model": "lanke/models/b10c384h6nbttflrs.bin.gz",
            "humanlike_model": "",
            "config": "lanke/KataGo/analysis_config.cfg",
            "max_visits": 500,
            "fast_visits": 25,
            "max_time": 8.0,
            "wide_root_noise": 0.04,
            "_enable_ownership": true
        },
        "contribute": {"katago": "", "maxgames": 6, "username": "someone"},
        "version-marker-never": {"x": 1},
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
        assert!(config.extra.contains_key("version-marker-never"));
        assert_eq!(config.engine.max_visits, 500);
        // typed contribute section parses with upstream defaults filled in
        assert_eq!(config.contribute.maxgames, 6);
        assert_eq!(config.contribute.username, "someone");
        assert_eq!(config.contribute.movespeed, 2.0);
        assert_eq!(
            config.contribute.config,
            "lanke/KataGo/contribute_config.cfg"
        );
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
    fn migrate_board_theme_out_of_trainer_theme() {
        // a Rust-saved board theme squatting in trainer.theme moves out
        let mut config: Config = serde_json::from_str(
            r#"{"trainer": {"theme": "theme:dark"}, "game": {"rules": "chinese"}}"#,
        )
        .unwrap();
        config.migrate();
        assert_eq!(config.ui_state.board_theme, "theme:dark");
        assert_eq!(config.trainer.theme, "theme:normal");
        // idempotent: a second migrate changes nothing
        let snapshot = serde_json::to_string(&config).unwrap();
        config.migrate();
        assert_eq!(snapshot, serde_json::to_string(&config).unwrap());
        // upstream-legal UI themes stay in trainer.theme
        let mut config: Config =
            serde_json::from_str(r#"{"trainer": {"theme": "theme:red-green-colourblind"}}"#)
                .unwrap();
        config.migrate();
        assert_eq!(config.trainer.theme, "theme:red-green-colourblind");
        assert_eq!(config.ui_state.board_theme, "");
        // empty/garbage values migrate to board_theme and reset the trainer
        let mut config: Config =
            serde_json::from_str(r#"{"trainer": {"theme": "nonsense"}}"#).unwrap();
        config.migrate();
        assert_eq!(config.ui_state.board_theme, "nonsense");
        assert_eq!(config.trainer.theme, "theme:normal");
        // an existing board_theme is never clobbered, and an empty
        // trainer.theme migrates nothing at all
        let mut config: Config = serde_json::from_str(
            r#"{"trainer": {"theme": "nonsense"}, "ui_state": {"board_theme": "theme:wood"}}"#,
        )
        .unwrap();
        config.migrate();
        assert_eq!(config.ui_state.board_theme, "theme:wood");
        assert_eq!(config.trainer.theme, "nonsense");
        let mut config: Config = serde_json::from_str(
            r#"{"trainer": {"theme": ""}, "ui_state": {"board_theme": "theme:wood"}}"#,
        )
        .unwrap();
        config.migrate();
        assert_eq!(config.ui_state.board_theme, "theme:wood");
        assert_eq!(config.trainer.theme, "");
    }

    #[test]
    fn default_config_is_chinese_rules_with_75_komi() {
        // product default: chinese rules first in the dropdown, 7.5 komi
        let config = Config::default();
        assert_eq!(config.game.rules, "chinese");
        assert_eq!(config.game.komi, 7.5);
        assert!(matches!(config.game.ruleset(), Ruleset::Chinese));
        // serde defaults agree (fields absent in a saved config.json)
        let parsed: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed.game.rules, "chinese");
        assert_eq!(parsed.game.komi, 7.5);
    }

    #[test]
    fn contribute_debug_output_masks_password() {
        let mut config = Config::default();
        config.contribute.username = "someone".into();
        config.contribute.password = "hunter2".into();
        let debug = format!("{:?}", config.contribute);
        assert!(debug.contains("password"), "field listed: {debug}");
        assert!(debug.contains("***"), "masked: {debug}");
        assert!(!debug.contains("hunter2"), "leaked: {debug}");
        // the whole Config debug output stays clean too
        let whole = format!("{:?}", config);
        assert!(!whole.contains("hunter2"), "leaked via Config: {whole}");
        // round-trip still carries the real value
        let json = serde_json::to_string(&config.contribute).unwrap();
        assert!(json.contains("hunter2"));
    }

    #[test]
    fn json_truncate_arrays_matches_upstream_shape() {
        let val = serde_json::json!({
            "scalar": 1.5,
            "text": "unchanged",
            "flag": true,
            "nothing": null,
            "short": [1, 2, 3],
            "long_ints": (0..25).collect::<Vec<i32>>(),
            "long_strs": vec!["a"; 30],
            "objects": (0..30)
                .map(|i| serde_json::json!({"nest": (0..40).map(|_| i).collect::<Vec<i32>>()}))
                .collect::<Vec<_>>(),
        });
        let out = json_truncate_arrays(&val, 20);
        assert_eq!(out["scalar"], serde_json::json!(1.5));
        assert_eq!(out["text"], serde_json::json!("unchanged"));
        assert_eq!(out["flag"], serde_json::json!(true));
        assert_eq!(out["nothing"], serde_json::json!(null));
        assert_eq!(out["short"], serde_json::json!([1, 2, 3]));
        // non-object lists collapse to a "N x type" summary
        assert_eq!(out["long_ints"], serde_json::json!(["25 x int"]));
        assert_eq!(out["long_strs"], serde_json::json!(["30 x str"]));
        // object lists are recursed element-wise and NOT collapsed, but their
        // inner arrays are truncated
        let objects = out["objects"].as_array().unwrap();
        assert_eq!(objects.len(), 30);
        assert_eq!(objects[0]["nest"], serde_json::json!(["40 x int"]));
        // exact boundary: len == max_len is kept
        let boundary: serde_json::Value = serde_json::json!([
            1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0,
            1.0, 1.0, 1.0
        ]);
        assert_eq!(json_truncate_arrays(&boundary, 20), boundary);
        // empty lists pass through untouched
        assert_eq!(
            json_truncate_arrays(&serde_json::json!([]), 0),
            serde_json::json!([])
        );
        // max_len 0 truncates any non-empty non-object list
        let one = serde_json::json!({"a": [7]});
        assert_eq!(
            json_truncate_arrays(&one, 0),
            serde_json::json!({"a": ["1 x int"]})
        );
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

    #[test]
    fn coach_and_records_config_defaults() {
        let config = Config::default();
        // coach: disabled by default — no hidden local LLM ever starts
        assert_eq!(config.coach.backend, CoachBackend::Disabled);
        assert_eq!(config.coach.port, 8137);
        assert!((config.coach.temperature - 0.35).abs() < 1e-9);
        assert_eq!(config.coach.max_tokens, 512);
        assert!(config.coach.lazy_load);
        assert_eq!(config.coach.prompt_lang, "zh-CN");
        assert_eq!(config.coach.api_key_env, "");
        assert_eq!(config.coach.api_key, "");
        // records: empty dir defers the root choice to the caller
        assert_eq!(config.records.dir, "");
        assert!(!config.records.tighten_comments);
        // engine / general additions
        assert!(config.engine.lazy_start);
        assert!((config.engine.settled_visit_ratio - 0.9).abs() < 1e-9);
        assert_eq!(config.general.last_update_check_ms, 0);
        // serde defaults agree (fields absent from a saved config.json)
        let parsed: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed.coach.backend, CoachBackend::Disabled);
        assert_eq!(parsed.coach.port, 8137);
        assert_eq!(parsed.records.dir, "");
        assert!(parsed.engine.lazy_start);
        assert!((parsed.engine.settled_visit_ratio - 0.9).abs() < 1e-9);
        assert_eq!(parsed.general.last_update_check_ms, 0);
        // hand-written Debug stays usable for env-var name and masks raw api_key
        let cfg = CoachConfig {
            api_key_env: "KATA_COACH_API_KEY".into(),
            api_key: "wk-fake-secret-99999999".into(),
            ..CoachConfig::default()
        };
        let debug = format!("{cfg:?}");
        assert!(debug.contains("KATA_COACH_API_KEY"));
        assert!(debug.contains("\"***\""));
        assert!(!debug.contains("wk-fake-secret"));
        let json = serde_json::to_string(&cfg).unwrap();
        assert!(json.contains("KATA_COACH_API_KEY"));
        assert!(json.contains("wk-fake-secret-99999999"));
        // absent api_key in legacy JSON defaults to empty
        let legacy: CoachConfig = serde_json::from_str(r#"{"api_key_env":"MY_KEY"}"#).unwrap();
        assert_eq!(legacy.api_key, "");
        assert_eq!(legacy.api_key_env, "MY_KEY");
        // Config::migrate() heals raw API keys accidentally saved in api_key_env
        let mut migrated = Config {
            coach: CoachConfig {
                api_key_env: "wk-fake-secret-99999999".into(),
                ..CoachConfig::default()
            },
            ..Config::default()
        };
        migrated.migrate();
        assert_eq!(migrated.coach.api_key, "wk-fake-secret-99999999");
        assert_eq!(migrated.coach.api_key_env, "");
        // Valid env-var names remain untouched in api_key_env
        let mut valid_env = Config {
            coach: CoachConfig {
                api_key_env: "KATA_COACH_API_KEY".into(),
                ..CoachConfig::default()
            },
            ..Config::default()
        };
        valid_env.migrate();
        assert_eq!(valid_env.coach.api_key, "");
        assert_eq!(valid_env.coach.api_key_env, "KATA_COACH_API_KEY");
        // shortcuts map defaults empty and round-trips custom overrides
        assert!(Config::default().shortcuts.is_empty());
        let mut sc_cfg = Config::default();
        sc_cfg.shortcuts.insert("open_dojo".into(), "shift-d".into());
        sc_cfg.shortcuts.insert("open_joseki".into(), String::new());
        let sc_json = serde_json::to_string(&sc_cfg).unwrap();
        let sc_back: Config = serde_json::from_str(&sc_json).unwrap();
        assert_eq!(sc_back.shortcuts.get("open_dojo").map(String::as_str), Some("shift-d"));
        assert_eq!(sc_back.shortcuts.get("open_joseki").map(String::as_str), Some(""));
        // unknown coach/records keys survive through `extra`
        let parsed: Config = serde_json::from_str(
            r#"{"coach": {"backend": "local-llama", "unknown-coach-key": 1}, "records": {"tighten_comments": true}}"#,
        )
        .unwrap();
        assert_eq!(parsed.coach.backend, CoachBackend::LocalLlama);
        assert!(parsed.coach.extra.contains_key("unknown-coach-key"));
        assert!(parsed.records.tighten_comments);
        // new prompt_profile & audience_level default cleanly when absent from old JSON
        assert_eq!(parsed.coach.prompt_profile, CoachPromptProfile::Auto);
        assert_eq!(parsed.coach.audience_level, CoachAudienceLevel::Intermediate);
    }

    #[test]
    fn coach_prompt_profile_resolve_rules() {
        assert_eq!(
            CoachPromptProfile::Auto.resolve(
                CoachBackend::OpenAiCompat,
                CoachApiMode::ChatCompletions,
                "deepseek-chat"
            ),
            CoachPromptProfile::GeneralLlm
        );
        assert_eq!(
            CoachPromptProfile::Auto.resolve(
                CoachBackend::OpenAiCompat,
                CoachApiMode::ChatCompletions,
                "LoGos-7B-Dyn-3.8bpw"
            ),
            CoachPromptProfile::LogosCompact
        );
        assert_eq!(
            CoachPromptProfile::Auto.resolve(
                CoachBackend::OpenAiCompat,
                CoachApiMode::Completions,
                "qwen2.5-32b"
            ),
            CoachPromptProfile::LogosCompact
        );
        assert_eq!(
            CoachPromptProfile::Auto.resolve(
                CoachBackend::LocalLlama,
                CoachApiMode::ChatCompletions,
                "any-model"
            ),
            CoachPromptProfile::LogosCompact
        );
        assert_eq!(
            CoachPromptProfile::GeneralLlm.resolve(
                CoachBackend::LocalLlama,
                CoachApiMode::Completions,
                "LoGos-7B"
            ),
            CoachPromptProfile::GeneralLlm
        );
    }

    #[test]
    fn save_to_is_atomic_and_enforces_0600_on_unix() {
        let dir = std::env::temp_dir().join(format!(
            "kata-config-atomic-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = dir.join("config.json");
        let mut cfg = Config::default();
        cfg.coach.api_key = "sk-test-secret-only-in-temp".into();
        cfg.save_to(&path).expect("save config atomically");
        let loaded = Config::load_from(&path).expect("reload config");
        assert_eq!(loaded.coach.api_key, "sk-test-secret-only-in-temp");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        // No lingering `.tmp` sibling left behind.
        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["config.json".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn engine_profile_and_ui_toggles_backwards_compatible() {
        let legacy = r#"{"engine":{"katago":"/bin/katago","max_visits":300},"ui_state":{"dark_mode":true}}"#;
        let cfg: Config = serde_json::from_str(legacy).expect("parse legacy config");
        assert!(cfg.engine.active_profile_id.is_empty());
        assert!(cfg.engine.profiles.is_empty());
        assert!(!cfg.ui_state.winrate_perspective_current);
        assert!(!cfg.ui_state.show_mini_eval_board);

        let prof = cfg.engine.snapshot_profile("prof-1".into(), "Fast".into());
        assert_eq!(prof.id, "prof-1");
        assert_eq!(prof.name, "Fast");
        assert_eq!(prof.katago, "/bin/katago");
        assert_eq!(prof.max_visits, 300);

        let mut other = Config::default();
        other.engine.apply_profile(&prof);
        assert_eq!(other.engine.katago, "/bin/katago");
        assert_eq!(other.engine.max_visits, 300);
        other.engine.active_profile_id = prof.id.clone();
        other.engine.profiles.push(prof);
        other.ui_state.winrate_perspective_current = true;
        other.ui_state.show_mini_eval_board = true;

        let json = serde_json::to_string(&other).unwrap();
        let reloaded: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(reloaded.engine.active_profile_id, "prof-1");
        assert_eq!(reloaded.engine.profiles.len(), 1);
        assert!(reloaded.ui_state.winrate_perspective_current);
        assert!(reloaded.ui_state.show_mini_eval_board);
    }

    #[test]
    fn migrate_legacy_load_sgf_rewind_once_and_preserves_explicit_v2_true() {
        let def = Config::default();
        assert!(!def.general.load_sgf_rewind);
        assert!(def.general.load_sgf_rewind_v2);

        let mut legacy: Config =
            serde_json::from_str(r#"{"general":{"load_sgf_rewind":true}}"#).unwrap();
        legacy.migrate();
        assert!(!legacy.general.load_sgf_rewind);
        assert!(legacy.general.load_sgf_rewind_v2);
        let snap = serde_json::to_string(&legacy).unwrap();
        legacy.migrate();
        assert_eq!(snap, serde_json::to_string(&legacy).unwrap());

        let mut v2: Config = serde_json::from_str(
            r#"{"general":{"load_sgf_rewind":true,"load_sgf_rewind_v2":true}}"#,
        )
        .unwrap();
        v2.migrate();
        assert!(v2.general.load_sgf_rewind);
        assert!(v2.general.load_sgf_rewind_v2);
    }

    #[test]
    fn desktop_shortcut_fields_default_false_for_legacy_json() {
        let legacy: Config = serde_json::from_str(r#"{"ui_state":{"dark_mode":true}}"#).unwrap();
        assert!(!legacy.ui_state.auto_create_desktop_shortcut);
        assert!(!legacy.ui_state.desktop_shortcut_prompted);

        let mut cfg = Config::default();
        cfg.ui_state.auto_create_desktop_shortcut = true;
        cfg.ui_state.desktop_shortcut_prompted = true;
        let json = serde_json::to_string(&cfg).unwrap();
        let reloaded: Config = serde_json::from_str(&json).unwrap();
        assert!(reloaded.ui_state.auto_create_desktop_shortcut);
        assert!(reloaded.ui_state.desktop_shortcut_prompted);
    }

    #[test]
    fn dismiss_gpu_accel_tip_defaults_false_and_round_trips() {
        let legacy: Config = serde_json::from_str(r#"{"ui_state":{"dark_mode":false}}"#).unwrap();
        assert!(!legacy.ui_state.dismiss_gpu_accel_tip);

        let mut cfg = Config::default();
        cfg.ui_state.dismiss_gpu_accel_tip = true;
        let json = serde_json::to_string(&cfg).unwrap();
        let reloaded: Config = serde_json::from_str(&json).unwrap();
        assert!(reloaded.ui_state.dismiss_gpu_accel_tip);
    }

    #[test]
    fn default_paths_use_lanke() {
        let default_path = Config::default_config_path();
        assert!(
            default_path.ends_with(std::path::Path::new(".lanke").join("config.json")),
            "unexpected default config path: {}",
            default_path.display()
        );
        assert_eq!(
            Config::default().contribute.config,
            "lanke/KataGo/contribute_config.cfg"
        );
    }

    #[test]
    fn trainer_top_move_display_defaults_dedup_cap_and_compat() {
        let mut trainer = TrainerConfig::default();
        assert_eq!(trainer.top_moves_show, TopMoveDisplay::Winrate);
        assert_eq!(trainer.top_moves_show_secondary, TopMoveDisplay::Visits);
        assert_eq!(trainer.top_moves_show_tertiary, TopMoveDisplay::Nothing);
        assert_eq!(
            trainer.active_top_move_displays(),
            vec![TopMoveDisplay::Winrate, TopMoveDisplay::Visits]
        );

        trainer.set_top_move_displays(&[
            TopMoveDisplay::Winrate,
            TopMoveDisplay::Nothing,
            TopMoveDisplay::Score,
            TopMoveDisplay::Winrate,
            TopMoveDisplay::Visits,
            TopMoveDisplay::DeltaScore,
        ]);
        assert_eq!(
            trainer.active_top_move_displays(),
            vec![
                TopMoveDisplay::Winrate,
                TopMoveDisplay::Score,
                TopMoveDisplay::Visits,
            ]
        );
        let json = serde_json::to_string(&trainer).unwrap();
        let reloaded: TrainerConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(
            reloaded.active_top_move_displays(),
            vec![
                TopMoveDisplay::Winrate,
                TopMoveDisplay::Score,
                TopMoveDisplay::Visits,
            ]
        );

        let legacy: TrainerConfig =
            serde_json::from_str(r#"{"top_moves_show":"top_move_delta_score"}"#).unwrap();
        assert_eq!(legacy.top_moves_show, TopMoveDisplay::DeltaScore);
        assert_eq!(legacy.top_moves_show_secondary, TopMoveDisplay::Visits);
        assert_eq!(legacy.top_moves_show_tertiary, TopMoveDisplay::Nothing);

        // Arbitrary custom orders are preserved verbatim across setters and JSON round-trips.
        for custom in [
            vec![
                TopMoveDisplay::Visits,
                TopMoveDisplay::Score,
                TopMoveDisplay::Winrate,
            ],
            vec![TopMoveDisplay::DeltaScore, TopMoveDisplay::Winrate],
        ] {
            trainer.set_top_move_displays(&custom);
            assert_eq!(trainer.active_top_move_displays(), custom);
            let json = serde_json::to_string(&trainer).unwrap();
            let reloaded: TrainerConfig = serde_json::from_str(&json).unwrap();
            assert_eq!(reloaded.active_top_move_displays(), custom);
        }
    }
}
