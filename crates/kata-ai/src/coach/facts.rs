//! 程序计算的「核对过的事实」——讲棋防幻觉的第一道闸。
//!
//! RapaceGo v7 实测教训（`.ref/RapaceGo/renderer/app.js:8060-8140`）：让 7B 模型自己读
//! 19×19 矩阵判断「这一手挨着谁」，它读不准就凭棋局感瞎编（空角说成「碰」、四个角
//! 都空说成「都有子力」）。所以落点术语、接触关系、四角子数全部由本模块算好，
//! prompt 只让它顺着事实讲道理。
//!
//! 传统中国围棋术语口径：星位/小目/三三/高目/目外/边星/中腹。

use kata_core::{BoardSize, Color, Coord, Move};
use serde::{Deserialize, Serialize};

/// 落点所在的棋盘大区（角 / 边 / 中腹）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BoardRegion {
    BottomLeftCorner,
    TopLeftCorner,
    BottomRightCorner,
    TopRightCorner,
    LeftSide,
    RightSide,
    TopSide,
    BottomSide,
    Center,
}

impl BoardRegion {
    pub fn label_zh(self) -> &'static str {
        match self {
            BoardRegion::BottomLeftCorner => "左下角",
            BoardRegion::TopLeftCorner => "左上角",
            BoardRegion::BottomRightCorner => "右下角",
            BoardRegion::TopRightCorner => "右上角",
            BoardRegion::LeftSide => "左边",
            BoardRegion::RightSide => "右边",
            BoardRegion::TopSide => "上边",
            BoardRegion::BottomSide => "下边",
            BoardRegion::Center => "中腹",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            BoardRegion::BottomLeftCorner => "bottom-left corner",
            BoardRegion::TopLeftCorner => "top-left corner",
            BoardRegion::BottomRightCorner => "bottom-right corner",
            BoardRegion::TopRightCorner => "top-right corner",
            BoardRegion::LeftSide => "left side",
            BoardRegion::RightSide => "right side",
            BoardRegion::TopSide => "top side",
            BoardRegion::BottomSide => "bottom side",
            BoardRegion::Center => "center",
        }
    }
}

/// 按棋盘尺寸缩放的大区判定（19 路距边 ≤5 线算角/边，9 路 ≤3，13 路 ≤4）。
pub fn board_region(size: BoardSize, coord: Coord) -> BoardRegion {
    let thresh = (size.x.min(size.y) / 3).clamp(2, 5);
    let is_left = coord.x < thresh;
    let is_right = size.x.saturating_sub(coord.x) <= thresh;
    let is_bottom = coord.y < thresh;
    let is_top = size.y.saturating_sub(coord.y) <= thresh;
    match (is_left, is_right, is_bottom, is_top) {
        (true, false, true, false) => BoardRegion::BottomLeftCorner,
        (true, false, false, true) => BoardRegion::TopLeftCorner,
        (false, true, true, false) => BoardRegion::BottomRightCorner,
        (false, true, false, true) => BoardRegion::TopRightCorner,
        (true, false, _, _) => BoardRegion::LeftSide,
        (false, true, _, _) => BoardRegion::RightSide,
        (_, _, false, true) => BoardRegion::TopSide,
        (_, _, true, false) => BoardRegion::BottomSide,
        _ => BoardRegion::Center,
    }
}

/// 对局阶段（传统中国围棋术语：布局 / 中盘 / 官子）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GamePhase {
    Opening,
    MiddleGame,
    Endgame,
}

impl GamePhase {
    pub fn label_zh(self) -> &'static str {
        match self {
            GamePhase::Opening => "布局",
            GamePhase::MiddleGame => "中盘",
            GamePhase::Endgame => "官子",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            GamePhase::Opening => "opening",
            GamePhase::MiddleGame => "middle game",
            GamePhase::Endgame => "endgame",
        }
    }
}

/// 按棋盘面积比例划分对局阶段（19×19：≤45 布局，46..=170 中盘，>170 官子）。
pub fn game_phase(size: BoardSize, move_number: usize) -> GamePhase {
    let scale = (size.x as f64 * size.y as f64) / 361.0;
    let opening_end = (45.0 * scale).round().max(1.0) as usize;
    let middle_end = (170.0 * scale).round().max((opening_end + 1) as f64) as usize;
    if move_number <= opening_end {
        GamePhase::Opening
    } else if move_number <= middle_end {
        GamePhase::MiddleGame
    } else {
        GamePhase::Endgame
    }
}

