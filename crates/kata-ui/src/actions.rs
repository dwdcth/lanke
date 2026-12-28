use kata_core::{
    BoardSize, Color, Coord, EngineConfig, NodeId, PlayerType, RegionOfInterest, Ruleset,
};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtraAnalysisKind {
    Extra,
    Equalize,
    Sweep,
    Alternative,
    Stop,
    ResetCurrent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayKind {
    Children,
    Eval,
    Hints,
    Policy,
    Ownership,
    MoveNumbers,
    Coordinates,
}

#[derive(Debug, Clone)]
pub struct NewGameParams {
    pub board_size: BoardSize,
    pub komi: f64,
    pub handicap: u8,
    pub ruleset: Ruleset,
    pub black_type: PlayerType,
    pub black_subtype: String,
    pub white_type: PlayerType,
    pub white_subtype: String,
}

/// All user intents — decoupled from CPUI widgets so `AppController` is 100% unit-testable.
#[derive(Debug, Clone)]
pub enum UserAction {
    PlayIntersection(Coord),
    Pass,
    Resign,
    Undo(usize),
    Redo(usize),
    UndoToBranch,
    UndoToMainBranch,
    JumpToNode(NodeId),
    PrevMistake,
    NextMistake,
    MakeMainline(NodeId),
    DeleteBranch(NodeId),
    /// Move between sibling branches at the same depth (`-1` up / `+1` down).
    SwitchBranch(i32),
    /// Collapse / expand the branch leading to `NodeId` into a shortcut.
    ToggleCollapseBranch(NodeId),
    /// Let the AI play both sides until the game ends (`L`).
    SelfplayToEnd,
    /// Cancel every outstanding analysis (whole-game queues too).
    StopAnalysis,
    RequestAiMove,
    ToggleMode,
    TogglePonder,
    AnalyzeExtra(ExtraAnalysisKind),
    ReAnalyzeGame {
        visits: u32,
        mistakes_only: bool,
        move_range: Option<(usize, usize)>,
    },
    SelectRoi(Option<RegionOfInterest>),
    ToggleInsertMode,
    RotateBoard,
    ToggleOverlay(OverlayKind),
    SetNote(String),
    NewGame(NewGameParams),
    LoadSgfFile(PathBuf),
    LoadSgfContent(String),
    SaveSgf(PathBuf),
    ApplyTsumegoFrame {
        ko: bool,
        margin: i32,
    },
    UpdateEngineConfig(EngineConfig),
    RestartEngine,
    UpdatePlayer {
        color: Color,
        player_type: PlayerType,
        subtype: String,
    },
    ToggleDarkMode,
    ToggleStoneSound,
}
