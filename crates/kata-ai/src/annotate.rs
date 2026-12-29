//! 着法标注与五维雷达（docs/research/ZEN_GO_INTEGRATION.md §3.2）。
//!
//! * [`annotate_game`] —— 沿主线逐手分级（妙手 `!!` 到恶手 `??`），妙手额外要求
//!   「引擎首选（父局面候选 order==0）且亏目极小」，防止单看数值误捧随手；
//! * [`find_turning_points`] —— 恶手连续段取首手，供「上一恶手 / 下一恶手」跳转；
//! * [`compute_skill_radar`] —— 布局/战斗/大局/官子/稳定度五维 0–100 分。
//!
//! 全部纯计算、确定性：同样的棋谱与阈值永远得到同样的结果。

use serde::{Deserialize, Serialize};

use kata_core::{Color, GameTree, Lang, NodeId};

use crate::rank::format_rank_label;
use crate::report::GameReport;

/// 着法标注（符号沿用棋评通行记号，label 用传统中国围棋术语）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MoveAnnotation {
    Brilliant,
    Good,
    Inaccuracy,
    Mistake,
    Blunder,
    Normal,
}

impl MoveAnnotation {
    pub fn symbol(self) -> &'static str {
        match self {
            MoveAnnotation::Brilliant => "!!",
            MoveAnnotation::Good => "!",
            MoveAnnotation::Inaccuracy => "?!",
            MoveAnnotation::Mistake => "?",
            MoveAnnotation::Blunder => "??",
            MoveAnnotation::Normal => "",
        }
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            MoveAnnotation::Brilliant => "妙手",
            MoveAnnotation::Good => "好手",
            MoveAnnotation::Inaccuracy => "缓手",
            MoveAnnotation::Mistake => "疑问手",
            MoveAnnotation::Blunder => "恶手",
            MoveAnnotation::Normal => "正常",
        }
    }
}

/// 标注阈值（单位：目 / 胜率小数）。默认值与 [`crate::coach::verdict::hand_verdict`]
/// 同刻度，保证棋盘标记与讲棋语气对同一手给出同一档判定。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnnotationThresholds {
    /// 亏目极小**且**是引擎首选招 → 妙手（双条件，缺一不可）。
    pub brilliant_points_lost: f64,
    pub good_points_lost: f64,
    pub inaccuracy_points_lost: f64,
    pub mistake_points_lost: f64,
    pub blunder_points_lost: f64,
    pub blunder_winrate_drop: f64,
}

impl Default for AnnotationThresholds {
    fn default() -> Self {
        Self {
            brilliant_points_lost: 0.5,
            good_points_lost: 1.0,
            inaccuracy_points_lost: 2.0,
            mistake_points_lost: 5.0,
            blunder_points_lost: 10.0,
            blunder_winrate_drop: 0.15,
        }
    }
}

/// 一手棋的标注结果。`points_lost` / `winrate_drop` 为 `None` 表示该维度无引擎数据。
///
/// serde 手工实现：`kata_core::NodeId` 未实现 serde，此处按其 `usize` 内值序列化
/// （round-trip 后 `node_id` 保持不变）。
#[derive(Debug, Clone)]
pub struct AnnotatedMove {
    pub node_id: NodeId,
    pub depth: usize,
    pub player: Color,
    pub annotation: MoveAnnotation,
    pub points_lost: Option<f64>,
    pub winrate_drop: Option<f64>,
}

impl Serialize for AnnotatedMove {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut s = serializer.serialize_struct("AnnotatedMove", 6)?;
        s.serialize_field("node_id", &self.node_id.0)?;
        s.serialize_field("depth", &self.depth)?;
        s.serialize_field("player", &self.player)?;
        s.serialize_field("annotation", &self.annotation)?;
        s.serialize_field("points_lost", &self.points_lost)?;
        s.serialize_field("winrate_drop", &self.winrate_drop)?;
        s.end()
    }
}

impl<'de> Deserialize<'de> for AnnotatedMove {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Helper {
            node_id: usize,
            depth: usize,
            player: Color,
            annotation: MoveAnnotation,
            points_lost: Option<f64>,
            winrate_drop: Option<f64>,
        }
        let h = Helper::deserialize(deserializer)?;
        Ok(AnnotatedMove {
            node_id: NodeId(h.node_id),
            depth: h.depth,
            player: h.player,
            annotation: h.annotation,
            points_lost: h.points_lost,
            winrate_drop: h.winrate_drop,
        })
    }
}