/// 落点在棋盘上的位置分类（按距最近边的 1 起算线数）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PositionKind {
    Star,
    Komoku,
    SanSan,
    Takamoku,
    Mokuhazushi,
    SideStar,
    Line(u8),
    Center,
}

impl PositionKind {
    /// 机器可读标识：`"star"` / `"komoku"` / `"san-san"` / `"takamoku"` /
    /// `"mokuhazushi"` / `"side-star"` / `"line-N"` / `"center"`。
    pub fn as_str(self) -> String {
        match self {
            PositionKind::Star => "star".to_string(),
            PositionKind::Komoku => "komoku".to_string(),
            PositionKind::SanSan => "san-san".to_string(),
            PositionKind::Takamoku => "takamoku".to_string(),
            PositionKind::Mokuhazushi => "mokuhazushi".to_string(),
            PositionKind::SideStar => "side-star".to_string(),
            PositionKind::Line(n) => format!("line-{n}"),
            PositionKind::Center => "center".to_string(),
        }
    }

    /// 传统中国围棋术语：星位/小目/三三/高目/目外/边星/N 线/中腹。
    pub fn label_zh(self) -> String {
        match self {
            PositionKind::Star => "星位".to_string(),
            PositionKind::Komoku => "小目".to_string(),
            PositionKind::SanSan => "三三".to_string(),
            PositionKind::Takamoku => "高目".to_string(),
            PositionKind::Mokuhazushi => "目外".to_string(),
            PositionKind::SideStar => "边星".to_string(),
            PositionKind::Line(n) => format!("{n} 线"),
            PositionKind::Center => "中腹".to_string(),
        }
    }

    pub fn label_en(self) -> String {
        match self {
            PositionKind::Star => "Star point".to_string(),
            PositionKind::Komoku => "Komoku".to_string(),
            PositionKind::SanSan => "3-3 point".to_string(),
            PositionKind::Takamoku => "Takamoku".to_string(),
            PositionKind::Mokuhazushi => "Mokuhazushi".to_string(),
            PositionKind::SideStar => "Side star".to_string(),
            PositionKind::Line(n) => format!("Line {n}"),
            PositionKind::Center => "Center".to_string(),
        }
    }

    pub fn label(self, lang: kata_core::Lang) -> String {
        match lang {
            kata_core::Lang::ZhCn | kata_core::Lang::ZhTw => self.label_zh(),
            _ => self.label_en(),
        }
    }
}

/// 落点八邻（含对角线）的接触事实。计数相对 `color`（行棋方）：
/// `own_adjacent` 是己方子数，`enemy_adjacent` 是对方子数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TouchFacts {
    pub own_adjacent: u8,
    pub enemy_adjacent: u8,
    /// 落点所在的 4×4 角区内双方均无子（落点不在任何角区时为 false）。
    pub empty_corner: bool,
}

impl TouchFacts {
    /// 接触事实的中文描述（进 prompt 用）。空接时明确写出「未碰未挨」，
    /// 代替在规矩里罗列禁词（防幻觉纪律：不把禁词当例句喂给模型）。
    pub fn describe_zh(&self) -> String {
        if self.own_adjacent == 0 && self.enemy_adjacent == 0 {
            return "四周八格内没有任何棋子，未碰未挨".to_string();
        }
        format!(
            "四周八格内有己方 {} 子、对方 {} 子",
            self.own_adjacent, self.enemy_adjacent
        )
    }
}

/// 一个 4×4 角区内的黑白子数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CornerCount {
    pub black: u32,
    pub white: u32,
}

/// 四个角的 4×4 子数，顺序固定 `[SW, NW, SE, NE]`
/// （(0,0)=左下 A1 坐标系：SW=左下、NW=左上、SE=右下、NE=右上）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CornerFacts {
    pub corners: [CornerCount; 4],
}

impl CornerFacts {
    pub const SW: usize = 0;
    pub const NW: usize = 1;
    pub const SE: usize = 2;
    pub const NE: usize = 3;

    /// 四角子数的中文描述，例如
    /// `左下 黑0白0 · 左上 黑1白0 · 右下 黑0白2 · 右上 黑0白0`。
    pub fn describe_zh(&self) -> String {
        const NAMES: [&str; 4] = ["左下", "左上", "右下", "右上"];
        let parts: Vec<String> = self
            .corners
            .iter()
            .zip(NAMES)
            .map(|(c, name)| format!("{name} 黑{}白{}", c.black, c.white))
            .collect();
        parts.join(" · ")
    }
}

