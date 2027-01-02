//! 分级与轮换开场白——结论由程序写死，模型只补理由。
//!
//! RapaceGo 实测（`.ref/RapaceGo/renderer/app.js:7990-8035`）：让模型自己判断
//! 「该骂还是该夸」完全不稳定——同一手亏 8.5% 的棋跑两次，一次骂一次夸。所以
//! 好坏分级由 [`hand_verdict`] 用引擎数据定死，开场白 [`verdict_lead`] 直接写进
//! 预填，模型顺着往下写理由。开场白按手数轮换取用（确定性，同盘同结果）。

use serde::{Deserialize, Serialize};

/// 一手棋的六级判定（传统中国围棋术语）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VerdictGrade {
    Great,
    Good,
    Ok,
    Inaccuracy,
    Mistake,
    Blunder,
}

impl VerdictGrade {
    pub fn as_str(self) -> &'static str {
        match self {
            VerdictGrade::Great => "great",
            VerdictGrade::Good => "good",
            VerdictGrade::Ok => "ok",
            VerdictGrade::Inaccuracy => "inaccuracy",
            VerdictGrade::Mistake => "mistake",
            VerdictGrade::Blunder => "blunder",
        }
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            VerdictGrade::Great => "妙手",
            VerdictGrade::Good => "好手",
            VerdictGrade::Ok => "可行",
            VerdictGrade::Inaccuracy => "缓手",
            VerdictGrade::Mistake => "疑问手",
            VerdictGrade::Blunder => "恶手",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            VerdictGrade::Great => "Great",
            VerdictGrade::Good => "Good",
            VerdictGrade::Ok => "OK",
            VerdictGrade::Inaccuracy => "Inaccuracy",
            VerdictGrade::Mistake => "Mistake",
            VerdictGrade::Blunder => "Blunder",
        }
    }

    pub fn label(self, lang: kata_core::Lang) -> &'static str {
        match lang {
            kata_core::Lang::ZhCn | kata_core::Lang::ZhTw => self.label_zh(),
            _ => self.label_en(),
        }
    }
}

/// 由引擎数据判定一手棋的等级。
///
/// 阈值依据：
/// * RapaceGo 的三级口径是 1.5 / 6 / 15 目（`.ref` `vGrade`，界面标记用）；
///   本项目把它对齐到 [`crate::annotate::AnnotationThresholds`] 的默认刻度
///   （2 / 5 / 10 目），让讲棋语气与界面着法标注**同一套标准**——同一手在讲解里
///   是「恶手」、在棋盘标记上也必须是 `??`，两处口径分叉会互相拆台。
/// * 胜率维度只设恶手一档（0.15）：RapaceGo 首相要求「胜率巨额波动要讲」，
///   目差正常但胜率崩掉（例如劫材误判）也要按最重的一档讲。
/// * 妙手/好手：亏目极小才算（< 0.5 且胜率几乎未动 → 妙手；< 1.0 → 好手）；
///   1.0–2.0 目之间是「可行」的普通手。
pub fn hand_verdict(points_lost: f64, winrate_drop: f64) -> VerdictGrade {
    let pl = points_lost.max(0.0);
    let wr = winrate_drop.max(0.0);
    if pl >= 10.0 || wr >= 0.15 {
        VerdictGrade::Blunder
    } else if pl >= 5.0 {
        VerdictGrade::Mistake
    } else if pl >= 2.0 {
        VerdictGrade::Inaccuracy
    } else if pl < 0.5 && wr < 0.01 {
        VerdictGrade::Great
    } else if pl < 1.0 {
        VerdictGrade::Good
    } else {
        VerdictGrade::Ok
    }
}

/// 每级 ≥3 条口语开场白池（传统中国围棋术语，结尾带逗号供模型续写）。
const LEAD_POOLS: &[(VerdictGrade, &[&str])] = &[
    (
        VerdictGrade::Great,
        &["这手是妙手，", "这一手下得漂亮，", "好手！这一手质量很高，"],
    ),
    (
        VerdictGrade::Good,
        &["这手不错，", "这一手下得好，", "这手可取，"],
    ),
    (
        VerdictGrade::Ok,
        &["这手可行，", "这一手中规中矩，", "这么下是可行之策，"],
    ),
    (
        VerdictGrade::Inaccuracy,
        &["这手稍缓，", "这一手略亏，", "这手欠了点味道，"],
    ),
    (
        VerdictGrade::Mistake,
        &["这手有疑问，", "这一手明显亏目，", "此处下亏了，"],
    ),
    (
        VerdictGrade::Blunder,
        &["这手棋问题很大，", "这一手亏得厉害，", "此处下亏大了，"],
    ),
];

/// 分级开场白，按 `seed_idx % pool.len()` 确定性轮换（推荐传手数）。
///
/// 同一 seed 同值、不同 seed 轮换——避免整盘讲解每句开头都长一个样（模板感），
/// 同时保证同一盘重讲结果一致，出了问题好复现。
pub fn verdict_lead(grade: VerdictGrade, seed_idx: usize) -> String {
    let pool = LEAD_POOLS
        .iter()
        .find(|(g, _)| *g == grade)
        .map(|(_, pool)| *pool)
        .unwrap_or(&["这手，"]);
    pool[seed_idx % pool.len()].to_string()
}

