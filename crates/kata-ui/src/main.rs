#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use kata_ui::KataApp;
use std::path::PathBuf;

fn main() -> Result<(), cpui::Error> {
    // Optional CLI argument: an .sgf file to open at startup.
    let start_sgf = std::env::args()
        .nth(1)
        .filter(|arg| {
            std::path::Path::new(arg)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("sgf"))
        })
        .map(PathBuf::from);
    let config = kata_ui::load_start_config();
    let mut app = KataApp::new(config, start_sgf);
    // Persist preferences changes + on close to the real config file (tests
    // keep the controller's config path unset for temp-dir isolation).
    app.controller
        .set_config_path(kata_core::Config::default_config_path());
    cpui::run(app.main_window_options(), app)
}
