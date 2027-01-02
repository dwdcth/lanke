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
    BoardRegion, CoachMoveFacts, CornerCount, CornerFacts, GamePhase, PositionKind, TouchFacts,
    board_region, compute_move_facts, corner_facts, game_phase, position_kind, touch_facts,
};
pub use coach::model::{
    BatchAskAction, BatchAskContext, CoachEntry, CoachRecordFile, PickSnapshot, RestartReason,
    batch_ask_plan,
};
pub use coach::prompt::{
    COACH_PROMPT_VERSION, CoachCandidateLine, DojoCoachContext, DraftCoachContext,
    ExplainPromptContext, GameSummaryCoachContext, JosekiBranchBrief, JosekiCoachContext,
    PickPromptContext, RecentMoveItem, build_dojo_prompt_for, build_draft_prompt_for,
    build_explain_prompt, build_explain_prompt_for, build_game_summary_prompt_for,
    build_joseki_prompt_for, build_pick_prompt, build_pick_prompt_for, coach_system_prompt,
    coach_system_prompt_for, collect_grounded_coords_dojo, collect_grounded_coords_draft,
    collect_grounded_coords_explain, collect_grounded_coords_joseki, collect_grounded_coords_pick,
    pick_prefill, resolve_prompt_profile,
};
pub use coach::sanitize::{
    clean_coach_text, clean_coach_text_live, clean_general_coach_text, coord_ok,
    dedupe_repeat_sentences, find_ungrounded_coords, is_usable, strip_percent_claims,
    trim_coach_tail,
};
pub use coach::service::{CoachPipeline, PipelineState};
pub use coach::verdict::{VerdictGrade, best_point_note, hand_verdict, verdict_lead};
pub use dojo_judge::{
    DojoVerdict, judge_from_analysis, judge_from_analysis_step, judge_from_solution_tree,
};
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
