//! Go Strength Assessment core engine (Modes A, B, and C):
//! - Unified rank normalization (`18级`/`18k`..`9段`/`9d`/`9p`) and exact
//!   `kyu_to_glicko_rating` inverse of [`rating_to_kyu_rank`].
//! - Mode A: Adaptive CAT exam (`AdaptiveCatEngine`) combining calibrated Dojo
//!   problems with continuous point-loss position-choice questions (16 built-in
//!   offline positions across 18k–5d).
//! - Mode B: Batch real-game L2 checkup aggregator (`aggregate_batch_checkup`).
//! - Mode C: Dynamic ladder placement match (`PlacementSession`) fusing Glicko-2
//!   match results with in-game ACPL quality.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::rating::{Glicko2Rating, SkillRadarPoint, format_go_rank_en, format_go_rank_zh, rating_to_kyu_rank};
use crate::types::{Color, Coord, Move};

pub const MAX_ASSESSMENT_RECORDS: usize = 100;

/// Assessment workflow mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssessmentMode {
    AdaptiveExam,
    BatchGamesCheckup,
    PlacementMatch,
}

impl AssessmentMode {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::AdaptiveExam => "自适应摸底考",
            Self::BatchGamesCheckup => "实战棋谱体检",
            Self::PlacementMatch => "阶梯定级赛",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::AdaptiveExam => "Adaptive Exam",
            Self::BatchGamesCheckup => "Games Checkup",
            Self::PlacementMatch => "Placement Match",
        }
    }

    pub fn label(self, lang: crate::Lang) -> &'static str {
        match lang {
            crate::Lang::ZhCn | crate::Lang::ZhTw => self.label_zh(),
            _ => self.label_en(),
        }
    }
}

/// Ability dimensions evaluated across the three assessment tracks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssessmentDimension {
    Opening,
    Tactics,
    Fighting,
    Endgame,
    Stability,
}

impl AssessmentDimension {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Opening => "布局",
            Self::Tactics => "计算",
            Self::Fighting => "战斗",
            Self::Endgame => "官子",
            Self::Stability => "稳定",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::Opening => "Opening",
            Self::Tactics => "Tactics",
            Self::Fighting => "Fighting",
            Self::Endgame => "Endgame",
            Self::Stability => "Stability",
        }
    }
}

/// Confidence tier derived from Glicko-2 RD.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssessmentConfidence {
    High,
    Medium,
    Low,
}

impl AssessmentConfidence {
    pub fn from_rd(rd: f64) -> Self {
        if rd <= 95.0 {
            Self::High
        } else if rd <= 165.0 {
            Self::Medium
        } else {
            Self::Low
        }
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::High => "高可信度",
            Self::Medium => "中可信度",
            Self::Low => "参考估值",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            Self::High => "High Confidence",
            Self::Medium => "Medium Confidence",
            Self::Low => "Preliminary",
        }
    }

    pub fn label(self, lang: crate::Lang) -> &'static str {
        match lang {
            crate::Lang::ZhCn | crate::Lang::ZhTw => self.label_zh(),
            _ => self.label_en(),
        }
    }
}

/// Parse common Chinese/Japanese/English Go rank labels into continuous kyu
/// (`18.0 = 18k`, `1.0 = 1k`, `0.0 = 1d`, `-8.0 = 9d`, `-9.0 = pro`).
pub fn parse_rank_label_to_kyu(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Common Chinese descriptive labels from multi-source dojo packs.
    match trimmed {
        "入门" | "启蒙" | "新手" => return Some(20.0),
        "初级" | "入门级" => return Some(13.0),
        "中级" => return Some(6.0),
        "高级" => return Some(1.0),
        "段位" | "有段" => return Some(-1.0),
        "职业" | "专业" => return Some(-8.5),
        "初段" => return Some(0.0),
        _ => {}
    }
    if trimmed.contains("入门") || trimmed.contains("启蒙") {
        return Some(20.0);
    }
    if trimmed.contains("初段") {
        return Some(0.0);
    }
    let lower = trimmed.to_ascii_lowercase();
    // Parse leading digits + suffix (handles "18k", "5K", "3d", "9p", "12级", "业余3段").
    let mut num_str = String::new();
    let mut suffix_start = 0usize;
    let chars: Vec<(usize, char)> = lower.char_indices().collect();
    let mut seen_digit = false;
    for &(idx, ch) in &chars {
        if ch.is_ascii_digit() {
            seen_digit = true;
            num_str.push(ch);
            suffix_start = idx + ch.len_utf8();
        } else if seen_digit {
            break;
        }
    }
    if let Ok(n) = num_str.parse::<f64>()
        && n > 0.0
    {
        let tail = lower[suffix_start..].trim();
        let is_pro = lower.contains("职业")
            || lower.contains("專業")
            || tail.starts_with('p')
            || lower.contains("pro");
        if is_pro {
            return Some((-8.0 - (n - 1.0).clamp(0.0, 8.0) * 0.12).clamp(-9.0, -8.0));
        }
        if tail.starts_with('k') || lower.contains('级') || lower.contains('級') || lower.contains("kyu") {
            return Some(n.clamp(1.0, 25.0));
        }
        if tail.starts_with('d') || lower.contains('段') || lower.contains("dan") {
            return Some((1.0 - n.clamp(1.0, 9.0)).clamp(-8.0, 0.0));
        }
    }
    // Single descriptive fallbacks without numbers.
    if trimmed.contains("初级") {
        return Some(13.0);
    }
    if trimmed.contains("中级") {
        return Some(6.0);
    }
    if trimmed.contains("高级") {
        return Some(1.0);
    }
    None
}

/// Exact inverse of [`rating_to_kyu_rank`] (`2000.0 = 1D`, `100 pts / rank`).
pub fn kyu_to_glicko_rating(kyu: f64) -> f64 {
    if !kyu.is_finite() {
        return 1500.0;
    }
    2000.0 - kyu.clamp(-9.0, 22.0) * 100.0
}

/// Format rank estimate and `±1 RD` confidence band in Chinese and English.
/// Returns `(rank_zh, rank_en, band_zh, band_en)`.
pub fn format_rank_band(rating: f64, rd: f64) -> (String, String, String, String) {
    let r = if rating.is_finite() { rating } else { 1500.0 };
    let spread = if rd.is_finite() { rd.clamp(40.0, 350.0) } else { 180.0 };
    let low_r = (r - spread).clamp(200.0, 2800.0);
    let high_r = (r + spread).clamp(200.0, 2800.0);
    let rank_zh = format_go_rank_zh(r);
    let rank_en = format_go_rank_en(r);
    let lo_zh = format_go_rank_zh(low_r);
    let hi_zh = format_go_rank_zh(high_r);
    let lo_en = format_go_rank_en(low_r);
    let hi_en = format_go_rank_en(high_r);
    let band_zh = if lo_zh == hi_zh {
        lo_zh
    } else {
        format!("{lo_zh} ~ {hi_zh}")
    };
    let band_en = if lo_en == hi_en {
        lo_en
    } else {
        format!("{lo_en}–{hi_en}")
    };
    (rank_zh, rank_en, band_zh, band_en)
}

