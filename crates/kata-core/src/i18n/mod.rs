//! Unified JSON-backed 10-language i18n store with optional user overrides.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Lang {
    En,
    De,
    Fr,
    Ua,
    Ru,
    #[default]
    ZhCn,
    ZhTw,
    Ko,
    Jp,
    Tr,
}

impl Lang {
    /// All 10 supported locales, with Simplified Chinese (and Traditional Chinese) first.
    pub const ALL: [Lang; 10] = [
        Self::ZhCn,
        Self::ZhTw,
        Self::En,
        Self::De,
        Self::Fr,
        Self::Ua,
        Self::Ru,
        Self::Ko,
        Self::Jp,
        Self::Tr,
    ];

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "en" | "en-us" | "en_us" | "en-gb" | "uk" => Self::En,
            "de" | "de-de" | "de_de" => Self::De,
            "fr" | "fr-fr" | "fr_fr" => Self::Fr,
            "ua" | "uk-ua" | "uk_ua" => Self::Ua,
            "ru" | "ru-ru" | "ru_ru" => Self::Ru,
            "tw" | "zh-tw" | "zh_tw" | "zh-hant" | "zh-hk" => Self::ZhTw,
            "ko" | "ko-kr" | "ko_kr" => Self::Ko,
            "jp" | "ja" | "ja-jp" | "ja_jp" => Self::Jp,
            "tr" | "tr-tr" | "tr_tr" => Self::Tr,
            "cn" | "zh" | "zh-cn" | "zh_cn" | "zh-hans" => Self::ZhCn,
            _ => Self::ZhCn,
        }
    }

    pub const fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::De => "de",
            Self::Fr => "fr",
            Self::Ua => "ua",
            Self::Ru => "ru",
            Self::ZhCn => "zh-CN",
            Self::ZhTw => "tw",
            Self::Ko => "ko",
            Self::Jp => "jp",
            Self::Tr => "tr",
        }
    }

    pub const fn locale_file_stem(self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::ZhTw => "zh-TW",
            Self::En => "en",
            Self::De => "de",
            Self::Fr => "fr",
            Self::Ua => "ua",
            Self::Ru => "ru",
            Self::Ko => "ko",
            Self::Jp => "jp",
            Self::Tr => "tr",
        }
    }

    pub const fn short_code(self) -> &'static str {
        match self {
            Self::En => "EN",
            Self::De => "DE",
            Self::Fr => "FR",
            Self::Ua => "UA",
            Self::Ru => "RU",
            Self::ZhCn => "简",
            Self::ZhTw => "繁",
            Self::Ko => "KO",
            Self::Jp => "JP",
            Self::Tr => "TR",
        }
    }

    pub const fn native_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::De => "Deutsch",
            Self::Fr => "Français",
            Self::Ua => "Українська",
            Self::Ru => "Русский",
            Self::ZhCn => "简体中文",
            Self::ZhTw => "繁體中文",
            Self::Ko => "한국어",
            Self::Jp => "日本語",
            Self::Tr => "Türkçe",
        }
    }

    pub const fn is_cjk(self) -> bool {
        matches!(self, Self::ZhCn | Self::ZhTw | Self::Jp | Self::Ko)
    }
}

/// Argument for [`tr_format`].
#[derive(Debug, Clone)]
pub enum FmtArg {
    Num(f64),
    Int(i64),
    Text(String),
}

impl FmtArg {
    fn render(&self, spec: &str) -> String {
        match self {
            FmtArg::Text(s) => s.clone(),
            FmtArg::Int(i) => match spec {
                "" => i.to_string(),
                other => format_spec(*i as f64, other),
            },
            FmtArg::Num(f) => match spec {
                "" => {
                    if f.fract() == 0.0 && f.abs() < 1e15 {
                        format!("{}", *f as i64)
                    } else {
                        format!("{f}")
                    }
                }
                other => format_spec(*f, other),
            },
        }
    }
}

