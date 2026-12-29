//! Three-tier Light/Dark design system + Go board visual themes + KaTrain
//! evaluation color palette. This module is the single place where visual
//! tokens live so a future CPUI upgrade touches only this file and
//! `cpui_compat.rs`.

use cpui::{Color, Theme};
use kata_core::{Color as StoneColor, Coord};
use std::path::Path;

/// KaTrain's 6 evaluation tiers: purple / red / orange / yellow / lime / green.
pub const EVAL_COLORS: [Color; 6] = [
    Color::hex(0x72216B), // 0: > 12 points lost
    Color::hex(0xCC0000), // 1
    Color::hex(0xE6661A), // 2
    Color::hex(0xF2F200), // 3
    Color::hex(0xABE62E), // 4
    Color::hex(0x1E9600), // 5: near-perfect
];

/// M9-19/M10-09: red-green colourblind evaluation palette
/// (upstream `Theme.EVAL_COLORS["theme:red-green-colourblind"]`, theme.py:93-100).
pub const EVAL_COLORS_COLOURBLIND: [Color; 6] = [
    Color::hex(0xFF00FF), // 0: magenta
    Color::hex(0xFF0000), // 1: red
    Color::hex(0xFF8000), // 2: orange
    Color::hex(0xFFFF00), // 3: yellow
    Color::hex(0x00FFFF), // 4: cyan
    Color::hex(0x0000FF), // 5: blue
];

/// Eval-tier color for the configured trainer theme (M9-19): the colourblind
/// palette is selected by `trainer.theme == "theme:red-green-colourblind"`,
/// independent of the board-wood theme in `ui_state.board_theme`.
pub fn eval_class_color_themed(class: usize, colourblind: bool) -> Color {
    let palette = if colourblind {
        &EVAL_COLORS_COLOURBLIND
    } else {
        &EVAL_COLORS
    };
    palette[class.min(palette.len() - 1)]
}

/// `Theme.TOP_MOVE_BORDER_COLOR` (theme.py:117): cyan ring on the engine best
/// move in the policy heatmap and candidate bubbles.
pub const TOP_MOVE_BORDER_COLOR: Color = Color::hex(0x0AC8FA);

/// Tan disc drawn over stones superseded by a PV preview started from an
/// ancestor node (badukpan.py `draw_pv` "hide_node" loop).
pub const PV_SUPERSEDE_COLOR: Color = Color::hex(0xD9AD66);

pub fn eval_class_color(class: usize) -> Color {
    EVAL_COLORS[class.min(EVAL_COLORS.len() - 1)]
}

/// Visual theme of the goban itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardTheme {
    ClassicWood,
    DarkWalnut,
    MinimalSlate,
    BookPrint,
}

pub const BOARD_THEMES: [(&str, BoardTheme); 4] = [
    ("theme:normal", BoardTheme::ClassicWood),
    ("theme:dark", BoardTheme::DarkWalnut),
    ("theme:slate", BoardTheme::MinimalSlate),
    ("theme:book", BoardTheme::BookPrint),
];

