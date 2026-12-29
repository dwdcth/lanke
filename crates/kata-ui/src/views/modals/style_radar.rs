//! Pure-CPU vector 6-axis hexagon style radar chart (`cpui::Painter`),
//! supporting single-player profile and dual-player overlay comparison.
//!
//! Frozen design-contract axis order (clockwise starting at 12 o'clock):
//! `0 = territory`, `1 = aggression`, `2 = sharpness (L2)`,
//! `3 = modern_opening`, `4 = flexibility`, `5 = ko_tenacity`.

use cpui::{Color, FillRule, Font, Path as VectorPath, Rect, StrokeStyle, Ui};

pub const AXIS_SHARPNESS: usize = 2;

#[allow(clippy::too_many_arguments)]
pub fn paint_style_radar_hexagon(
    ui: &mut Ui<'_>,
    labels: [String; 6],
    primary_vals: [f32; 6],
    compare_vals: Option<[f32; 6]>,
    primary_col: Color,
    compare_col: Color,
    grid_col: Color,
    text_col: Color,
    surface_col: Color,
    sharpness_pending: bool,
) {
    ui.canvas(320, 236).pointer_events_none().paint(move |p| {
        let (w, h) = p.size();
        let cx = w * 0.5;
        let cy = h * 0.50;
        let radius = 74.0_f32;
        let vertex = |i: usize, scale: f32| -> (f32, f32) {
            let angle = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::TAU / 6.0;
            (
                cx + radius * scale * angle.cos(),
                cy + radius * scale * angle.sin(),
            )
        };

        // Concentric hexagon grid rings (25 / 50 dashed / 75 / 100 percentiles).
        let dashes = [4.0_f32, 3.0];
        for ring in [0.25_f32, 0.5, 0.75, 1.0] {
            let mut poly = VectorPath::new();
            for i in 0..6 {
                let (x, y) = vertex(i, ring);
                if i == 0 {
                    poly.move_to(x, y);
                } else {
                    poly.line_to(x, y);
                }
            }
            poly.close();
            if (ring - 0.5).abs() < 0.01 {
                p.stroke_path(
                    &poly,
                    StrokeStyle::new(1.2).dash(&dashes, 0.0),
                    grid_col.alpha(1.0),
                );
            } else {
                p.stroke_path(&poly, StrokeStyle::new(1.0), grid_col.alpha(0.75));
            }
        }

        // Radial axes + localized labels.
        let font = Font::ui(11.0);
        for (i, label) in labels.iter().enumerate() {
            let (ax, ay) = vertex(i, 1.0);
            p.line((cx, cy), (ax, ay), 1.0, grid_col.alpha(0.80));
            let (lx, ly) = vertex(i, 1.24);
            let display = if i == AXIS_SHARPNESS && sharpness_pending {
                format!("{label} (L2)")
            } else {
                label.clone()
            };
            let tw = p.measure(font, &display);
            p.text(font, (lx - tw * 0.5, ly - 7.0), &display, text_col);
        }

        let draw_series = |p: &mut cpui::Painter<'_>, vals: [f32; 6], color: Color, fill_alpha: f32| {
            let mut poly = VectorPath::new();
            for (i, &val) in vals.iter().enumerate() {
                let s = (val / 100.0).clamp(0.12, 1.0);
                let (x, y) = vertex(i, s);
                if i == 0 {
                    poly.move_to(x, y);
                } else {
                    poly.line_to(x, y);
                }
            }
            poly.close();
            p.fill_path(&poly, FillRule::NonZero, color.alpha(fill_alpha));
            p.stroke_path(&poly, StrokeStyle::new(2.0), color);
        };

        // Comparison overlay polygon + diamond vertex markers.
        if let Some(cmp) = compare_vals {
            draw_series(p, cmp, compare_col, 0.14);
            for (i, &val) in cmp.iter().enumerate() {
                let (x, y) = vertex(i, (val / 100.0).clamp(0.12, 1.0));
                let mut d = VectorPath::new();
                d.move_to(x, y - 4.0);
                d.line_to(x + 4.0, y);
                d.line_to(x, y + 4.0);
                d.line_to(x - 4.0, y);
                d.close();
                p.fill_path(&d, FillRule::NonZero, compare_col);
                p.stroke_path(&d, StrokeStyle::new(1.0), surface_col);
            }
        }

        // Primary polygon + measured dot / pending hollow-ring markers.
        draw_series(p, primary_vals, primary_col, 0.24);
        for (i, &val) in primary_vals.iter().enumerate() {
            let (x, y) = vertex(i, (val / 100.0).clamp(0.12, 1.0));
            if i == AXIS_SHARPNESS && sharpness_pending {
                p.rounded(Rect::new(x - 4.0, y - 4.0, 8.0, 8.0), 4.0, surface_col);
                p.circle((x, y), 4.0, 1.5, primary_col);
            } else {
                p.rounded(Rect::new(x - 3.5, y - 3.5, 7.0, 7.0), 3.5, primary_col);
                p.circle((x, y), 3.5, 1.0, surface_col);
            }
        }
    });
}