fn format_spec(value: f64, spec: &str) -> String {
    // supports Python-style numeric format specs: .0f .1f .2f .0% .1% .2%
    if let Some(percent) = spec.strip_suffix('%') {
        let scaled = value * 100.0;
        match percent {
            ".0" => format!("{scaled:.0}%"),
            ".1" => format!("{scaled:.1}%"),
            ".2" => format!("{scaled:.2}%"),
            _ => format!("{scaled}{spec}"),
        }
    } else {
        // python fixed-point specs carry a trailing `f` (e.g. `.1f`)
        let plain = spec.strip_suffix('f').unwrap_or(spec);
        match plain {
            ".0" => format!("{value:.0}"),
            ".1" => format!("{value:.1}"),
            ".2" => format!("{value:.2}"),
            ".3" => format!("{value:.3}"),
            _ => format!("{value}{spec}"),
        }
    }
}

/// Translate `key` for `lang`, returning `None` if neither the active locale
/// nor English defines a non-empty entry.
pub fn tr_opt(lang: Lang, key: &str) -> Option<&'static str> {
    store::lookup(lang, key).or_else(|| store::lookup(Lang::En, key))
}

/// Translate `key` for `lang` without allocating on cache hit.
pub fn tr_str(lang: Lang, key: &str) -> std::borrow::Cow<'static, str> {
    match tr_opt(lang, key) {
        Some(s) => std::borrow::Cow::Borrowed(s),
        None => std::borrow::Cow::Owned(key.to_string()),
    }
}

/// Translate `key` for `lang`. Priority: user override JSON -> bundled
/// locale JSON -> English override/bundled JSON -> raw key.
pub fn tr(lang: Lang, key: &str) -> String {
    tr_opt(lang, key).unwrap_or(key).to_string()
}

/// Translate and substitute `{name}` / `{name:.1f}` / `{name:.2%}` placeholders.
pub fn tr_format(lang: Lang, key: &str, args: &[(&str, FmtArg)]) -> String {
    let template = tr(lang, key);
    format_template(&template, args)
}

