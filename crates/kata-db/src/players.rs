//! 5-stage multi-language player entity normalization, asymmetric matching,
//! homonym disambiguation, and in-memory + `fjall` player registry.
//!
//! Safety invariants:
//! - CJK/Hangul names NEVER use edit-distance fuzzy matching.
//! - Rank stripping protects real names containing `段` (e.g. `段荣`) and
//!   alphanumeric handles (e.g. `r2d2`).
//! - Latin fuzzy matching requires compact ASCII length >= 7, Jaro-Winkler >= 0.93,
//!   bounded Damerau-Levenshtein <= 2, and a uniqueness margin >= 0.02.

use std::collections::HashMap;

use crate::schema::{
    DYNAMIC_PLAYER_ID_START, PlayerEntity, SEED_PLAYER_ID_MAX, UNKNOWN_PLAYER_ID,
};
use crate::seed_players::seed_players;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RankHint {
    Pro(u8),
    AmateurDan(u8),
    Kyu(u8),
}

#[derive(Debug, Clone, Copy, Default)]
pub struct MatchContext {
    pub played_year: Option<u16>,
    pub rank_hint: Option<RankHint>,
}

/// Extract year (`1000..=2999`) from a packed `YYYYMMDD` integer.
#[inline]
pub fn year_from_date(yyyymmdd: u32) -> Option<u16> {
    let y = yyyymmdd / 10_000;
    (1000..=2999).contains(&y).then_some(y as u16)
}

/// Parse common SGF `BR[]` / `WR[]` rank hints (`9p`, `九段`, `5d`, `3k`, `9단`).
pub fn parse_rank_hint(raw: &str) -> Option<RankHint> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    if let Some(d) = parse_ascii_rank_suffix(&lower, 'p')
        && (1..=9).contains(&d)
    {
        return Some(RankHint::Pro(d));
    }
    if let Some(d) = parse_ascii_rank_suffix(&lower, 'd')
        && (1..=9).contains(&d)
    {
        return Some(RankHint::AmateurDan(d));
    }
    if let Some(k) = parse_ascii_rank_suffix(&lower, 'k')
        && (1..=30).contains(&k)
    {
        return Some(RankHint::Kyu(k));
    }
    if let Some(stem) = s.strip_suffix("段").or_else(|| s.strip_suffix("단"))
        && let Some(d) = parse_rank_num(stem.trim())
    {
        return Some(RankHint::Pro(d));
    }
    if let Some(stem) = s.strip_suffix("级").or_else(|| s.strip_suffix("級")).or_else(|| s.strip_suffix("급"))
        && let Some(k) = parse_rank_num(stem.trim())
    {
        return Some(RankHint::Kyu(k));
    }
    None
}

fn parse_ascii_rank_suffix(lower: &str, suffix: char) -> Option<u8> {
    let rest = lower.strip_suffix(suffix)?;
    let digits: String = rest
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse::<u8>().ok()
}

fn parse_rank_num(s: &str) -> Option<u8> {
    match s {
        "初" | "一" | "1" | "１" => Some(1),
        "二" | "2" | "２" => Some(2),
        "三" | "3" | "３" => Some(3),
        "四" | "4" | "４" => Some(4),
        "五" | "5" | "５" => Some(5),
        "六" | "6" | "６" => Some(6),
        "七" | "7" | "７" => Some(7),
        "八" | "8" | "８" => Some(8),
        "九" | "9" | "９" => Some(9),
        _ => s.parse::<u8>().ok().filter(|&v| (1..=30).contains(&v)),
    }
}

fn is_unknown_label(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "?" | "??" | "-" | "--" | "unknown" | "anonymous" | "anon" | "black" | "white" | "n/a"
    ) || matches!(t, "匿名" | "佚名" | "不详" | "不詳" | "未知" | "黑" | "白" | "黑方" | "白方")
}

fn is_noise_tag(tag: &str) -> bool {
    let t = tag.trim();
    let lower = t.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "b" | "w"
            | "black"
            | "white"
            | "cn"
            | "jp"
            | "kr"
            | "tw"
            | "us"
            | "eu"
            | "kor"
            | "chn"
            | "jpn"
            | "tpe"
            | "twn"
            | "hkg"
            | "usa"
            | "eur"
            | "pro"
            | "ama"
    ) || matches!(
        t,
        "黑" | "白"
            | "黑方"
            | "白方"
            | "中"
            | "中国"
            | "中國"
            | "日"
            | "日本"
            | "韩"
            | "韩国"
            | "韓國"
            | "台湾"
            | "台灣"
            | "中华台北"
            | "中華台北"
            | "业余"
            | "業餘"
            | "职业"
            | "職業"
            | "アマ"
            | "プロ"
    ) || parse_rank_hint(t).is_some()
}

