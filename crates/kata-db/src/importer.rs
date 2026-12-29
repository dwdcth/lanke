//! Simple, safe, streaming importer for single files, directories (symlink-safe
//! BFS + byte-budgeted chunks), `.zip` archives (with zip-bomb caps and 1-level
//! nested `.zip`, decoding flagless UTF-8 & GB18030 filenames), legacy
//! `records/` lossless migration, and batched dojo problem packs.

use std::collections::VecDeque;
use std::io::{Cursor, Read as _, Seek};
use std::path::{Path, PathBuf};

use kata_core::{
    DojoProblem, DojoTopic, Ruleset, SgfSaveOptions, SrsCard, decode_sgf_bytes, parse_gib,
    parse_ngf_with_default_ruleset, parse_sgf_with_default_ruleset, parse_zgf_with_default_ruleset,
    serialize_sgf, split_root_trees,
};
use rayon::prelude::*;

use crate::error::{DbError, DbResult};
use crate::schema::{CollectionKind, GameSource, ImportReport};
use crate::store::{GoDatabase, IngestOutcome, PreparedGame};

const GAME_EXTS: &[&str] = &["sgf", "mgt", "ngf", "gib", "zgf"];

/// Zip-bomb safety ceilings (P0-3).
pub const MAX_ZIP_ENTRY_BYTES: u64 = 64 * 1024 * 1024; // 64 MiB per SGF/game entry
pub const MAX_ZIP_NESTED_BYTES: u64 = 256 * 1024 * 1024; // 256 MiB per nested zip
pub const MAX_ZIP_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2 GiB cumulative per import
const MAX_DIR_DEPTH: usize = 32;
const CHUNK_MAX_ITEMS: usize = 500;
const CHUNK_MAX_BYTES: usize = 32 * 1024 * 1024; // 32 MiB chunk memory budget (P1-11)

/// Decode a raw ZIP entry filename cleanly:
/// 1. Explicit UTF-8 flag (`0x800`) or valid UTF-8 (handles macOS Finder flagless UTF-8);
/// 2. GB18030 fallback (handles Windows CP936/GBK archives);
/// 3. Lossy UTF-8 fallback.
pub fn decode_zip_entry_name(raw: &[u8], is_utf8_flag: bool) -> String {
    if is_utf8_flag
        && let Ok(s) = std::str::from_utf8(raw)
    {
        return s.to_string();
    }
    if let Ok(s) = std::str::from_utf8(raw) {
        return s.to_string();
    }
    let (gb, had_err) = encoding_rs::GB18030.decode_without_bom_handling(raw);
    if !had_err {
        return gb.into_owned();
    }
    String::from_utf8_lossy(raw).into_owned()
}

pub fn is_junk_archive_path(path: &str) -> bool {
    let norm = path.replace('\\', "/");
    if norm.starts_with("__MACOSX/") || norm.contains("/__MACOSX/") {
        return true;
    }
    for part in norm.split('/') {
        if part.is_empty() {
            continue;
        }
        if part == ".DS_Store" || part == "Thumbs.db" || part == ".git" || part.starts_with("._") {
            return true;
        }
    }
    false
}