/// Smooth conversion from competitive-position average point loss (ACPL) to
/// continuous kyu/dan (`0.45 -> -8.0 (9d)`, `2.0 -> -0.5 (1d–2d)`, `6.5 -> 10k`).
pub fn acpl_to_kyu(acpl: f64) -> f64 {
    if !acpl.is_finite() || acpl < 0.0 {
        return 5.0;
    }
    const KNOTS: &[(f64, f64)] = &[
        (0.30, -8.5),
        (0.45, -8.0),
        (0.90, -5.5),
        (1.40, -3.0),
        (2.00, -0.5),
        (2.90, 2.0),
        (4.20, 5.5),
        (6.50, 10.0),
        (10.00, 16.0),
        (14.00, 20.0),
    ];
    if acpl <= KNOTS[0].0 {
        return KNOTS[0].1;
    }
    for w in KNOTS.windows(2) {
        let (x0, y0) = w[0];
        let (x1, y1) = w[1];
        if acpl <= x1 {
            let t = (acpl - x0) / (x1 - x0);
            return y0 + t * (y1 - y0);
        }
    }
    20.0
}

/// Map KataGo point loss on a position-choice question to a continuous `0.0..=1.0` score.
pub fn score_choice_point_loss(point_loss: f64) -> f64 {
    if !point_loss.is_finite() {
        return 0.0;
    }
    let pl = point_loss.max(0.0);
    if pl <= 0.6 {
        1.0
    } else if pl <= 2.5 {
        let t = (pl - 0.6) / (2.5 - 0.6);
        0.95 - t * (0.95 - 0.55)
    } else if pl <= 6.0 {
        let t = (pl - 2.5) / (6.0 - 2.5);
        0.55 - t * (0.55 - 0.15)
    } else {
        0.0
    }
}

/// Candidate move with precomputed KataGo point loss for offline Mode A choice items.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChoiceCandidate {
    pub coord: Coord,
    pub point_loss: f64,
    pub note_zh: String,
    pub note_en: String,
}

/// Position-choice question ("where do you play next?") usable offline or with KataGo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChoiceQuestion {
    pub id: String,
    pub title_zh: String,
    pub title_en: String,
    pub sgf: String,
    pub to_play: Color,
    pub difficulty_kyu: f64,
    pub dimension: AssessmentDimension,
    pub candidates: Vec<ChoiceCandidate>,
    pub explain_zh: String,
    pub explain_en: String,
}

fn gtp_coord(gtp: &str) -> Coord {
    Move::from_gtp(gtp, Color::Black)
        .expect("valid built-in GTP coordinate")
        .coords
        .expect("non-pass built-in coordinate")
}

