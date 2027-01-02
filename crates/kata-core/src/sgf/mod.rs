//! SGF FF[4] parsing and serialization for LanKe +
//! pysgf semantics.

mod parser;
mod serializer;

pub(crate) use parser::expand_sgf_points;

pub mod formats;
pub mod patch;

use crate::error::CoreError;
use crate::i18n::Lang;
use crate::tree::{GameTree, NodeId};
use crate::types::{Coord, Ruleset};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SgfMark {
    Cross(Coord),
    Square(Coord),
    Triangle(Coord),
    Circle(Coord),
    Label(Coord, String),
    Arrow(Coord, Coord),
    Line(Coord, Coord),
    Dim(Coord),
}

#[derive(Debug, Clone)]
pub struct SgfSaveOptions {
    pub save_comments_player: [bool; 2],
    pub save_comments_class: Vec<bool>,
    pub eval_thresholds: Vec<f64>,
    pub save_analysis: bool,
    pub save_marks: bool,
}

impl Default for SgfSaveOptions {
    fn default() -> Self {
        Self {
            save_comments_player: [true, true],
            save_comments_class: vec![true, true, true, true, false, false],
            eval_thresholds: vec![12.0, 6.0, 3.0, 1.5, 0.5, 0.0],
            save_analysis: false,
            save_marks: false,
        }
    }
}

/// Parse an SGF FF[4] game record. Multiple roots: the first tree is used.
pub fn parse_sgf(input: &str) -> Result<GameTree, CoreError> {
    parser::parse_sgf(input)
}

/// Parse an SGF record, applying `default_ruleset` when the root carries no
/// `RU` property (upstream `BaseGame.__init__`, game.py:106-107: a rules-less
/// record inherits the current `game/rules` config, including on the root
/// property itself so saves carry it forward).
pub fn parse_sgf_with_default_ruleset(
    input: &str,
    default_ruleset: Ruleset,
) -> Result<GameTree, CoreError> {
    parser::parse_sgf_with_default_ruleset(input, default_ruleset)
}

/// Decode arbitrary text/filename bytes into UTF-8 using the shared encoding
/// detector pipeline (BOM -> ASCII -> strict UTF-8 / double-UTF-8 repair ->
/// damaged UTF-8 rescue -> `chardetng` -> CJK scorer -> Windows-1252).
pub fn decode_text_bytes_with_encoding(bytes: &[u8]) -> (String, &'static encoding_rs::Encoding) {
    decode_bytes_core(bytes, false)
}

/// Decode arbitrary text/filename bytes into UTF-8 using [`decode_text_bytes_with_encoding`].
pub fn decode_text_bytes(bytes: &[u8]) -> String {
    decode_text_bytes_with_encoding(bytes).0
}

/// Decode raw SGF bytes into text and report the chosen encoding, in priority order:
///
/// 1. UTF-8 / UTF-16LE / UTF-16BE BOM (`Encoding::for_bom`);
/// 2. strict UTF-8 (stripping a stray leading `\u{feff}` and repairing clear
///    double-encoded UTF-8 mojibake such as `2025éŸ©å›½...`);
/// 3. root-node `CA[...]` label (scanning past leading non-ASCII properties,
///    supporting SGF aliases such as `cp936`/`gb`/`big-5`/`cp932`/`cp949`,
///    never picking the WHATWG replacement encoding, and guarding against
///    stale `ISO-8859-1`/`windows-1252` claims on CJK byte streams);
/// 4. damaged UTF-8 rescue (e.g. CP1252-corrupted UTF-8 where a few bytes
///    became `?` while >= 72% of non-ASCII bytes are valid UTF-8 multibyte runs);
/// 5. `chardetng` detection + short-CJK heuristic fallback (`GB18030`,
///    `SHIFT_JIS`, `EUC_KR`, `BIG5`).
pub fn decode_sgf_bytes_with_encoding(bytes: &[u8]) -> (String, &'static encoding_rs::Encoding) {
    decode_bytes_core(bytes, true)
}