fn extension_lower(path: &str) -> String {
    path.rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

fn read_zip_entry_capped<R: std::io::Read>(
    entry: &mut zip::read::ZipFile<'_, R>,
    max_entry: u64,
    total_read: &mut u64,
) -> DbResult<Vec<u8>> {
    if entry.size() > max_entry {
        return Err(DbError::Invalid(format!(
            "zip entry exceeds limit ({} > {max_entry} bytes)",
            entry.size()
        )));
    }
    let mut buf = Vec::with_capacity((entry.size()).min(4 * 1024 * 1024) as usize);
    entry.take(max_entry + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > max_entry {
        return Err(DbError::Invalid(format!(
            "zip entry uncompressed stream exceeded {max_entry} bytes"
        )));
    }
    *total_read = total_read.saturating_add(buf.len() as u64);
    if *total_read > MAX_ZIP_TOTAL_BYTES {
        return Err(DbError::Invalid(format!(
            "zip archive exceeded cumulative safety budget ({MAX_ZIP_TOTAL_BYTES} bytes)"
        )));
    }
    Ok(buf)
}

struct RawEntry {
    label: String,
    ext: String,
    bytes: Vec<u8>,
    source: GameSource,
    coach_json: Option<Vec<u8>>,
}

fn parse_raw_entry(entry: &RawEntry, default_ruleset: Ruleset) -> Result<Vec<PreparedGame>, String> {
    if entry.bytes.len() < 4 {
        return Err("empty or too short".into());
    }
    let text = decode_sgf_bytes(&entry.bytes);
    let mut out = Vec::new();
    match entry.ext.as_str() {
        "ngf" => {
            let tree = parse_ngf_with_default_ruleset(&text, default_ruleset)
                .map_err(|e| e.to_string())?;
            let norm = serialize_sgf(&tree, &SgfSaveOptions::default());
            let mut pg = PreparedGame::from_tree(
                &tree,
                &entry.bytes,
                norm,
                entry.source,
                entry.label.clone(),
            );
            pg.coach_json = entry.coach_json.clone();
            out.push(pg);
        }
        "gib" => {
            let tree = parse_gib(&text).map_err(|e| e.to_string())?;
            let norm = serialize_sgf(&tree, &SgfSaveOptions::default());
            let mut pg = PreparedGame::from_tree(
                &tree,
                &entry.bytes,
                norm,
                entry.source,
                entry.label.clone(),
            );
            pg.coach_json = entry.coach_json.clone();
            out.push(pg);
        }
        "zgf" => {
            let tree = parse_zgf_with_default_ruleset(&text, default_ruleset)
                .map_err(|e| e.to_string())?;
            let norm = serialize_sgf(&tree, &SgfSaveOptions::default());
            let mut pg = PreparedGame::from_tree(
                &tree,
                &entry.bytes,
                norm,
                entry.source,
                entry.label.clone(),
            );
            pg.coach_json = entry.coach_json.clone();
            out.push(pg);
        }
        _ => {
            let trees = split_root_trees(&text);
            let slices: Vec<&str> = if trees.is_empty() {
                vec![text.as_str()]
            } else {
                trees
            };
            let multi = slices.len() > 1;
            for (i, slice) in slices.into_iter().enumerate() {
                match parse_sgf_with_default_ruleset(slice, default_ruleset.clone()) {
                    Ok(tree) => {
                        let norm = serialize_sgf(&tree, &SgfSaveOptions::default());
                        let label = if multi {
                            format!("{} #{}", entry.label, i + 1)
                        } else {
                            entry.label.clone()
                        };
                        let raw_for_hash = if multi { slice.as_bytes() } else { &entry.bytes };
                        let mut pg = PreparedGame::from_tree(
                            &tree,
                            raw_for_hash,
                            norm,
                            entry.source,
                            label,
                        );
                        if !multi {
                            pg.coach_json = entry.coach_json.clone();
                        }
                        out.push(pg);
                    }
                    Err(e) => {
                        if !multi {
                            return Err(e.to_string());
                        }
                    }
                }
            }
        }
    }
    if out.is_empty() {
        return Err("no valid game tree parsed".into());
    }
    Ok(out)
}

fn tally_outcomes(outcomes: &[IngestOutcome], report: &mut ImportReport) {
    for o in outcomes {
        match o {
            IngestOutcome::Inserted(_) => report.inserted += 1,
            IngestOutcome::DedupRaw(_) => report.dedup_raw += 1,
            IngestOutcome::DedupMetaMerged(_) => report.dedup_meta_merged += 1,
            IngestOutcome::NewEdition(_, _) => report.new_editions += 1,
            IngestOutcome::UpgradedPartial(_) => report.upgraded_partial += 1,
        }
    }
}

fn flush_raw_chunk(
    db: &GoDatabase,
    chunk: Vec<RawEntry>,
    collection_id: Option<u32>,
    report: &mut ImportReport,
) -> DbResult<()> {
    if chunk.is_empty() {
        return Ok(());
    }
    let parsed: Vec<Result<Vec<PreparedGame>, (String, String)>> = chunk
        .par_iter()
        .map(|entry| {
            parse_raw_entry(entry, Ruleset::Chinese).map_err(|e| (entry.label.clone(), e))
        })
        .collect();

    let mut prepared = Vec::with_capacity(chunk.len());
    for res in parsed {
        match res {
            Ok(mut pgs) => prepared.append(&mut pgs),
            Err((lbl, err)) => {
                report.skipped_broken += 1;
                if report.errors.len() < 32 {
                    report.errors.push(format!("{lbl}: {err}"));
                }
            }
        }
    }
    let outcomes = db.ingest_batch(prepared, collection_id)?;
    tally_outcomes(&outcomes, report);
    Ok(())
}

/// Import a single game file, a directory tree (symlink-safe BFS), or a `.zip`
/// archive (streamed from disk with zip-bomb caps and 1-level nested `.zip`).
pub fn import_path(
    db: &GoDatabase,
    path: &Path,
    collection_override: Option<&str>,
) -> DbResult<ImportReport> {
    if !path.exists() {
        return Err(DbError::NotFound(path.display().to_string()));
    }
    let default_coll = collection_override
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Imported")
                .to_string()
        });
    let coll_id = db.create_or_get_collection(&default_coll, CollectionKind::Book)?;

    if path.is_file() {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if ext == "zip" {
            let file = std::fs::File::open(path)?;
            let mut total_read = 0u64;
            let report = import_zip_reader(db, file, Some(coll_id), 0, &mut total_read)?;
            db.persist()?;
            return Ok(report);
        }
        let bytes = std::fs::read(path)?;
        let label = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("game.sgf")
            .to_string();
        let mut report = ImportReport {
            scanned: 1,
            ..ImportReport::default()
        };
        flush_raw_chunk(
            db,
            vec![RawEntry {
                label,
                ext,
                bytes,
                source: GameSource::ImportFile,
                coach_json: None,
            }],
            Some(coll_id),
            &mut report,
        )?;
        db.persist()?;
        return Ok(report);
    }

    // Symlink-safe iterative BFS directory scan with bounded chunk byte budget (P1-6, P1-11).
    let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
    queue.push_back((path.to_path_buf(), 0));
    let mut report = ImportReport::default();
    let mut chunk: Vec<RawEntry> = Vec::with_capacity(CHUNK_MAX_ITEMS);
    let mut chunk_bytes = 0usize;

    while let Some((dir, depth)) = queue.pop_front() {
        let mut entries: Vec<_> = std::fs::read_dir(&dir)?.filter_map(Result::ok).collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            // Never follow symlinks (prevents infinite symlink loops).
            if ft.is_symlink() {
                continue;
            }
            let p = entry.path();
            if ft.is_dir() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name == ".git" || name == "__MACOSX" || depth >= MAX_DIR_DEPTH {
                    continue;
                }
                queue.push_back((p, depth + 1));
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let rel = p
                .strip_prefix(path)
                .ok()
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|| p.to_string_lossy().to_string());
            if is_junk_archive_path(&rel) {
                report.skipped_junk += 1;
                continue;
            }
            let ext = extension_lower(&rel);
            if ext == "zip" {
                flush_raw_chunk(db, std::mem::take(&mut chunk), Some(coll_id), &mut report)?;
                chunk_bytes = 0;
                if let Ok(file) = std::fs::File::open(&p) {
                    let mut total_read = 0u64;
                    let sub = import_zip_reader(db, file, Some(coll_id), 0, &mut total_read)?;
                    report.merge(sub);
                }
                continue;
            }
            if !GAME_EXTS.contains(&ext.as_str()) {
                report.skipped_junk += 1;
                continue;
            }
            report.scanned += 1;
            match std::fs::read(&p) {
                Ok(bytes) => {
                    if bytes.is_empty() {
                        report.skipped_junk += 1;
                        continue;
                    }
                    chunk_bytes += bytes.len();
                    chunk.push(RawEntry {
                        label: rel,
                        ext,
                        bytes,
                        source: GameSource::ImportFile,
                        coach_json: None,
                    });
                    if chunk.len() >= CHUNK_MAX_ITEMS || chunk_bytes >= CHUNK_MAX_BYTES {
                        flush_raw_chunk(
                            db,
                            std::mem::take(&mut chunk),
                            Some(coll_id),
                            &mut report,
                        )?;
                        chunk_bytes = 0;
                    }
                }
                Err(e) => {
                    report.skipped_broken += 1;
                    if report.errors.len() < 32 {
                        report.errors.push(format!("{rel}: {e}"));
                    }
                }
            }
        }
    }
    flush_raw_chunk(db, chunk, Some(coll_id), &mut report)?;
    db.persist()?;
    Ok(report)
}

