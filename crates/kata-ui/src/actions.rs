use kata_core::{
    BoardSize, BoardTransform, CoachConfig, Color, Coord, DojoTopic, EngineConfig, EngineProfile,
    GameMetadataUpdate, Move, NodeId, OgsConfig, PlayerType, RegionOfInterest, Ruleset,
    SgfAnnotation,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EditTool {
    #[default]
    AutoMove,
    BlackStone,
    WhiteStone,
    Triangle,
    Circle,
    Square,
    Cross,
    Label,
    Eraser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MoveNumberMode {
    #[default]
    All,
    Last(u32),
    FromBranch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoardDisplayMode {
    #[default]
    Normal,
    OneColorBlack,
    OneColorWhite,
    Blindfold(u32),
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
    /// Player names for the root `PB`/`PW` properties (upstream NewGamePopup
    /// player-name inputs). `None` keeps the `Game::new` defaults. Field names
    /// are frozen: the new-game modal passes them straight through.
    pub black_name: Option<String>,
    pub white_name: Option<String>,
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
    TogglePvLock,
    PlayLockedPv,
    CycleCandidateMaxCount,
    CycleCandidateLossFilter,
    CycleTopMoveDisplayPreset,
    ToggleRoiZoom,
    RequestCrossCheck(String),
    ClearCrossCheck,
    ToggleInsertMode,
    RotateBoard,
    FlipBoard180,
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
    /// M8-38/M9-48/M10-04: pause the play clocks (and the minimal-use gate).
    ToggleTimerPause,
    /// M2-13: drop the whole subtree below `NodeId` (upstream prune_branch).
    PruneBranch(NodeId),
    /// M8-30: play a PV sequence onto the board from the current node
    /// (middle-click "play PV", badukpan.py:124-132).
    PlayPvSequence(Vec<Move>),
    /// M3-09/M9-26/M10-26/M4-03: load an SGF/NGF/GIB file with explicit fast
    /// analysis / rewind options (upstream `load_sgf_file(file, fast, rewind)`).
    LoadSgfFileWithOptions {
        path: PathBuf,
        fast_analysis: bool,
        rewind: bool,
    },
    /// M9-12: edit the rules of the running game (upstream editgame popup).
    EditGameRules {
        komi: f64,
        handicap: u8,
        ruleset: Ruleset,
        black_name: String,
        white_name: String,
        clear_cache: bool,
    },
    /// M2-19/M7-14: generate a position by AI self-play up to `until_move`
    /// aiming at `target_b_advantage` (upstream "selfplay-setup").
    SetupPosition {
        until_move: usize,
        target_b_advantage: f64,
    },
    /// M5-52: start contributing to KataGo distributed self-play training.
    StartContribute,
    StopContribute,
    ToggleContributePause,
    // --- Phase A (RapaceGo + Zen fusion) ---
    /// Explicitly unload KataGo to release GPU VRAM (lazy reload on demand).
    UnloadEngine,
    /// Emergency refresh: tear down stuck engine/queues, rebuild, re-analyze.
    RefreshEngine,
    /// Request a 2000-visit terminal scoring analysis on the current node.
    RequestTerminalScore,
    /// Toggle isolated Draft (试下推演) snapshot mode without polluting the tree.
    ToggleDraftMode,
    /// Restore the most recently deleted branch (if `tree_gen` still matches).
    UndoDeleteBranch,
    /// Jump to previous / next blunder turning point (`!!..??` annotation scan).
    PrevBlunder,
    NextBlunder,
    /// Local RecordLibrary actions.
    RefreshRecords,
    OpenRecord(String),
    SaveCurrentToRecords(Option<String>),
    ImportRecords(Vec<PathBuf>),
    RenameRecord {
        old_name: String,
        new_name: String,
    },
    DeleteRecord(String),
    SetRecordNote {
        name: String,
        note: String,
    },
    SetRecordPlayers {
        name: String,
        black: String,
        white: String,
    },
    /// Save node-level `C[]` comment (in memory and in-place SGF patch if backed by a record).
    SaveCommentAtCurrent(String),
    /// Coach (讲棋) actions — always compute offline geometry facts & verdict immediately;
    /// optionally stream LLM prose if `config.coach.backend` is enabled.
    ExplainCurrentMove,
    ExplainTopPicks,
    ExplainDojoProblem,
    ExplainJosekiContext,
    ExplainGameSummary,
    ExplainDraftComparison,
    ExplainContextSmart,
    CancelCoach,
    UpdateCoachConfig(CoachConfig),
    UpdateShortcuts(std::collections::BTreeMap<String, String>),
    // --- Phase B (Joseki + Dojo + 3-tier Progressive Hints) ---
    RequestProgressiveHint,
    ClearProgressiveHint,
    RefreshJoseki,
    PlayJosekiBranch(Coord),
    ExploreJosekiOpening {
        family: String,
        label: String,
        moves: Vec<(Coord, Color)>,
    },
    StopJosekiExplore,
    StartJosekiDrill(Option<String>),
    ShowJosekiDrillHint,
    StopJosekiDrill,
    LoadJosekiSgf(PathBuf),
    RefreshDojo,
    OpenDojoProblem(String),
    ExtractCurrentMistakeToDojo,
    PlayDojoMove(Coord),
    ResetDojoProblem,
    RateDojoProblem(kata_core::ReviewRating),
    // --- Phase C (Glicko-2 rating, campaigns, battle card, OGS guard) ---
    RefreshRatingProfile,
    RecordRatedGame {
        player_color: Color,
        score: f64,
        opponent_name: String,
        opponent_rating: f64,
    },
    StartCampaignStage {
        campaign_id: String,
    },
    StartSelfplayPreset(String),
    FetchOgsSpectatorGame(u64),
    EnterOgsActiveGame {
        game_id: u64,
        player_color: Color,
        opponent_name: String,
    },
    LeaveOgsActiveGame,
    UpdateOgsConfig(OgsConfig),
    // --- Phase D (full-loop closures) ---
    RequestBatchCoach,
    ConfirmBatchReviewChoice {
        run_review_first: bool,
    },
    StartBatchCoach {
        resume: bool,
    },
    StopBatchCoach,
    MigrateRecordsDir(PathBuf),
    RenamePlayer {
        color: Color,
        name: String,
    },
    SetDojoBoardMode(bool),
    ImportDojoSgf {
        paths: Vec<PathBuf>,
        topic: kata_core::DojoTopic,
    },
    SetDojoDir(PathBuf),
    LoadBuiltinClassicPack(String),
    StartDueDojoReview,
    MasterAndNextDojoProblem,
    ExtractAllMistakesToDojo,
    StartGuidedTeachingGame {
        board_size: u8,
        kyu_rank: f64,
    },
    RestoreTrashedRecord(String),
    PurgeTrashedRecord(String),
    EmptyRecordsTrash,
    AnalyzeJosekiBranches,
    DownloadJosekiPack(String),
    StartOgsOAuthLogin,
    CancelOgsOAuthLogin,
    FetchOgsActiveGames,
    // --- Phase E (Qidao Batch 1+2 & Clean-Room FoxWQ) ---
    ToggleEditMode,
    SetEditMode(bool),
    SetEditTool(EditTool),
    SetEditLabel(String),
    EditApplyAt {
        coord: Coord,
        right_click: bool,
    },
    EditBeginStroke,
    EditToggleManualStoneColor,
    EditPaintStone {
        coord: Coord,
        color: Option<Color>,
    },
    EditUndo,
    EditRedo,
    EditSetNodeName(String),
    EditToggleAnnotation(SgfAnnotation),
    EditToggleMoveNumberReset,
    SetMoveNumberMode {
        show: bool,
        mode: MoveNumberMode,
    },
    CycleMoveNumbers,
    EditTransformBoard(BoardTransform),
    EditTruncateToSetup,
    JumpNote(i32),
    SaveEditedToDojo {
        title: String,
        topic: DojoTopic,
        rank_label: String,
        open_after: bool,
    },
    EditClearBoard,
    EditClearAllMarks,
    EditSetNextPlayer(Color),
    UpdateGameMetadata(GameMetadataUpdate),
    SaveEngineProfile {
        name: String,
        profile: Option<EngineProfile>,
    },
    SwitchEngineProfile(String),
    DeleteEngineProfile(String),
    ClearEngineLogs,
    ToggleRawEngineLogs,
    ToggleWinratePerspective,
    ToggleMiniEvalBoard,
    FoxStartSearch {
        query: String,
        opponent: String,
        full_history: bool,
    },
    FoxCancelSearch,
    FoxToggleSelect(String),
    FoxSelectAllFiltered(bool),
    FoxDownloadSelected,
    FoxDownloadSingle {
        chessid: String,
        open_after: bool,
    },
    FoxCancelDownload,
    /// Persist per-strategy AI strength parameters & default strategy (used by New Game inline AI strength controls).
    UpdateAiStrategySettings {
        strategy: String,
        settings: serde_json::Value,
    },
    /// JSON-driven interactive onboarding tour controls.
    StartOnboardingTour,
    TriggerContextualOnboarding(&'static str),
    ResetAllOnboarding,
    OnboardingNext,
    OnboardingPrev,
    OnboardingSkip,
    OnboardingFinish,
    // --- Phase 1 `kata-db` (fjall 3.x) game database ---
    RefreshDb,
    RefreshDbTrash,
    OpenDbGame {
        game_id: u64,
        edition_id: u16,
    },
    SwitchDbEdition(u16),
    SaveCurrentToDb {
        collection_name: Option<String>,
        label: Option<String>,
    },
    ImportPathsToDb(Vec<PathBuf>),
    MigrateLegacyRecordsToDb,
    MergeBundledSeedDb,
    SelectExternalDbSource(PathBuf),
    CancelExternalDbSource,
    OpenDbDirInPlace(PathBuf),
    ImportExternalDbToDefault(PathBuf),
    ResetDbToDefaultDir,
    TrashDbGame(u64),
    RestoreDbGame(u64),
    PurgeDbGame(u64),
    EmptyDbTrash,
    ExportDbGameSgf {
        game_id: u64,
        edition_id: u16,
        path: PathBuf,
    },
    UpdateDbGameMeta {
        game_id: u64,
        game_name: String,
        pb: String,
        pw: String,
        event: String,
    },
    // --- Phase 2 players, aliases & 6-axis style radar ---
    RefreshDbPlayers,
    SelectDbPlayer(Option<u32>),
    CompareDbPlayer(Option<u32>),
    FilterDbByPlayer(Option<u32>),
    BindDbPlayerAlias {
        alias: String,
        player_id: u32,
    },
    RemoveDbPlayerAlias {
        player_id: u32,
        alias: String,
    },
    CreateDbCollection(String),
    RenameDbCollection {
        id: u32,
        name: String,
    },
    DeleteDbCollection(u32),
    AddGameToDbCollection {
        game_id: u64,
        edition_id: u16,
        collection_id: u32,
    },
    RemoveGameFromDbCollection {
        game_id: u64,
        collection_id: u32,
    },
    ExportDbCollectionZip {
        collection_id: u32,
        path: PathBuf,
    },
    CompactDb,
    // --- Persistent cross-filter multi-select & batch SGF/ZIP export ---
    ToggleDbGameSelection(u64),
    SelectDbGameIds {
        ids: Vec<u64>,
        selected: bool,
    },
    SelectAllFilteredDbGames {
        only_trashed: bool,
    },
    SelectPlayerFilteredDbGames(u32),
    ClearDbGameSelection,
    BatchExportDbGames {
        game_ids: Vec<u64>,
        path: PathBuf,
        as_zip: bool,
    },
    ToggleDbCollectionSelection(u32),
    ClearDbCollectionSelection,
    BatchExportDbCollections {
        collection_ids: Vec<u32>,
        path: PathBuf,
        as_zip: bool,
    },
    SelectLegacyRecordNames {
        names: Vec<String>,
        selected: bool,
    },
    ClearLegacyRecordSelection,
    BatchExportLegacyRecords {
        names: Vec<String>,
        path: PathBuf,
        as_zip: bool,
    },
    BatchExportFoxDownloaded {
        chessids: Vec<String>,
        path: PathBuf,
        as_zip: bool,
    },
    SelectDojoProblemIds {
        ids: Vec<String>,
        selected: bool,
    },
    ClearDojoProblemSelection,
    BatchExportLocalDojo {
        ids: Vec<String>,
        path: PathBuf,
        as_zip: bool,
    },
    SelectDbDojoIds {
        ids: Vec<u64>,
        selected: bool,
    },
    SelectAllFilteredDbDojo,
    ClearDbDojoSelection,
    BatchExportDbDojo {
        ids: Vec<u64>,
        path: PathBuf,
        as_zip: bool,
    },
    SelectJosekiCatalogKeys {
        keys: Vec<String>,
        selected: bool,
    },
    ClearJosekiCatalogSelection,
    BatchExportJosekiCatalog {
        keys: Vec<String>,
        path: PathBuf,
        as_zip: bool,
    },
    // --- Phase 3 on-demand LLM SGF translation ---
    TranslateCurrentGame,
    CancelGameTranslation,
    SetTranslationViewMode(kata_db::TranslationViewMode),
    ExportTranslatedSgf(PathBuf),
    // --- Phase 5 DB Dojo browser & expanded player analytics ---
    SetDojoUseDb(bool),
    SetDojoDbFilter {
        pack_id: Option<u32>,
        topic: Option<kata_core::DojoTopic>,
        page: usize,
    },
    OpenDbDojoProblem(u64),
    ImportPathsToDbDojo(Vec<PathBuf>),
    StartDueDbDojoReview,
    SetDbFilterOpening(Option<u16>),
    SetDbPlayerStyleFilters {
        filter_white: Option<bool>,
        era: u8,
        std19_only: bool,
    },
    CalibrateDbStyleBaseline,
    // --- Phase 6 background single-engine KataGo L2 backfill queue ---
    StartDbL2Backfill {
        player_id: Option<u32>,
        limit: usize,
        visits: u32,
    },
    StopDbL2Backfill,
    // --- Go Strength Assessment (Modes A / B / C) ---
    StartAdaptiveAssessment {
        start_kyu: f64,
        question_count: usize,
    },
    SubmitAssessmentMove(Coord),
    NextAssessmentItem,
    SkipAssessmentItem,
    ExitAssessmentExam,
    AddAssessmentWrongToDojo,
    SyncAssessmentToGlicko,
    ToggleAssessmentCheckupGame(u64),
    StartBatchGameCheckup {
        game_ids: Vec<u64>,
        player_name_hint: String,
        visits: u32,
    },
    StopAssessmentScan,
    StartPlacementMatch {
        start_kyu: f64,
        board_size: u8,
        total_games: u8,
    },
    FinishPlacementRound(Option<f64>),
    CancelPlacementMatch,
    RequestAssessmentCoachDiagnosis,
    SelectAssessmentReport(String),
    // --- Stage 2 core replay upgrades ---
    ToggleAutoReplay,
    StopAutoReplay,
    SetAutoReplayInterval(f64),
    ToggleAutoReplayPauseOnComment,
    ToggleAutoReplayPauseOnBranch,
    JumpToMoveNumber(usize),
    JumpToStoneMove(Coord),
    StartGuessMode(crate::controller::GuessSide),
    StopGuessMode,
    SetGuessSide(crate::controller::GuessSide),
    SubmitGuessMove(Coord),
    GuessHintRegion,
    GuessRevealNext,
    ToggleBookmark,
    JumpBookmark(i32),
    // --- Stage 3 pro replay suite ---
    SetBoardDisplayMode(BoardDisplayMode),
    SwitchCollectionGame(i32),
    SelectCollectionGame(usize),
    ExportKifuFigures {
        dir: PathBuf,
        moves_per_figure: usize,
    },
}
