//! SGF 原位文本补丁与编码保真读写。
//!
//! 所有补丁函数都只做字符串级别的原位替换/插入，**不重序列化整棵树**：
//! 未触碰的属性、属性顺序与其余字节一概保持不动（手写扫描，仓库内无
//! regex 依赖）。编码读写复用 encoding_rs / chardetng，写盘走同目录
//! 临时文件 + rename 的原子路径。

use std::path::Path;

use crate::error::CoreError;

/// 一个 SGF 节点在原文中的字节区间：从它的 `;` 起，到下一个 `;` 或
/// 闭合 `)` 之前（属性值内的分号与括号被跳过）。`end` 为开区间端点。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SgfNodeSpan {
    pub index: usize,
    pub start: usize,
    pub end: usize,
}

/// 索引文本里的全部 SGF 节点（跨多个顶层树，出现顺序即 `index` 顺序）。
pub fn index_sgf_nodes(text: &str) -> Vec<SgfNodeSpan> {
    let bytes = text.as_bytes();
    let mut spans: Vec<SgfNodeSpan> = Vec::new();
    let mut in_value = false;
    let mut open: Option<usize> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if in_value {
            if b == b'\\' {
                i += 2; // 转义字符整体跳过
                continue;
            }
            if b == b']' {
                in_value = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'[' => in_value = true,
            b';' => {
                if let Some(start) = open.replace(i) {
                    spans.push(SgfNodeSpan {
                        index: spans.len(),
                        start,
                        end: i,
                    });
                }
            }
            b')' => {
                if let Some(start) = open.take() {
                    spans.push(SgfNodeSpan {
                        index: spans.len(),
                        start,
                        end: i,
                    });
                }
            }
            _ => {}
        }
        i += 1;
    }
    if let Some(start) = open.take() {
        spans.push(SgfNodeSpan {
            index: spans.len(),
            start,
            end: bytes.len(),
        });
    }
    spans
}

/// SGF 属性值的转义：`\` 与 `]` 前加反斜杠（与序列化器一致）。
fn escape_sgf_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if c == ']' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// SGF 属性值的反转义：`\]`→`]`、`\\`→`\`，其余 `\x` 保留原样
/// （与 parser 的 `parse_value` 语义一致）。
fn unescape_sgf_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some(next @ (']' | '\\')) => out.push(next),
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

/// 在单个节点区间内查找属性 `key` 的第一个 `KEY[value]` 记号，返回其在
/// **全文**中的字节区间 `(ident_start, value_end)`（含标识符，不含记号
/// 后面的空白）。标识符与 `[` 之间允许空白；属性值内的 `[`/`;`/`)` 被
/// 状态机跳过。值未闭合时视为找不到（无可信终点）。
fn find_property(text: &str, span: &SgfNodeSpan, key: &str) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let seg_end = span.end;
    let mut i = span.start;
    while i < seg_end {
        if bytes[i] != b'[' {
            i += 1;
            continue;
        }
        // 标识符 = '[' 前连续的字母段（中间允许空白），不越过节点起点
        let mut j = i;
        while j > span.start && bytes[j - 1].is_ascii_whitespace() {
            j -= 1;
        }
        let mut k = j;
        while k > span.start && bytes[k - 1].is_ascii_alphabetic() {
            k -= 1;
        }
        let ident = &text[k..j];
        // 找到值的闭合 ']'（处理转义）
        let mut v = i + 1;
        let mut value_end = None;
        while v < seg_end {
            match bytes[v] {
                b'\\' => v += 2,
                b']' => {
                    value_end = Some(v + 1);
                    break;
                }
                _ => v += 1,
            }
        }
        let value_end = value_end?;
        if ident == key {
            return Some((k, value_end));
        }
        i = value_end;
    }
    None
}