fn decode_bytes_core(
    bytes: &[u8],
    use_sgf_ca_header: bool,
) -> (String, &'static encoding_rs::Encoding) {
    if bytes.is_empty() {
        return (String::new(), encoding_rs::UTF_8);
    }
    // 1. BOM
    if let Some((encoding, _)) = encoding_rs::Encoding::for_bom(bytes) {
        let (decoded, _, _) = encoding.decode(bytes);
        return (decoded.into_owned(), encoding);
    }
    // Pure ASCII fast path
    if bytes.is_ascii() {
        let text = String::from_utf8(bytes.to_vec()).unwrap_or_default();
        return (text, encoding_rs::UTF_8);
    }
    // 2. Strict UTF-8 (+ clear double-encoded UTF-8 repair)
    if let Ok(text) = std::str::from_utf8(bytes) {
        let clean = text.strip_prefix('\u{feff}').unwrap_or(text);
        if let Some(repaired) = try_repair_double_utf8(clean) {
            return (repaired, encoding_rs::UTF_8);
        }
        return (clean.to_owned(), encoding_rs::UTF_8);
    }
    // 3. Full root-node CA[...] label (SGF mode only; ignoring stale windows-1252 on CJK streams)
    let ca_enc = if use_sgf_ca_header {
        find_root_ca_label(bytes).and_then(|label| lookup_sgf_encoding(&label))
    } else {
        None
    };
    if let Some(encoding) = ca_enc
        && encoding != encoding_rs::WINDOWS_1252
    {
        let (decoded, had_errors) = encoding.decode_without_bom_handling(bytes);
        if !had_errors {
            return (decoded.into_owned(), encoding);
        }
    }
    // 4. Damaged UTF-8 rescue (e.g. foxwq CP1252-corrupted UTF-8)
    let (seqs, valid_mb_bytes, non_ascii) = count_valid_utf8_multibyte(bytes);
    if seqs >= 4 && non_ascii > 0 && (valid_mb_bytes as f64 / non_ascii as f64) >= 0.72 {
        let (decoded, _) = encoding_rs::UTF_8.decode_without_bom_handling(bytes);
        return (decoded.into_owned(), encoding_rs::UTF_8);
    }
    // 5. chardetng + short-CJK fallback
    let isolated_latin1 = is_isolated_latin1_high_bytes(bytes);
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(bytes, true);
    let guessed = detector.guess(None, true);
    if guessed != encoding_rs::WINDOWS_1252
        && guessed != encoding_rs::REPLACEMENT
        && !(isolated_latin1 && is_cjk_encoding(guessed))
    {
        let (decoded, had_errors) = guessed.decode_without_bom_handling(bytes);
        if !had_errors {
            return (decoded.into_owned(), guessed);
        }
    }
    // Score CJK encodings cleanly when chardetng picks windows-1252 or hits errors
    if !isolated_latin1
        && let Some((best_text, best_enc)) = best_cjk_decode(bytes)
    {
        return (best_text, best_enc);
    }
    if isolated_latin1
        || ca_enc == Some(encoding_rs::WINDOWS_1252)
        || guessed == encoding_rs::WINDOWS_1252
    {
        let (decoded, _) = encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes);
        return (decoded.into_owned(), encoding_rs::WINDOWS_1252);
    }
    let (decoded, _) = guessed.decode_without_bom_handling(bytes);
    (decoded.into_owned(), guessed)
}

fn is_cjk_encoding(enc: &'static encoding_rs::Encoding) -> bool {
    enc == encoding_rs::GBK
        || enc == encoding_rs::GB18030
        || enc == encoding_rs::BIG5
        || enc == encoding_rs::SHIFT_JIS
        || enc == encoding_rs::EUC_KR
        || enc == encoding_rs::EUC_JP
}

