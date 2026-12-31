pub mod analysis;
pub mod assessment;
pub mod board;
pub mod config;
pub mod dojo;
pub mod error;
pub mod game;
pub mod i18n;
pub mod joseki;
pub mod legacy_migration;
pub mod rating;
pub mod records;
pub mod sgf;
pub mod tree;
pub mod tsumego;
pub mod types;

pub use analysis::{
    ANALYSIS_FORMAT_VERSION, AnalysisData, AnalysisResponse, CandidateMove, MoveInfo, RootInfo,
    decode_kt_analysis, encode_kt_analysis, pack_floats, unpack_floats, var_to_grid,
};
pub use assessment::{
    AdaptiveCatEngine, AssessmentConfidence, AssessmentDimension, AssessmentItemResult,
    AssessmentMode, AssessmentRecord, ChoiceCandidate, ChoiceQuestion, GameCheckupSample,
    MAX_ASSESSMENT_RECORDS, PlacementRoundResult, PlacementSession, acpl_to_kyu,
    aggregate_batch_checkup, builtin_choice_questions, extract_weaknesses, format_rank_band,
    kyu_to_glicko_rating, offline_assessment_diagnosis, parse_rank_label_to_kyu,
    score_choice_point_loss,
};
pub use board::BoardState;
pub use config::{
    AiConfig, CoachApiMode, CoachAudienceLevel, CoachBackend, CoachConfig, CoachPromptProfile,
    Config, ContributeConfig, DojoConfig, EngineBackend, EngineConfig, EngineProfile, GameConfig,
    GeneralConfig, JosekiConfig, OgsConfig, RatingConfig, RecordsConfig, TimerConfig,
    TopMoveDisplay, TrainerConfig, UiStateConfig, is_valid_env_var_name, json_truncate_arrays,
};
pub use dojo::{
    BUILTIN_CLASSIC_PACKS, BuiltinClassicPack, DojoLibrary, DojoProblem, DojoTopic, ReviewRating,
    SrsCard, build_dojo_problem_from_edit, builtin_classroom_lessons,
    builtin_extended_dojo_problems, builtin_starter_problems, extract_mistake_problem,
};
pub use error::CoreError;
pub use game::{
    BoardTransform, DraftOriginInfo, Game, GameCommentOptions, GameMetadataUpdate,
    MistakeNavigation, SgfAnnotation,
};
pub use i18n::{Lang, tr};
pub use joseki::{
    BUILTIN_JOSEKI_META_LICENSE, BUILTIN_JOSEKI_META_NAME, BUILTIN_JOSEKI_SGF, CornerCanonicalKey,
    CornerQuadrant, CornerTransform, D4Transform, DrillOutcome, JosekiBranch, JosekiCategory,
    JosekiDrillSession, JosekiIndex, JosekiMatch, JosekiOpeningEntry, JosekiPackMeta, apply_d4,
    canonicalize_corner, canonicalize_local_stones, inverse_d4,
};
pub use legacy_migration::{LegacyMigrationReport, migrate_legacy_data_dir};
pub use rating::{
    CampaignKind, CampaignOutcome, CampaignPreset, CampaignStage, CampaignState, DEFAULT_RATING,
    DEFAULT_RD, DEFAULT_TAU, DEFAULT_VOLATILITY, GLICKO2_SCALE, Glicko2Match, Glicko2Rating,
    MAX_HISTORY_ENTRIES, PROFILE_SCHEMA_VERSION, PlayerProfile, RatedGameEntry, SkillRadarPoint,
    builtin_campaigns, find_campaign, format_go_rank_en, format_go_rank_zh, rating_to_kyu_rank,
};
pub use records::{RecordEntry, RecordLibrary, RecordText, TrashedRecordEntry};
pub use sgf::formats::{
    parse_game_file, parse_game_file_with_default_ruleset, parse_gib, parse_ngf,
    parse_ngf_with_default_ruleset, parse_zgf, parse_zgf_with_default_ruleset,
};
pub use sgf::patch::{
    EncodedWrite, SgfNodeSpan, backup_record_once, count_root_trees, index_sgf_nodes,
    patch_comment_at_node, patch_root_property, read_sgf_with_encoding, split_root_trees,
    write_file_atomic, write_sgf_preserving_encoding,
};
pub use sgf::{
    SgfMark, SgfSaveOptions, decode_sgf_bytes, decode_text_bytes, decode_text_bytes_with_encoding,
    parse_sgf, parse_sgf_with_default_ruleset, serialize_sgf,
};
pub use tree::{BranchTrash, GameNode, GameTree, NodeId, mainline_sig};
pub use tsumego::{TsumegoFrameResult, tsumego_frame_nodes};
pub use types::{
    ADDITIONAL_MOVE_ORDER, AppMode, BoardSize, Color, Coord, GameType, Move, PRIORITY_ALTERNATIVES,
    PRIORITY_DEFAULT, PRIORITY_EQUALIZE, PRIORITY_EXTRA_AI_QUERY, PRIORITY_EXTRA_ANALYSIS,
    PRIORITY_GAME_ANALYSIS, PRIORITY_SWEEP, PlayerInfo, PlayerType, RegionOfInterest, Ruleset,
    SGF_INTERNAL_COMMENTS_MARKER, SGF_SEPARATOR_MARKER, evaluation_class, format_visits,
    seat_stones,
};

/// Current local wall-clock time formatted as `HH:MM:SS` (for UI event logs).
pub fn format_local_hms() -> String {
    chrono::Local::now().format("%H:%M:%S").to_string()
}
