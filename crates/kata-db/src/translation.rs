//! Transport-agnostic on-demand SGF free-text translation engine with
//! deterministic tree path addressing, `SYS_PHRASE_CACHE` deduplication,
//! cooperative cancellation, and Go GTP coordinate integrity validation.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use kata_core::{GameTree, Lang, NodeId, SgfSaveOptions, serialize_sgf, write_file_atomic};

use crate::error::{DbError, DbResult};
use crate::schema::{GameTranslation, TranslationViewMode, lang_to_id, now_unix_ms};
use crate::store::GoDatabase;

const MAX_BATCH_ITEMS: usize = 20;
const MAX_BATCH_BYTES: usize = 3_000;
const MAX_PHRASE_CACHE_BYTES: usize = 240;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnitSlot {
    Event,
    GameName,
    GameComment,
    NodeComment(String),
}

#[derive(Debug, Clone)]
pub struct TranslatableUnit {
    pub slot: UnitSlot,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TranslationStats {
    pub total_units: usize,
    pub phrase_cache_hits: usize,
    pub llm_translated: usize,
    pub coord_fallbacks: usize,
    pub batches_sent: usize,
}

/// Stable human-readable language name for LLM translation prompts.
pub fn lang_prompt_label(lang: Lang) -> &'static str {
    match lang {
        Lang::ZhCn => "Simplified Chinese (简体中文)",
        Lang::ZhTw => "Traditional Chinese (繁體中文)",
        Lang::En => "English",
        Lang::Jp => "Japanese (日本語)",
        Lang::Ko => "Korean (한국어)",
        Lang::De => "German (Deutsch)",
        Lang::Fr => "French (Français)",
        Lang::Ru => "Russian (Русский)",
        Lang::Ua => "Ukrainian (Українська)",
        Lang::Tr => "Turkish (Türkçe)",
    }
}

/// Compute the deterministic DFS child-index path for `target`:
/// `""` = root, `"0"` = first child of root, `"0.1"` = second child of first child.
pub fn node_path_for(tree: &GameTree, target: NodeId) -> Option<String> {
    if target == tree.root {
        return Some(String::new());
    }
    let mut parts: Vec<usize> = Vec::new();
    let mut cur = target;
    let mut guard = 0usize;
    while cur != tree.root {
        guard += 1;
        if guard > tree.nodes.len() + 1 {
            return None;
        }
        let parent = tree.node(cur).parent?;
        let idx = tree.node(parent).children.iter().position(|&c| c == cur)?;
        parts.push(idx);
        cur = parent;
    }
    parts.reverse();
    Some(
        parts
            .into_iter()
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join("."),
    )
}

fn has_translatable_letters(s: &str) -> bool {
    s.chars().any(|c| c.is_alphabetic())
}

fn walk_translatable_units<F>(tree: &GameTree, hasher: &mut blake3::Hasher, mut visit: F)
where
    F: FnMut(UnitSlot, &str),
{
    let root = tree.node(tree.root);
    for (prop, slot) in [
        ("EV", UnitSlot::Event),
        ("GN", UnitSlot::GameName),
        ("GC", UnitSlot::GameComment),
    ] {
        if let Some(val) = root.get_property(prop) {
            let trimmed = val.trim();
            if !trimmed.is_empty() && has_translatable_letters(trimmed) {
                hasher.update(prop.as_bytes());
                hasher.update(b"\0");
                hasher.update(trimmed.as_bytes());
                hasher.update(b"\n");
                visit(slot, trimmed);
            }
        }
    }

    // Iterative preorder DFS so deep 10k-node trees never overflow the stack.
    let mut stack: Vec<(NodeId, String)> = vec![(tree.root, String::new())];
    while let Some((nid, path)) = stack.pop() {
        let node = tree.node(nid);
        let trimmed = node.note.trim();
        if !trimmed.is_empty() && has_translatable_letters(trimmed) {
            hasher.update(b"C:");
            hasher.update(path.as_bytes());
            hasher.update(b"\0");
            hasher.update(trimmed.as_bytes());
            hasher.update(b"\n");
            visit(UnitSlot::NodeComment(path.clone()), trimmed);
        }
        for (idx, &child) in node.children.iter().enumerate().rev() {
            let child_path = if path.is_empty() {
                idx.to_string()
            } else {
                format!("{path}.{idx}")
            };
            stack.push((child, child_path));
        }
    }
}