/// 16 curated offline position-choice questions spanning 18k–5d across Opening,
/// Fighting/Shape, and Endgame. All coordinates are generated via `Move::from_gtp`
/// to match `parse_sgf`'s board coordinate frame 1:1.
pub fn builtin_choice_questions() -> Vec<ChoiceQuestion> {
    vec![
        ChoiceQuestion {
            id: "ch_op_18k_corner".into(),
            title_zh: "开局第一步：占角优先".into(),
            title_en: "Opening Priority: Empty Corner".into(),
            sgf: "(;GM[1]FF[4]SZ[19];B[pd];W[dd])".into(),
            to_play: Color::Black,
            difficulty_kyu: 18.0,
            dimension: AssessmentDimension::Opening,
            candidates: vec![
                ChoiceCandidate { coord: gtp_coord("Q4"), point_loss: 0.0, note_zh: "占空角，金角银边草肚皮。".into(), note_en: "Claim the empty corner first.".into() },
                ChoiceCandidate { coord: gtp_coord("D4"), point_loss: 0.1, note_zh: "同样是优质占角。".into(), note_en: "Equally strong corner move.".into() },
                ChoiceCandidate { coord: gtp_coord("R4"), point_loss: 0.2, note_zh: "小目占角，稳健扎实。".into(), note_en: "Solid komoku corner.".into() },
                ChoiceCandidate { coord: gtp_coord("K10"), point_loss: 5.0, note_zh: "开局直接走天元效率较低。".into(), note_en: "Center is too slow on move 3.".into() },
            ],
            explain_zh: "序盘前几手应遵循「金角银边草肚皮」，优先占据剩余空角。".into(),
            explain_en: "Early opening prioritizes empty corners before sides or center.".into(),
        },
        ChoiceQuestion {
            id: "ch_op_15k_9x9_center".into(),
            title_zh: "九路开局：抢占要点".into(),
            title_en: "9x9 Opening: Central Influence".into(),
            sgf: "(;GM[1]FF[4]SZ[9];B[ee];W[ge])".into(),
            to_play: Color::Black,
            difficulty_kyu: 15.0,
            dimension: AssessmentDimension::Opening,
            candidates: vec![
                ChoiceCandidate { coord: gtp_coord("C5"), point_loss: 0.0, note_zh: "对称展开，兼顾全局。".into(), note_en: "Balanced opposite side opening.".into() },
                ChoiceCandidate { coord: gtp_coord("D7"), point_loss: 0.3, note_zh: "积极扩张上方。".into(), note_en: "Active expansion on top.".into() },
                ChoiceCandidate { coord: gtp_coord("F3"), point_loss: 0.4, note_zh: "抢先占领下方要点。".into(), note_en: "Key point on the bottom.".into() },
                ChoiceCandidate { coord: gtp_coord("A1"), point_loss: 6.5, note_zh: "角上过早爬一线太小。".into(), note_en: "First line corner is far too small.".into() },
            ],
            explain_zh: "九路盘贴身战斗来得很快，应围绕三线至五线扩张地盘与外势。".into(),
            explain_en: "On 9x9, develop along the 3rd–5th lines to balance territory and fighting.".into(),
        },
        ChoiceQuestion {
            id: "ch_fg_14k_tiger".into(),
            title_zh: "基本棋形：补断防冲".into(),
            title_en: "Basic Shape: Defend the Cut".into(),
            sgf: "(;GM[1]FF[4]SZ[9];B[dd];W[ed];B[dc];W[ec];B[fd];W[ee])".into(),
            to_play: Color::Black,
            difficulty_kyu: 14.0,
            dimension: AssessmentDimension::Fighting,
            candidates: vec![
                ChoiceCandidate { coord: gtp_coord("F5"), point_loss: 0.0, note_zh: "紧气扳打，棋形紧凑。".into(), note_en: "Tighten liberties and counter-attack.".into() },
                ChoiceCandidate { coord: gtp_coord("E4"), point_loss: 0.4, note_zh: "拐头挡住，保持联络。".into(), note_en: "Turn to block and stay connected.".into() },
                ChoiceCandidate { coord: gtp_coord("D5"), point_loss: 1.5, note_zh: "补断守住左侧。".into(), note_en: "Defend the left cutting point.".into() },
            ],
            explain_zh: "接触战里先看双方气紧与断点，避免被对手分断两块。".into(),
            explain_en: "In contact fights, always check liberties and cutting points first.".into(),
        },
        ChoiceQuestion {
            id: "ch_ed_12k_9x9_block".into(),
            title_zh: "小官子：阻渡守角".into(),
            title_en: "Endgame: Block the Edge".into(),
            sgf: "(;GM[1]FF[4]SZ[9];B[ee];W[ef];B[de];W[df];B[cf];W[cg];B[ce];W[bf])".into(),
            to_play: Color::Black,
            difficulty_kyu: 12.0,
            dimension: AssessmentDimension::Endgame,
            candidates: vec![
                ChoiceCandidate { coord: gtp_coord("B5"), point_loss: 0.0, note_zh: "稳健挡住守住左边实地。".into(), note_en: "Solid block protecting left side.".into() },
                ChoiceCandidate { coord: gtp_coord("B3"), point_loss: 0.5, note_zh: "扳住扩大边空并压缩白棋。".into(), note_en: "Strong hane squeezing White.".into() },
                ChoiceCandidate { coord: gtp_coord("D6"), point_loss: 2.2, note_zh: "稍软，让白棋扳入二线。".into(), note_en: "Slightly passive, allowing push.".into() },
            ],
            explain_zh: "边路定型时，先判断阻渡是否先手、能否兼顾自身眼位。".into(),
            explain_en: "Check whether blocking is sente and protects your own eye space.".into(),
        },
        ChoiceQuestion {
            id: "ch_op_10k_enclosure".into(),
            title_zh: "大局观：守角与挂角".into(),
            title_en: "Opening Direction: Enclosure vs Approach".into(),
            sgf: "(;GM[1]FF[4]SZ[19];B[pd];W[dd];B[pp];W[dp];B[qf])".into(),
            to_play: Color::White,
            difficulty_kyu: 10.0,
            dimension: AssessmentDimension::Opening,
            candidates: vec![
                ChoiceCandidate { coord: gtp_coord("C6"), point_loss: 0.0, note_zh: "守住左下并呼应左上白星。".into(), note_en: "Enclose/build on the left side.".into() },
                ChoiceCandidate { coord: gtp_coord("F3"), point_loss: 0.2, note_zh: "拆边稳健，兼顾下边展开。".into(), note_en: "Solid bottom-side extension.".into() },
                ChoiceCandidate { coord: gtp_coord("D14"), point_loss: 0.4, note_zh: "左上守角，构筑模样。".into(), note_en: "Develop the upper-left corner.".into() },
                ChoiceCandidate { coord: gtp_coord("Q3"), point_loss: 0.5, note_zh: "点三三破坏黑右下角空。".into(), note_en: "Invade 3-3 to take corner cash.".into() },
                ChoiceCandidate { coord: gtp_coord("J10"), point_loss: 5.5, note_zh: "放弃边角走中腹为时尚早。".into(), note_en: "Center move is premature here.".into() },
            ],
            explain_zh: "黑棋在右边筑起模样时，白棋应及时在左翼发展大场或抢占角地。".into(),
            explain_en: "When Black builds on the right, enlarge the left side or take corner territory.".into(),
        },
        ChoiceQuestion {
            id: "ch_op_8k_approach".into(),
            title_zh: "布局选点：应对挂角".into(),
            title_en: "Opening Response: Corner Approach".into(),
            sgf: "(;GM[1]FF[4]SZ[19];B[pd];W[dd];B[pq];W[dp];B[qf];W[nc])".into(),
            to_play: Color::Black,
            difficulty_kyu: 8.0,
            dimension: AssessmentDimension::Opening,
            candidates: vec![
                ChoiceCandidate { coord: gtp_coord("P17"), point_loss: 0.0, note_zh: "简单靠压或守角稳住右上。".into(), note_en: "Solid response defending the corner.".into() },
                ChoiceCandidate { coord: gtp_coord("R16"), point_loss: 0.2, note_zh: "最稳的守角，不给白棋借用。".into(), note_en: "Cleanest corner defense.".into() },
                ChoiceCandidate { coord: gtp_coord("Q15"), point_loss: 0.5, note_zh: "守角连成大模样。".into(), note_en: "Reinforce the right-side framework.".into() },
                ChoiceCandidate { coord: gtp_coord("L17"), point_loss: 1.6, note_zh: "夹击略显激进，需算清变化。".into(), note_en: "Aggressive pincer requiring deep reading.".into() },
            ],
            explain_zh: "面对白棋小飞挂，黑右上已有拆二型配合，稳健护角兼顾厚薄最实用。".into(),
            explain_en: "With Black already strong on the right, defending the corner cleanly is practical.".into(),
        },
        ChoiceQuestion {
            id: "ch_fg_6k_vital".into(),
            title_zh: "中盘棋形：跳出头与封锁".into(),
            title_en: "Midgame Shape: Head Out".into(),
            sgf: "(;GM[1]FF[4]SZ[19];B[pd];W[dd];B[pp];W[dp];B[cf];W[fc];B[dj];W[qf];B[qh];W[nc];B[pf];W[pg];B[qg];W[qd])".into(),
            to_play: Color::Black,
            difficulty_kyu: 6.0,
            dimension: AssessmentDimension::Fighting,
            candidates: vec![
                ChoiceCandidate { coord: gtp_coord("Q17"), point_loss: 0.0, note_zh: "挡角守住根本并分断白棋。".into(), note_en: "Block in the corner to split White.".into() },
                ChoiceCandidate { coord: gtp_coord("R15"), point_loss: 0.3, note_zh: "厚实接住加强右边。".into(), note_en: "Thick connection keeping initiative.".into() },
                ChoiceCandidate { coord: gtp_coord("P15"), point_loss: 1.4, note_zh: "外侧补强但角上损失较大。".into(), note_en: "Gives up too much corner territory.".into() },
            ],
            explain_zh: "角上被打入或点入时，先确认是否能稳住角地并将对方切开。".into(),
            explain_en: "Against corner probes, prioritize keeping base territory and separating the opponent.".into(),
        },
        ChoiceQuestion {
            id: "ch_ed_5k_yose".into(),
            title_zh: "官子意识：先手大官子".into(),
            title_en: "Endgame: Sente Priority".into(),
            sgf: "(;GM[1]FF[4]SZ[19];B[pd];W[dd];B[pq];W[dp];B[qk];W[fq];B[cn];W[bp];B[dk];W[jp];B[kq];W[iq];B[po];W[qm])".into(),
            to_play: Color::Black,
            difficulty_kyu: 5.0,
            dimension: AssessmentDimension::Endgame,
            candidates: vec![
                ChoiceCandidate { coord: gtp_coord("R6"), point_loss: 0.0, note_zh: "护住右边并威胁切断。".into(), note_en: "Secure the right while eyeing a cut.".into() },
                ChoiceCandidate { coord: gtp_coord("R8"), point_loss: 0.4, note_zh: "稳固右翼边空。".into(), note_en: "Stabilize the right side.".into() },
                ChoiceCandidate { coord: gtp_coord("Q8"), point_loss: 0.8, note_zh: "较厚但略慢。".into(), note_en: "Thick but slightly slow.".into() },
            ],
            explain_zh: "官子与定型交界处，优先抢占「既扩大自己又压制对方先手」的要点。".into(),
            explain_en: "Prioritize moves that simultaneously expand your own points and deny sente.".into(),
        },
        ChoiceQuestion {
            id: "ch_op_4k_direction".into(),
            title_zh: "大局方向：厚势远离原则".into(),
            title_en: "Opening Direction: Play Away from Thickness".into(),
            sgf: "(;GM[1]FF[4]SZ[19];B[pd];W[dd];B[pq];W[dp];B[fc];W[cf];B[db];W[cc];B[eb];W[jd])".into(),
            to_play: Color::Black,
            difficulty_kyu: 4.0,
            dimension: AssessmentDimension::Opening,
            candidates: vec![
                ChoiceCandidate { coord: gtp_coord("Q5"), point_loss: 0.0, note_zh: "大局转向右边与右下。".into(), note_en: "Pivot to the wide-open right side.".into() },
                ChoiceCandidate { coord: gtp_coord("R10"), point_loss: 0.3, note_zh: "守右边阵势，自然舒展。".into(), note_en: "Expand naturally along the right.".into() },
                ChoiceCandidate { coord: gtp_coord("M16"), point_loss: 1.5, note_zh: "靠近白棋厚势打入风险高。".into(), note_en: "Approaching White's thickness is risky.".into() },
            ],
            explain_zh: "上方白棋已形成厚壁，遵循「靠近厚势不围空」，将战场引向右边大场。".into(),
            explain_en: "White is thick near top; shift priority to the open right-side framework.".into(),
        },
        ChoiceQuestion {
            id: "ch_fg_3k_pincer".into(),
            title_zh: "中盘攻防：夹击与整形".into(),
            title_en: "Fighting: Counter-Play & Shape".into(),
            sgf: "(;GM[1]FF[4]SZ[19];B[pd];W[dd];B[pq];W[dp];B[qf];W[nd];B[pf];W[of];B[oe];W[ne];B[nf];W[og];B[mf])".into(),
            to_play: Color::White,
            difficulty_kyu: 3.0,
            dimension: AssessmentDimension::Fighting,
            candidates: vec![
                ChoiceCandidate { coord: gtp_coord("P16"), point_loss: 0.0, note_zh: "长出或拐出保持双方弹性。".into(), note_en: "Push cleanly to preserve flexibility.".into() },
                ChoiceCandidate { coord: gtp_coord("Q15"), point_loss: 0.6, note_zh: "紧逼反击，考验计算力。".into(), note_en: "Sharp counter-push requiring reading.".into() },
                ChoiceCandidate { coord: gtp_coord("M16"), point_loss: 2.0, note_zh: "脱离局部会导致中腹碎裂。".into(), note_en: "Tenuki leaves the center badly split.".into() },
            ],
            explain_zh: "扭断与贴靠交错时，优先确保己方孤棋眼位与出头通道顺畅。".into(),
            explain_en: "In tangled contact fights, secure exit routes and shape before grabbing side points.".into(),
        },
        ChoiceQuestion {
            id: "ch_op_2k_33".into(),
            title_zh: "现代布局：点三三时机".into(),
            title_en: "Modern Fuseki: 3-3 Invasion Timing".into(),
            sgf: "(;GM[1]FF[4]SZ[19];B[pd];W[dd];B[pp];W[dp];B[qn];W[fc];B[dj];W[fq];B[cf])".into(),
            to_play: Color::White,
            difficulty_kyu: 2.0,
            dimension: AssessmentDimension::Opening,
            candidates: vec![
                ChoiceCandidate { coord: gtp_coord("R17"), point_loss: 0.0, note_zh: "点右上三三抢占实地并试应手。".into(), note_en: "Direct 3-3 invasion takes corner cash.".into() },
                ChoiceCandidate { coord: gtp_coord("C17"), point_loss: 0.3, note_zh: "左上守角先稳自身。".into(), note_en: "Solid defense in upper left.".into() },
                ChoiceCandidate { coord: gtp_coord("D12"), point_loss: 0.7, note_zh: "反夹或压迫左翼。".into(), note_en: "Contest the left side actively.".into() },
            ],
            explain_zh: "黑棋在左翼和右边都已有布局时，点三三简洁高效且不留弱点。".into(),
            explain_en: "When Black spreads wide, a 3-3 invasion cleanly secures corner territory.".into(),
        },
        ChoiceQuestion {
            id: "ch_ed_1k_double_sente".into(),
            title_zh: "官子计算：逆先手防线".into(),
            title_en: "Endgame: Reverse Sente".into(),
            sgf: "(;GM[1]FF[4]SZ[19];B[pd];W[dd];B[pq];W[dp];B[qc];W[dq];B[qd];W[pp];B[qp];W[po];B[qo];W[pn];B[qm];W[qq])".into(),
            to_play: Color::Black,
            difficulty_kyu: 1.0,
            dimension: AssessmentDimension::Endgame,
            candidates: vec![
                ChoiceCandidate { coord: gtp_coord("R2"), point_loss: 0.0, note_zh: "角上做活兼守下边。".into(), note_en: "Protect corner base cleanly.".into() },
                ChoiceCandidate { coord: gtp_coord("P2"), point_loss: 0.5, note_zh: "外侧阻渡，计算对杀。".into(), note_en: "Block outside and contest liberties.".into() },
                ChoiceCandidate { coord: gtp_coord("S3"), point_loss: 1.8, note_zh: "角被掏空损失偏大。".into(), note_en: "Allows too much corner reduction.".into() },
            ],
            explain_zh: "右下角的二线扳黏直接影响双方角空归属与劫材数量，不可忽略。".into(),
            explain_en: "Second-line corner exchanges determine both base territory and ko threats.".into(),
        },
        ChoiceQuestion {
            id: "ch_op_1d_balance".into(),
            title_zh: "段位大局：模样消长".into(),
            title_en: "Dan Direction: Moyo Reduction".into(),
            sgf: "(;GM[1]FF[4]SZ[19];B[pd];W[dd];B[pp];W[dp];B[qf];W[nc];B[jd];W[fc];B[cj];W[ch];B[dn])".into(),
            to_play: Color::White,
            difficulty_kyu: 0.0,
            dimension: AssessmentDimension::Opening,
            candidates: vec![
                ChoiceCandidate { coord: gtp_coord("C8"), point_loss: 0.0, note_zh: "贴住或飞攻左翼，保持联系。".into(), note_en: "Keep left side stones connected and active.".into() },
                ChoiceCandidate { coord: gtp_coord("F6"), point_loss: 0.3, note_zh: "扩张左下外势呼应下方。".into(), note_en: "Expand lower-left influence.".into() },
                ChoiceCandidate { coord: gtp_coord("Q10"), point_loss: 0.6, note_zh: "浅消右边模样，考验腾挪。".into(), note_en: "Lightly reduce Black's right-side moyo.".into() },
            ],
            explain_zh: "高段棋局重视子效与配合，应先理顺己方强弱再决定侵消深度。".into(),
            explain_en: "At dan level, assess global group strength before choosing reduction depth.".into(),
        },
        ChoiceQuestion {
            id: "ch_fg_2d_sabaki".into(),
            title_zh: "腾挪整形：轻灵转身".into(),
            title_en: "Sabaki: Light Shape & Flexibility".into(),
            sgf: "(;GM[1]FF[4]SZ[19];B[pd];W[dd];B[pp];W[dp];B[qf];W[nc];B[pf];W[jd];B[fq];W[cn];B[jp];W[qm];B[ql];W[pm])".into(),
            to_play: Color::Black,
            difficulty_kyu: -1.0,
            dimension: AssessmentDimension::Fighting,
            candidates: vec![
                ChoiceCandidate { coord: gtp_coord("R6"), point_loss: 0.0, note_zh: "厚实护边，不急于硬杀。".into(), note_en: "Solidly secure the edge first.".into() },
                ChoiceCandidate { coord: gtp_coord("P6"), point_loss: 0.4, note_zh: "反击压迫白棋出头。".into(), note_en: "Pressure White's head into the center.".into() },
                ChoiceCandidate { coord: gtp_coord("Q8"), point_loss: 0.9, note_zh: "先加固上方断点。".into(), note_en: "Shore up the upper cut first.".into() },
            ],
            explain_zh: "白棋碰靠试探时，保持己方弹性并借攻势巩固边空往往优于盲目强杀。".into(),
            explain_en: "Against sabaki probes, stay flexible and profit naturally instead of forcing a kill.".into(),
        },
        ChoiceQuestion {
            id: "ch_fg_3d_ko_sense".into(),
            title_zh: "战斗判断：厚味与劫材".into(),
            title_en: "Combat Sense: Thickness & Ko".into(),
            sgf: "(;GM[1]FF[4]SZ[19];B[pd];W[dd];B[pq];W[dp];B[qk];W[fc];B[dj];W[qf];B[qh];W[nc];B[pf];W[qc];B[qd];W[rd];B[re])".into(),
            to_play: Color::White,
            difficulty_kyu: -2.0,
            dimension: AssessmentDimension::Fighting,
            candidates: vec![
                ChoiceCandidate { coord: gtp_coord("S17"), point_loss: 0.0, note_zh: "紧贴做活角上，留足弹性。".into(), note_en: "Secure corner life with maximum flexibility.".into() },
                ChoiceCandidate { coord: gtp_coord("R15"), point_loss: 0.4, note_zh: "反击角部并借用外势。".into(), note_en: "Counter in the corner using outside pressure.".into() },
                ChoiceCandidate { coord: gtp_coord("P17"), point_loss: 1.5, note_zh: "单连太软，被黑棋闷住角。".into(), note_en: "Too passive; allows Black to seal cleanly.".into() },
            ],
            explain_zh: "右上定型中，先计算白棋角部眼位与外围断点，利用弃子与反击换取先手。".into(),
            explain_en: "Balance corner life with outside cutting points, ready to sacrifice lightly for sente.".into(),
        },
        ChoiceQuestion {
            id: "ch_ed_5d_precision".into(),
            title_zh: "高段官子：细棋争先".into(),
            title_en: "High-Dan Yose: Counting & Sente".into(),
            sgf: "(;GM[1]FF[4]SZ[19];B[pd];W[dd];B[pp];W[dp];B[fc];W[cf];B[nc];W[qf];B[qh];W[of];B[nd];W[rd];B[qc];W[qd];B[rc];W[qe];B[re];W[rf];B[pe];W[od])".into(),
            to_play: Color::Black,
            difficulty_kyu: -4.0,
            dimension: AssessmentDimension::Endgame,
            candidates: vec![
                ChoiceCandidate { coord: gtp_coord("P17"), point_loss: 0.0, note_zh: "紧气守住上方厚味，反制白棋。".into(), note_en: "Maintain liberty pressure on top.".into() },
                ChoiceCandidate { coord: gtp_coord("Q18"), point_loss: 0.4, note_zh: "补活角上确保目数领先。".into(), note_en: "Secure corner eyes cleanly.".into() },
                ChoiceCandidate { coord: gtp_coord("P18"), point_loss: 0.8, note_zh: "稳健退让但略亏半目。".into(), note_en: "Safe but slightly passive.".into() },
            ],
            explain_zh: "细棋定型阶段每半目都要核算先手价值，避免无谓的俗手损劫材。".into(),
            explain_en: "In close games, verify exact sente value and avoid wasting ko threats.".into(),
        },
    ]
}

