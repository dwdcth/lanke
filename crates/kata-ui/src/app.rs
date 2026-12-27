use cpui::{App, AppControl, Frame, Options, Rect, Style, Ui};
use kata_core::Config;
use std::sync::mpsc;

use crate::bus::{AppMsg, UiBus};
use crate::controller::AppController;
use crate::theme::build_theme;

pub struct KataApp {
    pub controller: AppController,
    tx: mpsc::Sender<AppMsg>,
    rx: mpsc::Receiver<AppMsg>,
    bus: Option<UiBus>,
}

impl KataApp {
    pub fn new_default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            controller: AppController::new(Config::default()),
            tx,
            rx,
            bus: None,
        }
    }

    pub fn main_window_options(&self) -> Options {
        Options::new("KaTrain RS").size(1360, 860)
    }
}

impl App for KataApp {
    fn update(&mut self, app: &mut AppControl<'_>) {
        if self.bus.is_none() {
            self.bus = Some(UiBus::new(self.tx.clone(), app.waker()));
        }
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                AppMsg::Engine(ev) => self.controller.handle_engine_event(ev),
                AppMsg::Toast { message, .. } => self.controller.status_message = message,
            }
        }
        if app.windows().is_empty() {
            app.quit();
        }
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.set_theme(build_theme(
            self.controller.config.ui_state.dark_mode,
            self.controller.config.ui_state.accent_seed,
        ));
        ui.container(Style::column().w_fill().h_fill().p(16)).children(|ui| {
            ui.text("KaTrain RS").text_size(20).font_bold();
        });
    }

    fn paint(&mut self, _tag: u32, _frame: &mut Frame<'_>, _rect: Rect) {}
}