/// Stage 1: Strip bracketed noise, extract non-tag parenthetical candidates,
/// and safely strip trailing ranks/titles while preserving real names (`段荣`, `r2d2`).
fn extract_stage1_candidates(raw: &str) -> Vec<String> {
    let mut main_buf = String::with_capacity(raw.len());
    let mut paren_cands: Vec<String> = Vec::new();
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let open = chars[i];
        let close = match open {
            '(' => Some(')'),
            '（' => Some('）'),
            '[' => Some(']'),
            '【' => Some('】'),
            _ => None,
        };
        if let Some(cl) = close
            && let Some(rel) = chars[i + 1..].iter().position(|&c| c == cl)
        {
            let inner: String = chars[i + 1..i + 1 + rel].iter().collect();
            let inner_t = inner.trim();
            if !inner_t.is_empty() && !is_noise_tag(inner_t) {
                paren_cands.push(inner_t.to_string());
            }
            main_buf.push(' ');
            i += rel + 2;
            continue;
        }
        main_buf.push(open);
        i += 1;
    }

    let mut out = Vec::new();
    let push_uniq = |vec: &mut Vec<String>, s: String| {
        let t = s.trim();
        if !t.is_empty() && !is_unknown_label(t) && !vec.iter().any(|x| x == t) {
            vec.push(t.to_string());
        }
    };

    let primary = main_buf.trim().to_string();
    push_uniq(&mut out, primary.clone());
    let rank_stripped = strip_rank_suffix_safe(&primary);
    push_uniq(&mut out, rank_stripped.clone());
    let title_stripped = strip_title_suffix(&rank_stripped);
    push_uniq(&mut out, title_stripped);

    for pc in paren_cands {
        push_uniq(&mut out, pc.clone());
        let ps = strip_rank_suffix_safe(&pc);
        push_uniq(&mut out, ps.clone());
        push_uniq(&mut out, strip_title_suffix(&ps));
    }
    out
}

fn strip_rank_suffix_safe(s: &str) -> String {
    let t = s.trim();
    if t.is_empty() {
        return String::new();
    }
    // Guarded CJK rank suffix stripping: ONLY when preceded by valid rank numeral
    // AND remaining stem has >= 2 chars (never corrupts `段荣`!).
    for suf in ["段", "단", "级", "級", "급"] {
        let is_dan = suf == "段" || suf == "단";
        if let Some(before) = t.strip_suffix(suf) {
            let before_t = before.trim_end();
            for num_len in [2usize, 1usize] {
                let char_count = before_t.chars().count();
                if char_count <= num_len {
                    continue;
                }
                let split_idx = before_t
                    .char_indices()
                    .nth(char_count - num_len)
                    .map(|(idx, _)| idx)
                    .unwrap_or(0);
                let num_part = &before_t[split_idx..];
                let stem = before_t[..split_idx].trim();
                let valid = parse_rank_num(num_part)
                    .is_some_and(|v| if is_dan { (1..=9).contains(&v) } else { (1..=30).contains(&v) });
                if valid && stem.chars().count() >= 2 {
                    return stem.to_string();
                }
            }
        }
    }
    // Guarded ASCII rank suffix (`9p`, `5d`, `3k`): MUST be preceded by whitespace
    // or non-alphanumeric so handles like `r2d2` stay intact!
    let lower = t.to_ascii_lowercase();
    for suf in ['p', 'd', 'k'] {
        if let Some(before) = lower.strip_suffix(suf) {
            let mut digit_chars = 0usize;
            for ch in before.chars().rev() {
                if ch.is_ascii_digit() {
                    digit_chars += 1;
                } else {
                    break;
                }
            }
            if (1..=2).contains(&digit_chars) {
                let byte_cut = before.len() - digit_chars;
                if byte_cut > 0 {
                    let prev = before[..byte_cut].chars().next_back().unwrap_or('a');
                    if !prev.is_ascii_alphanumeric() {
                        let stem = t[..byte_cut].trim();
                        if stem.chars().count() >= 2 {
                            return stem.to_string();
                        }
                    }
                }
            }
        }
    }
    t.to_string()
}

fn strip_title_suffix(s: &str) -> String {
    let t = s.trim();
    const TITLES: &[&str] = &[
        "本因坊", "棋聖", "棋圣", "名人", "天元", "王座", "碁聖", "碁圣", "十段", "国手", "國手",
    ];
    for title in TITLES {
        if let Some(stem) = t.strip_suffix(title)
            && stem.trim().chars().count() >= 2
        {
            return stem.trim().to_string();
        }
    }
    t.to_string()
}

