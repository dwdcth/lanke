//! sidecar 数据模型与全盘讲解续跑计划（纯函数、字符串级，零 IO）。
//!
//! 讲解按手号存进棋谱旁的 `<棋谱名>.coach.json`（落盘由上层负责，本模块只管
//! 数据形状与「从哪一手继续讲」的判定）。两个关键指纹（RapaceGo 用血泪换来的）：
//! * `cv`（提示词版本）——改了 prompt 不升版本号，整盘会被缓存判成「已讲过」，
//!   一手不重讲；
//! * `sg`（主线手顺指纹）——换了主线还沿用旧讲解，内容与棋谱对不上。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::coach::prompt::COACH_PROMPT_VERSION;
use crate::coach::verdict::VerdictGrade;

/// 一手棋的讲解条目（text 为定稿清洗后的正文）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoachEntry {
    pub text: String,
    pub grade: VerdictGrade,
}

/// `<棋谱名>.coach.json` 的形状：版本号 + 主线指纹 + 按手号索引的讲解。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoachRecordFile {
    pub cv: u32,
    pub sg: String,
    pub entries: BTreeMap<usize, CoachEntry>,
}

impl CoachRecordFile {
    pub fn new(mainline_sig: &str) -> Self {
        Self {
            cv: COACH_PROMPT_VERSION,
            sg: mainline_sig.to_string(),
            entries: BTreeMap::new(),
        }
    }

    /// 序列化为 JSON 字符串（字符串级操作，不落盘）。
    pub fn to_json_string(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn parse_json(s: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(s)
    }
}

/// 「选点讲解」的一张快照：第几手时的候选点列表（GTP 坐标）。
/// 讲解是点击那一刻的快照，之后盘面会继续变化，两者可能不同。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PickSnapshot {
    pub move_index: usize,
    pub cands: Vec<String>,
}

/// `batch_ask_plan` 的输入（只读事实，不碰引擎、不弹窗——好单测）。
#[derive(Debug, Clone)]
pub struct BatchAskContext {
    /// 是否已有整盘复盘（AI 胜率记录）。
    pub review_present: bool,
    pub coach_file: Option<CoachRecordFile>,
    pub mainline_sig: String,
    pub total_moves: usize,
}

