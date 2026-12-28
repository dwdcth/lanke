//! Three-tier Light/Dark design system + Go board visual themes + KaTrain
//! evaluation color palette. This module is the single place where visual
//! tokens live so a future CPUI upgrade touches only this file and
//! `cpui_compat.rs`.

use cpui::{Color, Theme};
use kata_core::{Color as StoneColor, Coord};

/// KaTrain's 6 evaluation tiers: purple / red / orange / yellow / lime / green.
pub const EVAL_COLORS: [Color; 6] = [
    Color::hex(0x72216B), // 0: > 12 points lost
    Color::hex(0xCC0000), // 1
    Color::hex(0xE6661A), // 2
    Color::hex(0xF2F200), // 3
    Color::hex(0xABE62E), // 4
    Color::hex(0x1E9600), // 5: near-perfect
];

pub fn eval_class_color(class: usize) -> Color {
    EVAL_COLORS[class.min(EVAL_COLORS.len() - 1)]
}

/// Visual theme of the goban itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardTheme {
    ClassicWood,
    DarkWalnut,
    MinimalSlate,
}

pub const BOARD_THEMES: [(&str, BoardTheme); 3] = [
    ("theme:normal", BoardTheme::ClassicWood),
    ("theme:dark", BoardTheme::DarkWalnut),
    ("theme:slate", BoardTheme::MinimalSlate),
];

impl BoardTheme {
    pub fn from_config(raw: &str) -> Self {
        BOARD_THEMES
            .iter()
            .find(|(key, _)| *key == raw)
            .map(|(_, theme)| *theme)
            .unwrap_or(BoardTheme::ClassicWood)
    }

    pub fn key(self) -> &'static str {
        match self {
            BoardTheme::ClassicWood => "theme:normal",
            BoardTheme::DarkWalnut => "theme:dark",
            BoardTheme::MinimalSlate => "theme:slate",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            BoardTheme::ClassicWood => "经典木纹",
            BoardTheme::DarkWalnut => "深色胡桃",
            BoardTheme::MinimalSlate => "极简石板",
        }
    }

    /// Wood / board surface base color (top-left of the grain gradient).
    pub fn board_base(self) -> Color {
        match self {
            BoardTheme::ClassicWood => Color::hex(0xE3B978),
            BoardTheme::DarkWalnut => Color::hex(0x8A6844),
            BoardTheme::MinimalSlate => Color::hex(0xD8DCE2),
        }
    }

    /// Slightly darker companion for the grain gradient.
    pub fn board_accent(self) -> Color {
        match self {
            BoardTheme::ClassicWood => Color::hex(0xD6A968),
            BoardTheme::DarkWalnut => Color::hex(0x74522F),
            BoardTheme::MinimalSlate => Color::hex(0xC6CCD5),
        }
    }

    /// Grid line color on the board.
    pub fn grid_line(self) -> Color {
        match self {
            BoardTheme::ClassicWood => Color::hex(0x5E4326),
            BoardTheme::DarkWalnut => Color::hex(0x3D2B15),
            BoardTheme::MinimalSlate => Color::hex(0x55606E),
        }
    }

    /// Coordinate label ink.
    pub fn coord_ink(self) -> Color {
        match self {
            BoardTheme::ClassicWood => Color::hex(0x6B5330),
            BoardTheme::DarkWalnut => Color::hex(0xD9C6A8),
            BoardTheme::MinimalSlate => Color::hex(0x55606E),
        }
    }

    /// Dashed ROI border color.
    pub fn roi_border(self) -> Color {
        Color::hex(0x2AA7E0)
    }

    /// Insert-mode border cue.
    pub fn insert_border(self) -> Color {
        Color::hex(0xE0A52A)
    }
}

/// Stone rendering colors (with a subtle tint difference between themes).
pub fn stone_base(color: StoneColor) -> Color {
    match color {
        StoneColor::Black => Color::hex(0x1A1A1E),
        StoneColor::White => Color::hex(0xF4F2EC),
    }
}

