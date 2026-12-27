use kata_ai::AiRegistry;
use kata_core::{AppMode, Config, Game};
use kata_engine::{AnalysisEngine, EngineEvent};
use std::sync::Arc;

use crate::actions::UserAction;

/// UI-framework-agnostic application controller (owns game, config, engine, AI, overlays).
pub struct AppController {
    pub config: Config,
    pub game: Game,
    pub mode: AppMode,
    pub engine: Option<Arc<dyn AnalysisEngine>>,
    pub ai_registry: AiRegistry,
    pub pondering: bool,
    pub rotation: u8,
    pub status_message: String,
}

impl AppController {
    pub fn new(config: Config) -> Self {
        let game = Game::new(
            config.game.board_size(),
            config.game.komi,
            config.game.ruleset(),
            config.game.handicap,
        );
        Self {
            config,
            game,
            mode: AppMode::Analyze,
            engine: None,
            ai_registry: AiRegistry::with_builtin_strategies(),
            pondering: false,
            rotation: 0,
            status_message: String::new(),
        }
    }

    pub fn dispatch(&mut self, _action: UserAction) {}

    pub fn handle_engine_event(&mut self, _event: EngineEvent) {}
}
