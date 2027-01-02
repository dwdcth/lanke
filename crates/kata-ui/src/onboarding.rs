//! JSON-driven interactive onboarding tour & rich hover tooltip registry.
//!
//! Ships a bundled default (`assets/onboarding.json`) and automatically loads
//! an external override file (`<config_dir>/onboarding.json`, e.g.
//! `~/.lanke/onboarding.json`) when present and valid so guides/tooltips can
//! be extended without recompiling.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kata_core::Lang;
use serde::{Deserialize, Serialize};

pub const DEFAULT_ONBOARDING_JSON: &str = include_str!("../assets/onboarding.json");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TooltipSpec {
    #[serde(default)]
    pub title_zh: String,
    #[serde(default)]
    pub body_zh: String,
    #[serde(default)]
    pub title_tw: String,
    #[serde(default)]
    pub body_tw: String,
    #[serde(default)]
    pub title_en: String,
    #[serde(default)]
    pub body_en: String,
}

impl TooltipSpec {
    pub fn localized(&self, lang: Lang) -> (&str, &str) {
        (
            pick_str(lang, &self.title_zh, &self.title_tw, &self.title_en),
            pick_str(lang, &self.body_zh, &self.body_tw, &self.body_en),
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnboardingStep {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub anchor: Option<String>,
    #[serde(default = "default_placement")]
    pub placement: String,
    #[serde(default)]
    pub badge_zh: String,
    #[serde(default)]
    pub title_zh: String,
    #[serde(default)]
    pub body_zh: String,
    #[serde(default)]
    pub tip_zh: String,
    #[serde(default)]
    pub badge_tw: String,
    #[serde(default)]
    pub title_tw: String,
    #[serde(default)]
    pub body_tw: String,
    #[serde(default)]
    pub tip_tw: String,
    #[serde(default)]
    pub badge_en: String,
    #[serde(default)]
    pub title_en: String,
    #[serde(default)]
    pub body_en: String,
    #[serde(default)]
    pub tip_en: String,
}

fn default_placement() -> String {
    "below".to_string()
}

fn pick_str<'a>(lang: Lang, zh: &'a str, tw: &'a str, en: &'a str) -> &'a str {
    match lang {
        Lang::ZhTw => {
            if !tw.is_empty() {
                tw
            } else if !zh.is_empty() {
                zh
            } else {
                en
            }
        }
        Lang::ZhCn => {
            if !zh.is_empty() {
                zh
            } else {
                en
            }
        }
        _ => {
            if !en.is_empty() {
                en
            } else {
                zh
            }
        }
    }
}

impl OnboardingStep {
    pub fn badge(&self, lang: Lang) -> &str {
        pick_str(lang, &self.badge_zh, &self.badge_tw, &self.badge_en)
    }

    pub fn title(&self, lang: Lang) -> &str {
        pick_str(lang, &self.title_zh, &self.title_tw, &self.title_en)
    }

    pub fn body(&self, lang: Lang) -> &str {
        pick_str(lang, &self.body_zh, &self.body_tw, &self.body_en)
    }

