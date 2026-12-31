#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use kata_ui::KataApp;
use std::path::{Path, PathBuf};

/// A game-replay file loadable from the command line (upstream
/// `__main__.py:208-212` accepts sgf / ngf / gib).
fn is_replay_file(path: &str) -> bool {
    Path::new(path).extension().is_some_and(|e| {
        e.eq_ignore_ascii_case("sgf")
            || e.eq_ignore_ascii_case("ngf")
            || e.eq_ignore_ascii_case("gib")
    })
}

/// Parsed command line (M4-10, upstream `base_katrain.py:94-96`):
/// `--config <path>` (or `--config=<path>`) selects the config file, a bare
/// `argv` entry ending in `config.json` does the same, and any existing
/// replay file becomes the startup game.
struct Cli {
    config_path: Option<PathBuf>,
    start_sgf: Option<PathBuf>,
}

fn parse_cli(args: impl Iterator<Item = String>) -> Cli {
    let mut cli = Cli {
        config_path: None,
        start_sgf: None,
    };
    let args: Vec<String> = args.collect();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--config" {
            if let Some(path) = args.get(index + 1) {
                cli.config_path = Some(PathBuf::from(path));
                index += 2;
                continue;
            }
        } else if let Some(path) = arg.strip_prefix("--config=") {
            if !path.is_empty() {
                cli.config_path = Some(PathBuf::from(path));
                index += 1;
                continue;
            }
        } else if arg.ends_with("config.json") {
            cli.config_path = Some(PathBuf::from(arg));
        } else if cli.start_sgf.is_none() && is_replay_file(arg) && Path::new(arg).is_file() {
            cli.start_sgf = Some(PathBuf::from(arg));
        }
        index += 1;
    }
    cli
}

fn main() -> Result<(), cpui::Error> {
    kata_engine::suppress_windows_error_dialogs();
    let cli = parse_cli(std::env::args().skip(1));
    // A bad --config falls back to the user config instead of refusing to
    // start (upstream logs and continues). The load error is surfaced in the
    // status bar, and the broken file must NOT stay the save target: exiting
    // would otherwise silently overwrite the user's recoverable config with
    // defaults.
    let migration = if cli.config_path.is_none() {
        Some(kata_ui::migrate_legacy_data_dir(
            &kata_core::Config::default_data_dir(),
            &kata_core::Config::legacy_data_dir(),
        ))
    } else {
        None
    };
    let mut config_error: Option<String> = None;
    let config = match &cli.config_path {
        Some(path) => kata_core::Config::load_from(path)
            .map(|mut config| {
                config.migrate();
                config
            })
            .unwrap_or_else(|e| {
                config_error = Some(e.to_string());
                kata_ui::load_start_config()
            }),
        None => kata_ui::load_start_config(),
    };
    if config.general.debug_level > 0 {
        kata_engine::debug_log::set_engine_log_enabled(true);
    }
    // Filter empty parent (bare `--config config.json`) so overrides fall back to default dir.
    let config_dir = cli
        .config_path
        .as_deref()
        .and_then(Path::parent)
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .or_else(|| {
            kata_core::Config::default_config_path()
                .parent()
                .map(Path::to_path_buf)
        });
    if let Some(dir) = config_dir {
        kata_core::i18n::load_user_locale_overrides(&dir.join("locales"));
    }
    let mut app = KataApp::new(config, cli.start_sgf);
    let config_was_bad = config_error.is_some();
    if let Some(error) = config_error {
        app.controller.status_message = format!(
            "--config \"{}\" {error}{}",
            cli.config_path
                .as_ref()
                .map_or_else(|| "-".into(), |p| p.display().to_string()),
            kata_ui::i18n::tr_ui(
                app.controller.config.general.parsed_lang(),
                "config_fallback"
            ),
        );
    } else if let Some(report) = &migration
        && !report.is_empty()
    {
        if report.failed_items.is_empty() {
            app.controller.set_status_bi(
                "已自动将旧版 ~/.katrain 数据迁移至 ~/.lanke",
                "Migrated legacy ~/.katrain data to ~/.lanke",
            );
        } else {
            let failed = report.failed_items.join("; ");
            app.controller.set_status_bi(
                format!("部分旧版 ~/.katrain 数据迁移失败：{failed}"),
                format!("Some legacy ~/.katrain data failed to migrate: {failed}"),
            );
        }
    }
    // Persist preferences changes + on close to the real config file (tests
    // keep the controller's config path unset for temp-dir isolation). A
    // command-line --config stays the save target, like upstream — unless it
    // failed to load, in which case saves go to the default config path.
    let save_path = if config_was_bad {
        None
    } else {
        cli.config_path.clone()
    };
    app.controller
        .set_config_path(save_path.unwrap_or_else(kata_core::Config::default_config_path));
    app.controller.maybe_start_first_run_onboarding();
    app.prepare_startup_desktop_shortcut();
    kata_ui::desktop_shortcut::ensure_linux_app_icon_entry();
    cpui::run(app.main_window_options(), app)
}
