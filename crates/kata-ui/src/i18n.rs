//! Bilingual string helper: the language toggle switches the whole UI chrome
//! between Chinese and English (`config.general.lang` is the single source).

use kata_core::Lang;

/// Pick the Chinese or English text for `lang`.
pub fn tr(lang: Lang, zh: &str, en: &str) -> String {
    match lang {
        Lang::En => en.to_string(),
        Lang::ZhCn => zh.to_string(),
    }
}

/// Owned pair helper for tables of labels.
pub fn tr_pair(lang: Lang, pair: (&str, &str)) -> String {
    tr(lang, pair.0, pair.1)
}