pub fn stone_specular(color: StoneColor) -> Color {
    match color {
        StoneColor::Black => Color::hex(0x8C8C99).alpha(0.85),
        StoneColor::White => Color::hex(0xFFFFFF),
    }
}

pub fn stone_shadow(color: StoneColor) -> Color {
    match color {
        StoneColor::Black => Color::hex(0x000000).alpha(0.45),
        StoneColor::White => Color::hex(0x000000).alpha(0.35),
    }
}

/// Contrast ink drawn on top of a stone of the given color.
pub fn stone_ink(color: StoneColor) -> Color {
    match color {
        StoneColor::Black => Color::hex(0xFFFFFF),
        StoneColor::White => Color::hex(0x222222),
    }
}

/// Last-move marker ring color (badukpan.py:307): the inner disc uses the
/// opponent's color, so the ring contrasts with the stone under it.
pub fn last_move_ring(color: StoneColor) -> Color {
    match color {
        StoneColor::Black => Color::hex(0xF2F2F2),
        StoneColor::White => Color::hex(0x1A1A1E),
    }
}

/// Ownership square color (blended by |value| in the painter).
pub fn ownership_color(value: f32) -> Color {
    if value >= 0.0 {
        Color::hex(0x101018).alpha(0.75)
    } else {
        Color::hex(0xEBEBF5).alpha(0.80)
    }
}

/// Policy heatmap circle color (cyan for the mover, purple otherwise).
pub fn policy_color(_coord: Coord) -> Color {
    Color::hex(0x00D5D5).alpha(0.45)
}

/// Board-colored backing disc used under candidate bubbles (upstream
/// `Theme.APPROX_BOARD_COLOR` hides the grid lines beneath the bubble).
pub fn approx_board_color(theme: BoardTheme) -> Color {
    let base = theme.board_base();
    let accent = theme.board_accent();
    Color {
        r: (base.r + accent.r) * 0.5,
        g: (base.g + accent.g) * 0.5,
        b: (base.b + accent.b) * 0.5,
        a: 1.0,
    }
}

/// Readable ink on top of an eval-colored bubble: dark text on the bright
/// tiers (yellow/lime/green), light text on the dark purple/red tiers.
pub fn bubble_ink(color: Color) -> Color {
    let lum = 0.299 * color.r + 0.587 * color.g + 0.114 * color.b;
    if lum > 0.42 {
        Color::hex(0x141414)
    } else {
        Color::hex(0xF5F5F5)
    }
}

pub fn build_theme(dark: bool, seed_rgb: u32) -> Theme {
    // Deepen legacy default teal (0x0D9488) in light mode so CPUI selects crisp
    // white button ink (WCAG contrast 5.47:1 vs 3.77:1).
    let effective_seed = if !dark && seed_rgb == 0x0D9488 {
        0x0F766E
    } else {
        seed_rgb
    };
    let accent = Color::hex(effective_seed);
    if dark {
        Theme {
            background: Color::hex(0x0E1117),
            surface: Color::hex(0x161B24),
            muted: Color::hex(0x1E2532),
            border: Color::hex(0x283142),
            border_strong: Color::hex(0x3B475E),
            foreground: Color::hex(0xE8ECF4),
            muted_foreground: Color::hex(0x94A3B8),
            ..Theme::dark().with_accent(accent)
        }
    } else {
        Theme {
            background: Color::hex(0xF4F6FB),
            surface: Color::hex(0xFFFFFF),
            muted: Color::hex(0xECEFF6),
            border: Color::hex(0xDCE1EC),
            border_strong: Color::hex(0xC2CBDC),
            foreground: Color::hex(0x141A26),
            muted_foreground: Color::hex(0x5B667A),
            ..Theme::light().with_accent(accent)
        }
    }
}