/// One answered item inside Mode A's adaptive exam.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssessmentItemResult {
    pub item_id: String,
    pub is_choice: bool,
    pub dimension: AssessmentDimension,
    pub difficulty_kyu: f64,
    pub score: f64,
    pub point_loss: Option<f64>,
    pub elapsed_secs: f32,
}

/// Mode A Computerized Adaptive Testing (CAT) engine.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdaptiveCatEngine {
    pub theta: Glicko2Rating,
    pub target_count: usize,
    pub plan_is_choice: Vec<bool>,
    pub results: Vec<AssessmentItemResult>,
    pub used_ids: HashSet<String>,
}

impl AdaptiveCatEngine {
    pub fn new(start_kyu: f64, target_count: usize) -> Self {
        let count = target_count.clamp(4, 24);
        let plan_is_choice = (0..count)
            .map(|i| (i + 1) % 3 == 0)
            .collect();
        Self {
            theta: Glicko2Rating {
                rating: kyu_to_glicko_rating(start_kyu),
                rd: 220.0,
                volatility: 0.06,
            },
            target_count: count,
            plan_is_choice,
            results: Vec::new(),
            used_ids: HashSet::new(),
        }
    }

    pub fn current_index(&self) -> usize {
        self.results.len()
    }

    pub fn is_complete(&self) -> bool {
        self.results.len() >= self.target_count
    }