/// 一条「核对过的事实」：一个落点的位置术语、接触关系与全局角区概况。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoachMoveFacts {
    pub coord: Coord,
    pub gtp: String,
    pub position_kind: PositionKind,
    pub touch_facts: TouchFacts,
    pub corner_facts: CornerFacts,
    pub is_empty_corner: bool,
}

impl CoachMoveFacts {
    /// 整段事实的中文描述（进 prompt 的「核对过的事实」段）。
    pub fn describe_zh(&self) -> String {
        let mut out = format!("落点 {}，位置：{}", self.gtp, self.position_kind.label_zh());
        out.push('；');
        out.push_str(&self.touch_facts.describe_zh());
        out.push('；');
        if self.is_empty_corner {
            out.push_str("所在角的 4×4 区双方均无子，是空角；");
        }
        out.push_str(&format!(
            "四个角（每个角 4×4 格）里的子数：{}。",
            self.corner_facts.describe_zh()
        ));
        out
    }
}

/// 落点分类：dx/dy 为距最近竖边/横边的 1 起算距离（对称无序对）。
///
/// * `{4,4}` 星位、`{3,4}` 小目、`{3,3}` 三三、`{4,5}` 高目、`{3,5}` 目外；
/// * 恰一轴在中线（`x==(nx-1)/2` 或 `y==(ny-1)/2`）且另一轴为 3/4 线 → 边星；
/// * 两轴都在中线 → 中腹；
/// * 其余 → `Line(min(dx,dy))`。
pub fn position_kind(size: BoardSize, coord: Coord) -> PositionKind {
    let dx = (coord.x + 1).min(size.x - coord.x); // 1 起算距左/右竖边
    let dy = (coord.y + 1).min(size.y - coord.y); // 1 起算距下/上横边
    let pair = (dx.min(dy), dx.max(dy)); // 无序对
    match pair {
        (3, 3) => PositionKind::SanSan,
        (3, 4) => PositionKind::Komoku,
        (4, 4) => PositionKind::Star,
        (4, 5) => PositionKind::Takamoku,
        (3, 5) => PositionKind::Mokuhazushi,
        _ => {
            let on_center_x = coord.x == (size.x - 1) / 2;
            let on_center_y = coord.y == (size.y - 1) / 2;
            let other = if on_center_x { dy } else { dx };
            match (on_center_x, on_center_y) {
                (true, true) => PositionKind::Center,
                (true, false) | (false, true) if other == 3 || other == 4 => PositionKind::SideStar,
                _ => PositionKind::Line(dx.min(dy)),
            }
        }
    }
}

/// 八邻（含对角）己方/敌方子计数；`empty_corner` 为落点所在 4×4 角区（含落点自身）
/// 双方均无子。落点不在任何角区时 `empty_corner = false`。
pub fn touch_facts(board: &kata_core::BoardState, coord: Coord, color: Color) -> TouchFacts {
    let mut own = 0u8;
    let mut enemy = 0u8;
    for dy in [-1i32, 0, 1] {
        for dx in [-1i32, 0, 1] {
            if dx == 0 && dy == 0 {
                continue;
            }
            let nx = coord.x as i32 + dx;
            let ny = coord.y as i32 + dy;
            if nx < 0 || ny < 0 || nx >= board.size.x as i32 || ny >= board.size.y as i32 {
                continue;
            }
            match board.at(Coord::new(nx as u8, ny as u8)) {
                Some(c) if c == color => own += 1,
                Some(_) => enemy += 1,
                None => {}
            }
        }
    }
    let empty_corner = corner_region_of(board.size, coord)
        .map(|(rx, ry)| region_empty(board, rx, ry))
        .unwrap_or(false);
    TouchFacts {
        own_adjacent: own,
        enemy_adjacent: enemy,
        empty_corner,
    }
}

/// 四个角各 4×4 区的黑白子数，顺序 `[SW, NW, SE, NE]`。
pub fn corner_facts(board: &kata_core::BoardState) -> CornerFacts {
    let s = board.size;
    let w = s.x as i32;
    let h = s.y as i32;
    let near = 4i32.min(w.min(h));
    let regions = [
        (0, 0),               // SW 左下
        (0, h - near),        // NW 左上
        (w - near, 0),        // SE 右下
        (w - near, h - near), // NE 右上
    ];
    let mut corners = [CornerCount { black: 0, white: 0 }; 4];
    for (slot, &(rx, ry)) in regions.iter().enumerate() {
        for y in ry..ry + near {
            for x in rx..rx + near {
                match board.at(Coord::new(x as u8, y as u8)) {
                    Some(Color::Black) => corners[slot].black += 1,
                    Some(Color::White) => corners[slot].white += 1,
                    None => {}
                }
            }
        }
    }
    CornerFacts { corners }
}