/// 沿主线（root 沿原始 children[0]，与 report.rs 同口径——教学模式的 auto_undo
/// 重排不改变「实际下的这手」）逐手标注。
///
/// * 无分析的手（`points_lost` 算不出）整手跳过，不硬塞 Normal；
/// * 胜率跌落只设恶手一档：目差正常但胜率崩掉（如劫材误判）也按最重讲；
/// * 妙手双条件：亏目 < `brilliant_points_lost` **且** 落点是父局面引擎首选
///   （候选 order==0）——数值极小但引擎不认的随手只能是 Good。
pub fn annotate_game(tree: &GameTree, thresholds: &AnnotationThresholds) -> Vec<AnnotatedMove> {
    let mut out = Vec::new();
    let mut cur = tree.root;
    while let Some(&first_child) = tree.node(cur).children.first() {
        cur = first_child;
        let node = tree.node(cur);
        let Some(mv) = node.primary_move() else {
            continue;
        };
        let Some(raw_pl) = tree.points_lost(cur) else {
            continue; // 无分析的手跳过
        };
        let pl = raw_pl.max(0.0);
        let parent_id = node.parent.expect("mainline child has a parent");
        let wr = winrate_drop_between(tree, parent_id, cur, mv.player);
        let annotation = if pl >= thresholds.blunder_points_lost
            || wr.unwrap_or(0.0) >= thresholds.blunder_winrate_drop
        {
            MoveAnnotation::Blunder
        } else if pl >= thresholds.mistake_points_lost {
            MoveAnnotation::Mistake
        } else if pl >= thresholds.inaccuracy_points_lost {
            MoveAnnotation::Inaccuracy
        } else if pl < thresholds.brilliant_points_lost
            && is_engine_top_pick(tree, parent_id, &mv.to_gtp())
        {
            MoveAnnotation::Brilliant
        } else if pl < thresholds.good_points_lost {
            MoveAnnotation::Good
        } else {
            MoveAnnotation::Normal
        };
        out.push(AnnotatedMove {
            node_id: cur,
            depth: node.depth,
            player: mv.player,
            annotation,
            points_lost: Some(raw_pl),
            winrate_drop: wr,
        });
    }
    out
}

/// 父局面（落子前）与子局面（落子后）的胜率差（按行棋方视角，跌落为正）。
///
/// KataGo 根信息的 `winrate` 恒为黑方视角（`reportPlayer = BLACK`），与
/// `tree.points_lost` 同口径：`player.sign() * (parent_wr - child_wr)`。
/// 任一端无分析返回 `None`。
fn winrate_drop_between(
    tree: &GameTree,
    parent_id: NodeId,
    child_id: NodeId,
    player: Color,
) -> Option<f64> {
    let parent_wr = tree.node(parent_id).analysis.winrate()?;
    let child_wr = tree.node(child_id).analysis.winrate()?;
    Some(player.sign() * (parent_wr - child_wr))
}

/// 落点是否为父局面引擎首选（零拷贝检查 order==0，避免克隆整张候选表与 PV）。
fn is_engine_top_pick(tree: &GameTree, parent_id: NodeId, played_gtp: &str) -> bool {
    let analysis = &tree.node(parent_id).analysis;
    if analysis.root.is_none() {
        return false;
    }
    if analysis.moves.is_empty() {
        return analysis
            .policy_best_gtp(tree.board_size)
            .as_deref()
            .unwrap_or("pass")
            == played_gtp;
    }
    analysis
        .moves
        .values()
        .any(|m| m.order == 0 && m.move_gtp == played_gtp)
}

/// 标注为疑问手/恶手的**连续段**，各取首手的 node_id（「上一恶手/下一恶手」跳转
/// 的锚点；连续恶手算一个转折点，不逐手跳）。
pub fn find_turning_points(annotated: &[AnnotatedMove]) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut in_run = false;
    for am in annotated {
        let bad = matches!(
            am.annotation,
            MoveAnnotation::Mistake | MoveAnnotation::Blunder
        );
        if bad && !in_run {
            out.push(am.node_id);
        }
        in_run = bad;
    }
    out
}

/// 五维棋力雷达（各维 clamp 到 0.0..=100.0）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkillRadar {
    pub opening: f64,
    pub fighting: f64,
    pub whole_board: f64,
    pub endgame: f64,
    pub stability: f64,
    pub estimated_rank_label: String,
}

