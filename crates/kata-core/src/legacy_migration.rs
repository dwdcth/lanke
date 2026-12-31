//! Non-destructive one-time migration from legacy `~/.katrain` to `~/.lanke`.
//!
//! Shared between the `lanke` GUI binary and the `lanke-mcp` server so both
//! agree on the active data root without split-brain writes.

use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::sgf::patch::write_file_atomic_mode;

/// Summary of one-time migration from legacy `~/.katrain` to `~/.lanke`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LegacyMigrationReport {
    pub copied_files: Vec<&'static str>,
    pub moved_dirs: Vec<&'static str>,
    pub copied_locales: usize,
    pub failed_items: Vec<String>,
}

impl LegacyMigrationReport {
    pub fn has_changes(&self) -> bool {
        !self.copied_files.is_empty() || !self.moved_dirs.is_empty() || self.copied_locales > 0
    }

    pub fn is_empty(&self) -> bool {
        !self.has_changes() && self.failed_items.is_empty()
    }
}

const MAX_MIGRATED_LOCALE_BYTES: u64 = 4 * 1024 * 1024;
const MIGRATED_CONFIG_FILES: &[(&str, Option<u32>)] = &[
    ("config.json", Some(0o600)),
    ("rating_profile.json", None),
    ("onboarding.json", None),
    ("theme_override.json", None),
];
const MIGRATED_EXCLUSIVE_DIRS: &[&str] = &["records", "dojo", "joseki"];

fn is_valid_db_dir(dir: &Path) -> bool {
    dir.join("version").is_file() && dir.join("keyspaces").is_dir()
}

fn expand_home_tilde(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return dirs::home_dir()
            .map(|h| h.to_string_lossy().into_owned())
            .unwrap_or_else(|| trimmed.to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("~/").or_else(|| trimmed.strip_prefix("~\\")) {
        return dirs::home_dir()
            .map(|h| h.join(rest).to_string_lossy().into_owned())
            .unwrap_or_else(|| trimmed.to_string());
    }
    trimmed.to_string()
}

fn normalize_path_for_compare(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim().trim_end_matches(['/', '\\']);
    if cfg!(windows) {
        trimmed.replace('/', "\\").to_ascii_lowercase()
    } else {
        trimmed.to_string()
    }
}

fn paths_match(raw: &str, candidate: &Path) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let expanded = expand_home_tilde(trimmed);
    let expanded_path = PathBuf::from(&expanded);
    if normalize_path_for_compare(&expanded_path) == normalize_path_for_compare(candidate) {
        return true;
    }
    if let (Ok(a), Ok(b)) = (expanded_path.canonicalize(), candidate.canonicalize()) {
        return a == b;
    }
    false
}

fn strip_windows_verbatim(s: &str) -> &str {
    if cfg!(windows) {
        s.strip_prefix(r"\\?\").unwrap_or(s)
    } else {
        s
    }
}

/// If `raw` equals `legacy_prefix` or points inside it, rewrite the prefix to
/// `target_prefix` while preserving the relative suffix.
fn remap_path_prefix(raw: &str, legacy_prefix: &Path, target_prefix: &Path) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let expanded = expand_home_tilde(trimmed);
    let expanded_norm = if cfg!(windows) {
        strip_windows_verbatim(&expanded.replace('/', "\\")).to_string()
    } else {
        expanded.clone()
    };
    let legacy_norm = {
        let s = legacy_prefix.to_string_lossy();
        let t = s.trim_end_matches(['/', '\\']);
        if cfg!(windows) {
            strip_windows_verbatim(&t.replace('/', "\\")).to_string()
        } else {
            t.to_string()
        }
    };
    let cmp_expanded = if cfg!(windows) {
        expanded_norm.to_ascii_lowercase()
    } else {
        expanded_norm.clone()
    };
    let cmp_legacy = if cfg!(windows) {
        legacy_norm.to_ascii_lowercase()
    } else {
        legacy_norm.clone()
    };
    if cmp_expanded == cmp_legacy {
        return Some(target_prefix.to_string_lossy().into_owned());
    }
    if cmp_expanded.starts_with(&cmp_legacy) {
        let rest = &expanded_norm[legacy_norm.len()..];
        if let Some(rel) = rest.strip_prefix('/').or_else(|| rest.strip_prefix('\\')) {
            let mut rebuilt = target_prefix.to_path_buf();
            for part in rel.split(['/', '\\']).filter(|p| !p.is_empty()) {
                rebuilt.push(part);
            }
            return Some(rebuilt.to_string_lossy().into_owned());
        }
    }
    None
}