/// 「引擎首选对照」句：亏目 ≥ 0.5 时给出最佳着点与损失目数；近乎零亏时
/// 说明与引擎一致（RapaceGo 口径：好棋没什么可对照的，但仍报出首选点）。
pub fn best_point_note(best_move_gtp: &str, points_lost: f64) -> String {
    if points_lost >= 0.5 {
        format!("最佳着点是 {best_move_gtp}，此手约亏 {points_lost:.1} 目。")
    } else {
        format!("最佳着点是 {best_move_gtp}，此手与引擎首选基本一致。")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grade_labels() {
        assert_eq!(VerdictGrade::Great.as_str(), "great");
        assert_eq!(VerdictGrade::Blunder.as_str(), "blunder");
        assert_eq!(VerdictGrade::Great.label_zh(), "妙手");
        assert_eq!(VerdictGrade::Good.label_zh(), "好手");
        assert_eq!(VerdictGrade::Ok.label_zh(), "可行");
        assert_eq!(VerdictGrade::Inaccuracy.label_zh(), "缓手");
        assert_eq!(VerdictGrade::Mistake.label_zh(), "疑问手");
        assert_eq!(VerdictGrade::Blunder.label_zh(), "恶手");
    }

    #[test]
    fn verdict_thresholds() {
        // 恶手：目差或胜率崩盘
        assert_eq!(hand_verdict(10.0, 0.0), VerdictGrade::Blunder);
        assert_eq!(hand_verdict(9.9, 0.15), VerdictGrade::Blunder);
        // 疑问手
        assert_eq!(hand_verdict(5.0, 0.0), VerdictGrade::Mistake);
        assert_eq!(hand_verdict(9.9, 0.0), VerdictGrade::Mistake);
        // 缓手
        assert_eq!(hand_verdict(2.0, 0.0), VerdictGrade::Inaccuracy);
        assert_eq!(hand_verdict(4.9, 0.02), VerdictGrade::Inaccuracy);
        // 妙手：目差与胜率都几乎未动
        assert_eq!(hand_verdict(0.3, 0.005), VerdictGrade::Great);
        assert_eq!(hand_verdict(0.0, 0.0), VerdictGrade::Great);
        // 妙手被胜率挡住：0.3 目但胜率掉 0.02 → 不是妙手
        assert_eq!(hand_verdict(0.3, 0.02), VerdictGrade::Good);
        // 好手
        assert_eq!(hand_verdict(0.8, 0.0), VerdictGrade::Good);
        assert_eq!(hand_verdict(0.49, 0.02), VerdictGrade::Good);
        // 可行（1.0 ≤ 亏目 < 2.0 且胜率 < 0.15）
        assert_eq!(hand_verdict(1.0, 0.0), VerdictGrade::Ok);
        assert_eq!(hand_verdict(1.9, 0.05), VerdictGrade::Ok);
        // 可行被胜率抬档：1.9 目 + 0.15 胜率 → 恶手
        assert_eq!(hand_verdict(1.9, 0.15), VerdictGrade::Blunder);
        // 负值（增益）按 0 处理
        assert_eq!(hand_verdict(-2.0, 0.0), VerdictGrade::Great);
    }

    #[test]
    fn lead_is_stable_per_seed_and_rotates() {
        let g = VerdictGrade::Blunder;
        assert_eq!(verdict_lead(g, 0), verdict_lead(g, 0));
        let first = verdict_lead(g, 0);
        let second = verdict_lead(g, 1);
        let third = verdict_lead(g, 2);
        assert_ne!(first, second);
        assert_ne!(second, third);
        assert_ne!(first, third);
        // 轮换回到池首
        assert_eq!(verdict_lead(g, 3), first);
        assert_eq!(verdict_lead(g, 30), first);
    }

    #[test]
    fn lead_pools_are_populated_and_terminology_is_chinese() {
        assert_eq!(LEAD_POOLS.len(), 6);
        for (grade, pool) in LEAD_POOLS {
            assert!(pool.len() >= 3, "{grade:?} pool too small");
            for lead in *pool {
                assert!(!lead.is_empty());
                for banned in ["布石", "終盤", "悪手", "疑問手", "詰碁"] {
                    assert!(!lead.contains(banned), "{banned} in {lead}");
                }
            }
        }
        // 每个等级都能取到开场白
        for grade in [
            VerdictGrade::Great,
            VerdictGrade::Good,
            VerdictGrade::Ok,
            VerdictGrade::Inaccuracy,
            VerdictGrade::Mistake,
            VerdictGrade::Blunder,
        ] {
            assert!(!verdict_lead(grade, 0).is_empty());
        }
    }

    #[test]
    fn best_point_note_text() {
        assert_eq!(
            best_point_note("Q16", 12.5),
            "最佳着点是 Q16，此手约亏 12.5 目。"
        );
        assert_eq!(
            best_point_note("D4", 0.2),
            "最佳着点是 D4，此手与引擎首选基本一致。"
        );
    }
}