/// 汇总一个落点的全部核对事实。
pub fn compute_move_facts(
    board: &kata_core::BoardState,
    size: BoardSize,
    coord: Coord,
    color: Color,
) -> CoachMoveFacts {
    let touch = touch_facts(board, coord, color);
    CoachMoveFacts {
        coord,
        gtp: Move::play(color, coord.x, coord.y).to_gtp(),
        position_kind: position_kind(size, coord),
        is_empty_corner: touch.empty_corner,
        touch_facts: touch,
        corner_facts: corner_facts(board),
    }
}

/// 落点所属的 4×4 角区左下角（0 起算）。不在任何角区时返回 `None`。
fn corner_region_of(size: BoardSize, coord: Coord) -> Option<(i32, i32)> {
    let near_x = 4i32.min(size.x as i32);
    let near_y = 4i32.min(size.y as i32);
    let x = coord.x as i32;
    let y = coord.y as i32;
    let left = x < near_x;
    let right = x >= size.x as i32 - near_x;
    let bottom = y < near_y;
    let top = y >= size.y as i32 - near_y;
    match (left, right, bottom, top) {
        (true, _, true, _) => Some((0, 0)),
        (true, _, _, true) => Some((0, size.y as i32 - near_y)),
        (_, true, true, _) => Some((size.x as i32 - near_x, 0)),
        (_, true, _, true) => Some((size.x as i32 - near_x, size.y as i32 - near_y)),
        _ => None,
    }
}