/// Detect byte streams whose non-ASCII bytes are isolated Latin-1/CP1252 characters
/// (e.g. `François`, `Müller`, `très bien`), preventing CJK multibyte decoders from
/// swallowing following ASCII letters as trail bytes (`0xE7 0x6F` -> GBK `鏾`).
fn is_isolated_latin1_high_bytes(bytes: &[u8]) -> bool {
    if bytes.windows(2).any(|w| w[0] >= 0x80 && w[1] >= 0x80) {
        return false;
    }
    let mut saw_latin_high = false;
    for &b in bytes {
        if b < 0x80 {
            continue;
        }
        if matches!(b, 0x81 | 0x8D | 0x8F | 0x90 | 0x9D) {
            return false;
        }
        if b >= 0xC0 {
            saw_latin_high = true;
        }
    }
    saw_latin_high
}

/// Decode raw SGF bytes into UTF-8 text using [`decode_sgf_bytes_with_encoding`].
pub fn decode_sgf_bytes(bytes: &[u8]) -> String {
    decode_sgf_bytes_with_encoding(bytes).0
}

fn lookup_sgf_encoding(label: &str) -> Option<&'static encoding_rs::Encoding> {
    let norm = label.trim().to_ascii_lowercase();
    match norm.as_str() {
        "cp936" | "gb" | "gb2312" | "gb_2312" | "gbk" => Some(encoding_rs::GBK),
        "gb18030" => Some(encoding_rs::GB18030),
        "big-5" | "big5" | "cp950" | "big5hkscs" => Some(encoding_rs::BIG5),
        "cp932" | "ms932" | "sjis" | "shift-jis" | "shift_jis" => Some(encoding_rs::SHIFT_JIS),
        "cp949" | "uhc" | "euc_kr" | "euc-kr" | "ks_c_5601-1987" => Some(encoding_rs::EUC_KR),
        "euc_jp" | "euc-jp" => Some(encoding_rs::EUC_JP),
        "latin-1" | "latin1" | "iso-8859-1" | "iso8859-1" | "iso8859_1" | "cp1252"
        | "windows-1252" => Some(encoding_rs::WINDOWS_1252),
        "utf8" | "utf-8" | "utf_8" => Some(encoding_rs::UTF_8),
        _ => encoding_rs::Encoding::for_label_no_replacement(norm.as_bytes()),
    }
}

/// Scan the root node bytes (skipping `[...]` values and past earlier non-ASCII
/// properties such as `GN[...]`) for a `CA[...]` property at a property boundary.
pub(crate) fn find_root_ca_label(bytes: &[u8]) -> Option<String> {
    let limit = bytes.len().min(16 * 1024);
    let mut i = 0usize;
    // Skip any preamble up to the first `(\s*;`
    let scan_pre = bytes.len().min(4096);
    while i + 1 < scan_pre {
        if bytes[i] == b'(' {
            let mut j = i + 1;
            while j < scan_pre && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < scan_pre && bytes[j] == b';' {
                i = j + 1;
                break;
            }
        }
        i += 1;
    }
    if i + 1 >= scan_pre {
        i = 0;
    }
    let mut in_value = false;
    while i < limit {
        let b = bytes[i];
        if in_value {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b']' {
                in_value = false;
            }
            i += 1;
            continue;
        }
        if matches!(b, b';' | b'(' | b')') {
            break;
        }
        if b == b'[' {
            let mut j = i;
            while j > 0 && bytes[j - 1].is_ascii_whitespace() {
                j -= 1;
            }
            let mut k = j;
            while k > 0 && bytes[k - 1].is_ascii_alphabetic() {
                k -= 1;
            }
            let mut v = i + 1;
            while v < bytes.len() {
                if bytes[v] == b'\\' {
                    v += 2;
                    continue;
                }
                if bytes[v] == b']' {
                    break;
                }
                v += 1;
            }
            if v < bytes.len() && bytes[k..j].eq_ignore_ascii_case(b"CA") {
                return std::str::from_utf8(&bytes[i + 1..v])
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
            }
            i = v.saturating_add(1);
            continue;
        }
        i += 1;
    }
    None
}

