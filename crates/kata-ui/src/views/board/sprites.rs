//! Procedural raster assets for the goban: cached wood-grain board texture
//! and anti-aliased 3D-shaded stone sprites (drop shadow + specular
//! highlight), rendered as plain non-premultiplied RGBA buffers.

use kata_core::Color as StoneColor;

use crate::theme::{BoardTheme, stone_base, stone_shadow, stone_specular};

/// Deterministic per-pixel noise in 0..1 (hash of coordinates).
fn noise2(x: i32, y: i32, seed: i32) -> f32 {
    let mut h = x.wrapping_mul(374761393)
        ^ y.wrapping_mul(668265263)
        ^ seed.wrapping_mul(2246822519_u32 as i32);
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

/// M8-15: bilinear upscale of a straight-alpha RGBA control grid, e.g. the
/// `(N+2)^2` ownership lattice, to a device-resolution texture. Replaces the
/// upstream Kivy linear-filtered `Texture` (cpui's `pixels_scaled` is
/// unfiltered/nearest, so the smooth gradient must be baked in here).
///
/// Destination pixel centers are mapped into the source grid by area
/// (`u = (x + 0.5) * gw / dw - 0.5`) so texel centers stay aligned with the
/// intersections the caller laid out; sampling clamps at the edges.
pub fn bilinear_upscale(src: &[u8], gw: u32, gh: u32, dw: u32, dh: u32) -> Rgba {
    let gw = gw.max(1);
    let gh = gh.max(1);
    let dw = dw.max(1);
    let dh = dh.max(1);
    let mut rgba = Vec::with_capacity(dw as usize * dh as usize * 4);
    let fx = gw as f32 / dw as f32;
    let fy = gh as f32 / dh as f32;
    for y in 0..dh {
        // Continuous source coordinate of this destination pixel center.
        let sy = (y as f32 + 0.5) * fy - 0.5;
        let y0 = sy.floor().clamp(0.0, (gh - 1) as f32) as usize;
        let y1 = (y0 + 1).min(gh as usize - 1);
        let ty = (sy - y0 as f32).clamp(0.0, 1.0);
        for x in 0..dw {
            let sx = (x as f32 + 0.5) * fx - 0.5;
            let x0 = sx.floor().clamp(0.0, (gw - 1) as f32) as usize;
            let x1 = (x0 + 1).min(gw as usize - 1);
            let tx = (sx - x0 as f32).clamp(0.0, 1.0);
            let base = |ix: usize, iy: usize| -> [f32; 4] {
                let i = (iy * gw as usize + ix) * 4;
                [
                    src[i] as f32,
                    src[i + 1] as f32,
                    src[i + 2] as f32,
                    src[i + 3] as f32,
                ]
            };
            let c00 = base(x0, y0);
            let c10 = base(x1, y0);
            let c01 = base(x0, y1);
            let c11 = base(x1, y1);
            let put = |v: f32| (v.clamp(0.0, 255.0) + 0.5) as u8;
            let mut px = [0u8; 4];
            for c in 0..4 {
                let top = c00[c] + (c10[c] - c00[c]) * tx;
                let bottom = c01[c] + (c11[c] - c01[c]) * tx;
                px[c] = put(top + (bottom - top) * ty);
            }
            rgba.extend_from_slice(&px);
        }
    }
    Rgba {
        width: dw,
        height: dh,
        rgba,
    }
}

/// Render the wooden board surface at physical resolution `w` x `h`.
///
/// Vertical two-tone gradient with sinusoidal grain lines and a soft vignette.
pub fn wood_texture(theme: BoardTheme, w: u32, h: u32) -> Rgba {
    if theme.is_flat_print() {
        return Rgba {
            width: w,
            height: h,
            rgba: vec![255u8; (w as usize) * (h as usize) * 4],
        };
    }
    let base = theme.board_base();
    let accent = theme.board_accent();
    let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
    let (fw, fh) = (w as f32, h as f32);
    let seed = match theme {
        BoardTheme::ClassicWood => 11,
        BoardTheme::DarkWalnut => 47,
        BoardTheme::MinimalSlate => 83,
        BoardTheme::BookPrint => 0,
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

/// Render a flat matte book-print stone sprite (zero shadow, zero specular).
/// White stones receive a crisp black ring stroke so they stand out cleanly
/// against the pure white board background.
pub fn flat_stone_sprite(color: StoneColor, px: u32) -> Rgba {
    let px = px.max(4);
    let fpx = px as f32;
    let center = fpx * 0.5;
    let radius = fpx * 0.47;
    let stroke_w = (fpx * 0.055).max(1.25);
    let inner_r = (radius - stroke_w).max(0.5);
    let mut rgba = Vec::with_capacity((px as usize) * (px as usize) * 4);
    for y in 0..px {
        for x in 0..px {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let dist = ((fx - center).powi(2) + (fy - center).powi(2)).sqrt();
            let cov = 1.0 - smoothstep(radius - 0.75, radius + 0.75, dist);
            if cov <= 0.0 {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let a = (cov * 255.0 + 0.5) as u8;
            match color {
                StoneColor::Black => rgba.extend_from_slice(&[0x11, 0x11, 0x11, a]),
                StoneColor::White => {
                    let ring_t = smoothstep(inner_r - 0.65, inner_r + 0.65, dist);
                    let lum = (255.0 - ring_t * (255.0 - 0x11 as f32)).round() as u8;
                    rgba.extend_from_slice(&[lum, lum, lum, a]);
                }
            }
        }
    }
    Rgba {
        width: px,
        height: px,
        rgba,
    }
}
