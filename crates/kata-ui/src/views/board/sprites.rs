//! Procedural raster assets for the goban: cached wood-grain board texture
//! and anti-aliased 3D-shaded stone sprites (drop shadow + specular
//! highlight), rendered as plain non-premultiplied RGBA buffers.

use kata_core::Color as StoneColor;

use crate::theme::{BoardTheme, stone_base, stone_shadow, stone_specular};

/// Deterministic per-pixel noise in 0..1 (hash of coordinates).
fn noise2(x: i32, y: i32, seed: i32) -> f32 {
    let mut h =
        x.wrapping_mul(374761393) ^ y.wrapping_mul(668265263) ^ seed.wrapping_mul(2246822519_u32 as i32);
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    ((h ^ (h >> 16)) & 0xffff) as f32 / 65535.0
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A rendered RGBA surface.
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Render the wooden board surface at physical resolution `w` x `h`.
///
/// Vertical two-tone gradient with sinusoidal grain lines and a soft vignette.
pub fn wood_texture(theme: BoardTheme, w: u32, h: u32) -> Rgba {
    let base = theme.board_base();
    let accent = theme.board_accent();
    let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
    let (fw, fh) = (w as f32, h as f32);
    let seed = match theme {
        BoardTheme::ClassicWood => 11,
        BoardTheme::DarkWalnut => 47,
        BoardTheme::MinimalSlate => 83,
    };
    for y in 0..h {
        // Subtle vertical wash between the two board tones.
        let t = y as f32 / fh.max(1.0);
        let wash = 0.5 + 0.5 * (t * std::f32::consts::PI).sin();
        for x in 0..w {
            let n = noise2(x as i32, y as i32 / 3, seed);
            // Wavy horizontal grain bands.
            let wave = ((x as f32 * 0.055) + (y as f32 * 0.02).sin() * 5.0 + n * 1.7).sin();
            let band = wave * wave;
            let grain_mix = (band * 0.55 + n * 0.12).clamp(0.0, 1.0);
            let mix_t = (wash * 0.35 + grain_mix * 0.65).clamp(0.0, 1.0);
            let mut r = base.r + (accent.r - base.r) * mix_t;
            let mut g = base.g + (accent.g - base.g) * mix_t;
            let mut b = base.b + (accent.b - base.b) * mix_t;
            // Vignette: darken towards the edges.
            let (dx, dy) = (x as f32 / fw - 0.5, y as f32 / fh - 0.5);
            let vign = 1.0 - ((dx * dx + dy * dy) * 0.55).min(0.35);
            r *= vign;
            g *= vign;
            b *= vign;
            let put = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            rgba.extend_from_slice(&[put(r), put(g), put(b), 255]);
        }
    }
    Rgba {
        width: w,
        height: h,
        rgba,
    }
}

/// Render one anti-aliased stone sprite of `px` physical pixels square.
///
/// The stone fills ~94% of the square leaving room for the drop shadow; the
/// sprite is opaque black outside the stone+shadow only where they cover.
pub fn stone_sprite(color: StoneColor, px: u32) -> Rgba {
    let px = px.max(4);
    let fpx = px as f32;
    let center = fpx * 0.5;
    let radius = fpx * 0.47;
    let base = stone_base(color);
    let specular = stone_specular(color);
    let shadow = stone_shadow(color);
    // Specular highlight position: upper-left.
    let (hx, hy) = (center - radius * 0.34, center - radius * 0.38);
    let spec_sigma = radius * 0.55;
    let mut rgba = Vec::with_capacity((px as usize) * (px as usize) * 4);
    for y in 0..px {
        for x in 0..px {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            // Drop shadow (slightly offset down-right).
            let (sx, sy) = (fx - fpx * 0.055, fy - fpx * 0.075);
            let shadow_d = ((sx - center).powi(2) + (sy - center).powi(2)).sqrt();
            let shadow_cov = 1.0 - smoothstep(radius * 0.86, radius * 1.06, shadow_d);
            // Stone body.
            let dist = ((fx - center).powi(2) + (fy - center).powi(2)).sqrt();
            let cov = 1.0 - smoothstep(radius - 0.75, radius + 0.75, dist);
            if cov <= 0.0 && shadow_cov <= 0.0 {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            // Shaded base color: rim darkening + light from top-left.
            let t = (dist / radius).clamp(0.0, 1.0);
            let rim = 1.0 - 0.30 * t.powi(3);
            let light = 1.0
                + 0.16 * (1.0 - ((fx - center + radius) / (2.0 * radius)).clamp(0.0, 1.0))
                + 0.10 * (1.0 - ((fy - center + radius) / (2.0 * radius)).clamp(0.0, 1.0));
            let mut r = base.r * rim * light;
            let mut g = base.g * rim * light;
            let mut b = base.b * rim * light;
            // Specular highlight.
            let hd = ((fx - hx).powi(2) + (fy - hy).powi(2)).sqrt();
            let spec = (-(hd * hd) / (2.0 * spec_sigma * spec_sigma)).exp();
            r += (specular.r - r) * spec.min(0.9);
            g += (specular.g - g) * spec.min(0.9);
            b += (specular.b - b) * spec.min(0.9);
            let put = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            let (sr, sg, sb) = (put(r), put(g), put(b));
            if cov > 0.0 {
                // The opaque stone body wins wherever it covers.
                let a = (cov * 255.0 + 0.5) as u8;
                rgba.extend_from_slice(&[sr, sg, sb, a]);
            } else {
                // Only shadow here: a soft dark blob over the wood.
                let a = (shadow_cov * shadow.a * 255.0 + 0.5) as u8;
                let shade = 38u8;
                rgba.extend_from_slice(&[shade, shade, shade, a]);
            }
        }
    }
    Rgba {
        width: px,
        height: px,
        rgba,
    }
}