/// Stage 2: Fold Traditional/Shinjitai/Kyujitai/Korean-Hanja codepoints strictly
/// in the index key (never mutates displayed names).
pub fn fold_cjk_variant(ch: char) -> char {
    match ch {
        '諝' | '諑' => '谞',
        '眞' => '真',
        '趙' => '赵',
        '勳' | '勲' => '勋',
        '澤' | '沢' => '泽',
        '邊' | '辺' => '边',
        '衛' => '卫',
        '國' => '国',
        '榮' | '栄' => '荣',
        '龍' | '竜' => '龙',
        '華' => '华',
        '陳' => '陈',
        '張' => '张',
        '許' => '许',
        '謝' => '谢',
        '鄭' => '郑',
        '韓' => '韩',
        '羅' => '罗',
        '賴' => '赖',
        '關' | '関' => '关',
        '潔' => '洁',
        '銳' => '锐',
        '銘' => '铭',
        '鵬' => '鹏',
        '賢' => '贤',
        '鎬' => '镐',
        '鎭' => '镇',
        '碩' => '硕',
        '煥' => '焕',
        '鉉' => '铉',
        '勝' => '胜',
        '謙' => '谦',
        '誠' => '诚',
        '齊' | '斉' => '齐',
        '黃' => '黄',
        '馬' => '马',
        '劉' => '刘',
        '楊' => '杨',
        '吳' | '呉' => '吴',
        '濱' | '浜' => '滨',
        '瀨' | '瀬' => '濑',
        '嶋' | '島' => '岛',
        '齋' | '斎' => '斋',
        '櫻' | '桜' => '樱',
        '豐' | '豊' => '丰',
        '實' | '実' => '实',
        '與' => '与',
        '萬' => '万',
        '廣' | '広' => '广',
        '鐵' | '鉄' => '铁',
        '長' => '长',
        '陽' => '阳',
        '雲' => '云',
        '飛' => '飞',
        '鳳' => '凤',
        '鴻' => '鸿',
        '鶴' => '鹤',
        '淵' => '渊',
        '圓' | '円' => '圆',
        '慶' => '庆',
        '壽' | '寿' => '寿',
        '徹' => '彻',
        '學' | '学' => '学',
        '進' => '进',
        '東' => '东',
        '葉' => '叶',
        '蘇' => '苏',
        '盧' => '卢',
        '連' => '连',
        '鄧' => '邓',
        '魯' => '鲁',
        '傑' => '杰',
        '燿' | '曜' => '耀',
        '煒' => '炜',
        '黨' => '党',
        '軒' => '轩',
        '維' => '维',
        '範' => '范',
        '鈺' => '钰',
        '蘊' => '蕴',
        '羋' => '芈',
        '時' => '时',
        '韋' => '韦',
        '堯' => '尧',
        '爾' => '尔',
        '欽' => '钦',
        '迺' => '乃',
        '餘' => '余',
        '瑩' => '莹',
        '遼' => '辽',
        '樹' => '树',
        '覺' => '觉',
        '紳' => '绅',
        '紀' => '纪',
        '聰' => '聪',
        '臨' => '临',
        '絶' => '绝',
        '藝' | '芸' => '艺',
        '陣' => '阵',
        '聶' => '聂',
        '曉' => '晓',
        '鑄' => '铸',
        '錢' => '钱',
        '剛' => '刚',
        '乭' => '石',
        '準' => '准',
        '潤' => '润',
        '錫' => '锡',
        '駿' => '骏',
        '輝' => '辉',
        '於' => '于',
        '菫' => '堇',
        '愛' => '爱',
        _ => ch,
    }
}

fn fold_latin_diacritic(ch: char) -> char {
    match ch.to_ascii_lowercase() {
        'a'..='z' | '0'..='9' => ch.to_ascii_lowercase(),
        'ā' | 'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' | 'Ā' | 'Á' | 'À' | 'Â' | 'Ã' | 'Ä' | 'Å' => 'a',
        'ē' | 'é' | 'è' | 'ê' | 'ë' | 'Ē' | 'É' | 'È' | 'Ê' | 'Ë' => 'e',
        'ī' | 'í' | 'ì' | 'î' | 'ï' | 'Ī' | 'Í' | 'Ì' | 'Î' | 'Ï' => 'i',
        'ō' | 'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'ø' | 'Ō' | 'Ó' | 'Ò' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => 'o',
        'ū' | 'ú' | 'ù' | 'û' | 'ü' | 'Ū' | 'Ú' | 'Ù' | 'Û' | 'Ü' => 'u',
        'ç' | 'Ç' => 'c',
        'ñ' | 'Ñ' => 'n',
        'ý' | 'ÿ' | 'Ý' => 'y',
        other => other,
    }
}