/// 由复盘报告 + 着法标注计算某一方的五维雷达。
///
/// 公式（确定性，无随机成分，每步都可直接复算）：
///
/// * **阶段分区**：与 [`crate::report::depth_filter_from_fractions`] 同口径的
///   0.14 / 0.4 比例。
///   本函数签名拿不到棋盘尺寸，改用该方标注中出现的**最大手深 D** 做面积代理
///   （一手一深，D 与面积同量级，分区比例保持一致）：
///   `depth < ceil(0.14·D)` 为布局，`depth ≥ ceil(0.4·D)` 为官子，中间为中盘。
///   该阶段一手都没有时退回全盘均值（好棋手不因阶段无手而掉分）。
/// * **基础曲线**：`100 · 0.75^loss`——与 report.rs 的 accuracy 同一条曲线，
///   雷达分与复盘精度可直接对照。
/// * **布局/官子**：该阶段平均亏目过基础曲线。
/// * **战斗**：中盘亏目曲线与「疑问手+恶手中盘密度」各半权——中盘崩一手对
///   战斗维的杀伤比均值更直观。
/// * **大局**：引擎一致率（top_move_matches / num_moves，缺数据按 0.5）与
///   accuracy 曲线六四开——既看「跟不跟得上引擎」，也看「整体亏不亏目」。
/// * **稳定度**：失目波动 `max − mean` 过基础曲线——均值低但偶发大崩的
///   「过山车型」在此维暴露。
/// * 一手都没有（num_moves == 0）时五维取中性值 50。
/// * `estimated_rank_label`：report 侧估算段位经 [`format_rank_label`] 转中文
///   （`Lang::ZhCn`，输出形如「5段」「1级」；无估算时为「-」）。
pub fn compute_skill_radar(
    report: &GameReport,
    player: Color,
    annotations: &[AnnotatedMove],
) -> SkillRadar {
    let stats = match player {
        Color::Black => &report.black,
        Color::White => &report.white,
    };
    let label = format_rank_label(stats.estimated_rank.unwrap_or(f64::NAN), Lang::ZhCn);
    if stats.num_moves == 0 {
        return SkillRadar {
            opening: 50.0,
            fighting: 50.0,
            whole_board: 50.0,
            endgame: 50.0,
            stability: 50.0,
            estimated_rank_label: label,
        };
    }
    let overall = accuracy_curve(stats.mean_point_loss);
    let agreement = stats.top_move_matches as f64 / stats.num_moves as f64;

    let own: Vec<&AnnotatedMove> = annotations.iter().filter(|a| a.player == player).collect();
    let max_depth = own.iter().map(|a| a.depth).max().unwrap_or(0);
    let (opening_hi, endgame_lo) = phase_bounds(max_depth);

    let opening = mean_loss_in(&own, 0, opening_hi).map_or(overall, accuracy_curve);
    let endgame = mean_loss_in(&own, endgame_lo, usize::MAX).map_or(overall, accuracy_curve);
    let mid_total = own
        .iter()
        .filter(|a| a.depth >= opening_hi && a.depth < endgame_lo)
        .count();
    let fighting = match (mean_loss_in(&own, opening_hi, endgame_lo), mid_total) {
        (Some(ml), n) if n > 0 => {
            let mid_bad = own
                .iter()
                .filter(|a| {
                    a.depth >= opening_hi
                        && a.depth < endgame_lo
                        && matches!(
                            a.annotation,
                            MoveAnnotation::Mistake | MoveAnnotation::Blunder
                        )
                })
                .count();
            let density = mid_bad as f64 / n as f64;
            0.5 * accuracy_curve(ml) + 0.5 * 100.0 * (1.0 - density)
        }
        _ => overall,
    };
    let whole_board = 100.0 * (0.6 * agreement + 0.4 * overall / 100.0);
    let volatility = (stats.max_point_loss - stats.mean_point_loss).max(0.0);
    let stability = accuracy_curve(volatility);

    SkillRadar {
        opening: opening.clamp(0.0, 100.0),
        fighting: fighting.clamp(0.0, 100.0),
        whole_board: whole_board.clamp(0.0, 100.0),
        endgame: endgame.clamp(0.0, 100.0),
        stability: stability.clamp(0.0, 100.0),
        estimated_rank_label: label,
    }
}