    pub fn next_is_choice(&self) -> bool {
        self.plan_is_choice
            .get(self.results.len())
            .copied()
            .unwrap_or(false)
    }

    pub fn next_target_kyu(&self) -> f64 {
        rating_to_kyu_rank(self.theta.rating)
    }

    pub fn record_result(&mut self, res: AssessmentItemResult) {
        self.used_ids.insert(res.item_id.clone());
        let item_rating = kyu_to_glicko_rating(res.difficulty_kyu);
        let score = res.score.clamp(0.0, 1.0);
        self.theta = self.theta.record_single_match(item_rating, 90.0, score);
        self.results.push(res);
    }

    pub fn finalize(&self, timestamp_ms: u64) -> AssessmentRecord {
        let avg_dim = |pred: fn(AssessmentDimension) -> bool| -> f64 {
            let vals: Vec<f64> = self
                .results
                .iter()
                .filter(|r| pred(r.dimension))
                .map(|r| r.score)
                .collect();
            if vals.is_empty() {
                let all: f64 = if self.results.is_empty() {
                    0.5
                } else {
                    self.results.iter().map(|r| r.score).sum::<f64>() / self.results.len() as f64
                };
                (all * 100.0).clamp(15.0, 98.0)
            } else {
                ((vals.iter().sum::<f64>() / vals.len() as f64) * 100.0).clamp(10.0, 100.0)
            }
        };
        let opening = avg_dim(|d| d == AssessmentDimension::Opening);
        let fighting = avg_dim(|d| matches!(d, AssessmentDimension::Tactics | AssessmentDimension::Fighting));
        let endgame = avg_dim(|d| d == AssessmentDimension::Endgame);
        let whole_board = (opening * 0.55 + fighting * 0.25 + endgame * 0.20).clamp(10.0, 100.0);
        let stability = if self.results.is_empty() {
            50.0
        } else {
            let mean = self.results.iter().map(|r| r.score).sum::<f64>() / self.results.len() as f64;
            let var = self
                .results
                .iter()
                .map(|r| (r.score - mean).powi(2))
                .sum::<f64>()
                / self.results.len() as f64;
            ((1.0 - var.sqrt() * 1.4) * 100.0).clamp(20.0, 98.0)
        };
        let (rank_zh, rank_en, band_zh, band_en) = format_rank_band(self.theta.rating, self.theta.rd);
        let radar = SkillRadarPoint {
            timestamp_ms,
            opening,
            fighting,
            whole_board,
            endgame,
            stability,
            estimated_rank_label: rank_zh.clone(),
        };
        let avg_loss = {
            let losses: Vec<f64> = self.results.iter().filter_map(|r| r.point_loss).collect();
            (!losses.is_empty()).then(|| losses.iter().sum::<f64>() / losses.len() as f64)
        };
        let weaknesses = extract_weaknesses(&radar);
        AssessmentRecord {
            id: format!("exam-{timestamp_ms}"),
            timestamp_ms,
            mode: AssessmentMode::AdaptiveExam,
            rating: self.theta.rating,
            rd: self.theta.rd,
            estimated_rank_zh: rank_zh,
            estimated_rank_en: rank_en,
            band_zh,
            band_en,
            confidence: AssessmentConfidence::from_rd(self.theta.rd),
            sample_count: self.results.len() as u32,
            avg_acpl: avg_loss,
            top1_rate: None,
            blunders_per_100: None,
            radar,
            weaknesses,
            coach_summary: None,
            synced_to_glicko: false,
        }
    }
}