/// Substitute `{name[:spec]}` placeholders in a translated template.
pub fn format_template(template: &str, args: &[(&str, FmtArg)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let token = &after[..end];
        let (name, spec) = match token.split_once(':') {
            Some((n, s)) => (n, s),
            None => (token, ""),
        };
        if let Some((_, arg)) = args.iter().find(|(n, _)| *n == name) {
            out.push_str(&arg.render(spec));
        } else {
            out.push('{');
            out.push_str(token);
            out.push('}');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

mod store;

pub use store::load_user_locale_overrides;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tr_falls_back_english_then_key() {
        assert_eq!(tr(Lang::En, "short color B"), "B");
        assert_eq!(tr(Lang::ZhCn, "short color B"), "黑");
        assert_eq!(tr(Lang::En, "nonexistent key"), "nonexistent key");
        assert_eq!(tr(Lang::ZhCn, "nonexistent key"), "nonexistent key");
    }

    #[test]
    fn tr_ai_names_bilingual() {
        assert_eq!(tr(Lang::ZhCn, "ai:p:rank"), "参考段位");
        assert_eq!(tr(Lang::En, "ai:p:rank"), "Calibrated Rank");
        assert_eq!(tr(Lang::ZhCn, "ai:default"), "KataGo");
    }

    #[test]
    fn template_formatting_specs() {
        let args: Vec<(&str, FmtArg)> = vec![
            ("visits", FmtArg::Num(1200.0)),
            ("points_lost", FmtArg::Num(3.26)),
            ("probability", FmtArg::Num(0.4567)),
            ("move", FmtArg::Text("Q16".into())),
            ("num", FmtArg::Int(3)),
        ];
        assert_eq!(
            format_template("extra analysis {visits}", &args),
            "extra analysis 1200"
        );
        assert_eq!(
            format_template("point loss {points_lost:.1f}", &args),
            "point loss 3.3"
        );
        assert_eq!(
            format_template("rank {probability:.2%}", &args),
            "rank 45.67%"
        );
        assert_eq!(
            format_template("best {probability:.1%}", &args),
            "best 45.7%"
        );
        assert_eq!(format_template("move {move}", &args), "move Q16");
        assert_eq!(format_template("{num} seconds", &args), "3 seconds");
        // unknown placeholder kept verbatim
        assert_eq!(format_template("keep {unknown}", &args), "keep {unknown}");
    }

    #[test]
    fn tr_format_combines() {
        let out = tr_format(
            Lang::ZhCn,
            "ending insert mode",
            &[("num_copied", FmtArg::Int(4))],
        );
        assert_eq!(out, "嵌入完毕， 复制4手棋");
        let out = tr_format(
            Lang::En,
            "ending insert mode",
            &[("num_copied", FmtArg::Int(4))],
        );
        assert_eq!(out, "Inserting exchange(s) done, copied 4 following moves.");
    }

    #[test]
    fn all_ten_json_locales_have_identical_keys_and_non_empty_values() {
        use std::collections::BTreeSet;
        let en_table = store::bundled_table(Lang::En);
        let en_keys: BTreeSet<&str> = en_table.keys().map(String::as_str).collect();
        assert_eq!(en_keys.len(), 1812);
        for lang in Lang::ALL {
            let table = store::bundled_table(lang);
            let keys: BTreeSet<&str> = table.keys().map(String::as_str).collect();
            assert_eq!(keys, en_keys, "{lang:?} JSON keys differ from en.json");
            assert!(
                table.values().all(|v| !v.is_empty()),
                "{lang:?} JSON has empty translation value"
            );
        }
    }

    #[test]
    fn all_ten_json_locales_have_matching_placeholders() {
        use std::collections::BTreeSet;
        fn placeholders(s: &str) -> BTreeSet<String> {
            let mut out = BTreeSet::new();
            let mut rest = s;
            while let Some(start) = rest.find('{') {
                let after = &rest[start + 1..];
                let Some(end) = after.find('}') else { break };
                let token = &after[..end];
                let name = token.split(':').next().unwrap_or("");
                if !name.is_empty()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    out.insert(name.to_string());
                }
                rest = &after[end + 1..];
            }
            out
        }
        let en_table = store::bundled_table(Lang::En);
        for lang in Lang::ALL {
            if lang == Lang::En {
                continue;
            }
            let table = store::bundled_table(lang);
            for (k, en_val) in en_table {
                let val = table.get(k).expect("key parity checked above");
                assert_eq!(
                    placeholders(en_val),
                    placeholders(val),
                    "placeholder mismatch for {lang:?}/{k}: en={en_val:?} vs {val:?}"
                );
            }
        }
    }

    #[test]
    fn user_locale_overrides_from_temp_dir_and_malformed_fallback() {
        let dir = std::env::temp_dir().join(format!(
            "kata_rs_i18n_override_test_{}_{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("zh-CN.json"),
            r#"{"Opening": "自定义布局", "Endgame": "", "custom_only": "你好"}"#,
        )
        .unwrap();
        std::fs::write(dir.join("en.json"), "{ invalid json").unwrap();
        // Oversized (>4 MiB) override file must be skipped safely.
        let oversized = format!(r#"{{"Opening": "{}"}}"#, "x".repeat(4 * 1024 * 1024 + 64));
        std::fs::write(dir.join("de.json"), oversized).unwrap();
        let overrides = store::load_overrides_from_dir(&dir);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(
            store::lookup_in(Lang::ZhCn, "Opening", Some(&overrides)),
            Some("自定义布局")
        );
        // empty override value is ignored and falls back to bundled JSON
        assert_eq!(
            store::lookup_in(Lang::ZhCn, "Endgame", Some(&overrides)),
            Some("官子")
        );
        assert_eq!(
            store::lookup_in(Lang::ZhCn, "custom_only", Some(&overrides)),
            Some("你好")
        );
        // malformed en.json is safely ignored
        assert_eq!(
            store::lookup_in(Lang::En, "Opening", Some(&overrides)),
            Some("Opening")
        );
        // oversized de.json is safely ignored
        assert!(!overrides.contains_key(&Lang::De));
    }

    #[test]
    fn all_ten_locales_round_trip_and_resolve_core_keys() {
        assert_eq!(Lang::ALL.len(), 10);
        assert_eq!(Lang::ALL[0], Lang::ZhCn);
        for lang in Lang::ALL {
            assert_eq!(Lang::parse(lang.code()), lang);
            assert!(
                store::bundled_table(lang).len() >= 1040,
                "{lang:?} only loaded {} entries",
                store::bundled_table(lang).len()
            );
            for key in [
                "menu:newgame",
                "menu:playersetup",
                "ai:p:rank",
                "strength:dan",
                "strength:kyu",
                "short color B",
                "Jigo",
            ] {
                let val = tr(lang, key);
                assert!(!val.is_empty(), "{lang:?} missing {key}");
                assert!(
                    store::bundled_table(lang).contains_key(key),
                    "{lang:?} missing JSON entry for {key}"
                );
            }
        }
        assert_eq!(Lang::parse("ja-JP"), Lang::Jp);
        assert_eq!(Lang::parse("zh-TW"), Lang::ZhTw);
        assert_eq!(Lang::parse("uk-UA"), Lang::Ua);
        assert_eq!(tr(Lang::ZhCn, "ai:antimirror"), "破模仿棋");
    }

    #[test]
    fn ai_param_keys_resolve_in_both_languages() {
        for key in [
            "ai/param/automatic",
            "ai/param/pda",
            "ai/param/target_score",
            "ai/param/strength",
            "ai/param/opening_moves",
            "ai/param/max_points_lost",
            "ai/param/min_visits",
            "ai/param/settled_weight",
            "ai/param/opponent_fac",
            "ai/param/attach_penalty",
            "ai/param/tenuki_penalty",
            "ai/param/weaken_fac",
            "ai/param/pick_override",
            "ai/param/pick_override_two",
            "ai/param/lower_bound",
            "ai/param/pick_n",
            "ai/param/pick_frac",
            "ai/param/endgame",
            "ai/param/stddev",
            "ai/param/threshold",
            "ai/param/line_weight",
            "ai/param/kyu_rank",
            "ai/param/human_kyu_rank",
            "ai/param/modern_style",
            "ai/param/pro_year",
        ] {
            let zh = tr(Lang::ZhCn, key);
            let en = tr(Lang::En, key);
            assert_ne!(zh, key, "missing zh translation for {key}");
            assert_ne!(en, key, "missing en translation for {key}");
        }
    }

    #[test]
    fn traditional_terminology_overrides() {
        // zh-CN / zh-TW traditional Go terms layered over the upstream .po
        assert_eq!(tr(Lang::ZhCn, "Opening"), "布局");
        assert_eq!(tr(Lang::ZhTw, "Opening"), "佈局");
        assert_eq!(tr(Lang::ZhCn, "Endgame"), "官子");
        assert_eq!(tr(Lang::ZhTw, "Endgame"), "官子");
        assert_eq!(
            tr_format(
                Lang::ZhCn,
                "Info:PV",
                &[("pv", FmtArg::Text("D4,Q16".into()))]
            ),
            "变化图: D4,Q16"
        );
        assert_eq!(
            tr_format(Lang::ZhTw, "Info:PV", &[("pv", FmtArg::Text("D4".into()))]),
            "變化圖: D4"
        );
        assert_eq!(
            tr_format(
                Lang::ZhCn,
                "Info:undo predicted PV",
                &[("pv", FmtArg::Text("Q16".into()))]
            ),
            "推荐变化图: Q16"
        );
        assert_eq!(
            tr_format(
                Lang::ZhTw,
                "Info:undo predicted PV",
                &[("pv", FmtArg::Text("Q16".into()))]
            ),
            "推薦變化圖: Q16"
        );
        assert_eq!(tr(Lang::ZhCn, "ai:human"), "拟人棋风");
        assert_eq!(tr(Lang::ZhTw, "ai:human"), "擬人棋風");
        assert_eq!(tr(Lang::ZhCn, "engine:humanlike_model"), "拟人棋风模型路径");
        assert_eq!(tr(Lang::ZhTw, "engine:humanlike_model"), "擬人棋風模型路徑");
        let (cn_model, tw_model) = ("拟人棋风模型", "擬人棋風模型");
        assert!(tr(Lang::ZhCn, "human model required").contains(cn_model));
        assert!(tr(Lang::ZhTw, "human model required").contains(tw_model));
        assert!(tr(Lang::ZhCn, "human model no policy").contains(cn_model));
        assert!(tr(Lang::ZhTw, "human model no policy").contains(tw_model));
        assert!(tr(Lang::ZhCn, "human model prompt").contains(cn_model));
        assert!(tr(Lang::ZhTw, "human model prompt").contains(tw_model));
        assert!(tr(Lang::ZhCn, "setup position explanation").contains("官子"));
        assert!(tr(Lang::ZhTw, "setup position explanation").contains("官子"));
        assert!(!tr(Lang::ZhCn, "setup position explanation").contains("终盘"));
        assert_eq!(tr(Lang::ZhCn, "stone_scoring"), "古谱数子规则");
        assert_eq!(tr(Lang::ZhTw, "stone_scoring"), "古譜數子規則");
        assert_eq!(
            tr_format(
                Lang::ZhCn,
                "gui-locked",
                &[("action", FmtArg::Text("save".into()))]
            ),
            "在分布式自我对弈训练模式中，不允许save操作。请先停止贡献以退出此模式。"
        );
        assert_eq!(
            tr_format(
                Lang::En,
                "gui-locked",
                &[("action", FmtArg::Text("save".into()))]
            ),
            "Action save not allowed in distributed self-play training mode. Stop contributing to leave this mode."
        );
        // other languages keep their upstream .po values untouched
        assert_eq!(tr(Lang::En, "Opening"), "Opening");
        assert_eq!(tr(Lang::En, "Info:PV"), "PV: {pv}");
        assert_eq!(tr(Lang::Jp, "Endgame"), "終盤");
    }

    #[test]
    fn bundled_locales_contain_no_kivy_bbcode_and_have_engine_setup_keys() {
        let forbidden = ["[color=", "[/color]", "[ref=", "[/ref]", "[b]", "[/b]"];
        let required = [
            "engine_recovery:crash_heading",
            "engine_recovery:crash_hint",
            "engine_recovery:error_detail",
            "engine_recovery:exit_code",
            "engine_recovery:remote_heading",
            "engine_recovery:remote_hint",
            "engine_recovery:remote_title",
            "engine_setup:body_config_missing",
            "engine_setup:body_missing",
            "engine_setup:body_model_missing",
            "engine_setup:manual_setup",
            "engine_setup:not_now",
            "engine_setup:offline_tip",
            "engine_setup:one_click_download",
            "engine_setup:status_config_missing",
            "engine_setup:status_missing",
            "engine_setup:status_model_missing",
            "engine_setup:title_config_missing",
            "engine_setup:title_missing",
            "engine_setup:title_model_missing",
        ];
        for lang in Lang::ALL {
            let table = store::bundled_table(lang);
            for (k, v) in table.iter() {
                for tag in forbidden {
                    assert!(
                        !v.contains(tag),
                        "{lang:?} key {k:?} contains raw BBCode tag {tag:?}: {v:?}"
                    );
                }
            }
            for key in required {
                let val = table
                    .get(key)
                    .unwrap_or_else(|| panic!("{lang:?} missing required key {key}"));
                assert!(!val.trim().is_empty(), "{lang:?} key {key} is empty");
            }
            assert!(
                table["engine_recovery:exit_code"].contains("{code}"),
                "{lang:?} engine_recovery:exit_code missing {{code}}"
            );
        }
    }
}
