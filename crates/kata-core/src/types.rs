use serde::{Deserialize, Serialize};
use std::fmt;

use crate::error::CoreError;

pub const ADDITIONAL_MOVE_ORDER: i32 = 999;

pub const PRIORITY_GAME_ANALYSIS: i32 = -100;
pub const PRIORITY_SWEEP: i32 = -10;
pub const PRIORITY_ALTERNATIVES: i32 = 100;
pub const PRIORITY_EQUALIZE: i32 = 100;
pub const PRIORITY_EXTRA_ANALYSIS: i32 = 100;
pub const PRIORITY_DEFAULT: i32 = 1000;
pub const PRIORITY_EXTRA_AI_QUERY: i32 = 10_000;

pub const SGF_INTERNAL_COMMENTS_MARKER: &str = "\u{3164}\u{200b}";
pub const SGF_SEPARATOR_MARKER: &str = "\u{3164}\u{3164}";

pub const GTP_COLS: &[u8] = b"ABCDEFGHJKLMNOPQRSTUVWXYZ";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Color {
    #[serde(rename = "B")]
    Black,
    #[serde(rename = "W")]
    White,
}

impl Color {
    pub const ALL: [Color; 2] = [Color::Black, Color::White];

    pub const fn opponent(self) -> Color {
        match self {
            Color::Black => Color::White,
            Color::White => Color::Black,
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Color::Black => 0,
            Color::White => 1,
        }
    }

    pub const fn sign(self) -> f64 {
        match self {
            Color::Black => 1.0,
            Color::White => -1.0,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Color::Black => "B",
            Color::White => "W",
        }
    }