fn import_zip_reader<R: std::io::Read + Seek>(
    db: &GoDatabase,
    reader: R,
    collection_id: Option<u32>,
    depth: u8,
    total_read: &mut u64,
) -> DbResult<ImportReport> {
    let mut archive = zip::ZipArchive::new(reader)?;
    let mut report = ImportReport::default();
    let mut chunk: Vec<RawEntry> = Vec::with_capacity(CHUNK_MAX_ITEMS);
    let mut chunk_bytes = 0usize;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let name = decode_zip_entry_name(entry.name_raw(), false);
        if is_junk_archive_path(&name) {
            report.skipped_junk += 1;
            continue;
        }
        let ext = extension_lower(&name);
        if ext == "zip" && depth < 1 {
            flush_raw_chunk(db, std::mem::take(&mut chunk), collection_id, &mut report)?;
            chunk_bytes = 0;
            let nested = read_zip_entry_capped(&mut entry, MAX_ZIP_NESTED_BYTES, total_read)?;
            let sub = import_zip_reader(
                db,
                Cursor::new(nested),
                collection_id,
                depth + 1,
                total_read,
            )?;
            report.merge(sub);
            continue;
        }
        if !GAME_EXTS.contains(&ext.as_str()) {
            report.skipped_junk += 1;
            continue;
        }
        let bytes = read_zip_entry_capped(&mut entry, MAX_ZIP_ENTRY_BYTES, total_read)?;
        if bytes.is_empty() {
            report.skipped_junk += 1;
            continue;
        }
        report.scanned += 1;
        chunk_bytes += bytes.len();
        chunk.push(RawEntry {
            label: name,
            ext,
            bytes,
            source: GameSource::ImportZip,
            coach_json: None,
        });
        if chunk.len() >= CHUNK_MAX_ITEMS || chunk_bytes >= CHUNK_MAX_BYTES {
            flush_raw_chunk(db, std::mem::take(&mut chunk), collection_id, &mut report)?;
            chunk_bytes = 0;
        }
    }
    flush_raw_chunk(db, chunk, collection_id, &mut report)?;
    Ok(report)
}

