pub mod annotate;
pub mod coach;
pub mod dojo_judge;
pub mod error;
pub mod hint;
pub mod rank;
pub mod registry;
pub mod report;
pub mod sampling;
pub mod setup;
pub mod strategies;
pub mod strategy;

pub use annotate::{
    AnnotatedMove, AnnotationThresholds, MoveAnnotation, SkillRadar, annotate_game,
    compute_skill_radar, find_turning_points,
};
pub use coach::facts::{
    CoachMoveFacts, CornerCount, CornerFacts, PositionKind, TouchFacts, compute_move_facts,
    corner_facts, position_kind, touch_facts,
};
pub use coach::model::{
    BatchAskAction, BatchAskContext, CoachEntry, CoachRecordFile, PickSnapshot, RestartReason,
    batch_ask_plan,
};
pub use coach::prompt::{
    COACH_PROMPT_VERSION, ExplainPromptContext, PickPromptContext, build_explain_prompt,
    build_pick_prompt, coach_system_prompt, pick_prefill,
};
pub use coach::sanitize::{
    clean_coach_text, clean_coach_text_live, coord_ok, dedupe_repeat_sentences, is_usable,
    strip_percent_claims, trim_coach_tail,
};
pub use coach::service::{CoachPipeline, PipelineState};
pub use coach::verdict::{VerdictGrade, best_point_note, hand_verdict, verdict_lead};
pub use dojo_judge::{DojoVerdict, judge_from_analysis, judge_from_solution_tree};
pub use error::AiError;
pub use hint::{
    FocusBox, HintCandidate, HintTier, ProgressiveHint, compute_progressive_hint,
};
pub use rank::{
    AI_INFLUENCE_ELO_GRID, AI_LOCAL_ELO_GRID, AI_PICK_ELO_GRID, AI_SCORELOSS_ELO,
    AI_TENUKI_ELO_GRID, AI_TERRITORY_ELO_GRID, AI_WEIGHTED_ELO, CALIBRATED_RANK_ELO, EloGrid,
    elo_to_rank, format_rank_label, interp1d, interp2d,
};
pub use registry::{AI_STRATEGIES_RECOMMENDED_ORDER, AiRegistry};
pub use report::{
    GameReport, PlayerReportStats, depth_filter_from_fractions, generate_game_report,
};
pub use setup::{SelfplaySetupPick, selfplay_setup_pick_move};
pub use strategy::{
    AiMoveDecision, AiMovePlan, AiStrategy, ParamKind, ParamSpec, StrategyCategory,
    StrategyContext, StrategyMetadata,
};