/// 全盘讲解开跑前的行动判定（纯函数输出，弹窗/执行由上层决定）。
#[derive(Debug, Clone, PartialEq)]
pub enum BatchAskAction {
    /// 没有复盘记录——先做整盘分析，否则逐手讲解没有数据可讲。
    NeedReviewFirst,
    /// 讲解缓存作废（版本过期或主线不符），从 `from` 起重讲。
    Restart { reason: RestartReason, from: usize },
    /// 从 `from` 起讲（`from == total_moves` 表示全部讲完、无事可做）。
    RunFrom { from: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartReason {
    /// 提示词版本过期：老缓存锁死在旧格式上，必须整盘重讲。
    PromptVersionOutdated,
    /// 主线手顺指纹不符：讲解挂在了别的棋上。
    MainlineMismatch,
}

/// 全盘讲解计划，五分支（矩阵见测试）：
///
/// 1. 无复盘 → [`BatchAskAction::NeedReviewFirst`]；
/// 2. 有复盘、无 `.coach.json` → `RunFrom { 0 }`；
/// 3. `cv` 与当前提示词版本不符 → `Restart { PromptVersionOutdated, 0 }`；
/// 4. `sg` 与当前主线指纹不符 → `Restart { MainlineMismatch, 0 }`；
/// 5. 断点续讲：entries 覆盖 `[0, k)` 缺 `k` → `RunFrom { k }`；
///    全部齐备 → `RunFrom { total }`（调用方视为无事可做）。
pub fn batch_ask_plan(ctx: &BatchAskContext) -> BatchAskAction {
    if !ctx.review_present {
        return BatchAskAction::NeedReviewFirst;
    }
    let Some(coach) = &ctx.coach_file else {
        return BatchAskAction::RunFrom { from: 0 };
    };
    if coach.cv != COACH_PROMPT_VERSION {
        return BatchAskAction::Restart {
            reason: RestartReason::PromptVersionOutdated,
            from: 0,
        };
    }
    if coach.sg != ctx.mainline_sig {
        return BatchAskAction::Restart {
            reason: RestartReason::MainlineMismatch,
            from: 0,
        };
    }
    let from = (0..ctx.total_moves)
        .find(|&i| !coach.entries.contains_key(&i))
        .unwrap_or(ctx.total_moves);
    BatchAskAction::RunFrom { from }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(
        review: bool,
        coach: Option<CoachRecordFile>,
        sig: &str,
        total: usize,
    ) -> BatchAskContext {
        BatchAskContext {
            review_present: review,
            coach_file: coach,
            mainline_sig: sig.to_string(),
            total_moves: total,
        }
    }

    fn file_with(cv: u32, sig: &str, done: &[usize]) -> CoachRecordFile {
        CoachRecordFile {
            cv,
            sg: sig.to_string(),
            entries: done
                .iter()
                .map(|&i| {
                    (
                        i,
                        CoachEntry {
                            text: format!("第{i}手讲解"),
                            grade: VerdictGrade::Ok,
                        },
                    )
                })
                .collect(),
        }
    }

    #[test]
    fn no_review_needs_review_first() {
        assert_eq!(
            batch_ask_plan(&ctx(false, None, "sig", 10)),
            BatchAskAction::NeedReviewFirst
        );
        // 即使有讲解缓存，没复盘也讲不了（逐手讲解依赖整盘分析数据）
        let coach = file_with(COACH_PROMPT_VERSION, "sig", &[0, 1]);
        assert_eq!(
            batch_ask_plan(&ctx(false, Some(coach), "sig", 10)),
            BatchAskAction::NeedReviewFirst
        );
    }

    #[test]
    fn review_without_coach_file_runs_from_zero() {
        assert_eq!(
            batch_ask_plan(&ctx(true, None, "sig", 10)),
            BatchAskAction::RunFrom { from: 0 }
        );
        assert_eq!(
            batch_ask_plan(&ctx(true, None, "sig", 0)),
            BatchAskAction::RunFrom { from: 0 }
        );
    }

    #[test]
    fn outdated_prompt_version_restarts() {
        let coach = file_with(COACH_PROMPT_VERSION - 1, "sig", &[0, 1, 2]);
        assert_eq!(
            batch_ask_plan(&ctx(true, Some(coach), "sig", 10)),
            BatchAskAction::Restart {
                reason: RestartReason::PromptVersionOutdated,
                from: 0
            }
        );
    }

    #[test]
    fn mainline_mismatch_restarts() {
        let coach = file_with(COACH_PROMPT_VERSION, "old-sig", &[0, 1, 2]);
        assert_eq!(
            batch_ask_plan(&ctx(true, Some(coach), "new-sig", 10)),
            BatchAskAction::Restart {
                reason: RestartReason::MainlineMismatch,
                from: 0
            }
        );
    }

    #[test]
    fn resume_from_first_missing_move() {
        // 讲了 [0, 4)，缺 4 → 从 4 继续
        let coach = file_with(COACH_PROMPT_VERSION, "sig", &[0, 1, 2, 3]);
        assert_eq!(
            batch_ask_plan(&ctx(true, Some(coach), "sig", 10)),
            BatchAskAction::RunFrom { from: 4 }
        );
        // 中间有洞：补第一个缺的手
        let coach = file_with(COACH_PROMPT_VERSION, "sig", &[0, 1, 3]);
        assert_eq!(
            batch_ask_plan(&ctx(true, Some(coach), "sig", 10)),
            BatchAskAction::RunFrom { from: 2 }
        );
        // 全部讲完 → from == total（调用方视为无事可做）
        let coach = file_with(COACH_PROMPT_VERSION, "sig", &[0, 1, 2, 3, 4]);
        assert_eq!(
            batch_ask_plan(&ctx(true, Some(coach), "sig", 5)),
            BatchAskAction::RunFrom { from: 5 }
        );
        // 缓存里超出 total 的多余手号被忽略
        let coach = file_with(COACH_PROMPT_VERSION, "sig", &[0, 1, 7, 9]);
        assert_eq!(
            batch_ask_plan(&ctx(true, Some(coach), "sig", 2)),
            BatchAskAction::RunFrom { from: 2 }
        );
    }

    #[test]
    fn record_file_json_round_trip() {
        let mut file = CoachRecordFile::new("main-sig-abc");
        assert_eq!(file.cv, COACH_PROMPT_VERSION);
        assert_eq!(file.sg, "main-sig-abc");
        file.entries.insert(
            3,
            CoachEntry {
                text: "这一手明显亏目。".to_string(),
                grade: VerdictGrade::Mistake,
            },
        );
        let json = file.to_json_string();
        assert!(json.contains(&format!("\"cv\":{COACH_PROMPT_VERSION}")));
        let parsed = CoachRecordFile::parse_json(&json).expect("round trip");
        assert_eq!(parsed, file);
        assert!(CoachRecordFile::parse_json("{not json").is_err());
    }

    #[test]
    fn pick_snapshot_shape() {
        let snap = PickSnapshot {
            move_index: 7,
            cands: vec!["Q16".to_string(), "C3".to_string()],
        };
        let json = serde_json::to_string(&snap).expect("ser");
        let back: PickSnapshot = serde_json::from_str(&json).expect("de");
        assert_eq!(back, snap);
    }
}