    pub fn tip(&self, lang: Lang) -> &str {
        pick_str(lang, &self.tip_zh, &self.tip_tw, &self.tip_en)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnboardingGuide {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub tooltips: BTreeMap<String, TooltipSpec>,
    #[serde(default)]
    pub steps: Vec<OnboardingStep>,
    /// Click-triggered one-time contextual mini-tours keyed by topic ID.
    #[serde(default)]
    pub contextual: BTreeMap<String, Vec<OnboardingStep>>,
    /// True when loaded from a user override JSON outside the bundled defaults.
    #[serde(skip)]
    pub is_override: bool,
}

const fn default_version() -> u32 {
    1
}

impl OnboardingGuide {
    pub fn bundled() -> Self {
        serde_json::from_str(DEFAULT_ONBOARDING_JSON)
            .expect("bundled assets/onboarding.json must be valid JSON")
    }

    pub fn from_json_str(raw: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(raw)
    }

    /// Load external override JSON if present and valid; otherwise fall back to bundled guide
    /// and return a bilingual `(zh, en)` warning when an existing override file was ignored.
    pub fn load_with_warning(override_path: Option<&Path>) -> (Self, Option<(String, String)>) {
        if let Some(path) = override_path
            && path.exists()
        {
            let disp = path.display();
            match std::fs::read_to_string(path) {
                Ok(text) => match Self::from_json_str(&text) {
                    Ok(mut guide) if !guide.steps.is_empty() => {
                        guide.is_override = true;
                        return (guide, None);
                    }
                    Ok(_) => {
                        return (
                            Self::bundled(),
                            Some((
                                format!("{disp} steps 为空，已回退内置引导"),
                                format!("{disp} has empty steps, fell back to bundled onboarding"),
                            )),
                        );
                    }
                    Err(e) => {
                        return (
                            Self::bundled(),
                            Some((
                                format!("{disp} 解析失败（{e}），已回退内置引导"),
                                format!(
                                    "{disp} failed to parse ({e}), fell back to bundled onboarding"
                                ),
                            )),
                        );
                    }
                },
                Err(e) => {
                    return (
                        Self::bundled(),
                        Some((
                            format!("{disp} 读取失败（{e}），已回退内置引导"),
                            format!(
                                "{disp} failed to read ({e}), fell back to bundled onboarding"
                            ),
                        )),
                    );
                }
            }
        }
        (Self::bundled(), None)
    }

    /// Load external override JSON if present and valid; otherwise fall back to bundled guide.
    pub fn load(override_path: Option<&Path>) -> Self {
        Self::load_with_warning(override_path).0
    }

    pub fn tooltip(&self, id: &str, lang: Lang) -> Option<(Cow<'_, str>, Cow<'_, str>)> {
        let spec = self.tooltips.get(id)?;
        if !self.is_override
            && let (Some(title), Some(body)) = (
                kata_core::i18n::tr_opt(lang, &format!("tip:{id}:title")),
                kata_core::i18n::tr_opt(lang, &format!("tip:{id}:body")),
            )
        {
            return Some((Cow::Borrowed(title), Cow::Borrowed(body)));
        }
        let (title, body) = spec.localized(lang);
        Some((Cow::Borrowed(title), Cow::Borrowed(body)))
    }

    pub fn step_badge<'a>(&'a self, step: &'a OnboardingStep, lang: Lang) -> Cow<'a, str> {
        if !self.is_override
            && let Some(v) = kata_core::i18n::tr_opt(lang, &format!("onboard:{}:badge", step.id))
        {
            return Cow::Borrowed(v);
        }
        Cow::Borrowed(step.badge(lang))
    }

    pub fn step_title<'a>(&'a self, step: &'a OnboardingStep, lang: Lang) -> Cow<'a, str> {
        if !self.is_override
            && let Some(v) = kata_core::i18n::tr_opt(lang, &format!("onboard:{}:title", step.id))
        {
            return Cow::Borrowed(v);
        }
        Cow::Borrowed(step.title(lang))
    }

    pub fn step_body<'a>(&'a self, step: &'a OnboardingStep, lang: Lang) -> Cow<'a, str> {
        if !self.is_override
            && let Some(v) = kata_core::i18n::tr_opt(lang, &format!("onboard:{}:body", step.id))
        {
            return Cow::Borrowed(v);
        }
        Cow::Borrowed(step.body(lang))
    }

    pub fn step_tip<'a>(&'a self, step: &'a OnboardingStep, lang: Lang) -> Cow<'a, str> {
        if !self.is_override
            && let Some(v) = kata_core::i18n::tr_opt(lang, &format!("onboard:{}:tip", step.id))
        {
            return Cow::Borrowed(v);
        }
        Cow::Borrowed(step.tip(lang))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum OnboardingMode {
    #[default]
    Global,
    Contextual(String),
}

#[derive(Debug, Clone)]
pub struct OnboardingState {
    pub active: bool,
    pub mode: OnboardingMode,
    pub step_index: usize,
    /// Auto-triggering of contextual click-triggered guides is enabled by the app shell
    /// (and explicitly in onboarding tests) so headless UI tests remain undisturbed.
    pub contextual_auto_enabled: bool,
    pub guide: OnboardingGuide,
    pub override_path: Option<PathBuf>,
}

impl Default for OnboardingState {
    fn default() -> Self {
        Self {
            active: false,
            mode: OnboardingMode::Global,
            step_index: 0,
            contextual_auto_enabled: false,
            guide: OnboardingGuide::bundled(),
            override_path: None,
        }
    }
}

impl OnboardingState {
    pub fn is_contextual(&self) -> bool {
        matches!(self.mode, OnboardingMode::Contextual(_))
    }

    pub fn active_topic(&self) -> Option<&str> {
        match &self.mode {
            OnboardingMode::Global => None,
            OnboardingMode::Contextual(topic) => Some(topic.as_str()),
        }
    }

    pub fn active_steps(&self) -> &[OnboardingStep] {
        match &self.mode {
            OnboardingMode::Global => &self.guide.steps,
            OnboardingMode::Contextual(topic) => self
                .guide
                .contextual
                .get(topic)
                .map(Vec::as_slice)
                .unwrap_or(&[]),
        }
    }

    pub fn total_steps(&self) -> usize {
        self.active_steps().len()
    }

    pub fn current_step(&self) -> Option<&OnboardingStep> {
        self.active_steps().get(self.step_index)
    }

    pub fn contextual_topic_count(&self) -> usize {
        self.guide.contextual.len()
    }

    pub fn start_global(&mut self) -> bool {
        if self.guide.steps.is_empty() {
            return false;
        }
        self.mode = OnboardingMode::Global;
        self.step_index = 0;
        self.active = true;
        true
    }

    pub fn start_contextual(&mut self, topic: &str) -> bool {
        if !self
            .guide
            .contextual
            .get(topic)
            .is_some_and(|steps| !steps.is_empty())
        {
            return false;
        }
        self.mode = OnboardingMode::Contextual(topic.to_string());
        self.step_index = 0;
        self.active = true;
        true
    }

    pub fn reload_guide(&mut self) -> Option<(String, String)> {
        let (guide, warning) = OnboardingGuide::load_with_warning(self.override_path.as_deref());
        self.guide = guide;
        if let OnboardingMode::Contextual(ref topic) = self.mode
            && !self
                .guide
                .contextual
                .get(topic)
                .is_some_and(|steps| !steps.is_empty())
        {
            self.active = false;
            self.mode = OnboardingMode::Global;
            self.step_index = 0;
        } else if self.step_index >= self.total_steps() {
            self.step_index = 0;
        }
        warning
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::UserAction;
    use crate::controller::AppController;
    use kata_core::{Config, Lang};

    const KNOWN_ANCHORS: &[&str] = &[
        "menu",
        "display_menu",
        "overlays",
        "overlay_children",
        "overlay_eval",
        "overlay_hints",
        "overlay_policy",
        "overlay_ownership",
        "analysis_menu",
        "hint",
        "draft",
        "guess",
        "edit",
        "coach",
        "refresh_engine",
        "mode_switch",
        "engine_menu",
        "sound",
        "board_theme",
        "records",
        "dark_mode",
        "engine_badge",
        "board",
        "playback_bar",
        "studio_players",
        "studio_movetree",
        "studio_graph",
        "studio_tabs",
        "edit_toolbox",
        "edit_notes",
        "records_tabs",
        "records_search",
        "dojo_source",
        "dojo_filters",
        "joseki_toolbar",
        "rating_header",
        "assessment_header",
        "ogs_header",
        "tree_zoom_header",
    ];

    #[test]
    fn bundled_onboarding_json_is_valid_and_complete() {
        let guide = OnboardingGuide::bundled();
        assert!(guide.version >= 1);
        assert!(
            guide.steps.len() >= 14,
            "expected >= 14 global onboarding steps, got {}",
            guide.steps.len()
        );
        assert!(
            guide.contextual.len() >= 12,
            "expected >= 12 contextual onboarding topics, got {}",
            guide.contextual.len()
        );
        assert!(
            guide.tooltips.len() >= 30,
            "expected >= 30 tooltips, got {}",
            guide.tooltips.len()
        );
        for (id, spec) in &guide.tooltips {
            assert!(!spec.title_zh.trim().is_empty(), "empty title_zh for {id}");
            assert!(!spec.body_zh.trim().is_empty(), "empty body_zh for {id}");
            assert!(!spec.title_en.trim().is_empty(), "empty title_en for {id}");
            assert!(!spec.body_en.trim().is_empty(), "empty body_en for {id}");
        }
        for step in &guide.steps {
            assert!(!step.id.trim().is_empty());
            assert!(!step.title(Lang::ZhCn).trim().is_empty());
            assert!(!step.body(Lang::ZhCn).trim().is_empty());
            assert!(!step.title(Lang::En).trim().is_empty());
            assert!(!step.body(Lang::En).trim().is_empty());
            if let Some(a) = step.anchor.as_deref() {
                assert!(
                    KNOWN_ANCHORS.contains(&a),
                    "unknown anchor {a:?} in step {}",
                    step.id
                );
            }
        }
        for (topic, steps) in &guide.contextual {
            assert!(!steps.is_empty(), "contextual topic {topic} has no steps");
            for step in steps {
                assert!(!step.id.trim().is_empty(), "empty step id in {topic}");
                for lang in [Lang::ZhCn, Lang::ZhTw, Lang::En] {
                    assert!(
                        !step.badge(lang).trim().is_empty(),
                        "empty badge for {topic}/{} ({lang:?})",
                        step.id
                    );
                    assert!(
                        !step.title(lang).trim().is_empty(),
                        "empty title for {topic}/{} ({lang:?})",
                        step.id
                    );
                    assert!(
                        !step.body(lang).trim().is_empty(),
                        "empty body for {topic}/{} ({lang:?})",
                        step.id
                    );
                    assert!(
                        !step.tip(lang).trim().is_empty(),
                        "empty tip for {topic}/{} ({lang:?})",
                        step.id
                    );
                }
                if let Some(a) = step.anchor.as_deref() {
                    assert!(
                        KNOWN_ANCHORS.contains(&a),
                        "unknown anchor {a:?} in contextual step {topic}/{}",
                        step.id
                    );
                }
                // Verify all 10 locales resolve non-empty strings via i18n keys.
                let en_title = guide.step_title(step, Lang::En).into_owned();
                let zh_title = guide.step_title(step, Lang::ZhCn).into_owned();
                for lang in Lang::ALL {
                    for suffix in ["badge", "title", "body", "tip"] {
                        let key = format!("onboard:{}:{suffix}", step.id);
                        let val = kata_core::i18n::tr_opt(lang, &key)
                            .unwrap_or_else(|| panic!("missing i18n key {key} for {lang:?}"));
                        assert!(!val.trim().is_empty(), "empty {key} for {lang:?}");
                    }
                    if !matches!(lang, Lang::En | Lang::ZhCn) {
                        let t = guide.step_title(step, lang);
                        assert_ne!(
                            t.as_ref(),
                            en_title.as_str(),
                            "contextual step {} title stayed EN for {lang:?}",
                            step.id
                        );
                        assert_ne!(
                            t.as_ref(),
                            zh_title.as_str(),
                            "contextual step {} title stayed zh-CN for {lang:?}",
                            step.id
                        );
                    }
                }
            }
        }
        // Verify the 3 new global steps also have native translations in all 10 locales.
        for step in &guide.steps[11..] {
            let en_title = guide.step_title(step, Lang::En).into_owned();
            let zh_title = guide.step_title(step, Lang::ZhCn).into_owned();
            for lang in Lang::ALL {
                for suffix in ["badge", "title", "body", "tip"] {
                    let key = format!("onboard:{}:{suffix}", step.id);
                    let val = kata_core::i18n::tr_opt(lang, &key)
                        .unwrap_or_else(|| panic!("missing i18n key {key} for {lang:?}"));
                    assert!(!val.trim().is_empty(), "empty {key} for {lang:?}");
                }
                if !matches!(lang, Lang::En | Lang::ZhCn) {
                    let t = guide.step_title(step, lang);
                    assert_ne!(
                        t.as_ref(),
                        en_title.as_str(),
                        "global step {} title stayed EN for {lang:?}",
                        step.id
                    );
                    assert_ne!(
                        t.as_ref(),
                        zh_title.as_str(),
                        "global step {} title stayed zh-CN for {lang:?}",
                        step.id
                    );
                }
            }
        }
    }

    #[test]
    fn external_json_override_and_fallback_and_persistence() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "kata_rs_onboarding_{}_{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let override_path = dir.join("onboarding.json");

        // Invalid JSON gracefully falls back to bundled guide.
        std::fs::write(&override_path, "{broken json").unwrap();
        let fallback = OnboardingGuide::load(Some(&override_path));
        assert_eq!(fallback.steps.len(), OnboardingGuide::bundled().steps.len());

        // Valid custom JSON overrides steps & tooltips with zero code changes.
        let custom = r#"{
          "version": 9,
          "tooltips": {
            "edit": { "title_zh": "自定义编辑", "body_zh": "来自外部 JSON", "title_en": "Custom Edit", "body_en": "From JSON" }
          },
          "steps": [
            { "id": "custom1", "anchor": "edit", "placement": "below", "badge_zh": "自定义", "title_zh": "第一步", "body_zh": "外置加载成功", "badge_en": "Custom", "title_en": "Step 1", "body_en": "Loaded" }
          ]
        }"#;
        std::fs::write(&override_path, custom).unwrap();
        let loaded = OnboardingGuide::load(Some(&override_path));
        assert_eq!(loaded.version, 9);
        assert_eq!(loaded.steps.len(), 1);
        assert_eq!(
            loaded.tooltip("edit", Lang::ZhCn),
            Some((Cow::Borrowed("自定义编辑"), Cow::Borrowed("来自外部 JSON")))
        );

        // Bundled guide serves native localized tooltips & steps across all 10 locales.
        let bundled = OnboardingGuide::bundled();
        let (en_t, _) = bundled.tooltip("edit", Lang::En).unwrap();
        let (zh_t, _) = bundled.tooltip("edit", Lang::ZhCn).unwrap();
        let first_step = &bundled.steps[0];
        let en_step_t = bundled.step_title(first_step, Lang::En).into_owned();
        let zh_step_t = bundled.step_title(first_step, Lang::ZhCn).into_owned();
        for lang in [
            Lang::ZhTw,
            Lang::De,
            Lang::Fr,
            Lang::Jp,
            Lang::Ko,
            Lang::Ru,
            Lang::Tr,
            Lang::Ua,
        ] {
            let (t, b) = bundled.tooltip("edit", lang).expect("bundled edit tooltip");
            assert!(!t.is_empty() && !b.is_empty());
            assert_ne!(t.as_ref(), en_t.as_ref(), "edit tooltip stayed EN for {lang:?}");
            assert_ne!(t.as_ref(), zh_t.as_ref(), "edit tooltip stayed zh-CN for {lang:?}");
            let st = bundled.step_title(first_step, lang);
            assert_ne!(st.as_ref(), en_step_t.as_str(), "step title stayed EN for {lang:?}");
            assert_ne!(st.as_ref(), zh_step_t.as_str(), "step title stayed zh-CN for {lang:?}");
        }

        // First-run gating & persistence in temp config.json.
        let cfg_path = dir.join("config.json");
        let cfg = Config::default();
        cfg.save_to(&cfg_path).unwrap();
        let mut ctrl = AppController::new(cfg);
        ctrl.set_config_path(cfg_path.clone());
        assert_eq!(ctrl.onboarding.guide.version, 9);
        ctrl.maybe_start_first_run_onboarding();
        assert!(ctrl.onboarding.active);
        assert_eq!(ctrl.onboarding.step_index, 0);

        ctrl.dispatch(UserAction::OnboardingSkip);
        assert!(!ctrl.onboarding.active);
        assert!(ctrl.config.ui_state.onboarding_completed);
        assert_eq!(ctrl.config.ui_state.onboarding_version, 9);

        let reloaded_cfg = Config::load_from(&cfg_path).unwrap();
        let mut ctrl2 = AppController::new(reloaded_cfg);
        ctrl2.set_config_path(cfg_path);
        ctrl2.maybe_start_first_run_onboarding();
        assert!(!ctrl2.onboarding.active, "completed v9 must not re-open");

        // Re-opening manually always works.
        ctrl2.dispatch(UserAction::StartOnboardingTour);
        assert!(ctrl2.onboarding.active);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn contextual_onboarding_triggers_once_persists_and_resets() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "kata_rs_ctx_onboarding_{}_{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg_path = dir.join("config.json");
        let cfg = Config::default();
        cfg.save_to(&cfg_path).unwrap();

        // 1. Bare AppController::new must NOT auto-trigger contextual guides.
        let mut bare = AppController::new(Config::default());
        assert!(!bare.onboarding.contextual_auto_enabled);
        bare.dispatch(UserAction::ToggleEditMode);
        assert!(!bare.onboarding.active);
        bare.dispatch(UserAction::ToggleDraftMode);
        assert!(!bare.onboarding.active);
        bare.dispatch(UserAction::RequestProgressiveHint);
        assert!(!bare.onboarding.active);

        // 2. App shell path enables contextual auto-trigger & starts global tour first.
        let mut ctrl = AppController::new(cfg);
        ctrl.set_config_path(cfg_path.clone());
        ctrl.maybe_start_first_run_onboarding();
        assert!(ctrl.onboarding.contextual_auto_enabled);
        assert!(ctrl.onboarding.active);
        assert_eq!(ctrl.onboarding.mode, OnboardingMode::Global);

        // Must never interrupt an active global tour.
        assert!(!ctrl.trigger_contextual_onboarding("ctx_records"));
        assert!(ctrl.onboarding.active);
        assert_eq!(ctrl.onboarding.mode, OnboardingMode::Global);

        // 3. Finish global tour -> entering Edit mode triggers ctx_edit once.
        ctrl.dispatch(UserAction::OnboardingSkip);
        assert!(!ctrl.onboarding.active);
        assert!(ctrl.config.ui_state.onboarding_completed);

        ctrl.dispatch(UserAction::ToggleEditMode);
        assert!(ctrl.edit.active);
        assert!(ctrl.onboarding.active);
        assert_eq!(
            ctrl.onboarding.mode,
            OnboardingMode::Contextual("ctx_edit".to_string())
        );

        // 4. Advance through all ctx_edit steps to completion -> persists seen topic.
        let edit_total = ctrl.onboarding.total_steps();
        assert!(edit_total >= 2);
        for _ in 0..edit_total {
            ctrl.dispatch(UserAction::OnboardingNext);
        }
        assert!(!ctrl.onboarding.active);
        assert_eq!(ctrl.onboarding.mode, OnboardingMode::Global);
        assert!(ctrl.has_seen_onboarding_topic("ctx_edit"));

        // 5. Exiting and re-entering Edit mode does NOT re-trigger.
        ctrl.dispatch(UserAction::ToggleEditMode);
        assert!(!ctrl.edit.active);
        ctrl.dispatch(UserAction::ToggleEditMode);
        assert!(ctrl.edit.active);
        assert!(!ctrl.onboarding.active);

        // Reloading config into a fresh controller also remembers seen topic.
        let reloaded_cfg = Config::load_from(&cfg_path).unwrap();
        assert!(
            reloaded_cfg
                .ui_state
                .onboarding_seen_topics
                .contains(&"ctx_edit".to_string())
        );
        let mut ctrl2 = AppController::new(reloaded_cfg);
        ctrl2.set_config_path(cfg_path.clone());
        ctrl2.maybe_start_first_run_onboarding();
        assert!(!ctrl2.onboarding.active);
        ctrl2.dispatch(UserAction::ToggleEditMode);
        assert!(!ctrl2.onboarding.active, "seen ctx_edit must stay dismissed");

        // 6. Trigger ctx_records and skip -> also persisted and does not re-trigger.
        assert!(ctrl2.trigger_contextual_onboarding("ctx_records"));
        assert_eq!(
            ctrl2.onboarding.mode,
            OnboardingMode::Contextual("ctx_records".to_string())
        );
        ctrl2.dispatch(UserAction::OnboardingSkip);
        assert!(!ctrl2.onboarding.active);
        assert!(ctrl2.has_seen_onboarding_topic("ctx_records"));
        assert!(!ctrl2.trigger_contextual_onboarding("ctx_records"));

        // 7. ResetAllOnboarding clears global + contextual state and persists.
        ctrl2.dispatch(UserAction::ResetAllOnboarding);
        assert!(!ctrl2.config.ui_state.onboarding_completed);
        assert_eq!(ctrl2.config.ui_state.onboarding_version, 0);
        assert!(ctrl2.config.ui_state.onboarding_seen_topics.is_empty());

        let after_reset = Config::load_from(&cfg_path).unwrap();
        assert!(!after_reset.ui_state.onboarding_completed);
        assert_eq!(after_reset.ui_state.onboarding_version, 0);
        assert!(after_reset.ui_state.onboarding_seen_topics.is_empty());

        // Now ctx_edit triggers once again.
        ctrl2.dispatch(UserAction::ToggleEditMode); // exit
        ctrl2.dispatch(UserAction::ToggleEditMode); // re-enter
        assert!(ctrl2.onboarding.active);
        assert_eq!(
            ctrl2.onboarding.mode,
            OnboardingMode::Contextual("ctx_edit".to_string())
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