/// 原位替换/插入/清空指定节点的 `C[...]` 注释。`comment` 为空表示删除
/// 既有 `C` 属性（没有则原样返回）；同一节点的其他属性与其他字节不动。
/// `node_idx` 越界返回 [`CoreError::SgfParse`]。
pub fn patch_comment_at_node(
    text: &str,
    node_idx: usize,
    comment: &str,
) -> Result<String, CoreError> {
    let spans = index_sgf_nodes(text);
    let span = spans.get(node_idx).ok_or_else(|| {
        CoreError::SgfParse(format!(
            "node index {node_idx} out of range ({} nodes indexed)",
            spans.len()
        ))
    })?;
    let escaped = escape_sgf_value(comment);
    match find_property(text, span, "C") {
        Some((start, end)) => {
            let mut out = String::with_capacity(text.len() + escaped.len());
            out.push_str(&text[..start]);
            if !comment.is_empty() {
                out.push_str("C[");
                out.push_str(&escaped);
                out.push(']');
            }
            out.push_str(&text[end..]);
            Ok(out)
        }
        None => {
            if comment.is_empty() {
                return Ok(text.to_string());
            }
            // 紧跟节点的 ';' 之后插入，其余字节原样保留
            let insert_at = span.start + ';'.len_utf8();
            let mut out = String::with_capacity(text.len() + escaped.len() + 4);
            out.push_str(&text[..insert_at]);
            out.push_str("C[");
            out.push_str(&escaped);
            out.push(']');
            out.push_str(&text[insert_at..]);
            Ok(out)
        }
    }
}

/// 原位替换或插入首个根节点的 `GN`/`PB`/`PW` 属性；其他 key 一律拒绝
/// （根节点之外不受影响，其余字节不动）。
pub fn patch_root_property(text: &str, key: &str, value: &str) -> Result<String, CoreError> {
    if !matches!(key, "GN" | "PB" | "PW") {
        return Err(CoreError::SgfParse(format!(
            "unsupported root property {key:?} (only GN/PB/PW can be patched in place)"
        )));
    }
    let spans = index_sgf_nodes(text);
    let span = spans.first().ok_or_else(|| {
        CoreError::SgfParse("no SGF node found to patch root property".to_string())
    })?;
    let escaped = escape_sgf_value(value);
    match find_property(text, span, key) {
        Some((start, end)) => {
            let mut out = String::with_capacity(text.len() + escaped.len());
            out.push_str(&text[..start]);
            out.push_str(key);
            out.push('[');
            out.push_str(&escaped);
            out.push(']');
            out.push_str(&text[end..]);
            Ok(out)
        }
        None => {
            let insert_at = span.start + ';'.len_utf8();
            let mut out = String::with_capacity(text.len() + escaped.len() + key.len() + 4);
            out.push_str(&text[..insert_at]);
            out.push_str(key);
            out.push('[');
            out.push_str(&escaped);
            out.push(']');
            out.push_str(&text[insert_at..]);
            Ok(out)
        }
    }
}

/// 取第 `node_idx` 个节点上属性 `key` 的第一个值（已反转义）；节点或属性
/// 不存在返回 `None`。
pub fn node_property_first_value(text: &str, node_idx: usize, key: &str) -> Option<String> {
    let span = index_sgf_nodes(text).into_iter().nth(node_idx)?;
    let (start, end) = find_property(text, &span, key)?;
    let token = &text[start..end];
    let open = token.find('[')?;
    let value = &token[open + 1..token.len().saturating_sub(1)];
    Some(unescape_sgf_value(value))
}