/// Pure-CPU vector sparkline showing era-by-era Winrate %, Modern Opening %,
/// and Aggression % evolution with a 50% dashed midline.
#[allow(clippy::too_many_arguments)]
pub fn paint_career_trend_chart(
    ui: &mut Ui<'_>,
    buckets: Vec<kata_db::CareerBucket>,
    winrate_col: Color,
    modern_col: Color,
    aggr_col: Color,
    grid_col: Color,
    text_col: Color,
    bg_col: Color,
) {
    ui.canvas(cpui::Sizing::FILL, 96.0)
        .pointer_events_none()
        .paint(move |p| {
            let (w, h) = p.size();
            p.rounded(Rect::new(0.0, 0.0, w, h), 6.0, bg_col);
            let pad_x = 26.0_f32;
            let pad_top = 10.0_f32;
            let pad_bot = 18.0_f32;
            let plot_w = (w - pad_x - 10.0).max(1.0);
            let plot_h = (h - pad_top - pad_bot).max(1.0);
            let mid_y = pad_top + plot_h * 0.5;
            let font = Font::ui(9.5);

            // 50% dashed midline + bounds.
            let dashes = [4.0_f32, 3.0];
            let mut mid_path = VectorPath::new();
            mid_path.move_to(pad_x, mid_y);
            mid_path.line_to(pad_x + plot_w, mid_y);
            p.stroke_path(
                &mid_path,
                StrokeStyle::new(1.0).dash(&dashes, 0.0),
                grid_col.alpha(0.75),
            );
            p.text(font, (4.0, pad_top - 4.0), "100", text_col.alpha(0.65));
            p.text(font, (8.0, mid_y - 5.0), "50", text_col.alpha(0.65));
            p.text(font, (12.0, pad_top + plot_h - 6.0), "0", text_col.alpha(0.65));

            if buckets.is_empty() {
                return;
            }
            let mids: Vec<f32> = buckets
                .iter()
                .map(|b| (f32::from(b.start_year) + f32::from(b.end_year)) * 0.5)
                .collect();
            let min_mid = mids[0];
            let max_mid = mids[mids.len() - 1];
            let span_mid = max_mid - min_mid;
            let x_at = |i: usize| -> f32 {
                if buckets.len() <= 1 {
                    pad_x + plot_w * 0.5
                } else if span_mid > 0.0 {
                    pad_x + ((mids[i] - min_mid) / span_mid) * plot_w
                } else {
                    pad_x + (i as f32 / (buckets.len() - 1) as f32) * plot_w
                }
            };
            let y_at = |pct: f32| -> f32 {
                pad_top + (1.0 - (pct / 100.0).clamp(0.0, 1.0)) * plot_h
            };

            let draw_line = |p: &mut cpui::Painter<'_>, col: Color, width: f32, f: fn(&kata_db::CareerBucket) -> f32| {
                for i in 1..buckets.len() {
                    let a = (x_at(i - 1), y_at(f(&buckets[i - 1])));
                    let b = (x_at(i), y_at(f(&buckets[i])));
                    p.line(a, b, width, col);
                }
                for (i, bk) in buckets.iter().enumerate() {
                    let (cx, cy) = (x_at(i), y_at(f(bk)));
                    p.rounded(Rect::new(cx - 2.2, cy - 2.2, 4.4, 4.4), 2.2, col);
                }
            };

            draw_line(p, modern_col.alpha(0.85), 1.4, |b| b.modern_opening);
            draw_line(p, aggr_col.alpha(0.85), 1.4, |b| b.aggression);
            draw_line(p, winrate_col, 2.0, |b| b.winrate_pct);

            // First, middle, and last year labels.
            let n = buckets.len();
            let mut label_idxs = vec![0usize];
            if n >= 3 {
                label_idxs.push(n / 2);
            }
            if n >= 2 {
                label_idxs.push(n - 1);
            }
            for i in label_idxs {
                let b = &buckets[i];
                let lbl = if b.start_year == b.end_year {
                    b.start_year.to_string()
                } else if b.start_year / 100 != b.end_year / 100 {
                    format!("{}-{}", b.start_year, b.end_year)
                } else {
                    format!("{}-{:02}", b.start_year % 100, b.end_year % 100)
                };
                let tw = p.measure(font, &lbl);
                let lx = (x_at(i) - tw * 0.5).clamp(pad_x, (w - tw - 2.0).max(pad_x));
                p.text(font, (lx, h - pad_bot + 3.0), &lbl, text_col.alpha(0.75));
            }
        });
}
