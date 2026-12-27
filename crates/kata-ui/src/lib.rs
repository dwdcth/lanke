pub mod actions;
pub mod app;
pub mod board_geometry;
pub mod bus;
pub mod controller;
pub mod cpui_compat;
pub mod shortcuts;
pub mod sound;
pub mod theme;
pub mod view_model;
pub mod views;

#[cfg(test)]
mod visual_tests;

pub use app::KataApp;
pub use controller::AppController;

/// Startup config: the user's `~/.katrain/config.json` when present, else
/// defaults. (Never called from tests — they build `Config::default()`.)
pub fn load_start_config() -> kata_core::Config {
    kata_core::Config::load_from(&kata_core::Config::default_config_path()).unwrap_or_default()
}