/// One analyzed real game feeding Mode B's batch checkup.
#[derive(Debug, Clone, PartialEq)]
pub struct GameCheckupSample {
    pub game_id: u64,
    pub player_color: Color,
    pub opponent_kyu: Option<f64>,
    pub result_score: Option<f64>,
    pub opening_acpl: Option<f64>,
    pub midgame_acpl: Option<f64>,
    pub endgame_acpl: Option<f64>,
    pub overall_acpl: f64,
    pub top1_rate: f64,
    pub blunders_per_100: f64,
    pub radar: SkillRadarPoint,
}

/// Aggregate 1–10 analyzed real games into a high-confidence `AssessmentRecord`.
pub fn aggregate_batch_checkup(
    samples: &[GameCheckupSample],
    timestamp_ms: u64,
) -> Option<AssessmentRecord> {
    if samples.is_empty() {
        return None;
    }
    let n = samples.len() as f64;
    let avg_acpl = samples.iter().map(|s| s.overall_acpl).sum::<f64>() / n;
    let avg_top1 = samples.iter().map(|s| s.top1_rate).sum::<f64>() / n;
    let avg_blunders = samples.iter().map(|s| s.blunders_per_100).sum::<f64>() / n;

    let acpl_rating = kyu_to_glicko_rating(acpl_to_kyu(avg_acpl));
    let opp_pairs: Vec<(f64, f64)> = samples
        .iter()
        .filter_map(|s| Some((kyu_to_glicko_rating(s.opponent_kyu?), s.result_score?)))
        .collect();
    let final_rating = if !opp_pairs.is_empty() {
        let mut perf = Glicko2Rating {
            rating: acpl_rating,
            rd: 220.0,
            volatility: 0.06,
        };
        for (opp_r, sc) in &opp_pairs {
            perf = perf.record_single_match(*opp_r, 110.0, *sc);
        }
        (acpl_rating * 0.65 + perf.rating * 0.35).clamp(200.0, 2850.0)
    } else {
        acpl_rating.clamp(200.0, 2850.0)
    };
    let rd = (190.0 / n.sqrt()).clamp(55.0, 175.0);
    let (rank_zh, rank_en, band_zh, band_en) = format_rank_band(final_rating, rd);

    let avg_r = |f: fn(&SkillRadarPoint) -> f64| -> f64 {
        (samples.iter().map(|s| f(&s.radar)).sum::<f64>() / n).clamp(0.0, 100.0)
    };
    let radar = SkillRadarPoint {
        timestamp_ms,
        opening: avg_r(|r| r.opening),
        fighting: avg_r(|r| r.fighting),
        whole_board: avg_r(|r| r.whole_board),
        endgame: avg_r(|r| r.endgame),
        stability: avg_r(|r| r.stability),
        estimated_rank_label: rank_zh.clone(),
    };
    let weaknesses = extract_weaknesses(&radar);
    Some(AssessmentRecord {
        id: format!("checkup-{timestamp_ms}"),
        timestamp_ms,
        mode: AssessmentMode::BatchGamesCheckup,
        rating: final_rating,
        rd,
        estimated_rank_zh: rank_zh,
        estimated_rank_en: rank_en,
        band_zh,
        band_en,
        confidence: AssessmentConfidence::from_rd(rd),
        sample_count: samples.len() as u32,
        avg_acpl: Some(avg_acpl),
        top1_rate: Some(avg_top1),
        blunders_per_100: Some(avg_blunders),
        radar,
        weaknesses,
        coach_summary: None,
        synced_to_glicko: false,
    })
}

/// Result of one completed game inside Mode C's dynamic ladder placement match.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlacementRoundResult {
    pub round: u8,
    pub ai_kyu: f64,
    pub human_score: f64,
    pub acpl: Option<f64>,
    pub radar: Option<SkillRadarPoint>,
}

/// Mode C Dynamic Ladder Placement session (`1..=3` games with dynamic AI rank stepping).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlacementSession {
    pub board_size: u8,
    pub total_games: u8,
    pub current_round: u8,
    pub current_ai_kyu: f64,
    pub glicko: Glicko2Rating,
    pub rounds: Vec<PlacementRoundResult>,
    pub completed: bool,
}

impl PlacementSession {
    pub fn new(start_kyu: f64, board_size: u8, total_games: u8) -> Self {
        let clamped_kyu = start_kyu.clamp(-7.0, 20.0);
        Self {
            board_size: match board_size {
                9 | 13 => board_size,
                _ => 19,
            },
            total_games: total_games.clamp(1, 5),
            current_round: 0,
            current_ai_kyu: clamped_kyu,
            glicko: Glicko2Rating {
                rating: kyu_to_glicko_rating(clamped_kyu),
                rd: 220.0,
                volatility: 0.06,
            },
            rounds: Vec::new(),
            completed: false,
        }
    }

