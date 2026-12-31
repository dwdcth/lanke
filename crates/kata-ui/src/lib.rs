pub mod actions;
pub mod app;
pub mod board_geometry;
pub mod bus;
pub mod controller;
pub mod cpui_compat;
pub mod desktop_shortcut;
pub mod i18n;
pub mod onboarding;
pub mod shortcuts;
pub mod sound;
pub mod theme;
pub mod view_model;
pub mod views;

#[cfg(test)]
mod visual_tests;

pub use app::KataApp;
pub use controller::AppController;

use std::path::Path;

pub use kata_core::{LegacyMigrationReport, migrate_legacy_data_dir};

/// Load startup config from `primary` (`~/.lanke/config.json`) when present
/// and valid, otherwise fall back read-only to `legacy`
/// (`~/.katrain/config.json`), else defaults, then migrate once.
pub fn load_start_config_from(primary: &Path, legacy: &Path) -> kata_core::Config {
    let mut config = if primary.is_file() {
        kata_core::Config::load_from(primary)
            .or_else(|_| {
                if legacy.is_file() {
                    kata_core::Config::load_from(legacy)
                } else {
                    Ok(kata_core::Config::default())
                }
            })
            .unwrap_or_default()
    } else if legacy.is_file() {
        kata_core::Config::load_from(legacy).unwrap_or_default()
    } else {
        kata_core::Config::default()
    };
    config.migrate();
    config
}

/// Startup config: the user's `~/.lanke/config.json` when present, else
/// `~/.katrain/config.json` fallback, else defaults, then migrated once so
/// stale layouts never clobber saved preferences (P0-9). (Never called from
/// tests — they build `Config::default()`.)
pub fn load_start_config() -> kata_core::Config {
    load_start_config_from(
        &kata_core::Config::default_config_path(),
        &kata_core::Config::legacy_config_path(),
    )
}

#[cfg(test)]
mod migration_tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_root(tag: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lanke-ui-loader-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn load_start_config_from_prefers_primary_then_legacy_and_survives_corrupt_primary() {
        let root = temp_root("loader");
        let primary = root.join("primary.json");
        let legacy = root.join("legacy.json");

        let mut old_cfg = kata_core::Config::default();
        old_cfg.engine.max_visits = 321;
        old_cfg.contribute.config = "katrain/KataGo/contribute_config.cfg".into();
        old_cfg.save_to(&legacy).unwrap();

        let loaded_legacy = load_start_config_from(&primary, &legacy);
        assert_eq!(loaded_legacy.engine.max_visits, 321);
        assert_eq!(
            loaded_legacy.contribute.config,
            "lanke/KataGo/contribute_config.cfg"
        );

        std::fs::write(&primary, b"{corrupt").unwrap();
        let loaded_corrupt_fallback = load_start_config_from(&primary, &legacy);
        assert_eq!(loaded_corrupt_fallback.engine.max_visits, 321);

        let mut new_cfg = kata_core::Config::default();
        new_cfg.engine.max_visits = 777;
        new_cfg.save_to(&primary).unwrap();
        let loaded_primary = load_start_config_from(&primary, &legacy);
        assert_eq!(loaded_primary.engine.max_visits, 777);
        let _ = std::fs::remove_dir_all(root);
    }
}