/// 一个 4×4 区（左下角 0 起算 `(rx, ry)`）内双方是否均无子。
fn region_empty(board: &kata_core::BoardState, rx: i32, ry: i32) -> bool {
    for y in ry..ry + 4 {
        for x in rx..rx + 4 {
            if x >= board.size.x as i32 || y >= board.size.y as i32 {
                continue;
            }
            if board.at(Coord::new(x as u8, y as u8)).is_some() {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::strategies::testkit;
    use kata_core::{BoardSize, Color, Coord};

    fn pk(size: u8, x: u8, y: u8) -> PositionKind {
        position_kind(BoardSize::square(size), Coord::new(x, y))
    }

    #[test]
    fn position_kinds_on_empty_19x19() {
        // 0 起算坐标：D4=(3,3)、C4=(2,3)、C3=(2,2)、D5=(3,4)、C5=(2,4)
        assert_eq!(pk(19, 3, 3), PositionKind::Star); // D4 星位
        assert_eq!(pk(19, 2, 3), PositionKind::Komoku); // C4 小目
        assert_eq!(pk(19, 2, 2), PositionKind::SanSan); // C3 三三
        assert_eq!(pk(19, 3, 4), PositionKind::Takamoku); // D5 高目
        assert_eq!(pk(19, 2, 4), PositionKind::Mokuhazushi); // C5 目外
        assert_eq!(pk(19, 9, 9), PositionKind::Center); // K10 中腹
    }

    #[test]
    fn side_star_and_lines() {
        // K4/K16：x 在中线（9），y 距边 4 → 边星；D10 同理（y 在中线，x 距边 4）
        assert_eq!(pk(19, 9, 3), PositionKind::SideStar); // K4
        assert_eq!(pk(19, 9, 15), PositionKind::SideStar); // K16
        assert_eq!(pk(19, 3, 9), PositionKind::SideStar); // D10
        // 中线但距边不是 3/4 线 → Line
        assert_eq!(pk(19, 9, 6), PositionKind::Line(7)); // K7
        // 角部星位镜像到其余三角（Q = GTP 第 16 列，0 起算 x=15；Q17(16,16) 实为三三）
        assert_eq!(pk(19, 15, 15), PositionKind::Star); // Q16
        assert_eq!(pk(19, 15, 3), PositionKind::Star); // Q4
        assert_eq!(pk(19, 3, 15), PositionKind::Star); // D16
        assert_eq!(pk(19, 15, 2), PositionKind::Komoku); // Q3
        assert_eq!(pk(19, 2, 15), PositionKind::Komoku); // C16
        assert_eq!(pk(19, 16, 16), PositionKind::SanSan); // Q17：距右/上各 3 线
        // 5 线以上、非中线：Line
        assert_eq!(pk(19, 4, 4), PositionKind::Line(5)); // E5
        assert_eq!(pk(19, 0, 9), PositionKind::Line(1)); // A10 一线
    }

    #[test]
    fn as_str_and_label_zh() {
        assert_eq!(PositionKind::Star.as_str(), "star");
        assert_eq!(PositionKind::Komoku.as_str(), "komoku");
        assert_eq!(PositionKind::SanSan.as_str(), "san-san");
        assert_eq!(PositionKind::Takamoku.as_str(), "takamoku");
        assert_eq!(PositionKind::Mokuhazushi.as_str(), "mokuhazushi");
        assert_eq!(PositionKind::SideStar.as_str(), "side-star");
        assert_eq!(PositionKind::Center.as_str(), "center");
        assert_eq!(PositionKind::Line(5).as_str(), "line-5");
        assert_eq!(PositionKind::Star.label_zh(), "星位");
        assert_eq!(PositionKind::Komoku.label_zh(), "小目");
        assert_eq!(PositionKind::SanSan.label_zh(), "三三");
        assert_eq!(PositionKind::Takamoku.label_zh(), "高目");
        assert_eq!(PositionKind::Mokuhazushi.label_zh(), "目外");
        assert_eq!(PositionKind::SideStar.label_zh(), "边星");
        assert_eq!(PositionKind::Center.label_zh(), "中腹");
        assert_eq!(PositionKind::Line(3).label_zh(), "3 线");
    }

    #[test]
    fn empty_board_touch_and_corner_facts() {
        let game = testkit::game(19);
        let board = &game.board;
        let facts = compute_move_facts(board, game.tree.board_size, Coord::new(2, 2), Color::White);
        assert_eq!(facts.gtp, "C3");
        assert_eq!(facts.touch_facts.own_adjacent, 0);
        assert_eq!(facts.touch_facts.enemy_adjacent, 0);
        assert!(facts.touch_facts.empty_corner);
        assert!(facts.is_empty_corner);
        // 空角、无接触：描述必须写明「未碰未挨」；除此之外不得出现任何
        // 接触类着法字样（「未碰未挨」里的「碰」是唯一允许的出处）
        let text = facts.describe_zh();
        assert!(text.contains("未碰未挨"), "text={text}");
        let masked = text.replace("未碰未挨", "");
        for banned in ["碰", "靠", "挡", "断", "扳"] {
            assert!(!masked.contains(banned), "unexpected {banned} in {text}");
        }
        assert!(text.contains("空角"));
        assert!(text.contains("三三"));
        assert!(text.contains("左下 黑0白0"));
        // 四角全空
        assert_eq!(
            corner_facts(board),
            CornerFacts {
                corners: [CornerCount { black: 0, white: 0 }; 4]
            }
        );
    }

    #[test]
    fn touch_facts_count_own_and_enemy() {
        let mut game = testkit::game(19);
        // 中心 D4 不算自己的邻居：己方 E4/C4/D5 三颗贴邻，对方 E5/D3 两颗贴邻
        testkit::set_stones(
            &mut game,
            &[
                (3, 3, Color::Black), // D4（测量点本身，不计入八邻）
                (4, 3, Color::Black), // E4
                (2, 3, Color::Black), // C4
                (3, 4, Color::Black), // D5
                (4, 4, Color::White), // E5（对角）
                (3, 2, Color::White), // D3
            ],
        );
        let tf = touch_facts(&game.board, Coord::new(3, 3), Color::Black);
        assert_eq!(tf.own_adjacent, 3);
        assert_eq!(tf.enemy_adjacent, 2);
        assert!(!tf.empty_corner);
        // 换成白棋视角：黑白互换
        let tf_w = touch_facts(&game.board, Coord::new(3, 3), Color::White);
        assert_eq!(tf_w.own_adjacent, 2);
        assert_eq!(tf_w.enemy_adjacent, 3);
        assert!(tf_w.describe_zh().contains("己方 2 子、对方 3 子"));
    }

    #[test]
    fn corner_facts_distinguish_colors_per_corner() {
        let mut game = testkit::game(19);
        // SW 角一颗黑、NE 角两颗白
        testkit::set_stones(
            &mut game,
            &[
                (0, 0, Color::Black),
                (18, 18, Color::White),
                (17, 18, Color::White),
            ],
        );
        let cf = corner_facts(&game.board);
        assert_eq!(
            cf.corners[CornerFacts::SW],
            CornerCount { black: 1, white: 0 }
        );
        assert_eq!(
            cf.corners[CornerFacts::NE],
            CornerCount { black: 0, white: 2 }
        );
        assert_eq!(
            cf.corners[CornerFacts::NW],
            CornerCount { black: 0, white: 0 }
        );
        assert_eq!(
            cf.corners[CornerFacts::SE],
            CornerCount { black: 0, white: 0 }
        );
        let text = cf.describe_zh();
        assert!(text.contains("左下 黑1白0"));
        assert!(text.contains("右上 黑0白2"));
    }

    #[test]
    fn stone_in_corner_disables_empty_corner() {
        let mut game = testkit::game(19);
        testkit::set_stones(&mut game, &[(5, 5, Color::Black)]); // F6 在 SW 4×4 区外
        let facts = compute_move_facts(
            &game.board,
            game.tree.board_size,
            Coord::new(2, 2),
            Color::Black,
        );
        assert!(facts.is_empty_corner);
        testkit::set_stones(&mut game, &[(3, 3, Color::Black)]); // D4 在区内
        let facts = compute_move_facts(
            &game.board,
            game.tree.board_size,
            Coord::new(2, 2),
            Color::Black,
        );
        assert!(!facts.is_empty_corner);
    }

    #[test]
    fn center_point_is_not_in_any_corner() {
        let mut game = testkit::game(19);
        testkit::set_stones(&mut game, &[(0, 0, Color::Black)]);
        let tf = touch_facts(&game.board, Coord::new(9, 9), Color::Black);
        assert!(!tf.empty_corner);
    }

    #[test]
    fn small_board_touch_facts_clamp_to_bounds() {
        let mut game = testkit::game(5);
        testkit::set_stones(&mut game, &[(1, 1, Color::White)]);
        // 角上落点的八邻越过边界：只数盘内的
        let tf = touch_facts(&game.board, Coord::new(0, 0), Color::Black);
        assert_eq!(tf.own_adjacent, 0);
        assert_eq!(tf.enemy_adjacent, 1);
        // 5 路盘的角区覆盖几乎全盘
        let cf = corner_facts(&game.board);
        let total_black: u32 = cf.corners.iter().map(|c| c.black).sum();
        assert_eq!(total_black, 0);
        let total_white: u32 = cf.corners.iter().map(|c| c.white).sum();
        assert!(total_white >= 1);
    }

    #[test]
    fn board_region_and_game_phase_scaling() {
        let s19 = BoardSize::square(19);
        assert_eq!(board_region(s19, Coord::new(3, 3)), BoardRegion::BottomLeftCorner);
        assert_eq!(board_region(s19, Coord::new(15, 15)), BoardRegion::TopRightCorner);
        assert_eq!(board_region(s19, Coord::new(3, 15)), BoardRegion::TopLeftCorner);
        assert_eq!(board_region(s19, Coord::new(15, 3)), BoardRegion::BottomRightCorner);
        assert_eq!(board_region(s19, Coord::new(2, 9)), BoardRegion::LeftSide);
        assert_eq!(board_region(s19, Coord::new(16, 9)), BoardRegion::RightSide);
        assert_eq!(board_region(s19, Coord::new(9, 16)), BoardRegion::TopSide);
        assert_eq!(board_region(s19, Coord::new(9, 2)), BoardRegion::BottomSide);
        assert_eq!(board_region(s19, Coord::new(9, 9)), BoardRegion::Center);
        assert_eq!(BoardRegion::TopRightCorner.label_zh(), "右上角");
        assert_eq!(BoardRegion::Center.label_en(), "center");

        let s9 = BoardSize::square(9);
        assert_eq!(board_region(s9, Coord::new(2, 2)), BoardRegion::BottomLeftCorner);
        assert_eq!(board_region(s9, Coord::new(4, 4)), BoardRegion::Center);

        assert_eq!(game_phase(s19, 12), GamePhase::Opening);
        assert_eq!(game_phase(s19, 45), GamePhase::Opening);
        assert_eq!(game_phase(s19, 46), GamePhase::MiddleGame);
        assert_eq!(game_phase(s19, 170), GamePhase::MiddleGame);
        assert_eq!(game_phase(s19, 171), GamePhase::Endgame);
        assert_eq!(game_phase(s9, 10), GamePhase::Opening);
        assert_eq!(game_phase(s9, 11), GamePhase::MiddleGame);
        assert_eq!(game_phase(s9, 40), GamePhase::Endgame);
        assert_eq!(GamePhase::Opening.label_zh(), "布局");
        assert_eq!(GamePhase::Endgame.label_en(), "endgame");
    }
}
