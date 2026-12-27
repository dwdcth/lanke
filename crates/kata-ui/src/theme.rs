use cpui::{Color, Theme};

pub fn build_theme(dark: bool, seed_rgb: u32) -> Theme {
    let accent = Color::hex(seed_rgb);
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
