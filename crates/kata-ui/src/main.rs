use kata_ui::KataApp;

fn main() -> Result<(), cpui::Error> {
    let app = KataApp::new_default();
    cpui::run(app.main_window_options(), app)
}