/// Losslessly migrate legacy `~/.katrain/records/` files + `<stem>.coach.json` sidecars
/// into `GoDatabase` without deleting or modifying original files.
pub fn migrate_legacy_records(db: &GoDatabase, records_dir: &Path) -> DbResult<ImportReport> {
    migrate_legacy_records_into(db, records_dir, "Legacy Records")
}

/// Same as [`migrate_legacy_records`] with an explicit localized collection name (P1-14).
pub fn migrate_legacy_records_into(
    db: &GoDatabase,
    records_dir: &Path,
    collection_name: &str,
) -> DbResult<ImportReport> {
    if !records_dir.is_dir() {
        return Ok(ImportReport::default());
    }
    let coll_id = db.create_or_get_collection(collection_name, CollectionKind::Folder)?;
    let mut report = ImportReport::default();
    let mut chunk: Vec<RawEntry> = Vec::new();
    let mut chunk_bytes = 0usize;
    for entry in std::fs::read_dir(records_dir)?.filter_map(Result::ok) {
        let Ok(ft) = entry.file_type() else { continue };
        if !ft.is_file() {
            continue;
        }
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let ext = extension_lower(&name);
        if !GAME_EXTS.contains(&ext.as_str()) {
            continue;
        }
        let bytes = std::fs::read(&p)?;
        if bytes.is_empty() {
            report.skipped_junk += 1;
            continue;
        }
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(&name);
        let coach_path = records_dir.join(format!("{stem}.coach.json"));
        let coach_json = std::fs::read(&coach_path).ok();
        report.scanned += 1;
        chunk_bytes += bytes.len();
        chunk.push(RawEntry {
            label: name,
            ext,
            bytes,
            source: GameSource::LegacyRecords,
            coach_json,
        });
        if chunk.len() >= 250 || chunk_bytes >= CHUNK_MAX_BYTES {
            flush_raw_chunk(db, std::mem::take(&mut chunk), Some(coll_id), &mut report)?;
            chunk_bytes = 0;
        }
    }
    flush_raw_chunk(db, chunk, Some(coll_id), &mut report)?;
    db.persist()?;
    Ok(report)
}

