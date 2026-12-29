//! Atomic single-game SGF and collection ZIP export from `GoDatabase`.

use std::io::Write as _;
use std::path::Path;

use kata_core::write_file_atomic;
use zip::write::SimpleFileOptions;

use crate::error::{DbError, DbResult};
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
        trimmed.chars().take(80).collect()
    }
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

pub fn export_collection_zip(
    db: &GoDatabase,
    collection_id: u32,
    out_path: &Path,
) -> DbResult<usize> {
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::File::create(out_path)?;
    let mut writer = zip::ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut exported = 0usize;
    db.for_each_collection_member(collection_id, |game_id, edition_id| {
        let Some(meta) = db.get_game_meta(game_id)? else {
            return Ok(());
        };
        if meta.is_trashed() {
            return Ok(());
        }
        let Some(ed) = db.get_game_edition(game_id, edition_id)? else {
            return Ok(());
        };
        let label = if !meta.pb_raw.is_empty() || !meta.pw_raw.is_empty() {
            format!(
                "{:06}_{}_vs_{}.sgf",
                meta.game_id,
                safe_filename(&meta.pb_raw, "B"),
                safe_filename(&meta.pw_raw, "W"),
            )
        } else {
            format!("{:06}.sgf", meta.game_id)
        };
        writer.start_file(label, opts)?;
        writer.write_all(&ed.utf8_sgf)?;
        exported += 1;
        Ok(())
    })?;
    writer.finish()?;
    Ok(exported)
}
