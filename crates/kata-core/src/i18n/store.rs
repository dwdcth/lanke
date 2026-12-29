//! Unified JSON locale store for embedded translations and optional user overrides.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use super::Lang;

static LOCALE_EN: OnceLock<HashMap<String, String>> = OnceLock::new();
static LOCALE_DE: OnceLock<HashMap<String, String>> = OnceLock::new();
static LOCALE_FR: OnceLock<HashMap<String, String>> = OnceLock::new();
static LOCALE_UA: OnceLock<HashMap<String, String>> = OnceLock::new();
static LOCALE_RU: OnceLock<HashMap<String, String>> = OnceLock::new();
static LOCALE_ZH_CN: OnceLock<HashMap<String, String>> = OnceLock::new();
static LOCALE_ZH_TW: OnceLock<HashMap<String, String>> = OnceLock::new();
static LOCALE_KO: OnceLock<HashMap<String, String>> = OnceLock::new();
static LOCALE_JP: OnceLock<HashMap<String, String>> = OnceLock::new();
static LOCALE_TR: OnceLock<HashMap<String, String>> = OnceLock::new();

static USER_OVERRIDES: OnceLock<HashMap<Lang, HashMap<String, String>>> = OnceLock::new();

pub(super) fn parse_locale_json(raw: &str) -> Result<HashMap<String, String>, serde_json::Error> {
    let parsed: HashMap<String, String> = serde_json::from_str(raw)?;
    Ok(parsed
        .into_iter()
        .filter(|(k, v)| !k.is_empty() && !v.is_empty())
        .collect())
}

pub(super) fn bundled_table(lang: Lang) -> &'static HashMap<String, String> {
    match lang {
        Lang::En => LOCALE_EN.get_or_init(|| {
            parse_locale_json(include_str!("../../assets/locales/en.json"))
                .expect("bundled en.json must be valid JSON")
        }),
        Lang::De => LOCALE_DE.get_or_init(|| {
            parse_locale_json(include_str!("../../assets/locales/de.json"))
                .expect("bundled de.json must be valid JSON")
        }),
        Lang::Fr => LOCALE_FR.get_or_init(|| {
            parse_locale_json(include_str!("../../assets/locales/fr.json"))
                .expect("bundled fr.json must be valid JSON")
        }),
        Lang::Ua => LOCALE_UA.get_or_init(|| {
            parse_locale_json(include_str!("../../assets/locales/ua.json"))
                .expect("bundled ua.json must be valid JSON")
        }),
        Lang::Ru => LOCALE_RU.get_or_init(|| {
            parse_locale_json(include_str!("../../assets/locales/ru.json"))
                .expect("bundled ru.json must be valid JSON")
        }),
        Lang::ZhCn => LOCALE_ZH_CN.get_or_init(|| {
            parse_locale_json(include_str!("../../assets/locales/zh-CN.json"))
                .expect("bundled zh-CN.json must be valid JSON")
        }),
        Lang::ZhTw => LOCALE_ZH_TW.get_or_init(|| {
            parse_locale_json(include_str!("../../assets/locales/zh-TW.json"))
                .expect("bundled zh-TW.json must be valid JSON")
        }),
        Lang::Ko => LOCALE_KO.get_or_init(|| {
            parse_locale_json(include_str!("../../assets/locales/ko.json"))
                .expect("bundled ko.json must be valid JSON")
        }),
        Lang::Jp => LOCALE_JP.get_or_init(|| {
            parse_locale_json(include_str!("../../assets/locales/jp.json"))
                .expect("bundled jp.json must be valid JSON")
        }),
        Lang::Tr => LOCALE_TR.get_or_init(|| {
            parse_locale_json(include_str!("../../assets/locales/tr.json"))
                .expect("bundled tr.json must be valid JSON")
        }),
    }
}

const MAX_USER_LOCALE_BYTES: u64 = 4 * 1024 * 1024;

fn candidate_filenames(lang: Lang) -> Vec<String> {
    let mut names = vec![format!("{}.json", lang.locale_file_stem())];
    match lang {
        Lang::ZhCn => names.push("cn.json".to_string()),
        Lang::ZhTw => names.push("tw.json".to_string()),
        _ => {}
    }
    names
}

fn read_locale_file_capped(path: &Path) -> Option<String> {
    use std::io::Read as _;
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_USER_LOCALE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_USER_LOCALE_BYTES {
        return None;
    }
    String::from_utf8(bytes).ok()
}

pub(super) fn load_overrides_from_dir(dir: &Path) -> HashMap<Lang, HashMap<String, String>> {
    let mut out = HashMap::new();
    for lang in Lang::ALL {
        for filename in candidate_filenames(lang) {
            let path = dir.join(filename);
            if let Some(raw) = read_locale_file_capped(&path)
                && let Ok(map) = parse_locale_json(&raw)
                && !map.is_empty()
            {
                out.insert(lang, map);
                break;
            }
        }
    }
    out
}

/// Load optional runtime locale override JSON files from `dir` (e.g.
/// `~/.katrain/locales/zh-CN.json`). Missing directories or malformed files
/// are safely ignored so bundled locales always remain available.
///
/// Only the first call takes effect per process.
pub fn load_user_locale_overrides(dir: &Path) {
    let _ = USER_OVERRIDES.get_or_init(|| load_overrides_from_dir(dir));
}

pub(super) fn lookup_in<'a>(
    lang: Lang,
    key: &str,
    overrides: Option<&'a HashMap<Lang, HashMap<String, String>>>,
) -> Option<&'a str> {
    if let Some(map) = overrides.and_then(|all| all.get(&lang))
        && let Some(val) = map.get(key)
        && !val.is_empty()
    {
        return Some(val.as_str());
    }
    bundled_table(lang)
        .get(key)
        .map(String::as_str)
        .filter(|s| !s.is_empty())
}

pub(super) fn lookup(lang: Lang, key: &str) -> Option<&'static str> {
    lookup_in(lang, key, USER_OVERRIDES.get())
}