/// Zero-allocation hash of a tree's translatable root metadata and comments.
pub fn tree_translation_content_hash(tree: &GameTree) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    walk_translatable_units(tree, &mut hasher, |_, _| {});
    *hasher.finalize().as_bytes()
}

/// Collect root `EV`/`GN`/`GC` and all non-empty node `C[]` comments in
/// deterministic preorder DFS, returning `(units, source_content_hash)`.
pub fn collect_translatable_units(tree: &GameTree) -> (Vec<TranslatableUnit>, [u8; 32]) {
    let mut units = Vec::new();
    let mut hasher = blake3::Hasher::new();
    walk_translatable_units(tree, &mut hasher, |slot, trimmed| {
        units.push(TranslatableUnit {
            slot,
            text: trimmed.to_string(),
        });
    });
    (units, *hasher.finalize().as_bytes())
}

/// Extract word-boundary-delimited Go GTP coordinates (`A1`–`T19`, excluding `I`).
pub fn extract_gtp_coords(text: &str) -> BTreeSet<String> {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut out = BTreeSet::new();
    let is_col = |b: u8| {
        let u = b.to_ascii_uppercase();
        matches!(u, b'A'..=b'H' | b'J'..=b'T')
    };
    let mut i = 0usize;
    while i < n {
        if is_col(bytes[i]) {
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            if prev_ok && i + 1 < n && bytes[i + 1].is_ascii_digit() {
                let d1 = bytes[i + 1];
                if d1 != b'0' {
                    let (row_len, valid) = if i + 2 < n && bytes[i + 2].is_ascii_digit() {
                        let d2 = bytes[i + 2];
                        let two = (d1 - b'0') * 10 + (d2 - b'0');
                        if (10..=19).contains(&two) {
                            (2, true)
                        } else {
                            (2, false)
                        }
                    } else {
                        (1, true)
                    };
                    let end = i + 1 + row_len;
                    let next_ok = end == n || !bytes[end].is_ascii_alphanumeric();
                    if valid && next_ok {
                        let mut tok = String::with_capacity(1 + row_len);
                        tok.push(bytes[i].to_ascii_uppercase() as char);
                        for &db in &bytes[i + 1..end] {
                            tok.push(db as char);
                        }
                        out.insert(tok);
                        i = end;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    out
}

/// Validate that the LLM neither dropped, mutated, nor hallucinated any GTP board coordinate.
pub fn validate_coord_integrity(src: &str, dst: &str) -> bool {
    let sc = extract_gtp_coords(src);
    let dc = extract_gtp_coords(dst);
    sc == dc
}

fn parse_json_object_map(raw: &str) -> Option<HashMap<String, String>> {
    let trimmed = raw.trim();
    let stripped = if let Some(after) = trimmed.strip_prefix("```") {
        let body = after
            .strip_prefix("json")
            .or_else(|| after.strip_prefix("JSON"))
            .unwrap_or(after);
        body.trim().strip_suffix("```").unwrap_or(body).trim()
    } else {
        trimmed
    };
    let start = stripped.find('{')?;
    let end = stripped.rfind('}')?;
    if end < start {
        return None;
    }
    let slice = &stripped[start..=end];
    let val: serde_json::Value = serde_json::from_str(slice).ok()?;
    let obj = val.as_object()?;
    let mut out = HashMap::with_capacity(obj.len());
    for (k, v) in obj {
        if let Some(s) = v.as_str() {
            out.insert(k.clone(), s.to_string());
        }
    }
    Some(out)
}

/// Translate all translatable SGF metadata and comments using deduplication,
/// optional `SYS_PHRASE_CACHE`, cooperative cancellation, and coordinate checks.
pub fn translate_tree_with<F>(
    db: Option<&GoDatabase>,
    tree: &GameTree,
    edition_id: u16,
    target_lang: Lang,
    model_name: &str,
    cancel: &AtomicBool,
    mut call_llm: F,
) -> DbResult<(GameTranslation, TranslationStats)>
where
    F: FnMut(&str, &str) -> Result<String, String>,
{
    let lang_id = lang_to_id(target_lang);
    let (units, source_content_hash) = collect_translatable_units(tree);
    let mut stats = TranslationStats {
        total_units: units.len(),
        ..TranslationStats::default()
    };

    // Deduplicate identical strings within the game.
    let mut unique_order: Vec<String> = Vec::new();
    let mut resolved: HashMap<String, String> = HashMap::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for u in &units {
        if seen.insert(u.text.clone()) {
            unique_order.push(u.text.clone());
        }
    }

    // Check `SYS_PHRASE_CACHE` for short reusable Go phrases before hitting LLM.
    let mut uncached: Vec<String> = Vec::new();
    for src in unique_order {
        if let Some(database) = db
            && src.len() <= MAX_PHRASE_CACHE_BYTES
            && let Some(hit) = database.get_cached_phrase(lang_id, &src)?
        {
            resolved.insert(src, hit);
            stats.phrase_cache_hits += 1;
            continue;
        }
        uncached.push(src);
    }

    let system_prompt = format!(
        "You are a professional Go (Baduk/Weiqi) translator. Translate every value in the input JSON object into {}. \
         Use accurate Go terminology. Preserve ALL GTP board coordinates (such as A1, D4, Q16, R14), move numbers, \
         and variation labels verbatim without adding, removing, or changing any coordinate. \
         Return ONLY a valid JSON object mapping each exact string key to its translated string value.",
        lang_prompt_label(target_lang)
    );

    let mut idx = 0usize;
    while idx < uncached.len() {
        if cancel.load(Ordering::Acquire) {
            return Err(DbError::Invalid("translation cancelled".into()));
        }
        let mut batch_items: Vec<(String, String)> = Vec::new();
        let mut batch_bytes = 0usize;
        while idx < uncached.len() && batch_items.len() < MAX_BATCH_ITEMS {
            let s = &uncached[idx];
            if !batch_items.is_empty() && batch_bytes + s.len() > MAX_BATCH_BYTES {
                break;
            }
            let key = batch_items.len().to_string();
            batch_bytes += s.len();
            batch_items.push((key, s.clone()));
            idx += 1;
        }

        let mut req_obj = serde_json::Map::with_capacity(batch_items.len());
        for (k, v) in &batch_items {
            req_obj.insert(k.clone(), serde_json::Value::String(v.clone()));
        }
        let user_prompt = serde_json::to_string(&req_obj).map_err(|e| DbError::Invalid(e.to_string()))?;

        stats.batches_sent += 1;
        let raw_resp = call_llm(&system_prompt, &user_prompt).map_err(DbError::Invalid)?;
        if cancel.load(Ordering::Acquire) {
            return Err(DbError::Invalid("translation cancelled".into()));
        }
        let Some(map) = parse_json_object_map(&raw_resp) else {
            return Err(DbError::Invalid(
                "LLM translation response was not valid JSON object".into(),
            ));
        };

        for (k, src) in batch_items {
            let candidate = map.get(&k).map(|s| s.trim()).unwrap_or("");
            if candidate.is_empty() || !validate_coord_integrity(&src, candidate) {
                if !candidate.is_empty() {
                    stats.coord_fallbacks += 1;
                }
                resolved.insert(src.clone(), src);
                continue;
            }
            if let Some(database) = db
                && src.len() <= MAX_PHRASE_CACHE_BYTES
            {
                let _ = database.put_cached_phrase(lang_id, &src, candidate);
            }
            resolved.insert(src, candidate.to_string());
            stats.llm_translated += 1;
        }
    }

    let mut tr = GameTranslation {
        edition_id,
        target_lang_id: lang_id,
        source_content_hash,
        model_name: model_name.to_string(),
        event: None,
        game_name: None,
        game_comment: None,
        node_comments: BTreeMap::new(),
        updated_ms: now_unix_ms(),
    };
    for u in units {
        let translated = resolved.get(&u.text).cloned().unwrap_or(u.text);
        match u.slot {
            UnitSlot::Event => tr.event = Some(translated),
            UnitSlot::GameName => tr.game_name = Some(translated),
            UnitSlot::GameComment => tr.game_comment = Some(translated),
            UnitSlot::NodeComment(path) => {
                tr.node_comments.insert(path, translated);
            }
        }
    }

    Ok((tr, stats))
}

fn format_text(orig: &str, trans: &str, mode: TranslationViewMode) -> String {
    match mode {
        TranslationViewMode::Original => orig.to_string(),
        TranslationViewMode::Translated => trans.to_string(),
        TranslationViewMode::Bilingual => {
            if orig.trim() == trans.trim() {
                orig.to_string()
            } else {
                format!("{trans}\n---\n{orig}")
            }
        }
    }
}

/// Apply a cached translation onto a cloned `GameTree` without modifying any move or variation.
pub fn apply_translation_to_tree(
    tree: &GameTree,
    tr: &GameTranslation,
    mode: TranslationViewMode,
) -> GameTree {
    let mut out = tree.clone();
    if mode == TranslationViewMode::Original {
        return out;
    }

    {
        let root = out.node_mut(out.root);
        if let Some(ev_t) = tr.event.as_deref()
            && let Some(ev_o) = root.get_property("EV").map(str::to_string)
        {
            root.set_property("EV", format_text(ev_o.trim(), ev_t, mode));
        }
        if let Some(gn_t) = tr.game_name.as_deref()
            && let Some(gn_o) = root.get_property("GN").map(str::to_string)
        {
            root.set_property("GN", format_text(gn_o.trim(), gn_t, mode));
        }
        if let Some(gc_t) = tr.game_comment.as_deref()
            && let Some(gc_o) = root.get_property("GC").map(str::to_string)
        {
            root.set_property("GC", format_text(gc_o.trim(), gc_t, mode));
        }
    }

    let mut stack: Vec<(NodeId, String)> = vec![(out.root, String::new())];
    while let Some((nid, path)) = stack.pop() {
        let children = out.node(nid).children.clone();
        if let Some(trans) = tr.node_comments.get(&path) {
            let orig = out.node(nid).note.trim().to_string();
            if !orig.is_empty() {
                out.node_mut(nid).note = format_text(&orig, trans, mode);
            }
        }
        for (idx, child) in children.into_iter().enumerate().rev() {
            let child_path = if path.is_empty() {
                idx.to_string()
            } else {
                format!("{path}.{idx}")
            };
            stack.push((child, child_path));
        }
    }
    out
}

/// Export an in-memory `GameTree` with a translation applied (atomic write).
pub fn export_tree_with_translation(
    tree: &GameTree,
    tr: &GameTranslation,
    mode: TranslationViewMode,
    out_path: &Path,
) -> DbResult<()> {
    let applied = apply_translation_to_tree(tree, tr, mode);
    let sgf = serialize_sgf(&applied, &SgfSaveOptions::default());
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    write_file_atomic(out_path, sgf.as_bytes())?;
    Ok(())
}

/// Export a DB game edition with its cached translation for `lang` applied.
pub fn export_translated_sgf(
    db: &GoDatabase,
    game_id: u64,
    edition_id: u16,
    lang: Lang,
    mode: TranslationViewMode,
    out_path: &Path,
) -> DbResult<()> {
    let ed = db
        .get_game_edition(game_id, edition_id)?
        .ok_or_else(|| DbError::NotFound(format!("edition {game_id}:{edition_id}")))?;
    let tree = kata_core::parse_sgf(&String::from_utf8_lossy(&ed.utf8_sgf))?;
    let tr = db
        .get_game_translation(game_id, lang)?
        .ok_or_else(|| DbError::NotFound(format!("translation {game_id} for {lang:?}")))?;
    if tr.edition_id != edition_id
        || tree_translation_content_hash(&tree) != tr.source_content_hash
    {
        return Err(DbError::NotFound(format!(
            "matching translation {game_id}:{edition_id} for {lang:?}"
        )));
    }
    export_tree_with_translation(&tree, &tr, mode, out_path)
}
