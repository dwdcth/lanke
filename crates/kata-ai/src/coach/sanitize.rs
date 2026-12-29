//! 输出清洗与坐标校验。
//!
//! 移植自 `.ref/RapaceGo/renderer/app.js:8234-8570`（清洗/坐标校验/去重），并按
//! 2026-10-15 P2-16 审查教训重写为**无正则、单遍线性**实现：百分数剥离在病态
//! 输入（超长数字串）上曾经要 4 秒以上（灾难性回溯），线性扫描后是 O(n)。
//!
//! 分层：
//! * [`clean_coach_text_live`] —— 流式期间的温和清洗（只 trim/折叠空白/去控制
//!   字符，绝不缩短或改写正文，否则打字机渲染会「疯狂重置」）；
//! * [`clean_coach_text`] —— 定稿清洗（live + 剥百分数断言 + 连续重复句去重 +
//!   去残尾）；
//! * [`coord_ok`] —— 坐标核对，**必须在拼接预填句之前对模型原始输出调用**。

/// 剥掉「12.3%」类百分数断言（含前缀数字/小数点/正负号），「百分之xx」也删。
///
/// 单遍线性、无回溯：`%` 出现时向前回看输出缓冲区里紧邻的数字串（含小数点、
/// 正负号、数字与百分号之间的空白）并一并删除；整段没有 `%` 时走快路径原样
/// 返回（克隆）。
pub fn strip_percent_claims(s: &str) -> String {
    if !s.contains('%') && !s.contains('百') {
        return s.to_string();
    }
    let mut out: Vec<char> = Vec::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '%' {
            // 依序收回：数字与 % 之间的少量空白 → 数字串（含小数点，至多 13 字）
            // → 紧贴数字串的前导正负号
            let mut end = out.len();
            let mut spaces = 0usize;
            while end > 0 && (out[end - 1] == ' ' || out[end - 1] == '\t') && spaces < 4 {
                end -= 1;
                spaces += 1;
            }
            let mut n = 0usize;
            while n < 13
                && end > n
                && (out[end - 1 - n].is_ascii_digit() || out[end - 1 - n] == '.')
            {
                n += 1;
            }
            end -= n;
            if n > 0 && end > 0 && (out[end - 1] == '+' || out[end - 1] == '-') {
                end -= 1;
            }
            out.truncate(end);
            i += 1;
        } else if c == '百' && i + 2 < chars.len() && chars[i + 1] == '分' && chars[i + 2] == '之'
        {
            // 「百分之xx」：连同后面的数字（阿拉伯或中文）一起删
            i += 3;
            while i < chars.len() && is_numeral(chars[i]) {
                i += 1;
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    out.into_iter().collect()
}

fn is_numeral(c: char) -> bool {
    c.is_ascii_digit()
        || matches!(
            c,
            '零' | '一'
                | '二'
                | '三'
                | '四'
                | '五'
                | '六'
                | '七'
                | '八'
                | '九'
                | '十'
                | '百'
                | '千'
                | '万'
                | '点'
        )
}

/// 流式期间的温和清洗：trim、折叠空白、去控制字符。不做任何结构性删减。
pub fn clean_coach_text_live(s: &str) -> String {
    let filtered: String = s
        .chars()
        // 保留换行与制表符（正文排版需要），剔除其余 C0/C1 控制字符
        .filter(|&c| c == '\n' || c == '\t' || !c.is_control())
        .collect();
    collapse_whitespace(&filtered)
}

/// 折叠空白：空格/制表符连排压成一个空格，三个以上换行压成两个，首尾 trim。
fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_space = false;
    let mut newline_run = 0usize;
    for c in s.chars() {
        match c {
            '\n' => {
                in_space = false;
                newline_run += 1;
                // 换行前残留的占位空格一并去掉（「x \n」应为「x\n」）
                if newline_run == 1 && out.ends_with(' ') {
                    out.pop();
                }
                if newline_run <= 2 {
                    out.push('\n');
                }
            }
            ' ' | '\t' | '\r' => {
                newline_run = 0;
                if !in_space {
                    in_space = true;
                    out.push(' ');
                }
            }
            _ => {
                in_space = false;
                newline_run = 0;
                out.push(c);
            }
        }
    }
    out.trim().to_string()
}

/// 定稿清洗：温和清洗 + 剥百分数断言 + 连续重复句去重 + 去残尾（用于 `LoGos-7B` 紧凑模式）。
pub fn clean_coach_text(s: &str) -> String {
    let live = clean_coach_text_live(s);
    let no_pct = strip_percent_claims(&live);
    let deduped = dedupe_repeat_sentences(&no_pct);
    trim_coach_tail(&deduped)
}

/// 通用大模型定稿清洗：保留来自 KataGo 核对数据的合法百分数，去除控制字符与连续重复句。
pub fn clean_general_coach_text(s: &str) -> String {
    let live = clean_coach_text_live(s);
    dedupe_repeat_sentences(&live)
}

/// 检测文本中出现的未锚定 GTP 坐标（词边界匹配 `[A-HJ-T](1[0-9]|[1-9])`，跳过 `I`）。
///
/// 若 `allowed_coords` 为空则不做拦截返回空列表；返回去重排序后的大写未锚定坐标。
pub fn find_ungrounded_coords(text: &str, allowed_coords: &[String]) -> Vec<String> {
    if allowed_coords.is_empty() {
        return Vec::new();
    }
    let allowed: std::collections::BTreeSet<String> = allowed_coords
        .iter()
        .map(|s| normalize_gtp(s))
        .filter(|s| !s.is_empty())
        .collect();
    if allowed.is_empty() {
        return Vec::new();
    }
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut bad = std::collections::BTreeSet::new();
    let mut i = 0usize;
    while i < n {
        let ch = chars[i].to_ascii_uppercase();
        let is_gtp_col = ch.is_ascii_uppercase() && ('A'..='T').contains(&ch) && ch != 'I';
        if is_gtp_col && chars[i].is_ascii_alphabetic() {
            let start = i;
            let mut j = i + 1;
            while j < n && chars[j].is_ascii_digit() && j - i <= 2 {
                j += 1;
            }
            let digit_end = j;
            let boundary_before = start == 0 || !chars[start - 1].is_ascii_alphanumeric();
            let boundary_after = digit_end >= n || !chars[digit_end].is_ascii_alphanumeric();
            if boundary_before && boundary_after && digit_end > start + 1 {
                let row_str: String = chars[start + 1..digit_end].iter().collect();
                if let Ok(row) = row_str.parse::<u8>()
                    && (1..=19).contains(&row)
                    && !row_str.starts_with('0')
                {
                    let token = format!("{ch}{row}");
                    if !allowed.contains(&token) {
                        bad.insert(token);
                    }
                }
            }
            i = digit_end.max(i + 1);
        } else {
            i += 1;
        }
    }
    bad.into_iter().collect()
}

/// 连续重复句只留一份：按 `。！？；` 切分，长度 ≥8 字符的句子与**紧邻前一句**
/// 完全相同时丢弃（刻意从严：隔着别的句子不算，短句天然可能连说）。
pub fn dedupe_repeat_sentences(s: &str) -> String {
    let parts = split_sentences(s);
    if parts.len() < 2 {
        return s.to_string();
    }
    let mut out: Vec<String> = Vec::with_capacity(parts.len());
    for raw in parts {
        let cur = raw.trim();
        if cur.chars().count() >= 8 && out.last().is_some_and(|prev| prev.trim() == cur) {
            continue;
        }
        out.push(raw);
    }
    out.concat()
}

/// 按句末标点（。！？；）切分，保留终结标点。
fn split_sentences(s: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    for c in s.chars() {
        cur.push(c);
        if matches!(c, '。' | '！' | '？' | '；') {
            parts.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    parts
}

/// 去掉尾部无终结标点的残句与尾随空白：截到最后一个 `。！？` 为止。
/// 整段都没有终结标点时保持原样（只 trim），避免把一句话的正文整段砍空。
pub fn trim_coach_tail(s: &str) -> String {
    let trimmed = s.trim();
    // 最后一个句末标点（。！？）若不是文本末尾，其后就是被截断的残句
    let mut last: Option<(usize, char)> = None;
    for (p, c) in trimmed.char_indices() {
        if matches!(c, '。' | '！' | '？') {
            last = Some((p, c));
        }
    }
    match last.filter(|&(p, c)| p + c.len_utf8() < trimmed.len()) {
        Some((p, c)) => trimmed[..p + c.len_utf8()].trim().to_string(),
        None => trimmed.to_string(),
    }
}

/// 文本中是否出现期望的 GTP 坐标（词边界匹配、大小写不敏感，`expected` 如 `"C3"`）。
///
/// # 义务（调用方必须遵守）
///
/// **必须在拼接预填句之前对模型的原始输出调用**——预填句本身（「如果黑棋下在
/// C3，」）和正文开头必然包含该坐标，先拼接再校验则永远为真，校验形同虚设。
/// 正确顺序：`coord_ok(raw, "C3")` → 通过后再 `prefill + clean_coach_text(raw)`。
///
/// 词边界：坐标 token 为一个字母加 1–2 位数字，前后都不得再贴字母或数字，
/// 因此 `"C30"` 不算 `"C3"` 命中、`"AC3"` 里的 `"C3"` 也不算。
pub fn coord_ok(text: &str, expected_coord: &str) -> bool {
    let expected = normalize_gtp(expected_coord);
    if expected.is_empty() {
        return false;
    }
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut i = 0usize;
    while i < n {
        if chars[i].is_ascii_alphabetic() {
            // 收一个「字母 + 1..2 位数字」的 token
            let start = i;
            let mut j = i + 1;
            while j < n && chars[j].is_ascii_digit() && j - i <= 2 {
                j += 1;
            }
            let digit_end = j;
            let boundary_before = start == 0 || !(chars[start - 1].is_ascii_alphanumeric());
            let boundary_after = digit_end >= n || !(chars[digit_end].is_ascii_alphanumeric());
            if boundary_before && boundary_after && digit_end > start + 1 {
                let token: String = chars[start..digit_end].iter().collect();
                if normalize_gtp(&token) == expected {
                    return true;
                }
            }
            i = digit_end.max(i + 1);
        } else {
            i += 1;
        }
    }
    false
}

fn normalize_gtp(s: &str) -> String {
    s.trim().to_ascii_uppercase()
}

/// 清洗后的讲解是否可用：非空、≥12 字符、含 CJK 或字母（纯数字/标点不算话）。
pub fn is_usable(text: &str) -> bool {
    let s = text.trim();
    if s.chars().count() < 12 {
        return false;
    }
    s.chars().any(|c| is_cjk(c) || c.is_alphabetic())
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x4E00..=0x9FFF      // CJK 统一表意文字
        | 0x3400..=0x4DBF    // 扩展 A
        | 0xF900..=0xFAFF    // 兼容表意文字
        | 0x3000..=0x303F    // CJK 标点
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn strip_percent_fast_path_and_linear_time() {
        // 快路径：无 % 无「百」原样返回
        let bangs = "!".repeat(3200);
        let t0 = Instant::now();
        let out = strip_percent_claims(&bangs);
        let dt = t0.elapsed();
        assert_eq!(out, bangs);
        assert!(dt.as_millis() < 5, "fast path took {dt:?}");

        // 病态混合输入（数字串 + 大量 %）：线性扫描必须远低于 5ms
        let nasty = "胜率提升了12.5%，黑棋优势。".repeat(60)
            + &"0123456789".repeat(20)
            + &"%".repeat(600)
            + &"白棋胜率百分之七十左右。".repeat(20);
        assert!(nasty.len() > 3200);
        let t1 = Instant::now();
        let out = strip_percent_claims(&nasty);
        let dt1 = t1.elapsed();
        assert!(dt1.as_millis() < 5, "linear scan took {dt1:?}");
        assert!(!out.contains('%'));
    }

    #[test]
    fn strip_percent_removes_number_token() {
        assert_eq!(
            strip_percent_claims("胜率提升了12.5%，黑棋优势"),
            "胜率提升了，黑棋优势"
        );
        let cleaned = strip_percent_claims("这个变化下白棋胜率71.4%");
        assert!(!cleaned.contains('%'));
        assert!(!cleaned.contains("71.4"));
        assert!(cleaned.contains("胜率"));
        // 前导正负号
        assert_eq!(strip_percent_claims("差-3%左右"), "差左右");
        // 数字与 % 之间的空白随数字串一并删除（数字前的空白保留）
        assert_eq!(strip_percent_claims("约 45 %强"), "约 强");
        // 百分之xx（中文数字与阿拉伯数字都删）
        assert_eq!(
            strip_percent_claims("白棋胜率百分之七十上下"),
            "白棋胜率上下"
        );
        assert_eq!(strip_percent_claims("约有百分之45可能"), "约有可能");
        // 非断言数字保留
        assert_eq!(strip_percent_claims("第12手的下法"), "第12手的下法");
    }

    #[test]
    fn clean_live_collapses_and_strips_controls() {
        assert_eq!(
            clean_coach_text_live("  你好   世界  \n\n\n\n下  "),
            "你好 世界\n\n下"
        );
        let out = clean_coach_text_live("\u{1}黑棋\u{7}不错\n\u{2}白棋应对");
        assert!(!out.contains('\u{1}'));
        assert!(!out.contains('\u{7}'));
        assert!(out.contains("黑棋不错"));
    }

    #[test]
    fn dedupe_removes_consecutive_repeats_only() {
        let sentence = "这一手明显亏目且局势急转直下。";
        let text = format!("{sentence}{sentence}{sentence}");
        assert_eq!(dedupe_repeat_sentences(&text), sentence);
        // 中间隔着别的句子不算重复
        let other = "白棋趁机打入右下角。";
        assert_eq!(
            dedupe_repeat_sentences(&format!("{sentence}{other}{sentence}")),
            format!("{sentence}{other}{sentence}")
        );
        // 短句（<8 字符）连说不算退化
        assert_eq!(dedupe_repeat_sentences("好棋。好棋。"), "好棋。好棋。");
    }

    #[test]
    fn trim_tail_drops_unterminated_fragment() {
        assert_eq!(trim_coach_tail("这手不错。因为接下来"), "这手不错。");
        assert_eq!(trim_coach_tail("这手不错。  "), "这手不错。");
        assert_eq!(
            trim_coach_tail("这手不错。怎么说呢！"),
            "这手不错。怎么说呢！"
        );
        // 无任何终结标点：保持原样（只 trim），不整段砍空
        assert_eq!(trim_coach_tail("  没有标点的整段  "), "没有标点的整段");
        assert_eq!(trim_coach_tail(""), "");
    }

    #[test]
    fn clean_coach_text_pipeline() {
        let raw = "胜率提升了12.5%，黑棋优势。  黑棋占到了便宜。\n\n\n\n这半句没说完——";
        let out = clean_coach_text(raw);
        assert!(!out.contains('%'));
        assert!(!out.contains("12.5"));
        assert!(out.ends_with('。'));
        assert!(!out.contains("\n\n\n"));
    }

    #[test]
    fn coord_ok_matching_and_word_boundary() {
        assert!(coord_ok("白棋下在C3附近", "C3"));
        assert!(coord_ok("黑棋于c3位打入", "C3")); // 大小写不敏感
        assert!(coord_ok("黑棋下在 c3", "c3"));
        assert!(!coord_ok("黑棋下在D4", "C3")); // 未命中
        assert!(!coord_ok("编号C30一带", "C3")); // 词边界：C30 不算 C3
        assert!(!coord_ok("坐标AC3处", "C3")); // 前贴字母不算
        assert!(!coord_ok("这一手没有任何坐标", "C3")); // 无坐标 → 通过条件不满足
        // 文本中间出现的期望坐标也算（任务口径：text 中出现期望坐标）
        assert!(coord_ok("先占大场，之后与C3呼应", "C3"));
        // 非法 expected
        assert!(!coord_ok("下在C3", ""));
    }

    #[test]
    fn is_usable_boundaries() {
        assert!(!is_usable(""));
        assert!(!is_usable("   "));
        assert!(!is_usable("短"));
        assert!(!is_usable("1234567890123")); // 纯数字不算话
        assert!(is_usable("这是一段足够长的完整讲解文字。"));
        assert!(is_usable("abcdefghijk1")); // 12 字符且含字母
    }

    #[test]
    fn doc_obligation_coord_ok_runs_before_prefill() {
        // 复现文档注释里的义务：先拼预填再校验会永远为真（反面示例，
        // 用错误顺序展示为什么必须在拼接之前调用）
        let model_raw = "黑棋下在Q16一带是常见下法。";
        assert!(!coord_ok(model_raw, "C3"));
        let prefilled = format!("如果黑棋下在C3，{model_raw}");
        // 拼接之后再校验就永远为真——这正是义务存在的原因
        assert!(coord_ok(&prefilled, "C3"));
    }

    #[test]
    fn clean_general_preserves_percentages_and_dedupes() {
        let sentence = "黑棋此手后胜率约为 52.3%，领先约 1.8 目。";
        let raw = format!("  {sentence}{sentence}\n\n\n- 要点：保持厚势");
        let out = clean_general_coach_text(&raw);
        assert!(out.contains("52.3%"), "out={out}");
        assert_eq!(out.matches("52.3%").count(), 1, "out={out}");
        assert!(out.contains("- 要点：保持厚势"), "out={out}");
        assert!(!out.contains("\n\n\n"));
    }

    #[test]
    fn find_ungrounded_coords_catches_hallucinations_only() {
        let allowed = vec!["D4".to_string(), "q16".to_string(), "R14".to_string()];
        let txt = "这手 D4 与 Q16 呼应，但不要去 K12 或 c3，也别管 I5、U4、C30、A0 和 k12。";
        assert_eq!(
            find_ungrounded_coords(txt, &allowed),
            vec!["C3".to_string(), "K12".to_string()]
        );
        assert!(find_ungrounded_coords(txt, &[]).is_empty());
        assert!(find_ungrounded_coords("D4 和 r14 都合理", &allowed).is_empty());
    }
}
