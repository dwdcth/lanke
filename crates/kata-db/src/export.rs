//! Atomic single-game SGF, multi-item ZIP/directory bundle, collection, and dojo export from `GoDatabase`.

use std::collections::HashSet;
use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use kata_core::write_file_atomic;
use zip::write::SimpleFileOptions;

use crate::error::{DbError, DbResult};
use crate::schema::GameMeta;
use crate::store::GoDatabase;

fn safe_filename(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
                || c.is_control()
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        let truncated: String = trimmed.chars().take(80).collect();
        let stem = truncated
            .split('.')
            .next()
            .unwrap_or("")
            .to_ascii_uppercase();
        let is_win_reserved = matches!(
            stem.as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        );
        if is_win_reserved {
            format!("_{truncated}")
        } else {
            truncated
        }
    }
}

fn unique_sgf_name(raw_name: &str, idx: usize, used: &mut HashSet<String>) -> String {
    let base_raw = raw_name
        .strip_suffix(".sgf")
        .or_else(|| raw_name.strip_suffix(".SGF"))
        .unwrap_or(raw_name);
    let stem = safe_filename(base_raw, &format!("game_{:06}", idx + 1));
    let candidate = format!("{stem}.sgf");
    if used.insert(candidate.to_lowercase()) {
        return candidate;
    }
    let mut n = 2usize;
    loop {
        let next = format!("{stem}_{n}.sgf");
        if used.insert(next.to_lowercase()) {
            return next;
        }
        n += 1;
    }
}

fn game_filename(meta: &GameMeta) -> String {
    let prefix = if meta.played_date > 0 {
        format!("{}_{:06}", meta.played_date, meta.game_id)
    } else {
        format!("{:06}", meta.game_id)
    };
    if !meta.pb_raw.is_empty() || !meta.pw_raw.is_empty() {
        format!(
            "{prefix}_{}_vs_{}.sgf",
            safe_filename(&meta.pb_raw, "B"),
            safe_filename(&meta.pw_raw, "W"),
        )
    } else if !meta.game_name.is_empty() {
        format!("{prefix}_{}.sgf", safe_filename(&meta.game_name, "game"))
    } else {
        format!("{prefix}.sgf")
    }
}

fn temp_zip_path(out_path: &Path) -> std::path::PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let fname = out_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("export.zip");
    out_path.with_file_name(format!(".{fname}.tmp.{}.{seq}", std::process::id()))
}