fn eligible_locale_files(legacy_locales: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(legacy_locales) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_json = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"));
        if !is_json {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() > MAX_MIGRATED_LOCALE_BYTES {
            continue;
        }
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            out.push((name.to_string(), path));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Non-destructively copy config/override files and move LanKe-exclusive data
/// directories from `legacy_dir` (`~/.katrain`) to `target_dir` (`~/.lanke`).
///
/// Strictly additive: existing files/directories under `target_dir` are never
/// overwritten, and if nothing is eligible to migrate `target_dir` is not
/// created.
pub fn migrate_legacy_data_dir(target_dir: &Path, legacy_dir: &Path) -> LegacyMigrationReport {
    let mut report = LegacyMigrationReport::default();
    if !legacy_dir.is_dir() || target_dir == legacy_dir {
        return report;
    }
    if let (Ok(t), Ok(l)) = (target_dir.canonicalize(), legacy_dir.canonicalize())
        && t == l
    {
        return report;
    }

    let eligible_files: Vec<(&'static str, Option<u32>)> = MIGRATED_CONFIG_FILES
        .iter()
        .copied()
        .filter(|(name, _)| legacy_dir.join(name).is_file() && !target_dir.join(name).exists())
        .collect();

    let legacy_locales = legacy_dir.join("locales");
    let target_locales = target_dir.join("locales");
    let locale_files = if legacy_locales.is_dir() && !target_locales.exists() {
        eligible_locale_files(&legacy_locales)
    } else {
        Vec::new()
    };

    let legacy_db = legacy_dir.join("db");
    let target_db = target_dir.join("db");
    let db_eligible = is_valid_db_dir(&legacy_db) && !target_db.exists();

    let eligible_dirs: Vec<&'static str> = MIGRATED_EXCLUSIVE_DIRS
        .iter()
        .copied()
        .filter(|name| legacy_dir.join(name).is_dir() && !target_dir.join(name).exists())
        .collect();

    if eligible_files.is_empty()
        && locale_files.is_empty()
        && !db_eligible
        && eligible_dirs.is_empty()
    {
        return report;
    }

    if let Err(e) = std::fs::create_dir_all(target_dir) {
        report.failed_items.push(format!("create_dir_all: {e}"));
        return report;
    }

    let mut copied_config = false;
    let mut copied_rating = false;
    for (name, mode) in eligible_files {
        let src = legacy_dir.join(name);
        let dst = target_dir.join(name);
        match std::fs::read(&src).and_then(|bytes| {
            write_file_atomic_mode(&dst, &bytes, mode)
                .map_err(|e| std::io::Error::other(e.to_string()))
        }) {
            Ok(()) => {
                if name == "config.json" {
                    copied_config = true;
                } else if name == "rating_profile.json" {
                    copied_rating = true;
                }
                report.copied_files.push(name);
            }
            Err(e) => report.failed_items.push(format!("{name}: {e}")),
        }
    }

    if !locale_files.is_empty() {
        if let Err(e) = std::fs::create_dir_all(&target_locales) {
            report.failed_items.push(format!("locales: {e}"));
        } else {
            for (name, src) in locale_files {
                let dst = target_locales.join(&name);
                if dst.exists() {
                    continue;
                }
                match std::fs::read(&src).and_then(|bytes| {
                    if bytes.len() as u64 > MAX_MIGRATED_LOCALE_BYTES {
                        return Err(std::io::Error::other("locale file exceeds 4 MiB limit"));
                    }
                    write_file_atomic_mode(&dst, &bytes, None)
                        .map_err(|e| std::io::Error::other(e.to_string()))
                }) {
                    Ok(()) => report.copied_locales += 1,
                    Err(e) => report.failed_items.push(format!("locales/{name}: {e}")),
                }
            }
        }
    }

    let mut db_moved = false;
    if db_eligible {
        match std::fs::rename(&legacy_db, &target_db) {
            Ok(()) => {
                db_moved = true;
                report.moved_dirs.push("db");
            }
            Err(e) => report.failed_items.push(format!("db: {e}")),
        }
    }

    let mut records_moved = false;
    let mut dojo_moved = false;
    let mut joseki_moved = false;
    for name in eligible_dirs {
        let src = legacy_dir.join(name);
        let dst = target_dir.join(name);
        match std::fs::rename(&src, &dst) {
            Ok(()) => {
                match name {
                    "records" => records_moved = true,
                    "dojo" => dojo_moved = true,
                    "joseki" => joseki_moved = true,
                    _ => {}
                }
                report.moved_dirs.push(name);
            }
            Err(e) => report.failed_items.push(format!("{name}: {e}")),
        }
    }

    // Rewrite explicit legacy paths in a freshly copied config.json so moved
    // directories point to the new ~/.lanke defaults (and a failed db move
    // keeps existing games reachable at legacy_dir/db).
    if copied_config {
        let target_cfg = target_dir.join("config.json");
        if let Ok(mut cfg) = Config::load_from(&target_cfg) {
            let mut modified = false;
            if db_moved && paths_match(&cfg.records.db_dir, &legacy_db) {
                cfg.records.db_dir.clear();
                modified = true;
            } else if db_eligible
                && !db_moved
                && !target_db.exists()
                && is_valid_db_dir(&legacy_db)
                && cfg.records.db_dir.trim().is_empty()
            {
                cfg.records.db_dir = legacy_db.to_string_lossy().into_owned();
                modified = true;
            }
            if records_moved && paths_match(&cfg.records.dir, &legacy_dir.join("records")) {
                cfg.records.dir.clear();
                modified = true;
            }
            if dojo_moved && paths_match(&cfg.dojo.dir, &legacy_dir.join("dojo")) {
                cfg.dojo.dir.clear();
                modified = true;
            }
            if joseki_moved {
                let legacy_joseki = legacy_dir.join("joseki");
                let target_joseki = target_dir.join("joseki");
                for entry in &mut cfg.joseki.active_pack_paths {
                    if let Some(updated) =
                        remap_path_prefix(entry, &legacy_joseki, &target_joseki)
                    {
                        *entry = updated;
                        modified = true;
                    }
                }
            }
            if copied_rating
                && paths_match(
                    &cfg.rating.rating_file,
                    &legacy_dir.join("rating_profile.json"),
                )
            {
                cfg.rating.rating_file.clear();
                modified = true;
            }
            if modified
                && let Err(e) = cfg.save_to(&target_cfg)
            {
                report
                    .failed_items
                    .push(format!("config.json path update: {e}"));
            }
        }
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_root(tag: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lanke-legacy-migrate-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_fake_db(dir: &Path) {
        std::fs::create_dir_all(dir.join("keyspaces")).unwrap();
        std::fs::write(dir.join("version"), b"1").unwrap();
    }

    #[test]
    fn missing_legacy_dir_does_not_create_target() {
        let root = temp_root("missing");
        let target = root.join(".lanke");
        let legacy = root.join(".katrain");
        let report = migrate_legacy_data_dir(&target, &legacy);
        assert!(report.is_empty());
        assert!(!target.exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn migrates_files_locales_dirs_and_is_idempotent() {
        let root = temp_root("full");
        let target = root.join(".lanke");
        let legacy = root.join(".katrain");
        std::fs::create_dir_all(legacy.join("locales")).unwrap();
        std::fs::create_dir_all(legacy.join("records")).unwrap();
        std::fs::create_dir_all(legacy.join("dojo")).unwrap();
        std::fs::create_dir_all(legacy.join("joseki")).unwrap();
        make_fake_db(&legacy.join("db"));

        std::fs::write(legacy.join("config.json"), b"{}").unwrap();
        std::fs::write(legacy.join("rating_profile.json"), b"{}").unwrap();
        std::fs::write(legacy.join("onboarding.json"), b"{}").unwrap();
        std::fs::write(legacy.join("theme_override.json"), b"{}").unwrap();
        std::fs::write(legacy.join("locales").join("zh-CN.json"), b"{}").unwrap();
        std::fs::write(legacy.join("locales").join("ignore.txt"), b"x").unwrap();
        std::fs::write(legacy.join("records").join("g.sgf"), b"(;SZ[19])").unwrap();

        let report = migrate_legacy_data_dir(&target, &legacy);
        assert!(report.failed_items.is_empty(), "{:?}", report.failed_items);
        assert_eq!(report.copied_files.len(), 4);
        assert_eq!(report.copied_locales, 1);
        assert_eq!(report.moved_dirs, vec!["db", "records", "dojo", "joseki"]);
        assert!(target.join("config.json").is_file());
        assert!(target.join("locales").join("zh-CN.json").is_file());
        assert!(!target.join("locales").join("ignore.txt").exists());
        assert!(is_valid_db_dir(&target.join("db")));
        assert!(target.join("records").join("g.sgf").is_file());
        assert!(!legacy.join("db").exists());
        assert!(legacy.join("config.json").is_file());

        let second = migrate_legacy_data_dir(&target, &legacy);
        assert!(second.is_empty(), "{second:?}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn never_overwrites_existing_target_assets() {
        let root = temp_root("no-overwrite");
        let target = root.join(".lanke");
        let legacy = root.join(".katrain");
        std::fs::create_dir_all(&target).unwrap();
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::create_dir_all(legacy.join("records")).unwrap();
        std::fs::create_dir_all(target.join("records")).unwrap();
        make_fake_db(&legacy.join("db"));
        make_fake_db(&target.join("db"));

        std::fs::write(legacy.join("config.json"), b"{\"old\":true}").unwrap();
        std::fs::write(target.join("config.json"), b"{\"new\":true}").unwrap();
        std::fs::write(legacy.join("records").join("old.sgf"), b"old").unwrap();
        std::fs::write(target.join("records").join("new.sgf"), b"new").unwrap();

        let report = migrate_legacy_data_dir(&target, &legacy);
        assert!(report.is_empty(), "{report:?}");
        assert_eq!(
            std::fs::read_to_string(target.join("config.json")).unwrap(),
            "{\"new\":true}"
        );
        assert!(legacy.join("db").exists());
        assert!(legacy.join("records").join("old.sgf").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn remaps_legacy_paths_including_joseki_packs_and_keeps_custom_paths() {
        let root = temp_root("remap");
        let target = root.join(".lanke");
        let legacy = root.join(".katrain");
        let custom_records = root.join("my_custom_records");
        let custom_pack = root.join("external_joseki.sgf");
        std::fs::create_dir_all(legacy.join("dojo")).unwrap();
        std::fs::create_dir_all(legacy.join("joseki")).unwrap();
        make_fake_db(&legacy.join("db"));
        std::fs::write(legacy.join("rating_profile.json"), b"{}").unwrap();

        let mut cfg = Config::default();
        cfg.records.db_dir = legacy.join("db").to_string_lossy().into_owned();
        cfg.records.dir = custom_records.to_string_lossy().into_owned();
        cfg.dojo.dir = legacy.join("dojo").to_string_lossy().into_owned();
        cfg.joseki.active_pack_paths = vec![
            legacy
                .join("joseki")
                .join("kogo-joseki.sgf")
                .to_string_lossy()
                .into_owned(),
            custom_pack.to_string_lossy().into_owned(),
        ];
        cfg.rating.rating_file = legacy
            .join("rating_profile.json")
            .to_string_lossy()
            .into_owned();
        cfg.save_to(&legacy.join("config.json")).unwrap();

        let report = migrate_legacy_data_dir(&target, &legacy);
        assert!(report.failed_items.is_empty(), "{:?}", report.failed_items);
        let migrated = Config::load_from(&target.join("config.json")).unwrap();
        assert_eq!(migrated.records.db_dir, "");
        assert_eq!(migrated.dojo.dir, "");
        assert_eq!(migrated.rating.rating_file, "");
        assert_eq!(
            migrated.records.dir,
            custom_records.to_string_lossy().as_ref()
        );
        assert_eq!(
            migrated.joseki.active_pack_paths,
            vec![
                target
                    .join("joseki")
                    .join("kogo-joseki.sgf")
                    .to_string_lossy()
                    .into_owned(),
                custom_pack.to_string_lossy().into_owned(),
            ]
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
