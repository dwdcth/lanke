//! Runtime parser for embedded upstream KaTrain gettext `.po` locale files.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::Lang;

static PO_EN: OnceLock<HashMap<String, String>> = OnceLock::new();
static PO_DE: OnceLock<HashMap<String, String>> = OnceLock::new();
static PO_FR: OnceLock<HashMap<String, String>> = OnceLock::new();
static PO_UA: OnceLock<HashMap<String, String>> = OnceLock::new();
static PO_RU: OnceLock<HashMap<String, String>> = OnceLock::new();
static PO_CN: OnceLock<HashMap<String, String>> = OnceLock::new();
static PO_TW: OnceLock<HashMap<String, String>> = OnceLock::new();
static PO_KO: OnceLock<HashMap<String, String>> = OnceLock::new();
static PO_JP: OnceLock<HashMap<String, String>> = OnceLock::new();
static PO_TR: OnceLock<HashMap<String, String>> = OnceLock::new();

fn table(lang: Lang) -> &'static HashMap<String, String> {
    match lang {
        Lang::En => PO_EN.get_or_init(|| parse_po(include_str!("../../assets/locales/en.po"))),
        Lang::De => PO_DE.get_or_init(|| parse_po(include_str!("../../assets/locales/de.po"))),
        Lang::Fr => PO_FR.get_or_init(|| parse_po(include_str!("../../assets/locales/fr.po"))),
        Lang::Ua => PO_UA.get_or_init(|| parse_po(include_str!("../../assets/locales/ua.po"))),
        Lang::Ru => PO_RU.get_or_init(|| parse_po(include_str!("../../assets/locales/ru.po"))),
        Lang::ZhCn => PO_CN.get_or_init(|| parse_po(include_str!("../../assets/locales/cn.po"))),
        Lang::ZhTw => PO_TW.get_or_init(|| parse_po(include_str!("../../assets/locales/tw.po"))),
        Lang::Ko => PO_KO.get_or_init(|| parse_po(include_str!("../../assets/locales/ko.po"))),
        Lang::Jp => PO_JP.get_or_init(|| parse_po(include_str!("../../assets/locales/jp.po"))),
        Lang::Tr => PO_TR.get_or_init(|| parse_po(include_str!("../../assets/locales/tr.po"))),
    }
}

pub(super) fn lookup(lang: Lang, key: &str) -> Option<&'static str> {
    table(lang).get(key).map(String::as_str)
}

#[cfg(test)]
pub(super) fn entry_count(lang: Lang) -> usize {
    table(lang).len()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PoField {
    None,
    MsgId,
    MsgStr,
}

fn unescape_po(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn extract_quoted(line: &str) -> Option<&str> {
    let start = line.find('"')?;
    let end = line.rfind('"')?;
    (end > start).then_some(&line[start + 1..end])
}

fn flush_entry(map: &mut HashMap<String, String>, id: &mut String, val: &mut String) {
    if !id.is_empty() && !val.is_empty() {
        map.insert(std::mem::take(id), std::mem::take(val));
    } else {
        id.clear();
        val.clear();
    }
}

pub(super) fn parse_po(input: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut cur_id = String::new();
    let mut cur_val = String::new();
    let mut field = PoField::None;

    for raw_line in input.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("msgid ") {
            if field == PoField::MsgStr {
                flush_entry(&mut map, &mut cur_id, &mut cur_val);
            } else {
                cur_id.clear();
                cur_val.clear();
            }
            if let Some(q) = extract_quoted(rest) {
                cur_id.push_str(&unescape_po(q));
            }
            field = PoField::MsgId;
        } else if let Some(rest) = line.strip_prefix("msgstr ") {
            cur_val.clear();
            if let Some(q) = extract_quoted(rest) {
                cur_val.push_str(&unescape_po(q));
            }
            field = PoField::MsgStr;
        } else if line.starts_with('"')
            && let Some(q) = extract_quoted(line)
        {
            let unescaped = unescape_po(q);
            match field {
                PoField::MsgId => cur_id.push_str(&unescaped),
                PoField::MsgStr => cur_val.push_str(&unescaped),
                PoField::None => {}
            }
        }
    }
    if field == PoField::MsgStr {
        flush_entry(&mut map, &mut cur_id, &mut cur_val);
    }
    map
}