fn export_sgf_stream_zip<F>(out_path: &Path, produce: F) -> DbResult<usize>
where
    F: FnOnce(&mut dyn FnMut(&str, &[u8]) -> DbResult<()>) -> DbResult<()>,
{
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = temp_zip_path(out_path);
    let res = (|| -> DbResult<usize> {
        let file = std::fs::File::create(&tmp)?;
        let mut writer = zip::ZipWriter::new(file);
        let opts =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let mut used = HashSet::new();
        let mut exported = 0usize;
        let mut emit = |raw_name: &str, bytes: &[u8]| -> DbResult<()> {
            let entry_name = unique_sgf_name(raw_name, exported, &mut used);
            writer.start_file(entry_name, opts)?;
            writer.write_all(bytes)?;
            exported += 1;
            Ok(())
        };
        produce(&mut emit)?;
        writer.finish()?;
        std::fs::rename(&tmp, out_path)?;
        Ok(exported)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

fn export_sgf_stream_dir<F>(out_dir: &Path, produce: F) -> DbResult<usize>
where
    F: FnOnce(&mut dyn FnMut(&str, &[u8]) -> DbResult<()>) -> DbResult<()>,
{
    std::fs::create_dir_all(out_dir)?;
    let mut used = HashSet::new();
    let mut exported = 0usize;
    let mut emit = |raw_name: &str, bytes: &[u8]| -> DbResult<()> {
        let entry_name = unique_sgf_name(raw_name, exported, &mut used);
        write_file_atomic(&out_dir.join(entry_name), bytes)?;
        exported += 1;
        Ok(())
    };
    produce(&mut emit)?;
    Ok(exported)
}

/// Write a slice of `(suggested_filename, utf8_sgf_bytes)` entries into an
/// atomic ZIP archive with filename sanitization and collision deduplication.
pub fn export_sgf_bundle_zip(items: &[(String, Vec<u8>)], out_path: &Path) -> DbResult<usize> {
    export_sgf_stream_zip(out_path, |emit| {
        for (raw_name, bytes) in items {
            emit(raw_name, bytes)?;
        }
        Ok(())
    })
}

/// Write a slice of `(suggested_filename, utf8_sgf_bytes)` entries as individual
/// atomically written `.sgf` files inside `out_dir`, deduplicating collisions.
/// Each file is written atomically via temp+rename, though if a later write fails,
/// earlier files written in the same call remain on disk.
pub fn export_sgf_bundle_dir(items: &[(String, Vec<u8>)], out_dir: &Path) -> DbResult<usize> {
    export_sgf_stream_dir(out_dir, |emit| {
        for (raw_name, bytes) in items {
            emit(raw_name, bytes)?;
        }
        Ok(())
    })
}

pub fn export_game_sgf(
    db: &GoDatabase,
    game_id: u64,
    edition_id: u16,
    out_path: &Path,
) -> DbResult<()> {
    let ed = db
        .get_game_edition(game_id, edition_id)?
        .ok_or_else(|| DbError::NotFound(format!("edition {game_id}:{edition_id}")))?;
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    write_file_atomic(out_path, &ed.utf8_sgf)?;
    Ok(())
}

fn stream_games(
    db: &GoDatabase,
    game_ids: &[u64],
    emit: &mut dyn FnMut(&str, &[u8]) -> DbResult<()>,
) -> DbResult<()> {
    let mut seen = HashSet::with_capacity(game_ids.len());
    for &gid in game_ids {
        if !seen.insert(gid) {
            continue;
        }
        let Some(meta) = db.get_game_meta(gid)? else {
            continue;
        };
        let Some(ed) = db.get_game_edition(gid, meta.default_edition_id)? else {
            continue;
        };
        emit(&game_filename(&meta), &ed.utf8_sgf)?;
    }
    Ok(())
}

/// Export arbitrary selected game IDs (active or trashed) into one atomic ZIP.
pub fn export_games_zip(db: &GoDatabase, game_ids: &[u64], out_path: &Path) -> DbResult<usize> {
    export_sgf_stream_zip(out_path, |emit| stream_games(db, game_ids, emit))
}

/// Export arbitrary selected game IDs (active or trashed) as `.sgf` files into `out_dir`.
pub fn export_games_dir(db: &GoDatabase, game_ids: &[u64], out_dir: &Path) -> DbResult<usize> {
    export_sgf_stream_dir(out_dir, |emit| stream_games(db, game_ids, emit))
}

fn stream_collections(
    db: &GoDatabase,
    collection_ids: &[u32],
    emit: &mut dyn FnMut(&str, &[u8]) -> DbResult<()>,
) -> DbResult<()> {
    let mut seen_gids = HashSet::new();
    for &cid in collection_ids {
        db.for_each_collection_member(cid, |game_id, edition_id| {
            if !seen_gids.insert(game_id) {
                return Ok(());
            }
            let Some(meta) = db.get_game_meta(game_id)? else {
                return Ok(());
            };
            if meta.is_trashed() {
                return Ok(());
            }
            let Some(ed) = db.get_game_edition(game_id, edition_id)? else {
                return Ok(());
            };
            emit(&game_filename(&meta), &ed.utf8_sgf)?;
            Ok(())
        })?;
    }
    Ok(())
}

pub fn export_collection_zip(
    db: &GoDatabase,
    collection_id: u32,
    out_path: &Path,
) -> DbResult<usize> {
    export_collections_zip(db, &[collection_id], out_path)
}

/// Export all non-trashed games across one or more collections (deduplicated by `game_id`) to ZIP.
pub fn export_collections_zip(
    db: &GoDatabase,
    collection_ids: &[u32],
    out_path: &Path,
) -> DbResult<usize> {
    export_sgf_stream_zip(out_path, |emit| stream_collections(db, collection_ids, emit))
}

/// Export all non-trashed games across one or more collections (deduplicated by `game_id`) to a folder.
pub fn export_collections_dir(
    db: &GoDatabase,
    collection_ids: &[u32],
    out_dir: &Path,
) -> DbResult<usize> {
    export_sgf_stream_dir(out_dir, |emit| stream_collections(db, collection_ids, emit))
}

fn stream_dojo_problems(
    db: &GoDatabase,
    dojo_ids: &[u64],
    emit: &mut dyn FnMut(&str, &[u8]) -> DbResult<()>,
) -> DbResult<()> {
    let mut seen = HashSet::with_capacity(dojo_ids.len());
    for &did in dojo_ids {
        if !seen.insert(did) {
            continue;
        }
        let Some(stored) = db.get_dojo_problem(did)? else {
            continue;
        };
        let p = &stored.problem;
        let rank = safe_filename(&p.rank_label, "rank");
        let title = safe_filename(&p.title, "problem");
        let name = format!("{did:05}_{rank}_{title}.sgf");
        emit(&name, p.to_sgf().as_bytes())?;
    }
    Ok(())
}

/// Export selected DB dojo problems as standalone SGF files inside one atomic ZIP.
pub fn export_dojo_problems_zip(
    db: &GoDatabase,
    dojo_ids: &[u64],
    out_path: &Path,
) -> DbResult<usize> {
    export_sgf_stream_zip(out_path, |emit| stream_dojo_problems(db, dojo_ids, emit))
}

/// Export selected DB dojo problems as standalone SGF files inside `out_dir`.
pub fn export_dojo_problems_dir(
    db: &GoDatabase,
    dojo_ids: &[u64],
    out_dir: &Path,
) -> DbResult<usize> {
    export_sgf_stream_dir(out_dir, |emit| stream_dojo_problems(db, dojo_ids, emit))
}