    pub fn human_color_for_round(&self) -> Color {
        if self.current_round.is_multiple_of(2) {
            Color::Black
        } else {
            Color::White
        }
    }

    pub fn record_round(
        &mut self,
        human_score: f64,
        acpl: Option<f64>,
        radar: Option<SkillRadarPoint>,
    ) {
        if self.completed {
            return;
        }
        let sc = human_score.clamp(0.0, 1.0);
        let opp_r = kyu_to_glicko_rating(self.current_ai_kyu);
        self.glicko = self.glicko.record_single_match(opp_r, 95.0, sc);
        self.rounds.push(PlacementRoundResult {
            round: self.current_round + 1,
            ai_kyu: self.current_ai_kyu,
            human_score: sc,
            acpl,
            radar,
        });
        let delta_kyu = if sc >= 0.99 {
            if acpl.is_some_and(|a| a < 2.2) {
                -2.5
            } else {
                -1.5
            }
        } else if sc <= 0.01 {
            if acpl.is_some_and(|a| a > 5.0) {
                2.5
            } else {
                1.5
            }
        } else {
            0.0
        };
        self.current_ai_kyu = (self.current_ai_kyu + delta_kyu).clamp(-7.0, 20.0);
        self.current_round = self.current_round.saturating_add(1);
        if self.current_round >= self.total_games {
            self.completed = true;
        }
    }

    pub fn finalize(&self, timestamp_ms: u64) -> AssessmentRecord {
        let acpls: Vec<f64> = self.rounds.iter().filter_map(|r| r.acpl).collect();
        let avg_acpl = (!acpls.is_empty()).then(|| acpls.iter().sum::<f64>() / acpls.len() as f64);
        let final_rating = match avg_acpl {
            Some(a) => (self.glicko.rating * 0.60 + kyu_to_glicko_rating(acpl_to_kyu(a)) * 0.40)
                .clamp(200.0, 2850.0),
            None => self.glicko.rating.clamp(200.0, 2850.0),
        };
        let rd = self.glicko.rd.clamp(65.0, 220.0);
        let (rank_zh, rank_en, band_zh, band_en) = format_rank_band(final_rating, rd);

        let radars: Vec<&SkillRadarPoint> = self
            .rounds
            .iter()
            .filter_map(|r| r.radar.as_ref())
            .collect();
        let radar = if !radars.is_empty() {
            let n = radars.len() as f64;
            let avg = |f: fn(&SkillRadarPoint) -> f64| {
                (radars.iter().map(|r| f(r)).sum::<f64>() / n).clamp(0.0, 100.0)
            };
            SkillRadarPoint {
                timestamp_ms,
                opening: avg(|r| r.opening),
                fighting: avg(|r| r.fighting),
                whole_board: avg(|r| r.whole_board),
                endgame: avg(|r| r.endgame),
                stability: avg(|r| r.stability),
                estimated_rank_label: rank_zh.clone(),
            }
        } else {
            let base = if self.rounds.is_empty() {
                55.0
            } else {
                let wr = self.rounds.iter().map(|r| r.human_score).sum::<f64>()
                    / self.rounds.len() as f64;
                (45.0 + wr * 35.0).clamp(35.0, 85.0)
            };
            SkillRadarPoint {
                timestamp_ms,
                opening: base,
                fighting: base,
                whole_board: base,
                endgame: base,
                stability: base,
                estimated_rank_label: rank_zh.clone(),
            }
        };
        let weaknesses = extract_weaknesses(&radar);
        AssessmentRecord {
            id: format!("place-{timestamp_ms}"),
            timestamp_ms,
            mode: AssessmentMode::PlacementMatch,
            rating: final_rating,
            rd,
            estimated_rank_zh: rank_zh,
            estimated_rank_en: rank_en,
            band_zh,
            band_en,
            confidence: AssessmentConfidence::from_rd(rd),
            sample_count: self.rounds.len() as u32,
            avg_acpl,
            top1_rate: None,
            blunders_per_100: None,
            radar,
            weaknesses,
            coach_summary: None,
            synced_to_glicko: false,
        }
    }
}

/// Persistent assessment report saved inside `PlayerProfile::assessments`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssessmentRecord {
    pub id: String,
    pub timestamp_ms: u64,
    pub mode: AssessmentMode,
    pub rating: f64,
    pub rd: f64,
    pub estimated_rank_zh: String,
    pub estimated_rank_en: String,
    pub band_zh: String,
    pub band_en: String,
    pub confidence: AssessmentConfidence,
    pub sample_count: u32,
    pub avg_acpl: Option<f64>,
    pub top1_rate: Option<f64>,
    pub blunders_per_100: Option<f64>,
    pub radar: SkillRadarPoint,
    pub weaknesses: Vec<AssessmentDimension>,
    #[serde(default)]
    pub coach_summary: Option<String>,
    #[serde(default)]
    pub synced_to_glicko: bool,
}

pub fn extract_weaknesses(radar: &SkillRadarPoint) -> Vec<AssessmentDimension> {
    let mut axes = [
        (AssessmentDimension::Opening, radar.opening),
        (AssessmentDimension::Fighting, radar.fighting),
        (AssessmentDimension::Endgame, radar.endgame),
        (AssessmentDimension::Stability, radar.stability),
    ];
    axes.sort_by(|a, b| a.1.total_cmp(&b.1));
    axes.iter()
        .take(2)
        .filter(|(_, score)| *score < 85.0)
        .map(|(dim, _)| *dim)
        .collect()
}