/// 基础评分曲线：`100 · 0.75^loss`（与 report.rs 的 accuracy 同源）。
fn accuracy_curve(mean_loss: f64) -> f64 {
    100.0 * 0.75f64.powf(mean_loss.max(0.0))
}

/// 阶段分区（0.14 / 0.4 比例，以最大手深 D 为棋盘面积代理）。
fn phase_bounds(max_depth: usize) -> (usize, usize) {
    let d = max_depth as f64;
    ((0.14 * d).ceil() as usize, (0.4 * d).ceil() as usize)
}

/// `depth ∈ [lo, hi)` 的手平均亏目（无一手返回 `None`）。
fn mean_loss_in(own: &[&AnnotatedMove], lo: usize, hi: usize) -> Option<f64> {
    let losses: Vec<f64> = own
        .iter()
        .filter(|a| a.depth >= lo && a.depth < hi)
        .filter_map(|a| a.points_lost.map(|pl| pl.max(0.0)))
        .collect();
    if losses.is_empty() {
        None
    } else {
        Some(losses.iter().sum::<f64>() / losses.len() as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::generate_game_report;
    use crate::strategies::testkit;
    use kata_core::{Game, Move};

    const THRESHOLDS: &[f64] = &[12.0, 6.0, 3.0, 1.5, 0.5, 0.0];

    /// 一手计划：落点、按行棋方计的亏目、是否引擎首选、子局面胜率。
    struct Planned {
        x: u8,
        y: u8,
        loss: f64,
        top_pick: bool,
        child_wr: f64,
        analyzed: bool,
    }

    fn planned(x: u8, y: u8, loss: f64, top_pick: bool) -> Planned {
        Planned {
            x,
            y,
            loss,
            top_pick,
            child_wr: 0.5,
            analyzed: true,
        }
    }

    /// 造一盘按计划亏目的棋：黑先，逐手落子并给父子两端分析。
    /// 分数链从 0 起：黑 pl = parent − child，白 pl = −(parent − child)。
    fn build_game(moves: &[Planned]) -> Game {
        let mut game = testkit::game(9);
        let mut score = 0.0f64; // 黑方视角 score lead
        let mut parent_wr = 0.5f64;
        for (i, m) in moves.iter().enumerate() {
            let parent = game.current;
            let player = if i % 2 == 0 {
                Color::Black
            } else {
                Color::White
            };
            let gtp = Move::play(player, m.x, m.y).to_gtp();
            let top_gtp = if m.top_pick {
                gtp.clone()
            } else {
                "T19".to_string()
            };
            let cands = vec![
                testkit::move_info(&top_gtp, 0, score, parent_wr, 60, 0.6, None),
                testkit::move_info(
                    &gtp,
                    if m.top_pick { 1 } else { 2 },
                    score,
                    parent_wr,
                    30,
                    0.3,
                    None,
                ),
            ];
            if m.analyzed {
                testkit::set_analysis(
                    &mut game,
                    parent,
                    testkit::root_info(score, parent_wr, 100),
                    cands,
                );
            }
            let nid = testkit::play(&mut game, m.x, m.y);
            score = match player {
                Color::Black => score - m.loss,
                Color::White => score + m.loss,
            };
            if m.analyzed {
                testkit::set_analysis(
                    &mut game,
                    nid,
                    testkit::root_info(score, m.child_wr, 100),
                    vec![testkit::move_info(
                        "A1", 0, score, m.child_wr, 50, 0.5, None,
                    )],
                );
            }
            parent_wr = m.child_wr;
        }
        game.set_current_node(game.tree.root).expect("jump to root");
        game
    }

    #[test]
    fn symbols_and_labels() {
        assert_eq!(MoveAnnotation::Brilliant.symbol(), "!!");
        assert_eq!(MoveAnnotation::Good.symbol(), "!");
        assert_eq!(MoveAnnotation::Inaccuracy.symbol(), "?!");
        assert_eq!(MoveAnnotation::Mistake.symbol(), "?");
        assert_eq!(MoveAnnotation::Blunder.symbol(), "??");
        assert_eq!(MoveAnnotation::Normal.symbol(), "");
        assert_eq!(MoveAnnotation::Brilliant.label_zh(), "妙手");
        assert_eq!(MoveAnnotation::Good.label_zh(), "好手");
        assert_eq!(MoveAnnotation::Inaccuracy.label_zh(), "缓手");
        assert_eq!(MoveAnnotation::Mistake.label_zh(), "疑问手");
        assert_eq!(MoveAnnotation::Blunder.label_zh(), "恶手");
        assert_eq!(MoveAnnotation::Normal.label_zh(), "正常");
    }

    #[test]
    fn default_thresholds_match_verdict_scale() {
        let t = AnnotationThresholds::default();
        assert_eq!(t.brilliant_points_lost, 0.5);
        assert_eq!(t.good_points_lost, 1.0);
        assert_eq!(t.inaccuracy_points_lost, 2.0);
        assert_eq!(t.mistake_points_lost, 5.0);
        assert_eq!(t.blunder_points_lost, 10.0);
        assert_eq!(t.blunder_winrate_drop, 0.15);
    }

    #[test]
    fn grading_by_points_lost() {
        let game = build_game(&[
            planned(2, 2, 0.3, true),   // B 妙手：亏目极小 + 引擎首选
            planned(6, 2, 0.3, false),  // W 亏目极小但不是首选 → 好手
            planned(2, 6, 0.8, true),   // B 好手（0.8 ≥ 0.5 不满足妙手）
            planned(6, 6, 3.0, false),  // W 缓手
            planned(4, 2, 7.0, false),  // B 疑问手
            planned(4, 6, 15.0, false), // W 恶手
        ]);
        let annotated = annotate_game(&game.tree, &AnnotationThresholds::default());
        assert_eq!(annotated.len(), 6);
        let got: Vec<MoveAnnotation> = annotated.iter().map(|a| a.annotation).collect();
        assert_eq!(
            got,
            vec![
                MoveAnnotation::Brilliant,
                MoveAnnotation::Good,
                MoveAnnotation::Good,
                MoveAnnotation::Inaccuracy,
                MoveAnnotation::Mistake,
                MoveAnnotation::Blunder,
            ]
        );
        // 数值与深度按节点记录
        assert!((annotated[0].points_lost.unwrap() - 0.3).abs() < 1e-9);
        assert_eq!(annotated[0].depth, 1);
        assert_eq!(annotated[0].player, Color::Black);
        assert_eq!(annotated[1].player, Color::White);
    }

    #[test]
    fn normal_band_between_good_and_inaccuracy() {
        let game = build_game(&[planned(2, 2, 1.5, false)]);
        let annotated = annotate_game(&game.tree, &AnnotationThresholds::default());
        assert_eq!(annotated[0].annotation, MoveAnnotation::Normal);
    }

    #[test]
    fn winrate_collapse_is_blunder_even_with_small_loss() {
        let mut plan = planned(4, 4, 0.3, true);
        plan.child_wr = 0.2; // 黑方视角 0.5 → 0.2：黑方胜率跌落 0.3
        let game = build_game(&[plan]);
        let annotated = annotate_game(&game.tree, &AnnotationThresholds::default());
        assert_eq!(annotated[0].annotation, MoveAnnotation::Blunder);
        assert!((annotated[0].winrate_drop.unwrap() - 0.3).abs() < 1e-9);
    }

    #[test]
    fn steady_non_even_winrate_is_not_blunder() {
        // 黑方视角持续 0.62 → 0.62：不能因为视角误翻被判恶手
        // （注：build_game 上一手子分析留有占位的 order==0 "A1"，故此手可能落在 Good 或 Brilliant）
        let mut m1 = planned(2, 2, 0.2, true);
        m1.child_wr = 0.62;
        let mut m2 = planned(6, 6, 0.2, true);
        m2.child_wr = 0.62;
        let game = build_game(&[m1, m2]);
        let annotated = annotate_game(&game.tree, &AnnotationThresholds::default());
        assert_ne!(annotated[1].annotation, MoveAnnotation::Blunder);
        assert!(matches!(
            annotated[1].annotation,
            MoveAnnotation::Good | MoveAnnotation::Brilliant
        ));
        assert!(annotated[1].winrate_drop.unwrap().abs() < 1e-9);
    }

    #[test]
    fn nodes_without_analysis_are_skipped() {
        // 最后一手无分析 → 该手被跳过，不影响前面两手
        let mut m3 = planned(4, 6, 7.0, false);
        m3.analyzed = false;
        let game = build_game(&[planned(2, 2, 3.0, false), planned(6, 6, 4.0, false), m3]);
        let annotated = annotate_game(&game.tree, &AnnotationThresholds::default());
        assert_eq!(annotated.len(), 2);

        // 第一手无分析（root 无分数）→ 第一手被跳过；第二手照常标注
        let mut m1 = planned(2, 2, 3.0, false);
        m1.analyzed = false;
        let game = build_game(&[m1, planned(6, 6, 4.0, false)]);
        let annotated = annotate_game(&game.tree, &AnnotationThresholds::default());
        assert_eq!(annotated.len(), 1);
        assert_eq!(annotated[0].node_id, NodeId(2));
    }

    #[test]
    fn turning_points_merge_consecutive_bad_moves() {
        let game = build_game(&[
            planned(2, 2, 7.0, false),  // B 疑问手 ┐
            planned(6, 2, 15.0, false), // W 恶手   ┘ 连续段 1
            planned(2, 6, 0.3, true),   // B 妙手
            planned(6, 6, 0.3, true),   // W 好手
            planned(4, 2, 5.0, false),  // B 疑问手 ─ 段 2（单手）
        ]);
        let annotated = annotate_game(&game.tree, &AnnotationThresholds::default());
        let tps = find_turning_points(&annotated);
        assert_eq!(tps.len(), 2);
        assert_eq!(tps[0], annotated[0].node_id);
        assert_eq!(tps[1], annotated[4].node_id);
        // 无恶手则无转折点
        let clean = build_game(&[planned(2, 2, 0.3, true), planned(6, 6, 0.3, true)]);
        let ann = annotate_game(&clean.tree, &AnnotationThresholds::default());
        assert!(find_turning_points(&ann).is_empty());
    }

    #[test]
    fn radar_bounds_and_good_player_outranks_collapsing_one() {
        // 黑：6 手全部引擎首选、亏 0.2 目；白：5 手亏 8 目 + 1 手亏 20 目。
        // 12 个落点互不重叠（黑白各自一组固定坐标）。
        let mut plans = Vec::new();
        let black_spots = [(2, 2), (2, 6), (4, 2), (4, 6), (6, 2), (6, 6)];
        let white_spots = [(1, 1), (1, 7), (3, 1), (3, 7), (5, 1), (5, 7)];
        for (i, &(bx, by)) in black_spots.iter().enumerate() {
            plans.push(planned(bx, by, 0.2, true));
            let loss = if i == 5 { 20.0 } else { 8.0 };
            plans.push(planned(white_spots[i].0, white_spots[i].1, loss, false));
        }
        let game = build_game(&plans);
        let annotated = annotate_game(&game.tree, &AnnotationThresholds::default());
        let report = generate_game_report(&game, THRESHOLDS, None);
        assert_eq!(report.black.num_moves, 6);
        assert_eq!(report.white.num_moves, 6);

        let rb = compute_skill_radar(&report, Color::Black, &annotated);
        let rw = compute_skill_radar(&report, Color::White, &annotated);
        for (name, b, w) in [
            ("opening", rb.opening, rw.opening),
            ("fighting", rb.fighting, rw.fighting),
            ("whole_board", rb.whole_board, rw.whole_board),
            ("endgame", rb.endgame, rw.endgame),
            ("stability", rb.stability, rw.stability),
        ] {
            assert!((0.0..=100.0).contains(&b), "black {name} out of range: {b}");
            assert!((0.0..=100.0).contains(&w), "white {name} out of range: {w}");
            assert!(b > w, "{name}: good player {b} should beat collapsing {w}");
        }
        let sum_b = rb.opening + rb.fighting + rb.whole_board + rb.endgame + rb.stability;
        let sum_w = rw.opening + rw.fighting + rw.whole_board + rw.endgame + rw.stability;
        assert!(sum_b > sum_w);
        assert!(!rb.estimated_rank_label.is_empty());
        assert!(!rw.estimated_rank_label.is_empty());
    }

    #[test]
    fn radar_empty_game_is_neutral() {
        let game = testkit::game(9);
        let report = generate_game_report(&game, THRESHOLDS, None);
        let radar = compute_skill_radar(&report, Color::Black, &[]);
        assert_eq!(radar.opening, 50.0);
        assert_eq!(radar.fighting, 50.0);
        assert_eq!(radar.whole_board, 50.0);
        assert_eq!(radar.endgame, 50.0);
        assert_eq!(radar.stability, 50.0);
        assert_eq!(radar.estimated_rank_label, "-");
    }
}