fn count_valid_utf8_multibyte(bytes: &[u8]) -> (usize, usize, usize) {
    let n = bytes.len();
    let mut i = 0usize;
    let mut seqs = 0usize;
    let mut valid_mb = 0usize;
    let mut non_ascii = 0usize;
    while i < n {
        let b = bytes[i];
        if b < 0x80 {
            i += 1;
            continue;
        }
        if (0xC2..=0xDF).contains(&b) && i + 1 < n && (0x80..=0xBF).contains(&bytes[i + 1]) {
            seqs += 1;
            valid_mb += 2;
            non_ascii += 2;
            i += 2;
        } else if (0xE0..=0xEF).contains(&b) && i + 2 < n {
            let (b1, b2) = (bytes[i + 1], bytes[i + 2]);
            let ok = (0x80..=0xBF).contains(&b1)
                && (0x80..=0xBF).contains(&b2)
                && !(b == 0xE0 && b1 < 0xA0)
                && !(b == 0xED && b1 >= 0xA0);
            if ok {
                seqs += 1;
                valid_mb += 3;
                non_ascii += 3;
                i += 3;
            } else {
                non_ascii += 1;
                i += 1;
            }
        } else if (0xF0..=0xF4).contains(&b) && i + 3 < n {
            let (b1, b2, b3) = (bytes[i + 1], bytes[i + 2], bytes[i + 3]);
            let ok = (0x80..=0xBF).contains(&b1)
                && (0x80..=0xBF).contains(&b2)
                && (0x80..=0xBF).contains(&b3)
                && !(b == 0xF0 && b1 < 0x90)
                && !(b == 0xF4 && b1 >= 0x90);
            if ok {
                seqs += 1;
                valid_mb += 4;
                non_ascii += 4;
                i += 4;
            } else {
                non_ascii += 1;
                i += 1;
            }
        } else {
            non_ascii += 1;
            i += 1;
        }
    }
    (seqs, valid_mb, non_ascii)
}

/// Convert a single Unicode scalar back to its byte value in Latin-1 or Windows-1252
/// (handling CP1252 `0x80..=0x9F` printable mappings such as `Ÿ` -> `0x9F`).
fn cp1252_or_latin1_byte(ch: char) -> Option<u8> {
    let cp = ch as u32;
    if cp <= 0xFF {
        return Some(cp as u8);
    }
    match ch {
        '\u{20AC}' => Some(0x80),
        '\u{201A}' => Some(0x82),
        '\u{0192}' => Some(0x83),
        '\u{201E}' => Some(0x84),
        '\u{2026}' => Some(0x85),
        '\u{2020}' => Some(0x86),
        '\u{2021}' => Some(0x87),
        '\u{02C6}' => Some(0x88),
        '\u{2030}' => Some(0x89),
        '\u{0160}' => Some(0x8A),
        '\u{2039}' => Some(0x8B),
        '\u{0152}' => Some(0x8C),
        '\u{017D}' => Some(0x8E),
        '\u{2018}' => Some(0x91),
        '\u{2019}' => Some(0x92),
        '\u{201C}' => Some(0x93),
        '\u{201D}' => Some(0x94),
        '\u{2022}' => Some(0x95),
        '\u{2013}' => Some(0x96),
        '\u{2014}' => Some(0x97),
        '\u{02DC}' => Some(0x98),
        '\u{2122}' => Some(0x99),
        '\u{0161}' => Some(0x9A),
        '\u{203A}' => Some(0x9B),
        '\u{0153}' => Some(0x9C),
        '\u{017E}' => Some(0x9E),
        '\u{0178}' => Some(0x9F),
        _ => None,
    }
}

