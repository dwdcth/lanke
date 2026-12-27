use kata_engine::EngineEvent;
use std::sync::mpsc;

#[derive(Debug)]
pub enum AppMsg {
    Engine(EngineEvent),
    Toast { message: String, is_error: bool },
}

#[derive(Clone)]
pub struct UiBus {
    tx: mpsc::Sender<AppMsg>,
    waker: cpui::Waker,
}

impl UiBus {
    pub fn new(tx: mpsc::Sender<AppMsg>, waker: cpui::Waker) -> Self {
        Self { tx, waker }
    }

    pub fn send(&self, msg: AppMsg) {
        if self.tx.send(msg).is_ok() {
            self.waker.wake();
        }
    }
}
