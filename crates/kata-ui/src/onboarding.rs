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

#[derive(Debug, Clone)]
pub struct OnboardingState {
    pub active: bool,
    pub step_index: usize,
    pub guide: OnboardingGuide,
    pub override_path: Option<PathBuf>,
}

impl Default for OnboardingState {
    fn default() -> Self {
        Self {
            active: false,
            step_index: 0,
            guide: OnboardingGuide::bundled(),
            override_path: None,
        }
    }
}

impl OnboardingState {
    pub fn total_steps(&self) -> usize {
        self.guide.steps.len()
    }

    pub fn current_step(&self) -> Option<&OnboardingStep> {
        self.guide.steps.get(self.step_index)
    }

    pub fn reload_guide(&mut self) -> Option<(String, String)> {
        let (guide, warning) = OnboardingGuide::load_with_warning(self.override_path.as_deref());
        self.guide = guide;
        if self.step_index >= self.guide.steps.len() {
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
    ];

    #[test]
    fn bundled_onboarding_json_is_valid_and_complete() {
        let guide = OnboardingGuide::bundled();
        assert!(guide.version >= 1);
        assert!(
            guide.steps.len() >= 11,
            "expected >= 11 onboarding steps, got {}",
            guide.steps.len()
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
}