// ---------------------------------------------------------------------------
// Dojo problem pack importer (parallel rayon parse + batched fjall commits)
// ---------------------------------------------------------------------------

fn infer_dojo_topic(path: &str, pack_name: &str, gn: &str) -> DojoTopic {
    let comb = format!("{path} {pack_name} {gn}").to_lowercase();
    let has_ko_word = comb
        .split(['/', '\\', '_', '-', ' ', '.', ':'])
        .any(|w| w == "ko");
    if comb.contains("guanzipu") || comb.contains("官子") || comb.contains("endgame") {
        DojoTopic::Endgame
    } else if comb.contains("手筋") || comb.contains("tesuji") || comb.contains("guishou") {
        DojoTopic::Tesuji
    } else if comb.contains("劫") || has_ko_word {
        DojoTopic::Ko
    } else {
        DojoTopic::LifeDeath
    }
}

fn sgf_to_dojo_problem(
    raw: &[u8],
    entry_path: &str,
    pack_name: &str,
    seq: usize,
) -> Option<(DojoProblem, bool)> {
    let text = decode_sgf_bytes(raw);
    let tree = parse_sgf_with_default_ruleset(&text, Ruleset::Chinese).ok()?;
    let root = tree.node(tree.root);
    if root.placements.is_empty() {
        return None;
    }
    let ai_judge_only = entry_path.contains("ai-judge-only");
    let gn = root
        .get_property("GN")
        .or_else(|| root.get_property("N"))
        .unwrap_or("")
        .trim()
        .to_string();
    let gc = root.get_property("GC").unwrap_or("").trim().to_string();
    let stem = Path::new(entry_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("problem");
    let title = if !gn.is_empty() {
        gn.clone()
    } else {
        format!("{pack_name} {stem}")
    };
    let rank_label = gc
        .split('|')
        .map(str::trim)
        .find(|p| p.ends_with('K') || p.ends_with('D') || p.ends_with("K+") || p.ends_with("D+"))
        .unwrap_or("?")
        .to_string();
    let topic = infer_dojo_topic(entry_path, pack_name, &gn);
    let id = format!(
        "db-{}-{seq:06}",
        pack_name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect::<String>()
            .to_lowercase()
    );
    let prob = DojoProblem {
        id,
        title,
        topic,
        rank_label,
        board_size: tree.board_size,
        first_player: tree.initial_player,
        komi: 0.0,
        roi: None,
        setup_stones: root.placements.clone(),
        solution_tree_sgf: serialize_sgf(&tree, &SgfSaveOptions::default()),
        source_note: format!("{pack_name} · {entry_path}"),
        source_game_gen: None,
        lesson_brief: if !root.note.trim().is_empty() {
            Some(root.note.trim().to_string())
        } else {
            None
        },
        srs: SrsCard::default(),
    };
    Some((prob, ai_judge_only))
}

fn flush_dojo_chunk(
    db: &GoDatabase,
    pack_id: u32,
    ai_pack_id: u32,
    pack_name: &str,
    chunk: Vec<(usize, String, Vec<u8>)>,
    report: &mut ImportReport,
) -> DbResult<()> {
    if chunk.is_empty() {
        return Ok(());
    }
    let parsed: Vec<Option<(DojoProblem, bool)>> = chunk
        .par_iter()
        .map(|(seq, name, bytes)| sgf_to_dojo_problem(bytes, name, pack_name, *seq))
        .collect();
    let mut normal = Vec::new();
    let mut ai_only = Vec::new();
    for item in parsed {
        match item {
            Some((p, true)) => ai_only.push((p, true)),
            Some((p, false)) => normal.push((p, false)),
            None => report.skipped_broken += 1,
        }
    }
    for (pid, batch) in [(pack_id, normal), (ai_pack_id, ai_only)] {
        if batch.is_empty() {
            continue;
        }
        let outcomes = db.ingest_dojo_batch(pid, batch)?;
        for o in outcomes {
            if o.is_some() {
                report.inserted += 1;
            } else {
                report.dedup_raw += 1;
            }
        }
    }
    Ok(())
}

/// Import a curated dojo problem `.zip` (or symlink-safe dir) straight into `fjall`
/// using parallel `rayon` parsing and 500-item `WriteBatch` commits.
pub fn import_dojo_pack(db: &GoDatabase, path: &Path, pack_name: &str) -> DbResult<ImportReport> {
    let mut report = ImportReport::default();
    let default_pack_id = db.create_or_get_dojo_pack(pack_name, false)?;
    let ai_pack_id = db.create_or_get_dojo_pack(&format!("{pack_name} (AI)"), true)?;
    let mut seq = 0usize;
    let mut chunk: Vec<(usize, String, Vec<u8>)> = Vec::with_capacity(CHUNK_MAX_ITEMS);
    let mut chunk_bytes = 0usize;

    if path.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
        let mut archive = zip::ZipArchive::new(std::fs::File::open(path)?)?;
        let mut total_read = 0u64;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            if entry.is_dir() {
                continue;
            }
            let name = decode_zip_entry_name(entry.name_raw(), false);
            if is_junk_archive_path(&name) {
                report.skipped_junk += 1;
                continue;
            }
            let ext = extension_lower(&name);
            if !matches!(ext.as_str(), "sgf" | "mgt") {
                report.skipped_junk += 1;
                continue;
            }
            let buf = read_zip_entry_capped(&mut entry, MAX_ZIP_ENTRY_BYTES, &mut total_read)?;
            report.scanned += 1;
            seq += 1;
            chunk_bytes += buf.len();
            chunk.push((seq, name, buf));
            if chunk.len() >= CHUNK_MAX_ITEMS || chunk_bytes >= CHUNK_MAX_BYTES {
                flush_dojo_chunk(
                    db,
                    default_pack_id,
                    ai_pack_id,
                    pack_name,
                    std::mem::take(&mut chunk),
                    &mut report,
                )?;
                chunk_bytes = 0;
            }
        }
    } else if path.is_dir() {
        let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
        queue.push_back((path.to_path_buf(), 0));
        while let Some((dir, depth)) = queue.pop_front() {
            let mut entries: Vec<_> = std::fs::read_dir(&dir)?.filter_map(Result::ok).collect();
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                let Ok(ft) = entry.file_type() else { continue };
                if ft.is_symlink() {
                    continue;
                }
                let p = entry.path();
                if ft.is_dir() {
                    if depth < MAX_DIR_DEPTH {
                        queue.push_back((p, depth + 1));
                    }
                    continue;
                }
                if !ft.is_file() {
                    continue;
                }
                let name = p
                    .strip_prefix(path)
                    .ok()
                    .map(|r| r.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                if is_junk_archive_path(&name) {
                    report.skipped_junk += 1;
                    continue;
                }
                let ext = extension_lower(&name);
                if !matches!(ext.as_str(), "sgf" | "mgt") {
                    report.skipped_junk += 1;
                    continue;
                }
                let buf = std::fs::read(&p)?;
                report.scanned += 1;
                seq += 1;
                chunk_bytes += buf.len();
                chunk.push((seq, name, buf));
                if chunk.len() >= CHUNK_MAX_ITEMS || chunk_bytes >= CHUNK_MAX_BYTES {
                    flush_dojo_chunk(
                        db,
                        default_pack_id,
                        ai_pack_id,
                        pack_name,
                        std::mem::take(&mut chunk),
                        &mut report,
                    )?;
                    chunk_bytes = 0;
                }
            }
        }
    }
    flush_dojo_chunk(db, default_pack_id, ai_pack_id, pack_name, chunk, &mut report)?;
    db.persist()?;
    Ok(report)
}