fn is_separator(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '·' | '・' | '•' | '･' | '　' | '-' | '_' | '\'' | '’' | '.' | ',' | '/'
        )
}

fn is_cjk_or_hangul(s: &str) -> bool {
    s.chars().any(|c| {
        let cp = c as u32;
        (0x3040..=0x30FF).contains(&cp)
            || (0x4E00..=0x9FFF).contains(&cp)
            || (0x3400..=0x4DBF).contains(&cp)
            || (0xAC00..=0xD7AF).contains(&cp)
    })
}

/// Normalize a single candidate string into a compact folded key.
pub fn normalize_alias_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if is_separator(ch) {
            continue;
        }
        let f = fold_cjk_variant(ch);
        if f.is_ascii() {
            out.push(f.to_ascii_lowercase());
        } else {
            out.push(fold_latin_diacritic(f));
        }
    }
    out
}

/// Stage 3: Build forward + surname-rotated compact ASCII keys for 2- and 3-token Latin names.
fn latin_keys_with_rotations(raw: &str) -> Vec<String> {
    let tokens: Vec<String> = raw
        .split(|c: char| is_separator(c))
        .map(|tok| {
            tok.chars()
                .map(fold_latin_diacritic)
                .filter(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
        })
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(4);
    let forward = tokens.concat();
    out.push(forward.clone());
    if tokens.len() == 2 {
        let rot = format!("{}{}", tokens[1], tokens[0]);
        if rot != forward {
            out.push(rot);
        }
    } else if tokens.len() == 3 {
        let rot1 = format!("{}{}{}", tokens[2], tokens[0], tokens[1]);
        let rot2 = format!("{}{}{}", tokens[1], tokens[2], tokens[0]);
        for r in [rot1, rot2] {
            if !out.contains(&r) {
                out.push(r);
            }
        }
    }
    out
}

/// Stage 4a: East-Asian romanization phonetic skeleton for exact cross-system lookup
/// (e.g. `Park Jeong-hwan` <-> `Park Junghwan`, `Park Younghoon` <-> `Park Yeonghun`).
pub fn phonetic_skeleton(ascii_key: &str) -> String {
    let mut s = ascii_key.to_ascii_lowercase();
    for (from, to) in [
        ("yeong", "yung"),
        ("young", "yung"),
        ("jeong", "jung"),
        ("hyeok", "hyuk"),
        ("hyeon", "hyun"),
        ("gyeong", "kyung"),
        ("seong", "sung"),
        ("myeong", "myung"),
        ("myoung", "myung"),
        ("cheol", "chul"),
        ("byeon", "byun"),
        ("gukhyeon", "gukhyun"),
        ("seok", "suk"),
        ("joon", "jun"),
        ("hoon", "hun"),
        ("gyu", "kyu"),
        ("eo", "u"),
        ("oo", "u"),
        ("ee", "i"),
        ("ae", "e"),
    ] {
        s = s.replace(from, to);
    }
    s
}

/// Stage 4b: Pure-Rust ASCII Jaro-Winkler similarity (`0.0..=1.0`).
pub fn jaro_winkler_ascii(a: &str, b: &str) -> f64 {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab == bb {
        return 1.0;
    }
    let al = ab.len();
    let bl = bb.len();
    if al == 0 || bl == 0 {
        return 0.0;
    }
    let match_dist = (al.max(bl) / 2).saturating_sub(1);
    let mut a_match = vec![false; al];
    let mut b_match = vec![false; bl];
    let mut matches = 0usize;
    for i in 0..al {
        let start = i.saturating_sub(match_dist);
        let end = (i + match_dist + 1).min(bl);
        for j in start..end {
            if !b_match[j] && ab[i] == bb[j] {
                a_match[i] = true;
                b_match[j] = true;
                matches += 1;
                break;
            }
        }
    }
    if matches == 0 {
        return 0.0;
    }
    let mut k = 0usize;
    let mut transpositions = 0usize;
    for i in 0..al {
        if !a_match[i] {
            continue;
        }
        while !b_match[k] {
            k += 1;
        }
        if ab[i] != bb[k] {
            transpositions += 1;
        }
        k += 1;
    }
    let m = matches as f64;
    let jaro = (m / al as f64 + m / bl as f64 + (m - transpositions as f64 / 2.0) / m) / 3.0;
    let prefix = ab
        .iter()
        .zip(bb.iter())
        .take(4)
        .take_while(|(x, y)| x == y)
        .count() as f64;
    jaro + prefix * 0.1 * (1.0 - jaro)
}

/// Bounded optimal string alignment (Damerau-Levenshtein) capped at `max_dist`.
pub fn damerau_levenshtein_bounded(a: &str, b: &str, max_dist: usize) -> usize {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let n = ab.len();
    let m = bb.len();
    if n.abs_diff(m) > max_dist {
        return max_dist + 1;
    }
    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in dp.iter_mut().enumerate().take(n + 1) {
        row[0] = i;
    }
    for (j, cell) in dp[0].iter_mut().enumerate().take(m + 1) {
        *cell = j;
    }
    for i in 1..=n {
        let mut row_min = usize::MAX;
        for j in 1..=m {
            let cost = usize::from(ab[i - 1] != bb[j - 1]);
            let mut val = (dp[i - 1][j] + 1)
                .min(dp[i][j - 1] + 1)
                .min(dp[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && ab[i - 1] == bb[j - 2] && ab[i - 2] == bb[j - 1] {
                val = val.min(dp[i - 2][j - 2] + 1);
            }
            dp[i][j] = val;
            row_min = row_min.min(val);
        }
        if row_min > max_dist {
            return max_dist + 1;
        }
    }
    dp[n][m]
}

/// Return `(cleaned_display_name, folded_norm_key)` for dynamic player creation.
pub fn canonical_dynamic_key(raw: &str) -> Option<(String, String)> {
    let cands = extract_stage1_candidates(raw);
    let display = cands
        .get(1)
        .or_else(|| cands.first())
        .cloned()?;
    let norm = normalize_alias_key(&display);
    if norm.is_empty() || is_unknown_label(&display) {
        return None;
    }
    Some((display, norm))
}

#[derive(Debug, Default)]
pub struct PlayerRegistry {
    entities: HashMap<u32, PlayerEntity>,
    exact_aliases: HashMap<String, Vec<u32>>,
    phonetic_aliases: HashMap<String, Vec<u32>>,
    latin_buckets: HashMap<char, Vec<(String, u32)>>,
    search_haystacks: HashMap<u32, String>,
}

impl PlayerRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn load_with_seed_diff(
        existing_entities: Vec<PlayerEntity>,
        persisted_aliases: Vec<(String, u32)>,
    ) -> (Self, Vec<PlayerEntity>) {
        let mut reg = Self::new();
        let mut existing_ids: HashMap<u32, PlayerEntity> = existing_entities
            .into_iter()
            .map(|e| (e.player_id, e))
            .collect();
        let mut seed_to_persist = Vec::new();

        let mut seen_seed_ids = std::collections::HashSet::new();
        for spec in seed_players() {
            let pid = spec.entity.player_id;
            debug_assert!(
                (1..=SEED_PLAYER_ID_MAX).contains(&pid),
                "seed player_id {pid} outside 1..={SEED_PLAYER_ID_MAX}"
            );
            debug_assert!(
                seen_seed_ids.insert(pid),
                "duplicate seed player_id {pid}"
            );
            if let Some(mut saved) = existing_ids.remove(&pid) {
                // Keep user custom aliases while refreshing seed metadata.
                let custom = std::mem::take(&mut saved.custom_aliases);
                let mut merged = spec.entity;
                merged.custom_aliases = custom;
                reg.index_entity(&merged, spec.extra_aliases);
                reg.entities.insert(pid, merged);
            } else {
                reg.index_entity(&spec.entity, spec.extra_aliases);
                seed_to_persist.push(spec.entity.clone());
                reg.entities.insert(pid, spec.entity);
            }
        }

        // Load remaining persisted dynamic entities (>= DYNAMIC_PLAYER_ID_START).
        for (pid, ent) in existing_ids {
            reg.index_entity(&ent, &[]);
            reg.entities.insert(pid, ent);
        }

        // Load persisted custom/dynamic aliases.
        for (alias, pid) in persisted_aliases {
            if reg.entities.contains_key(&pid) {
                reg.insert_alias_str(&alias, pid);
            }
        }
        (reg, seed_to_persist)
    }

    fn insert_alias_str(&mut self, raw: &str, pid: u32) {
        let norm = normalize_alias_key(raw);
        if norm.is_empty() {
            return;
        }
        let push_id = |map: &mut HashMap<String, Vec<u32>>, k: String, id: u32| {
            let vec = map.entry(k).or_default();
            if !vec.contains(&id) {
                vec.push(id);
            }
        };
        push_id(&mut self.exact_aliases, norm.clone(), pid);
        if !is_cjk_or_hangul(raw) && norm.is_ascii() {
            for rk in latin_keys_with_rotations(raw) {
                push_id(&mut self.exact_aliases, rk.clone(), pid);
                let ph = phonetic_skeleton(&rk);
                if ph.len() >= 4 {
                    push_id(&mut self.phonetic_aliases, ph, pid);
                }
                if rk.len() >= 7
                    && let Some(first) = rk.chars().next()
                {
                    let bucket = self.latin_buckets.entry(first).or_default();
                    if !bucket.iter().any(|(s, id)| *id == pid && s == &rk) {
                        bucket.push((rk, pid));
                    }
                }
            }
        }
    }

    fn build_search_haystack(e: &PlayerEntity) -> String {
        let mut hay = e.canonical_name.to_lowercase();
        for s in [&e.zh_hans, &e.zh_hant, &e.ja, &e.ko, &e.en]
            .into_iter()
            .flatten()
        {
            if !s.is_empty() {
                hay.push('\0');
                hay.push_str(&s.to_lowercase());
            }
        }
        for a in &e.custom_aliases {
            if !a.is_empty() {
                hay.push('\0');
                hay.push_str(&a.to_lowercase());
            }
        }
        hay
    }

    fn index_entity(&mut self, e: &PlayerEntity, extra: &[&str]) {
        let pid = e.player_id;
        self.insert_alias_str(&e.canonical_name, pid);
        for s in [&e.zh_hans, &e.zh_hant, &e.ja, &e.ko, &e.en]
            .into_iter()
            .flatten()
        {
            self.insert_alias_str(s, pid);
        }
        for a in &e.custom_aliases {
            self.insert_alias_str(a, pid);
        }
        for a in extra {
            self.insert_alias_str(a, pid);
        }
        self.search_haystacks
            .insert(pid, Self::build_search_haystack(e));
    }

    pub fn insert_dynamic_entity(&mut self, entity: PlayerEntity, norm_alias: &str) {
        let pid = entity.player_id;
        self.index_entity(&entity, &[norm_alias]);
        self.entities.insert(pid, entity);
    }

    pub fn exact_owners(&self, norm_alias: &str) -> Vec<u32> {
        self.exact_aliases
            .get(norm_alias)
            .cloned()
            .unwrap_or_default()
    }

    pub fn reassign_alias(&mut self, raw_alias: &str, old_owners: &[u32], target_id: u32) -> bool {
        let trimmed = raw_alias.trim();
        let norm = normalize_alias_key(trimmed);
        if trimmed.is_empty() || norm.is_empty() || !self.entities.contains_key(&target_id) {
            return false;
        }
        for &old_id in old_owners {
            if old_id == target_id {
                continue;
            }
            if let Some(ent) = self.entities.get_mut(&old_id) {
                ent.custom_aliases.retain(|a| normalize_alias_key(a) != norm);
                let hay = Self::build_search_haystack(ent);
                self.search_haystacks.insert(old_id, hay);
            }
            if let Some(vec) = self.exact_aliases.get_mut(&norm) {
                vec.retain(|&id| id != old_id);
            }
            if !is_cjk_or_hangul(trimmed) && norm.is_ascii() {
                for rk in latin_keys_with_rotations(trimmed) {
                    if let Some(vec) = self.exact_aliases.get_mut(&rk) {
                        vec.retain(|&id| id != old_id);
                    }
                    let ph = phonetic_skeleton(&rk);
                    if let Some(vec) = self.phonetic_aliases.get_mut(&ph) {
                        vec.retain(|&id| id != old_id);
                    }
                }
            }
        }
        self.bind_custom_alias(trimmed, target_id)
    }

    pub fn bind_custom_alias(&mut self, raw_alias: &str, player_id: u32) -> bool {
        let Some(ent) = self.entities.get_mut(&player_id) else {
            return false;
        };
        let trimmed = raw_alias.trim();
        if trimmed.is_empty() {
            return false;
        }
        if !ent.custom_aliases.iter().any(|a| a == trimmed) {
            ent.custom_aliases.push(trimmed.to_string());
        }
        let hay = Self::build_search_haystack(ent);
        self.search_haystacks.insert(player_id, hay);
        self.insert_alias_str(trimmed, player_id);
        true
    }

    pub fn remove_custom_alias(&mut self, player_id: u32, raw_alias: &str) -> bool {
        let Some(ent) = self.entities.get_mut(&player_id) else {
            return false;
        };
        let trimmed = raw_alias.trim();
        let norm = normalize_alias_key(trimmed);
        let before = ent.custom_aliases.len();
        ent.custom_aliases
            .retain(|a| normalize_alias_key(a) != norm && a != trimmed);
        if ent.custom_aliases.len() == before {
            return false;
        }
        if !norm.is_empty()
            && let Some(vec) = self.exact_aliases.get_mut(&norm)
        {
            vec.retain(|&id| id != player_id);
        }
        if !is_cjk_or_hangul(trimmed) && norm.is_ascii() {
            for rk in latin_keys_with_rotations(trimmed) {
                if let Some(vec) = self.exact_aliases.get_mut(&rk) {
                    vec.retain(|&id| id != player_id);
                }
                let ph = phonetic_skeleton(&rk);
                if let Some(vec) = self.phonetic_aliases.get_mut(&ph) {
                    vec.retain(|&id| id != player_id);
                }
                if rk.len() >= 7
                    && let Some(first) = rk.chars().next()
                    && let Some(bucket) = self.latin_buckets.get_mut(&first)
                {
                    bucket.retain(|(s, id)| !(*id == player_id && s == &rk));
                }
            }
        }
        // Re-index any remaining names on this entity in case the removed alias matched one.
        let ent_clone = ent.clone();
        self.index_entity(&ent_clone, &[]);
        true
    }

    /// Return all player IDs whose canonical name, localized names, or custom aliases match `needle_lower`.
    pub fn matching_player_ids(&self, needle_lower: &str) -> std::collections::HashSet<u32> {
        let mut out = std::collections::HashSet::new();
        if needle_lower.is_empty() {
            return out;
        }
        for (&pid, hay) in &self.search_haystacks {
            if hay.contains(needle_lower) {
                out.insert(pid);
            }
        }
        out
    }

    pub fn get(&self, player_id: u32) -> Option<&PlayerEntity> {
        self.entities.get(&player_id)
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    pub fn all_entities(&self) -> impl Iterator<Item = &PlayerEntity> {
        self.entities.values()
    }

    /// Stage 5: disambiguate homonyms by matching `played_year` against `[active_from, active_to]`.
    fn disambiguate(&self, ids: &[u32], ctx: MatchContext) -> u32 {
        if ids.len() == 1 {
            return ids[0];
        }
        if let Some(year) = ctx.played_year {
            let mut best: Option<(i32, u32)> = None;
            for &pid in ids {
                let Some(e) = self.entities.get(&pid) else {
                    continue;
                };
                let dist = match (e.active_from, e.active_to) {
                    (Some(lo), Some(hi)) => {
                        if year >= lo && year <= hi {
                            0
                        } else if year < lo {
                            i32::from(lo - year)
                        } else {
                            i32::from(year - hi)
                        }
                    }
                    (Some(lo), None) => {
                        if year < lo {
                            i32::from(lo - year)
                        } else {
                            0
                        }
                    }
                    _ => 50,
                };
                if best.is_none_or(|(bd, _)| dist < bd) {
                    best = Some((dist, pid));
                }
            }
            if let Some((_, pid)) = best {
                return pid;
            }
        }
        // Fallback: prefer lower seed ID (stable deterministic tie-break).
        ids.iter().copied().min().unwrap_or(UNKNOWN_PLAYER_ID)
    }

    /// Read-only 5-stage lookup (lock-free under `RwLock::read` / `rayon`).
    pub fn resolve_readonly(&self, raw: &str, ctx: MatchContext) -> Option<u32> {
        if is_unknown_label(raw) {
            return Some(UNKNOWN_PLAYER_ID);
        }
        let cands = extract_stage1_candidates(raw);
        if cands.is_empty() {
            return Some(UNKNOWN_PLAYER_ID);
        }

        // Stage 2: Exact folded key match (CJK/Hangul + Latin).
        for cand in &cands {
            let norm = normalize_alias_key(cand);
            if let Some(ids) = self.exact_aliases.get(&norm) {
                return Some(self.disambiguate(ids, ctx));
            }
            if !is_cjk_or_hangul(cand) {
                for rk in latin_keys_with_rotations(cand) {
                    if let Some(ids) = self.exact_aliases.get(&rk) {
                        return Some(self.disambiguate(ids, ctx));
                    }
                }
            }
        }

        // Stage 4a: Latin phonetic skeleton exact match (CJK/Hangul STRICTLY skipped).
        for cand in &cands {
            if is_cjk_or_hangul(cand) {
                continue;
            }
            for rk in latin_keys_with_rotations(cand) {
                let ph = phonetic_skeleton(&rk);
                if ph.len() >= 4
                    && let Some(ids) = self.phonetic_aliases.get(&ph)
                {
                    return Some(self.disambiguate(ids, ctx));
                }
            }
        }

        // Stage 4b: Bounded Jaro-Winkler (>= 0.93) + Damerau-Levenshtein (<= 2)
        // with uniqueness margin >= 0.02 across distinct `player_id`s.
        let mut best_by_pid: HashMap<u32, f64> = HashMap::new();
        for cand in &cands {
            if is_cjk_or_hangul(cand) {
                continue;
            }
            for rk in latin_keys_with_rotations(cand) {
                if !rk.is_ascii() || rk.len() < 7 {
                    continue;
                }
                let Some(first) = rk.chars().next() else {
                    continue;
                };
                let Some(bucket) = self.latin_buckets.get(&first) else {
                    continue;
                };
                for (target, pid) in bucket {
                    let max_ed = if rk.len() >= 10 { 2 } else { 1 };
                    if rk.len().abs_diff(target.len()) > max_ed {
                        continue;
                    }
                    if let Some(year) = ctx.played_year
                        && let Some(ent) = self.entities.get(pid)
                        && !is_year_compatible(ent, year, 30)
                    {
                        continue;
                    }
                    let sim = jaro_winkler_ascii(&rk, target);
                    if sim >= 0.93 && damerau_levenshtein_bounded(&rk, target, max_ed) <= max_ed {
                        best_by_pid
                            .entry(*pid)
                            .and_modify(|v| *v = v.max(sim))
                            .or_insert(sim);
                    }
                }
            }
        }
        if !best_by_pid.is_empty() {
            let mut ranked: Vec<(u32, f64)> = best_by_pid.into_iter().collect();
            ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let top = ranked[0];
            let second_score = ranked.get(1).map(|x| x.1).unwrap_or(0.0);
            if top.1 - second_score >= 0.02 {
                return Some(top.0);
            }
        }
        None
    }

    pub fn next_dynamic_id_from_existing(&self) -> u64 {
        let max_dyn = self
            .entities
            .keys()
            .copied()
            .filter(|&id| id >= DYNAMIC_PLAYER_ID_START)
            .max();
        match max_dyn {
            Some(m) => u64::from(m) + 1,
            None => u64::from(DYNAMIC_PLAYER_ID_START),
        }
    }

    pub fn is_seed_id(id: u32) -> bool {
        (1..=SEED_PLAYER_ID_MAX).contains(&id)
    }
}

fn is_year_compatible(ent: &PlayerEntity, year: u16, tolerance: u16) -> bool {
    let lo_ok = ent
        .active_from
        .is_none_or(|lo| year.saturating_add(tolerance) >= lo);
    let hi_ok = ent
        .active_to
        .is_none_or(|hi| year <= hi.saturating_add(tolerance));
    lo_ok && hi_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_custom_alias_prunes_latin_buckets() {
        let mut idx = PlayerRegistry::default();
        let ent = PlayerEntity {
            player_id: 900_001,
            canonical_name: "Alpha Player".into(),
            ..PlayerEntity::default()
        };
        idx.insert_dynamic_entity(ent, "alpha player");
        assert!(idx.bind_custom_alias("Shadowfoxman", 900_001));
        assert_eq!(
            idx.resolve_readonly("Shadowfoxmam", MatchContext::default()),
            Some(900_001),
            "1-edit typo should match via latin_buckets while alias exists"
        );
        assert!(idx.remove_custom_alias(900_001, "Shadowfoxman"));
        assert_eq!(
            idx.resolve_readonly("Shadowfoxmam", MatchContext::default()),
            None,
            "removed >=7-char alias must not fuzzy-match via stale latin_buckets"
        );
    }

    #[test]
    fn matching_player_ids_uses_cached_haystacks() {
        let mut idx = PlayerRegistry::default();
        let ent = PlayerEntity {
            player_id: 900_002,
            canonical_name: "Lee Sedol".into(),
            zh_hans: Some("李世石".into()),
            ..PlayerEntity::default()
        };
        idx.insert_dynamic_entity(ent, "lee sedol");
        assert!(idx.matching_player_ids("sedol").contains(&900_002));
        assert!(idx.matching_player_ids("李世石").contains(&900_002));
        assert!(!idx.matching_player_ids("alphago").contains(&900_002));
        assert!(idx.bind_custom_alias("AlphaKiller", 900_002));
        assert!(idx.matching_player_ids("alphakiller").contains(&900_002));
        assert!(idx.remove_custom_alias(900_002, "AlphaKiller"));
        assert!(!idx.matching_player_ids("alphakiller").contains(&900_002));
    }
}