impl BoardTheme {
    pub fn is_flat_print(self) -> bool {
        matches!(self, BoardTheme::BookPrint)
    }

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
            BoardTheme::BookPrint => "theme:book",
        }
    }

    pub fn i18n_key(self) -> &'static str {
        match self {
            BoardTheme::ClassicWood => "board_theme:classic",
            BoardTheme::DarkWalnut => "board_theme:walnut",
            BoardTheme::MinimalSlate => "board_theme:slate",
            BoardTheme::BookPrint => "board_theme:book",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            BoardTheme::ClassicWood => "经典木纹",
            BoardTheme::DarkWalnut => "深色胡桃",
            BoardTheme::MinimalSlate => "极简石板",
            BoardTheme::BookPrint => "黑白棋书",
        }
    }

    /// Wood / board surface base color (top-left of the grain gradient).
    pub fn board_base(self) -> Color {
        match self {
            BoardTheme::ClassicWood => Color::hex(0xE3B978),
            BoardTheme::DarkWalnut => Color::hex(0x8A6844),
            BoardTheme::MinimalSlate => Color::hex(0xD8DCE2),
            BoardTheme::BookPrint => Color::hex(0xFFFFFF),
        }
    }

    /// Slightly darker companion for the grain gradient.
    pub fn board_accent(self) -> Color {
        match self {
            BoardTheme::ClassicWood => Color::hex(0xD6A968),
            BoardTheme::DarkWalnut => Color::hex(0x74522F),
            BoardTheme::MinimalSlate => Color::hex(0xC6CCD5),
            BoardTheme::BookPrint => Color::hex(0xFFFFFF),
        }
    }

    /// Grid line color on the board.
    pub fn grid_line(self) -> Color {
        match self {
            BoardTheme::ClassicWood => Color::hex(0x5E4326),
            BoardTheme::DarkWalnut => Color::hex(0x3D2B15),
            BoardTheme::MinimalSlate => Color::hex(0x55606E),
            BoardTheme::BookPrint => Color::hex(0x111111),
        }
    }

    /// Coordinate label ink.
    pub fn coord_ink(self) -> Color {
        match self {
            BoardTheme::ClassicWood => Color::hex(0x6B5330),
            BoardTheme::DarkWalnut => Color::hex(0xD9C6A8),
            BoardTheme::MinimalSlate => Color::hex(0x55606E),
            BoardTheme::BookPrint => Color::hex(0x222222),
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

/// Ownership square color (blended by |value| in the painter). Kept as the
/// non-override entry point for callers without a [`BoardPaintConfig`].
pub fn ownership_color(value: f32) -> Color {
    if value >= 0.0 {
        Color::hex(0x00001A).alpha(0.75)
    } else {
        Color::hex(0xEBEBFF).alpha(0.80)
    }
}

// ---------------------------------------------------------------------
// M8-15..M8-18 / M10-10: territory paint tunables + user theme override
// ---------------------------------------------------------------------

/// Territory / dead-stone paint tunables mirroring upstream `Theme`
/// constants (theme.py:120-140). Defaults equal upstream; a user
/// `theme_override.json` merges over them via [`BoardPaintConfig::apply_override`].
#[derive(Debug, Clone)]
pub struct BoardPaintConfig {
    /// `OWNERSHIP_GAMMA` = 1.33: ownership alpha is `|v|^(1/gamma)`.
    pub ownership_gamma: f32,
    /// `BLOCKS_THRESHOLD` = 0.3: raw ownership above which "blocks" mode
    /// paints a full-opacity cell.
    pub blocks_threshold: f32,
    /// `MARK_SIZE` = 0.42: square mark side as a fraction of the stone width,
    /// scaled by the ownership/loss strength.
    pub mark_size: f32,
    /// `STONE_MIN_ALPHA` = 0.85: minimum opacity of dead/weak stones.
    pub stone_min_alpha: f32,
    /// `POLICY_ALPHA` = 0.5: fill opacity of policy heatmap circles.
    pub policy_alpha: f32,
    /// `HINTS_ALPHA` = 0.8: base opacity of the teaching-loss red tint.
    pub hints_alpha: f32,
    /// `OWNERSHIP_COLORS["B"]` = rgba(0, 0, 0.10, 0.75).
    pub ownership_black: Color,
    /// `OWNERSHIP_COLORS["W"]` = rgba(0.92, 0.92, 1.0, 0.80).
    pub ownership_white: Color,
    /// Eval palettes per trainer theme (M9-19); index 1 doubles as the
    /// teaching-loss red.
    pub eval_normal: [Color; 6],
    pub eval_colourblind: [Color; 6],
}

impl Default for BoardPaintConfig {
    fn default() -> Self {
        Self {
            ownership_gamma: 1.33,
            blocks_threshold: 0.3,
            mark_size: 0.42,
            stone_min_alpha: 0.85,
            policy_alpha: 0.5,
            hints_alpha: 0.8,
            ownership_black: Color::hex(0x00001A).alpha(0.75),
            ownership_white: Color::hex(0xEBEBFF).alpha(0.80),
            eval_normal: EVAL_COLORS,
            eval_colourblind: EVAL_COLORS_COLOURBLIND,
        }
    }
}

impl BoardPaintConfig {
    /// Eval palette for the trainer theme flag (M9-19).
    pub fn eval_palette(&self, colourblind: bool) -> &[Color; 6] {
        if colourblind {
            &self.eval_colourblind
        } else {
            &self.eval_normal
        }
    }

    /// Ownership base color for a signed ownership value.
    pub fn ownership_color(&self, value: f32) -> Color {
        if value >= 0.0 {
            self.ownership_black
        } else {
            self.ownership_white
        }
    }

    /// Merge a parsed `theme_override.json` object over this config
    /// (M10-10, upstream `__main__.py:905-914` sets the same `Theme` attrs).
    /// Recognizes the upstream attribute names; anything else — including
    /// malformed values — is silently ignored.
    pub fn apply_override(&mut self, value: &serde_json::Value) {
        let Some(obj) = value.as_object() else {
            return;
        };
        let num = |v: &serde_json::Value, cur: f32| -> f32 {
            v.as_f64()
                .map(|f| f as f32)
                .filter(|f| f.is_finite() && *f > 0.0)
                .unwrap_or(cur)
        };
        for (key, val) in obj {
            match key.as_str() {
                "OWNERSHIP_GAMMA" => self.ownership_gamma = num(val, self.ownership_gamma),
                "BLOCKS_THRESHOLD" => self.blocks_threshold = num(val, self.blocks_threshold),
                "MARK_SIZE" => self.mark_size = num(val, self.mark_size),
                "STONE_MIN_ALPHA" => self.stone_min_alpha = num(val, self.stone_min_alpha),
                "POLICY_ALPHA" => self.policy_alpha = num(val, self.policy_alpha),
                "HINTS_ALPHA" => self.hints_alpha = num(val, self.hints_alpha),
                "OWNERSHIP_COLORS" => {
                    if let Some(colors) = val.as_object() {
                        if let Some(c) = colors.get("B").and_then(json_color) {
                            self.ownership_black = c;
                        }
                        if let Some(c) = colors.get("W").and_then(json_color) {
                            self.ownership_white = c;
                        }
                    }
                }
                "EVAL_COLORS" => {
                    if let Some(themes) = val.as_object() {
                        if let Some(list) = themes.get("theme:normal").and_then(json_palette) {
                            self.eval_normal = list;
                        }
                        if let Some(list) = themes
                            .get("theme:red-green-colourblind")
                            .and_then(json_palette)
                        {
                            self.eval_colourblind = list;
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// Parse a Kivy-style float color `[r, g, b]` / `[r, g, b, a]` in 0..1.
fn json_color(value: &serde_json::Value) -> Option<Color> {
    let arr = value.as_array()?;
    if arr.len() < 3 {
        return None;
    }
    let channel = |v: &serde_json::Value| -> Option<f32> { v.as_f64().map(|f| f as f32) };
    Some(Color {
        r: channel(&arr[0])?.clamp(0.0, 1.0),
        g: channel(&arr[1])?.clamp(0.0, 1.0),
        b: channel(&arr[2])?.clamp(0.0, 1.0),
        a: arr.get(3).and_then(channel).unwrap_or(1.0).clamp(0.0, 1.0),
    })
}

/// Parse a full 6-tier evaluation palette.
fn json_palette(value: &serde_json::Value) -> Option<[Color; 6]> {
    let arr = value.as_array()?;
    if arr.len() < 6 {
        return None;
    }
    let mut palette = [Color::hex(0); 6];
    for (slot, item) in palette.iter_mut().zip(arr.iter()) {
        *slot = json_color(item)?;
    }
    Some(palette)
}

/// M10-10: read `<dir>/theme_override.json` (upstream globs `theme*.json` in
/// `~/.katrain`). Any read or parse failure is silently ignored — a broken
/// override must never take the app down.
pub fn load_theme_override(dir: &Path) -> Option<serde_json::Value> {
    let path = dir.join("theme_override.json");
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// The user's home `.katrain` directory (`$HOME/.katrain`, falling back to
/// `$USERPROFILE\.katrain` on Windows). Kept in-crate because `dirs` is not a
/// kata-ui dependency.
fn katrain_home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from)
        .map(|home| home.join(".katrain"))
}

/// Effective board paint config: upstream defaults merged with the user's
/// `~/.katrain/theme_override.json`, resolved once per process.
///
/// The home lookup is skipped under `cfg!(test)` so the in-crate test and
/// visual-regression suites never read the real `~/.katrain` (they exercise
/// [`BoardPaintConfig::apply_override`] with temp dirs instead).
pub fn user_paint_config() -> &'static BoardPaintConfig {
    static CFG: std::sync::OnceLock<BoardPaintConfig> = std::sync::OnceLock::new();
    CFG.get_or_init(|| {
        let mut config = BoardPaintConfig::default();
        if !cfg!(test)
            && let Some(home) = katrain_home_dir()
            && let Some(overrides) = load_theme_override(&home)
        {
            config.apply_override(&overrides);
        }
        config
    })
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

// ---------------------------------------------------------------------
// Tests (temp dirs only — never the real ~/.katrain)
// ---------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "kata-ui-theme-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn load_theme_override_missing_dir_is_silent() {
        let dir = temp_dir("missing");
        std::fs::remove_dir_all(&dir).ok();
        assert!(load_theme_override(&dir).is_none());
    }

    #[test]
    fn load_theme_override_parses_and_ignores_garbage() {
        let dir = temp_dir("parse");
        std::fs::write(dir.join("theme_override.json"), "{not json").unwrap();
        assert!(load_theme_override(&dir).is_none());
        std::fs::write(
            dir.join("theme_override.json"),
            r#"{"OWNERSHIP_GAMMA": 2.0, "JUNK": [1]}"#,
        )
        .unwrap();
        let value = load_theme_override(&dir).expect("valid json");
        let mut config = BoardPaintConfig::default();
        config.apply_override(&value);
        assert!((config.ownership_gamma - 2.0).abs() < 1e-6);
    }

    #[test]
    fn apply_override_merges_colors_and_ignores_bad_ones() {
        let mut config = BoardPaintConfig::default();
        let value: serde_json::Value = serde_json::from_str(
            r#"{
                "OWNERSHIP_COLORS": {"B": [0.1, 0.2, 0.3, 0.9], "W": "bad"},
                "EVAL_COLORS": {"theme:normal": [[1,0,0,1],[1,0,0,1],[1,0,0,1],[1,0,0,1],[1,0,0,1],[1,0,0,1]]},
                "MARK_SIZE": 0.5,
                "BLOCKS_THRESHOLD": -3.0
            }"#,
        )
        .unwrap();
        config.apply_override(&value);
        // Component-wise tolerance compare: the JSON floats parse exactly
        // (0.1 is NOT 26/255), so no hex literal round-trips cleanly.
        let b = config.ownership_black;
        assert!((b.r - 0.1).abs() < 1e-6);
        assert!((b.g - 0.2).abs() < 1e-6);
        assert!((b.b - 0.3).abs() < 1e-6);
        assert!((b.a - 0.9).abs() < 1e-6);
        // "W" malformed -> untouched default.
        assert_eq!(config.ownership_white, Color::hex(0xEBEBFF).alpha(0.80));
        assert_eq!(config.eval_normal[0], Color::hex(0xFF0000));
        assert!((config.mark_size - 0.5).abs() < 1e-6);
        // Non-positive numbers are rejected.
        assert!((config.blocks_threshold - 0.3).abs() < 1e-6);
    }

    #[test]
    fn colourblind_palette_selects_tier_colors() {
        assert_eq!(eval_class_color_themed(4, true), EVAL_COLORS_COLOURBLIND[4]);
        assert_eq!(eval_class_color_themed(9, false), EVAL_COLORS[5]);
    }
}