/// Deterministic offline coaching summary used when Coach LLM is disabled.
pub fn offline_assessment_diagnosis(rec: &AssessmentRecord, zh: bool) -> String {
    let weak_names: Vec<&str> = rec
        .weaknesses
        .iter()
        .map(|d| if zh { d.label_zh() } else { d.label_en() })
        .collect();
    if zh {
        let mut lines = vec![format!(
            "【{}】预估棋力：{}（区间 {}，{}，样本 {} {}）",
            rec.mode.label_zh(),
            rec.estimated_rank_zh,
            rec.band_zh,
            rec.confidence.label_zh(),
            rec.sample_count,
            if rec.mode == AssessmentMode::AdaptiveExam { "题" } else { "局" }
        )];
        if let Some(acpl) = rec.avg_acpl {
            lines.push(format!("平均失误/目损：{acpl:.2} 目"));
        }
        if let Some(top1) = rec.top1_rate {
            lines.push(format!("AI 首选吻合度：{:.1}%", top1 * 100.0));
        }
        if let Some(bl) = rec.blunders_per_100 {
            lines.push(format!("百手大恶手率：{bl:.1} 次/百手"));
        }
        lines.push(format!(
            "五维雷达：布局 {:.0} · 战斗 {:.0} · 大局 {:.0} · 官子 {:.0} · 稳定 {:.0}",
            rec.radar.opening,
            rec.radar.fighting,
            rec.radar.whole_board,
            rec.radar.endgame,
            rec.radar.stability
        ));
        if !weak_names.is_empty() {
            lines.push(format!(
                "优先突破方向：{}。建议针对性练习道场专项题，并复盘近期对局的转折手。",
                weak_names.join("、")
            ));
        } else {
            lines.push("五维发展较为均衡，建议通过高强度实战与复盘继续精进。".into());
        }
        lines.join("\n")
    } else {
        let mut lines = vec![format!(
            "[{}] Estimated Strength: {} (range {}, {}, {} samples)",
            rec.mode.label_en(),
            rec.estimated_rank_en,
            rec.band_en,
            rec.confidence.label_en(),
            rec.sample_count
        )];
        if let Some(acpl) = rec.avg_acpl {
            lines.push(format!("Average point loss: {acpl:.2} pts"));
        }
        if let Some(top1) = rec.top1_rate {
            lines.push(format!("AI Top-1 match: {:.1}%", top1 * 100.0));
        }
        lines.push(format!(
            "5-axis radar: Opening {:.0} · Fighting {:.0} · Whole-board {:.0} · Endgame {:.0} · Stability {:.0}",
            rec.radar.opening,
            rec.radar.fighting,
            rec.radar.whole_board,
            rec.radar.endgame,
            rec.radar.stability
        ));
        if !weak_names.is_empty() {
            lines.push(format!(
                "Focus areas: {}. Practice targeted Dojo problems and review turning points.",
                weak_names.join(", ")
            ));
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sgf::parse_sgf;

    #[test]
    fn rank_parse_and_glicko_inverse_roundtrip() {
        assert_eq!(parse_rank_label_to_kyu("18k"), Some(18.0));
        assert_eq!(parse_rank_label_to_kyu("5级"), Some(5.0));
        assert_eq!(parse_rank_label_to_kyu("1d"), Some(0.0));
        assert_eq!(parse_rank_label_to_kyu("初段"), Some(0.0));
        assert_eq!(parse_rank_label_to_kyu("业余3段"), Some(-2.0));
        assert_eq!(parse_rank_label_to_kyu("9d"), Some(-8.0));
        assert!(parse_rank_label_to_kyu("3p").unwrap() < -8.0);
        assert_eq!(parse_rank_label_to_kyu("入门"), Some(20.0));
        assert_eq!(parse_rank_label_to_kyu("中级"), Some(6.0));
        assert_eq!(parse_rank_label_to_kyu(""), None);

        for kyu in [-8.0, -5.0, -2.0, 0.0, 1.0, 5.0, 10.0, 18.0] {
            let r = kyu_to_glicko_rating(kyu);
            assert!((rating_to_kyu_rank(r) - kyu).abs() < 1e-9);
        }
    }

    #[test]
    fn builtin_choice_questions_parse_and_have_empty_inbounds_candidates() {
        let qs = builtin_choice_questions();
        assert_eq!(qs.len(), 16);
        for q in &qs {
            let tree = parse_sgf(&q.sgf).unwrap_or_else(|e| panic!("{}: {e}", q.id));
            let mut leaf = tree.root;
            while let Some(&next) = tree.node(leaf).children.first() {
                leaf = next;
            }
            let mut board = crate::BoardState::new(tree.board_size);
            board.rebuild_from_path(&tree, leaf).unwrap();
            assert!(!q.candidates.is_empty(), "{} has no candidates", q.id);
            for c in &q.candidates {
                assert!(
                    c.coord.x < tree.board_size.x && c.coord.y < tree.board_size.y,
                    "{} coord out of bounds: {:?}",
                    q.id,
                    c.coord
                );
                assert!(
                    board.at(c.coord).is_none(),
                    "{} candidate {:?} already occupied",
                    q.id,
                    c.coord
                );
            }
        }
    }

    #[test]
    fn cat_engine_converges_and_finalizes() {
        let mut cat = AdaptiveCatEngine::new(5.0, 12);
        let init_r = cat.theta.rating;
        // Perfect answers drive rating significantly upward.
        for i in 0..12 {
            let target = cat.next_target_kyu();
            cat.record_result(AssessmentItemResult {
                item_id: format!("q{i}"),
                is_choice: cat.next_is_choice(),
                dimension: if i % 3 == 0 {
                    AssessmentDimension::Opening
                } else {
                    AssessmentDimension::Tactics
                },
                difficulty_kyu: target,
                score: 1.0,
                point_loss: Some(0.1),
                elapsed_secs: 5.0,
            });
        }
        assert!(cat.is_complete());
        assert!(cat.theta.rating > init_r + 150.0);
        let rec = cat.finalize(1234);
        assert_eq!(rec.mode, AssessmentMode::AdaptiveExam);
        assert_eq!(rec.sample_count, 12);
        assert!(rec.radar.opening > 90.0);
    }

    #[test]
    fn choice_score_and_batch_checkup_and_placement_behave_smoothly() {
        assert_eq!(score_choice_point_loss(0.2), 1.0);
        assert!(score_choice_point_loss(1.5) > 0.6 && score_choice_point_loss(1.5) < 0.9);
        assert!(score_choice_point_loss(4.0) > 0.2 && score_choice_point_loss(4.0) < 0.5);
        assert_eq!(score_choice_point_loss(7.0), 0.0);

        let sample = GameCheckupSample {
            game_id: 1,
            player_color: Color::Black,
            opponent_kyu: Some(-1.0), // 2d
            result_score: Some(1.0),
            opening_acpl: Some(1.2),
            midgame_acpl: Some(1.8),
            endgame_acpl: Some(1.1),
            overall_acpl: 1.4,
            top1_rate: 0.61,
            blunders_per_100: 2.0,
            radar: SkillRadarPoint {
                timestamp_ms: 100,
                opening: 78.0,
                fighting: 62.0,
                whole_board: 75.0,
                endgame: 82.0,
                stability: 70.0,
                estimated_rank_label: "4段".into(),
            },
        };
        let rec = aggregate_batch_checkup(&[sample.clone(), sample], 200).unwrap();
        assert_eq!(rec.mode, AssessmentMode::BatchGamesCheckup);
        assert_eq!(rec.sample_count, 2);
        assert!(rec.rating > 2050.0);
        assert_eq!(rec.weaknesses[0], AssessmentDimension::Fighting);

        let mut pl = PlacementSession::new(5.0, 19, 3);
        let r0 = pl.current_ai_kyu;
        pl.record_round(1.0, Some(1.5), None);
        assert!(pl.current_ai_kyu < r0); // stronger opponent next round
        pl.record_round(0.0, Some(5.5), None);
        pl.record_round(1.0, Some(2.0), None);
        assert!(pl.completed);
        let prec = pl.finalize(300);
        assert_eq!(prec.mode, AssessmentMode::PlacementMatch);
        assert_eq!(prec.sample_count, 3);
        assert!(!offline_assessment_diagnosis(&prec, true).is_empty());
    }
}