/// 统计顶层游戏树数量（zz 多题集把多个 `(;...)` 串在一个文件里）。
/// 只数深度为 0 的 `(`；属性值里的括号被跳过。
pub fn count_root_trees(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut count = 0usize;
    let mut in_value = false;
    let mut i = 0usize;
    while i < bytes.len() {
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
        match b {
            b'[' => in_value = true,
            b'(' => {
                if depth == 0 {
                    count += 1;
                }
                depth += 1;
            }
            b')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    count
}

/// 将包含一个或多个顶层 `(;...)` 博弈树的 SGF 文本拆分为切片列表。
/// 跳过 `[...]` 属性值内的括号与转义符，保证 `C[(note)]` 不误切树。
pub fn split_root_trees(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut start: Option<usize> = None;
    let mut in_value = false;
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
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
        match b {
            b'[' => in_value = true,
            b'(' => {
                if depth == 0 {
                    start = Some(i);
                }
                depth += 1;
            }
            b')' if depth > 0 => {
                depth -= 1;
                if depth == 0
                    && let Some(s) = start.take()
                {
                    let slice = text[s..=i].trim();
                    if !slice.is_empty() {
                        out.push(slice);
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// 读取棋谱文件并按以下优先级选定编码：`CA[...]` 声明（仅当无错解码时
/// 采用）> BOM > 合法 UTF-8 > chardetng 检测。返回解码文本与所用编码。
pub fn read_sgf_with_encoding(
    path: &Path,
) -> Result<(String, &'static encoding_rs::Encoding), CoreError> {
    let bytes = std::fs::read(path)?;
    let encoding = detect_encoding(&bytes);
    let (text, _) = encoding.decode_with_bom_removal(&bytes);
    Ok((text.into_owned(), encoding))
}

fn detect_encoding(bytes: &[u8]) -> &'static encoding_rs::Encoding {
    // 1. CA[] 声明优先：解码无错才采信（声明错了会损伤内容）
    if let Some(label) = super::ascii_header_ca_label(bytes)
        && let Some(encoding) = encoding_rs::Encoding::for_label(label.as_bytes())
    {
        let (_, had_errors) = encoding.decode_without_bom_handling(bytes);
        if !had_errors {
            return encoding;
        }
    }
    // 2. BOM
    if let Some((encoding, _)) = encoding_rs::Encoding::for_bom(bytes) {
        return encoding;
    }
    // 3. 合法 UTF-8
    if std::str::from_utf8(bytes).is_ok() {
        return encoding_rs::UTF_8;
    }
    // 4. chardetng 检测（无 TLD 提示，UTF-8 保持候选）
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(bytes, true);
    detector.guess(None, true)
}

/// 按指定编码编码一段 SGF 文本的结果：`bytes` 是写入文件的字节
/// （不可编码字符按 WHATWG 规则以 `&#...;` 数字字符引用落盘），
/// `unencodable_chars` 依出现顺序列出所有编不进去的字符。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedWrite {
    pub bytes: Vec<u8>,
    pub unencodable_chars: Vec<char>,
}

/// 用 encoding_rs 把文本编码进 `encoding`，逐字符探测不可编码字符并
/// 收集进列表（同字符重复出现会重复记录；探测按去重缓存执行）。
pub fn write_sgf_preserving_encoding(
    text: &str,
    encoding: &'static encoding_rs::Encoding,
) -> EncodedWrite {
    let mut unencodable_chars: Vec<char> = Vec::new();
    let mut known: std::collections::HashMap<char, bool> = std::collections::HashMap::new();
    for ch in text.chars() {
        // ASCII 在所有候选编码里都可编码
        if ch.is_ascii() {
            continue;
        }
        let encodable = *known.entry(ch).or_insert_with(|| {
            let (_, _, had_errors) = encoding.encode(ch.to_string().as_str());
            !had_errors
        });
        if !encodable {
            unencodable_chars.push(ch);
        }
    }
    let (bytes, _, _) = encoding.encode(text);
    EncodedWrite {
        bytes: bytes.into_owned(),
        unencodable_chars,
    }
}

/// 原子写文件：同目录临时文件（文件名带 `.tmp`、进程 pid 与单调计数防撞）+ 写入 +
/// `sync_all` + rename 覆盖。任何一步失败都会清理临时文件且不触碰原文件。
pub fn write_file_atomic(path: &Path, bytes: &[u8]) -> Result<(), CoreError> {
    write_file_atomic_mode(path, bytes, None)
}

/// 同 [`write_file_atomic`]，但可在 Unix 上从临时文件创建时即设定权限位（如 `0o600`），
/// 消除“先按 umask 0644 落盘再 chmod”的暴露窗口。
pub fn write_file_atomic_mode(
    path: &Path,
    bytes: &[u8],
    unix_mode: Option<u32>,
) -> Result<(), CoreError> {
    use std::io::Write;
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let file_name = path.file_name().ok_or_else(|| {
        CoreError::Io(std::io::Error::other(format!(
            "atomic write target has no file name: {}",
            path.display()
        )))
    })?;
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = dir.join(format!(
        "{}.tmp{}-{}",
        file_name.to_string_lossy(),
        std::process::id(),
        seq
    ));
    let write = || -> Result<(), CoreError> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        if let Some(mode) = unix_mode {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(mode);
        }
        #[cfg(not(unix))]
        let _ = unix_mode;
        let mut file = opts.open(&tmp)?;
        #[cfg(unix)]
        if let Some(mode) = unix_mode {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        }
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)?;
        Ok(())
    };
    let result = write();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// 首次备份：`<path>.bak` 不存在时复制一份并返回其路径；已存在则返回
/// `None`（只备份一次，永不覆盖更早的备份）。`path` 本身不存在时 Err。
pub fn backup_record_once(path: &Path) -> Result<Option<std::path::PathBuf>, CoreError> {
    if !path.is_file() {
        return Err(CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("record to back up not found: {}", path.display()),
        )));
    }
    let mut bak_name = path.as_os_str().to_os_string();
    bak_name.push(".bak");
    let bak = std::path::PathBuf::from(bak_name);
    if bak.exists() {
        return Ok(None);
    }
    std::fs::copy(path, &bak)?;
    Ok(Some(bak))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir().join(format!("kata-core-patch-{tag}-{}-{n}", std::process::id()))
    }

    #[test]
    fn index_nodes_counts_and_skips_value_semis() {
        // `C[a;b]` 里的分号在属性值内，不切分节点
        let text = "(;GM[1]FF[4]C[a;b]c];B[dd];W[pp])";
        let spans = index_sgf_nodes(text);
        assert_eq!(spans.len(), 3);
        for span in &spans {
            assert!(text[span.start..].starts_with(';'));
            assert!(span.start < span.end);
        }
        // 节点顺序即文本顺序，区间互不重叠
        for w in spans.windows(2) {
            assert!(w[0].start < w[1].start);
            assert!(w[0].end <= w[1].start);
        }
    }

    #[test]
    fn comment_insert_replace_clear_and_escape() {
        let base = "(;GM[1]FF[4];B[dd])";
        // 插入：紧跟 ';' 之后
        let inserted = patch_comment_at_node(base, 1, "hello").unwrap();
        assert_eq!(inserted, "(;GM[1]FF[4];C[hello]B[dd])");
        let parsed = crate::sgf::parse_sgf(&inserted).unwrap();
        assert_eq!(
            parsed.node(parsed.node(parsed.root).children[0]).note,
            "hello"
        );

        // 替换：已有 C 的节点
        let with_c = "(;GM[1]FF[4];B[dd]C[old])";
        let replaced = patch_comment_at_node(with_c, 1, "new").unwrap();
        assert_eq!(replaced, "(;GM[1]FF[4];B[dd]C[new])");
        // 其他属性不动
        assert!(replaced.contains("GM[1]FF[4]"));
        assert!(replaced.contains("B[dd]"));

        // 清空：删除整个 C 属性
        let cleared = patch_comment_at_node(with_c, 1, "").unwrap();
        assert_eq!(cleared, "(;GM[1]FF[4];B[dd])");
        // 无 C 时清空 = 原样
        assert_eq!(patch_comment_at_node(base, 1, "").unwrap(), base);

        // 转义 ] 与 \
        let escaped = patch_comment_at_node(base, 1, "a]b\\c").unwrap();
        assert_eq!(escaped, "(;GM[1]FF[4];C[a\\]b\\\\c]B[dd])");
        let parsed = crate::sgf::parse_sgf(&escaped).unwrap();
        assert_eq!(
            parsed.node(parsed.node(parsed.root).children[0]).note,
            "a]b\\c"
        );

        // 值里的分号不构成节点边界
        let semi = patch_comment_at_node("(;GM[1];C[x];W[pp])", 0, "y").unwrap();
        assert_eq!(semi, "(;C[y]GM[1];C[x];W[pp])");

        // 越界
        assert!(patch_comment_at_node(base, 7, "x").is_err());
    }

    #[test]
    fn root_property_patch_whitelisted_keys_only() {
        let base = "(;GM[1]RU[japanese]GN[old]PB[黑];B[dd])";
        let patched = patch_root_property(base, "GN", "new").unwrap();
        assert_eq!(patched, "(;GM[1]RU[japanese]GN[new]PB[黑];B[dd])");
        // 其他属性逐字节不动
        let replaced = patch_root_property(base, "GN", "new").unwrap();
        assert_eq!(
            replaced.matches("RU[japanese]").count(),
            base.matches("RU[japanese]").count()
        );

        // 插入缺失属性
        let no_pb = "(;GM[1]PW[w];B[dd])";
        let with_pb = patch_root_property(no_pb, "PB", "b").unwrap();
        assert_eq!(with_pb, "(;PB[b]GM[1]PW[w];B[dd])");

        // 拒绝非白名单 key
        for key in ["RU", "RE", "KM", "C", "gn", ""] {
            assert!(patch_root_property(base, key, "x").is_err(), "{key}");
        }
        // 值里的 ] 与 \ 会被转义
        let esc = patch_root_property(no_pb, "PB", "a]b").unwrap();
        assert_eq!(esc, "(;PB[a\\]b]GM[1]PW[w];B[dd])");
    }

    #[test]
    fn count_root_trees_counts_top_level_only() {
        assert_eq!(count_root_trees("(;A[b(c)])(;B[x])"), 2);
        assert_eq!(count_root_trees("(;C[)](](])"), 1);
        assert_eq!(count_root_trees(""), 0);
        assert_eq!(count_root_trees("(;A(;B[c])(;D))"), 1);
    }

    #[test]
    fn node_property_first_value_unescapes() {
        let text = "(;GN[n\\]ame]PB[p];B[dd]C[cs])";
        assert_eq!(
            node_property_first_value(text, 0, "GN").as_deref(),
            Some("n]ame")
        );
        assert_eq!(
            node_property_first_value(text, 0, "PB").as_deref(),
            Some("p")
        );
        assert_eq!(
            node_property_first_value(text, 1, "C").as_deref(),
            Some("cs")
        );
        assert_eq!(node_property_first_value(text, 0, "PW"), None);
        assert_eq!(node_property_first_value(text, 9, "GN"), None);
    }

    #[test]
    fn gbk_roundtrip_with_and_without_ca_declaration() {
        let dir = temp_dir("gbk");
        std::fs::create_dir_all(&dir).unwrap();

        // 带 CA[gbk] 声明：读回必须按声明解码，无损往返
        let text = "(;GM[1]FF[4]CA[gbk]PB[吴清源]PW[本因坊秀哉]C[黑白棋谱编码测试];B[pd];W[dp])";
        let (bytes, _, had_errors) = encoding_rs::GBK.encode(text);
        assert!(!had_errors);
        let declared = dir.join("declared.sgf");
        std::fs::write(&declared, bytes.as_ref()).unwrap();
        let (decoded, encoding) = read_sgf_with_encoding(&declared).unwrap();
        assert_eq!(encoding, encoding_rs::GBK);
        assert_eq!(decoded, text);

        // 无 CA 声明：chardetng 兜底识别 GBK（去掉 CA 属性再编码）
        let no_ca =
            "(;GM[1]FF[4]PB[吴清源]PW[本因坊秀哉]C[明清古谱座子制测试，数子法还棋头];B[pd];W[dp])";
        let (bytes2, _, _) = encoding_rs::GBK.encode(no_ca);
        let bare = dir.join("bare.sgf");
        std::fs::write(&bare, bytes2.as_ref()).unwrap();
        let (decoded2, _) = read_sgf_with_encoding(&bare).unwrap();
        assert_eq!(decoded2, no_ca);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_preserving_encoding_reports_unencodable() {
        // 中文在 GBK 里可编码
        let clean = write_sgf_preserving_encoding("(;PB[吴清源])", encoding_rs::GBK);
        assert!(clean.unencodable_chars.is_empty());
        let (expected, _, _) = encoding_rs::GBK.encode("(;PB[吴清源])");
        assert_eq!(clean.bytes, expected.as_ref());

        // emoji 编不进 GBK：被收集并按 NCR（&#...;）落盘
        let dirty = write_sgf_preserving_encoding("(;C[好棋😀再来😀])", encoding_rs::GBK);
        assert_eq!(dirty.unencodable_chars, vec!['😀', '😀']);
        let ncr = b"&#128512;";
        let mut ncr_hits = 0usize;
        let mut i = 0usize;
        while i + ncr.len() <= dirty.bytes.len() {
            if &dirty.bytes[i..i + ncr.len()] == ncr {
                ncr_hits += 1;
                i += ncr.len();
            } else {
                i += 1;
            }
        }
        assert_eq!(ncr_hits, 2, "both emoji become numeric references");
        // GBK 视角无损：把 emoji 换成 NCR 后重编码，字节一致
        let (expected, _, had_errors) = encoding_rs::GBK.encode("(;C[好棋&#128512;再来&#128512;])");
        assert!(!had_errors);
        assert_eq!(dirty.bytes, expected.as_ref());

        // UTF-8 永远全可编码
        let utf8 = write_sgf_preserving_encoding("(;C[好棋😀])", encoding_rs::UTF_8);
        assert!(utf8.unencodable_chars.is_empty());
        assert_eq!(utf8.bytes, "(;C[好棋😀])".as_bytes());
    }

    #[test]
    fn write_file_atomic_success_and_failure_paths() {
        let dir = temp_dir("atomic");
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("f.sgf");
        write_file_atomic(&target, b"v1").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"v1");
        write_file_atomic(&target, b"v2").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"v2");

        // 失败路径：目标是已存在的目录 → rename 失败，目录无损，无临时残留
        let subdir = dir.join("subdir");
        std::fs::create_dir_all(&subdir).unwrap();
        std::fs::write(subdir.join("keep.txt"), b"keep").unwrap();
        assert!(write_file_atomic(&subdir, b"xxx").is_err());
        assert!(subdir.is_dir());
        assert_eq!(std::fs::read(subdir.join("keep.txt")).unwrap(), b"keep");
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "no temp file may survive a failure");
        // 成功写也不留临时文件
        assert_eq!(std::fs::read(&target).unwrap(), b"v2");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_record_once_backs_up_only_once() {
        let dir = temp_dir("backup");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("g.sgf");
        std::fs::write(&file, b"first").unwrap();

        let bak = backup_record_once(&file)
            .unwrap()
            .expect("first backup created");
        assert_eq!(bak, dir.join("g.sgf.bak"));
        assert_eq!(std::fs::read(&bak).unwrap(), b"first");

        std::fs::write(&file, b"second").unwrap();
        assert!(backup_record_once(&file).unwrap().is_none());
        assert_eq!(
            std::fs::read(&bak).unwrap(),
            b"first",
            "existing backup is never overwritten"
        );

        // 源不存在 → Err
        assert!(backup_record_once(&dir.join("missing.sgf")).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn split_root_trees_handles_single_multi_and_bracket_comments() {
        let single = "(;GM[1]SZ[9]C[note (keep)];B[ee])";
        assert_eq!(split_root_trees(single), vec![single]);
        assert_eq!(count_root_trees(single), 1);

        let multi = "  (;GM[1]GN[1];B[aa])\n(;GM[1]GN[2]C[a)b(c\\])];W[bb])  (;GM[1]GN[3])";
        let parts = split_root_trees(multi);
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0], "(;GM[1]GN[1];B[aa])");
        assert_eq!(parts[1], "(;GM[1]GN[2]C[a)b(c\\])];W[bb])");
        assert_eq!(parts[2], "(;GM[1]GN[3])");
        assert_eq!(count_root_trees(multi), 3);
    }
}