    pub fn from_str_code(s: &str) -> Option<Self> {
        match s.trim().to_ascii_uppercase().as_str() {
            "B" | "BLACK" => Some(Color::Black),
            "W" | "WHITE" => Some(Color::White),
            _ => None,
        }
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 0-indexed board coordinate with origin (0, 0) at bottom-left (A1), matching KaTrain/pysgf.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Coord {
    pub x: u8,
    pub y: u8,
}

impl Coord {
    pub const fn new(x: u8, y: u8) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BoardSize {
    pub x: u8,
    pub y: u8,
}

impl BoardSize {
    pub const fn square(n: u8) -> Self {
        Self { x: n, y: n }
    }

    pub const fn new(x: u8, y: u8) -> Self {
        Self { x, y }
    }

    pub const fn len(self) -> usize {
        (self.x as usize) * (self.y as usize)
    }

    pub const fn contains(self, c: Coord) -> bool {
        c.x < self.x && c.y < self.y
    }

    pub fn parse_sgf(raw: &str) -> Result<Self, CoreError> {
        let s = raw.trim();
        if let Some((lx, ly)) = s.split_once(':') {
            let x: u8 = lx
                .trim()
                .parse()
                .map_err(|_| CoreError::InvalidCoord(s.into()))?;
            let y: u8 = ly
                .trim()
                .parse()
                .map_err(|_| CoreError::InvalidCoord(s.into()))?;
            Ok(Self { x, y })
        } else {
            let n: u8 = s.parse().map_err(|_| CoreError::InvalidCoord(s.into()))?;
            Ok(Self::square(n))
        }
    }

    pub fn to_sgf(self) -> String {
        if self.x == self.y {
            self.x.to_string()
        } else {
            format!("{}:{}", self.x, self.y)
        }
    }
}

impl Default for BoardSize {
    fn default() -> Self {
        Self::square(19)
    }
}

impl BoardSize {
    /// Companion to `len` (clippy `len_without_is_empty`); boards are never empty.
    pub const fn is_empty(self) -> bool {
        self.x == 0 || self.y == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Move {
    pub coords: Option<Coord>,
    pub player: Color,
}

impl Move {
    pub const fn play(player: Color, x: u8, y: u8) -> Self {
        Self {
            coords: Some(Coord { x, y }),
            player,
        }
    }

    pub const fn pass(player: Color) -> Self {
        Self {
            coords: None,
            player,
        }
    }

    pub const fn is_pass(self) -> bool {
        self.coords.is_none()
    }

    pub fn to_gtp(self) -> String {
        match self.coords {
            None => "pass".to_string(),
            Some(c) => {
                let col = GTP_COLS.get(c.x as usize).copied().unwrap_or(b'?') as char;
                format!("{col}{}", c.y + 1)
            }
        }
    }

    pub fn from_gtp(gtp: &str, player: Color) -> Result<Self, CoreError> {
        let trimmed = gtp.trim();
        if trimmed.eq_ignore_ascii_case("pass") || trimmed.is_empty() {
            return Ok(Self::pass(player));
        }
        let bytes = trimmed.as_bytes();
        let col_char = bytes[0].to_ascii_uppercase();
        let x = GTP_COLS
            .iter()
            .position(|&c| c == col_char)
            .ok_or_else(|| CoreError::InvalidCoord(gtp.to_string()))? as u8;
        let row: u8 = trimmed[1..]
            .parse::<u8>()
            .map_err(|_| CoreError::InvalidCoord(gtp.to_string()))?;
        if row == 0 {
            return Err(CoreError::InvalidCoord(gtp.to_string()));
        }
        Ok(Self::play(player, x, row - 1))
    }

    pub fn from_sgf(sgf: &str, board_size: BoardSize, player: Color) -> Result<Self, CoreError> {
        let s = sgf.trim();
        if s.is_empty() || (s == "tt" && board_size.x <= 19 && board_size.y <= 19) {
            return Ok(Self::pass(player));
        }
        let mut chars = s.chars();
        let cx = chars
            .next()
            .ok_or_else(|| CoreError::InvalidCoord(s.into()))?;
        let cy = chars
            .next()
            .ok_or_else(|| CoreError::InvalidCoord(s.into()))?;
        let decode = |ch: char| -> Result<u8, CoreError> {
            match ch {
                'a'..='z' => Ok((ch as u8) - b'a'),
                'A'..='Z' => Ok((ch as u8) - b'A' + 26),
                _ => Err(CoreError::InvalidCoord(s.into())),
            }
        };
        let x = decode(cx)?;
        let y_top = decode(cy)?;
        if x >= board_size.x || y_top >= board_size.y {
            return Err(CoreError::InvalidCoord(s.into()));
        }
        // reject trailing garbage like "abcd" or "a1"
        if chars.next().is_some() {
            return Err(CoreError::InvalidCoord(s.into()));
        }
        Ok(Self::play(player, x, board_size.y - 1 - y_top))
    }

    pub fn to_sgf(self, board_size: BoardSize) -> String {
        let Some(c) = self.coords else {
            return String::new();
        };
        let encode = |v: u8| -> char {
            if v < 26 {
                (b'a' + v) as char
            } else {
                (b'A' + (v - 26)) as char
            }
        };
        let y_top = board_size.y.saturating_sub(1).saturating_sub(c.y);
        format!("{}{}", encode(c.x), encode(y_top))
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum Ruleset {
    // Product default is Chinese rules with 7.5 komi (dropdown first entry);
    // every international ruleset stays available.
    #[default]
    Chinese,
    Japanese,
    Korean,
    Aga,
    TrompTaylor,
    NewZealand,
    StoneScoring,
    /// 明清古谱规则（座子制）。对应 KataGo 的 `ancient-area`：
    /// scoring=AREA（数子）、tax=ALL（还棋头），不贴目（komi 0），白先行。
    /// 座子由 [`seat_stones`] 生成，作为 root 的 AB/AW 预置写入。
    AncientArea,
    Custom(serde_json::Value),
}

impl Ruleset {
    pub fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.starts_with('{')
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
            && val.is_object()
        {
            return Self::Custom(val);
        }
        match trimmed.to_ascii_lowercase().as_str() {
            "jp" | "japanese" => Self::Japanese,
            "cn" | "chinese" => Self::Chinese,
            "ko" | "korean" => Self::Korean,
            "aga" => Self::Aga,
            "tt" | "tromp-taylor" | "tromp_taylor" => Self::TrompTaylor,
            "nz" | "new zealand" | "new-zealand" | "new_zealand" => Self::NewZealand,
            "stone_scoring" | "stone-scoring" => Self::StoneScoring,
            "ancient-area" | "ancient_area" | "ancient" => Self::AncientArea,
            // unknown labels fall back to the product default (Chinese)
            _ => Self::Chinese,
        }
    }

    pub fn as_canonical_str(&self) -> String {
        match self {
            Self::Japanese => "japanese".to_string(),
            Self::Chinese => "chinese".to_string(),
            Self::Korean => "korean".to_string(),
            Self::Aga => "aga".to_string(),
            Self::TrompTaylor => "tromp-taylor".to_string(),
            Self::NewZealand => "new zealand".to_string(),
            Self::StoneScoring => "stone_scoring".to_string(),
            Self::AncientArea => "ancient-area".to_string(),
            Self::Custom(v) => v.to_string(),
        }
    }

    pub fn to_katago_json(&self) -> serde_json::Value {
        match self {
            Self::Custom(v) => v.clone(),
            other => serde_json::Value::String(other.as_canonical_str()),
        }
    }

    pub fn allows_suicide(&self) -> bool {
        match self {
            Self::TrompTaylor | Self::NewZealand => true,
            Self::Custom(v) => v.get("suicide").and_then(|b| b.as_bool()).unwrap_or(false),
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegionOfInterest {
    pub x_min: u8,
    pub x_max: u8,
    pub y_min: u8,
    pub y_max: u8,
}

impl RegionOfInterest {
    pub fn normalized(x1: u8, x2: u8, y1: u8, y2: u8, size: BoardSize) -> Option<Self> {
        let x_min = x1.min(x2).min(size.x.saturating_sub(1));
        let x_max = x1.max(x2).min(size.x.saturating_sub(1));
        let y_min = y1.min(y2).min(size.y.saturating_sub(1));
        let y_max = y1.max(y2).min(size.y.saturating_sub(1));
        if (x_min == x_max && y_min == y_max)
            || ((x_max - x_min + 1) >= size.x && (y_max - y_min + 1) >= size.y)
        {
            None
        } else {
            Some(Self {
                x_min,
                x_max,
                y_min,
                y_max,
            })
        }
    }

    pub const fn contains(self, c: Coord) -> bool {
        c.x >= self.x_min && c.x <= self.x_max && c.y >= self.y_min && c.y <= self.y_max
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayerType {
    #[serde(rename = "player:human")]
    Human,
    #[serde(rename = "player:ai")]
    Ai,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GameType {
    #[serde(rename = "game:normal")]
    Normal,
    #[serde(rename = "game:teach")]
    Teaching,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppMode {
    #[serde(rename = "play")]
    Play,
    #[serde(rename = "analyze")]
    Analyze,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerInfo {
    pub color: Color,
    pub player_type: PlayerType,
    /// For Human: "game:normal" or "game:teach"; for AI: "ai:default", "ai:p:rank", etc.
    pub subtype: String,
    pub name: String,
    pub sgf_rank: Option<String>,
    pub calculated_rank: Option<f64>,
    pub periods_used: u32,
}

impl PlayerInfo {
    pub fn human(color: Color) -> Self {
        Self {
            color,
            player_type: PlayerType::Human,
            subtype: "game:normal".to_string(),
            name: String::new(),
            sgf_rank: None,
            calculated_rank: None,
            periods_used: 0,
        }
    }

    pub fn is_ai(&self) -> bool {
        self.player_type == PlayerType::Ai
    }

    pub fn is_human(&self) -> bool {
        self.player_type == PlayerType::Human
    }

    pub fn is_being_taught(&self) -> bool {
        self.player_type == PlayerType::Human && self.subtype == "game:teach"
    }

    pub fn strategy_key(&self) -> &str {
        if self.is_ai() {
            &self.subtype
        } else {
            "ai:default"
        }
    }
}

pub fn evaluation_class(points_lost: f64, eval_thresholds: &[f64]) -> usize {
    if eval_thresholds.is_empty() {
        return 0;
    }
    let mut i = 0;
    while i < eval_thresholds.len() - 1 && points_lost < eval_thresholds[i] {
        i += 1;
    }
    i
}

pub fn format_visits(n: u64) -> String {
    if n < 1_000 {
        n.to_string()
    } else if n < 100_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else if n < 1_000_000 {
        format!("{:.0}k", n as f64 / 1_000.0)
    } else {
        format!("{:.0}M", n as f64 / 1_000_000.0)
    }
}

/// 明清古谱的预置座子（座子制）：四角星位各一子、对角同色，古谱白先、
/// 不贴目。颜色判定对照 `.ref/RapaceGo/renderer/app.js` 的 `seatStones`
/// （2026-10-07 规则审查后的改正版）：**黑子在左下与右上**，白子在左上
/// 与右下。本项目坐标 y 轴向上（(0,0)=左下 A1），因此判定式为
/// `(x < mid_x && y < mid_y) || (x > mid_x && y > mid_y)` 为黑
/// （19 路：黑 D4(3,3)/Q16(15,15)，白 D16(3,15)/Q4(15,3)）。
///
/// 通用化：逐轴取近边星位 `near = if n >= 13 { 3 } else { 2.min(n - 1) }`，
/// 四角星位为 `(near, near)`/`(near, far)`/`(far, near)`/`(far, far)`
/// （`far = n - 1 - near`），非方盘按同逻辑取四角（`mid` 逐轴独立，
/// `mid = (n - 1) / 2`）。任一边小于 9 的盘没有星位约定，返回空 Vec。
/// 返回的 [`Move`] 的 player 即座子颜色，供调用方写入 root 的预置棋子。
pub fn seat_stones(size: BoardSize) -> Vec<Move> {
    if size.x < 9 || size.y < 9 {
        return Vec::new();
    }
    let near = |n: u8| -> u8 { if n >= 13 { 3 } else { 2.min(n - 1) } };
    let near_x = near(size.x);
    let near_y = near(size.y);
    let far_x = size.x - 1 - near_x;
    let far_y = size.y - 1 - near_y;
    let mid_x = (size.x - 1) / 2;
    let mid_y = (size.y - 1) / 2;
    let corners = [
        (near_x, near_y),
        (near_x, far_y),
        (far_x, near_y),
        (far_x, far_y),
    ];
    corners
        .into_iter()
        .map(|(x, y)| {
            let player = if (x < mid_x && y < mid_y) || (x > mid_x && y > mid_y) {
                Color::Black
            } else {
                Color::White
            };
            Move::play(player, x, y)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(seats: &[Move], x: u8, y: u8) -> Move {
        *seats
            .iter()
            .find(|m| m.coords == Some(Coord::new(x, y)))
            .unwrap_or_else(|| panic!("no seat stone at ({x},{y})"))
    }

    #[test]
    fn ruleset_ancient_area_parsing_and_json() {
        for label in ["ancient-area", "ancient_area", "ancient", " ANCIENT "] {
            assert!(
                matches!(Ruleset::parse(label), Ruleset::AncientArea),
                "{label}"
            );
        }
        let rules = Ruleset::AncientArea;
        assert_eq!(rules.as_canonical_str(), "ancient-area");
        assert_eq!(
            rules.to_katago_json(),
            serde_json::Value::String("ancient-area".to_string())
        );
        assert!(!rules.allows_suicide());
        // unknown labels still fall back to the product default
        assert!(matches!(Ruleset::parse("atlantis"), Ruleset::Chinese));
    }

    #[test]
    fn seat_stones_19x19_diagonal_colors() {
        let seats = seat_stones(BoardSize::square(19));
        assert_eq!(seats.len(), 4);
        // black: bottom-left D4 and top-right Q16; white: top-left D16 and
        // bottom-right Q4 (y grows upwards from A1)
        assert_eq!(find(&seats, 3, 3).player, Color::Black);
        assert_eq!(find(&seats, 15, 15).player, Color::Black);
        assert_eq!(find(&seats, 3, 15).player, Color::White);
        assert_eq!(find(&seats, 15, 3).player, Color::White);
    }

    #[test]
    fn seat_stones_13_and_9_use_their_own_hoshi() {
        let seats13 = seat_stones(BoardSize::square(13));
        assert_eq!(seats13.len(), 4);
        assert_eq!(find(&seats13, 3, 3).player, Color::Black);
        assert_eq!(find(&seats13, 9, 9).player, Color::Black);
        assert_eq!(find(&seats13, 3, 9).player, Color::White);
        assert_eq!(find(&seats13, 9, 3).player, Color::White);

        let seats9 = seat_stones(BoardSize::square(9));
        assert_eq!(seats9.len(), 4);
        assert_eq!(find(&seats9, 2, 2).player, Color::Black);
        assert_eq!(find(&seats9, 6, 6).player, Color::Black);
        assert_eq!(find(&seats9, 2, 6).player, Color::White);
        assert_eq!(find(&seats9, 6, 2).player, Color::White);
    }

    #[test]
    fn seat_stones_empty_on_boards_without_hoshi() {
        assert!(seat_stones(BoardSize::square(7)).is_empty());
        assert!(seat_stones(BoardSize::square(5)).is_empty());
        assert!(seat_stones(BoardSize::new(7, 19)).is_empty());
    }
}
