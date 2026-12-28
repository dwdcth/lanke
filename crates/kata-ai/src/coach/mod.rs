//! 讲棋内核（coach）——RapaceGo v10 方法论的纯计算 Rust 化。
//!
//! 分工铁律（防幻觉，源自 `.ref/RapaceGo/renderer/app.js:7805-7830`）：
//! **点位、好坏、数值全部由程序算好，LLM 只负责解释「为什么」。**
//!
//! * [`facts`] —— 程序计算的「核对过的事实」（落点术语、接触关系、四角子数）；
//! * [`verdict`] —— 分级与轮换开场白（结论由程序写死，不让模型自评好坏）；
//! * [`prompt`] —— v10 防幻觉提示词（不把禁词当例句写给模型）；
//! * [`sanitize`] —— 输出清洗与坐标校验（百分数断言、重复句、残尾、坐标核对）；
//! * [`model`] —— sidecar 数据模型与全盘讲解续跑计划（纯函数，零 IO）；
//! * [`service`] —— 单飞互斥流水线状态机（不建线程、不开网络，传输由 kata-ai 之外注入）。
//!
//! 本模块零 IO、零后台线程：不 fs、不 net、不 spawn。

pub mod facts;
pub mod model;
pub mod prompt;
pub mod sanitize;
pub mod service;
pub mod verdict;

pub use facts::{
    CoachMoveFacts, CornerCount, CornerFacts, PositionKind, TouchFacts, compute_move_facts,
    corner_facts, position_kind, touch_facts,
};
pub use model::{
    BatchAskAction, BatchAskContext, CoachEntry, CoachRecordFile, PickSnapshot, RestartReason,
    batch_ask_plan,
};
pub use prompt::{
    COACH_PROMPT_VERSION, ExplainPromptContext, PickPromptContext, build_explain_prompt,
    build_pick_prompt, coach_system_prompt, pick_prefill,
};
pub use sanitize::{
    clean_coach_text, clean_coach_text_live, coord_ok, dedupe_repeat_sentences, is_usable,
    strip_percent_claims, trim_coach_tail,
};
pub use service::{CoachPipeline, PipelineState};
pub use verdict::{VerdictGrade, best_point_note, hand_verdict, verdict_lead};