/// Repair UTF-8 text that was erroneously decoded as Latin-1 or Windows-1252
/// and re-encoded as UTF-8 (e.g., `2025éŸ©å›½...` -> `2025韩国...`). Returns
/// `None` when no clear CJK/Hangul double-encoding signature is present.
fn try_repair_double_utf8(text: &str) -> Option<String> {
    if !text.bytes().any(|b| b >= 0x80) {
        return None;
    }
    let mut prev_b: Option<u8> = None;
    let mut has_pair = false;
    for ch in text.chars() {
        let cur_b = cp1252_or_latin1_byte(ch);
        if let (Some(a), Some(b)) = (prev_b, cur_b)
            && (0xC2..=0xF4).contains(&a)
            && (0x80..=0xBF).contains(&b)
        {
            has_pair = true;
            break;
        }
        prev_b = cur_b;
    }
    if !has_pair {
        return None;
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    let mut i = 0usize;
    while i < chars.len() {
        let Some(b0) = cp1252_or_latin1_byte(chars[i]) else {
            out.push(chars[i]);
            i += 1;
            continue;
        };
        if b0 < 0x80 {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let mut j = i;
        let mut raw = Vec::new();
        while j < chars.len() {
            let Some(b) = cp1252_or_latin1_byte(chars[j]) else {
                break;
            };
            raw.push(b);
            j += 1;
        }
        if let Ok(dec) = std::str::from_utf8(&raw)
            && dec.chars().any(|c| {
                let v = c as u32;
                (0x2000..=0x9FFF).contains(&v)
                    || (0xAC00..=0xD7AF).contains(&v)
                    || (0xFF00..=0xFFEF).contains(&v)
            })
        {
            out.push_str(dec);
            changed = true;
        } else {
            for &ch in &chars[i..j] {
                out.push(ch);
            }
        }
        i = j;
    }
    changed.then_some(out)
}

fn cjk_text_score(text: &str) -> f64 {
    let mut non_ascii = 0i32;
    let mut good = 0i32;
    let mut bad = 0i32;
    for ch in text.chars() {
        let cp = ch as u32;
        if cp < 128 {
            continue;
        }
        non_ascii += 1;
        if ch == '\u{FFFD}' {
            bad += 5;
        } else if (0x4E00..=0x9FFF).contains(&cp)
            || (0x3000..=0x30FF).contains(&cp)
            || (0xAC00..=0xD7AF).contains(&cp)
        {
            good += 3;
        } else if (0xFF00..=0xFFEF).contains(&cp)
            || (0x2010..=0x203F).contains(&cp)
            || (0x2460..=0x25FF).contains(&cp)
        {
            good += 2;
        } else if (0x00C0..=0x024F).contains(&cp) {
            good += 1;
        } else if cp < 0xA0 || (0xE000..=0xF8FF).contains(&cp) {
            bad += 3;
        } else {
            bad += 1;
        }
    }
    if non_ascii == 0 {
        return 0.0;
    }
    f64::from(good - bad * 2) / f64::from(non_ascii)
}

fn best_cjk_decode(bytes: &[u8]) -> Option<(String, &'static encoding_rs::Encoding)> {
    // Structural SGF delimiter guard: a real CJK decode must NEVER swallow
    // raw ASCII `[`, `]`, or `;` delimiters as trail bytes (which happens when
    // Latin-1 `café]` is misread as GBK `caf閉`).
    let raw_open = bytes.iter().filter(|&&b| b == b'[').count();
    let raw_close = bytes.iter().filter(|&&b| b == b']').count();
    let raw_semi = bytes.iter().filter(|&&b| b == b';').count();
    let non_ascii = bytes.iter().filter(|&&b| b >= 0x80).count();
    if non_ascii < 2 {
        return None;
    }

    let mut best: Option<(f64, String, &'static encoding_rs::Encoding)> = None;
    for enc in [
        encoding_rs::GBK,
        encoding_rs::GB18030,
        encoding_rs::SHIFT_JIS,
        encoding_rs::EUC_KR,
        encoding_rs::BIG5,
    ] {
        let (decoded, had_errors) = enc.decode_without_bom_handling(bytes);
        if had_errors {
            continue;
        }
        let dec_open = decoded.bytes().filter(|&b| b == b'[').count();
        let dec_close = decoded.bytes().filter(|&b| b == b']').count();
        let dec_semi = decoded.bytes().filter(|&b| b == b';').count();
        if dec_open < raw_open || dec_close < raw_close || dec_semi < raw_semi {
            continue;
        }
        // Guard against short Latin-1 text with an accidental 2-byte GBK pair:
        // require real CJK/Kana/Hangul chars to be both >= 2 and >= 60% of non-ASCII chars.
        let mut cjk_chars = 0usize;
        let mut non_ascii_chars = 0usize;
        for ch in decoded.chars() {
            let cp = ch as u32;
            if cp >= 128 {
                non_ascii_chars += 1;
                if (0x4E00..=0x9FFF).contains(&cp)
                    || (0x3040..=0x30FF).contains(&cp)
                    || (0xAC00..=0xD7AF).contains(&cp)
                {
                    cjk_chars += 1;
                }
            }
        }
        if cjk_chars < 2
            || non_ascii_chars == 0
            || (cjk_chars as f64 / non_ascii_chars as f64) < 0.60
        {
            continue;
        }
        let mut score = cjk_text_score(&decoded);
        if enc == encoding_rs::GBK {
            score += 0.05;
        }
        if score >= 1.5 && best.as_ref().is_none_or(|b| score > b.0) {
            best = Some((score, decoded.into_owned(), enc));
        }
    }
    best.map(|(_, s, e)| (s, e))
}

/// Serialize the tree to SGF. Comments are written in the default language
/// (zh-CN, the product default); use [`serialize_sgf_lang`] to override.
pub fn serialize_sgf(tree: &GameTree, opts: &SgfSaveOptions) -> String {
    serializer::serialize(tree, opts, Lang::default())
}

/// Serialize the tree to SGF with localized auto-generated comments.
pub fn serialize_sgf_lang(tree: &GameTree, opts: &SgfSaveOptions, lang: Lang) -> String {
    serializer::serialize(tree, opts, lang)
}

/// Marks (`MA`/`SQ`/`TR`/`CR`/`LB`) attached to a node, with compressed point
/// ranges (`aa:cc`) expanded.
pub fn node_marks(tree: &GameTree, node_id: NodeId) -> Vec<SgfMark> {
    let node = tree.node(node_id);
    let size = tree.board_size;
    let mut out = Vec::new();
    let empty: Vec<String> = Vec::new();
    let coords =
        |key: &str| parser::expand_sgf_points(node.properties.get(key).unwrap_or(&empty), size);
    for c in coords("MA") {
        out.push(SgfMark::Cross(c));
    }
    for c in coords("SQ") {
        out.push(SgfMark::Square(c));
    }
    for c in coords("TR") {
        out.push(SgfMark::Triangle(c));
    }
    for c in coords("CR") {
        out.push(SgfMark::Circle(c));
    }
    if let Some(values) = node.properties.get("LB") {
        for v in values {
            if let Some((coord_raw, label)) = v.split_once(':')
                && let Ok(Some(mv)) =
                    parser::sgf_value_to_move(coord_raw, size, crate::types::Color::Black)
                && let Some(c) = mv.coords
            {
                out.push(SgfMark::Label(c, label.to_string()));
            }
        }
    }
    for (key, is_arrow) in [("AR", true), ("LN", false)] {
        if let Some(values) = node.properties.get(key) {
            for v in values {
                if let Some((from_raw, to_raw)) = v.split_once(':')
                    && let Ok(Some(mf)) =
                        parser::sgf_value_to_move(from_raw, size, crate::types::Color::Black)
                    && let Ok(Some(mt)) =
                        parser::sgf_value_to_move(to_raw, size, crate::types::Color::Black)
                    && let (Some(cf), Some(ct)) = (mf.coords, mt.coords)
                    && cf != ct
                {
                    if is_arrow {
                        out.push(SgfMark::Arrow(cf, ct));
                    } else {
                        out.push(SgfMark::Line(cf, ct));
                    }
                }
            }
        }
    }
    for c in coords("DD") {
        out.push(SgfMark::Dim(c));
    }
    out
}

#[cfg(test)]
mod tests;
