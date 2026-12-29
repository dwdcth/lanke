//! Thin compatibility shim absorbing `cpui` version upgrades in one place:
//! reusable composite components, board-adjacent drawing helpers, and
//! shortcut parsing.

use cpui::StrokeStyle;
use cpui::{Color, Frame, Rect, Shortcut, Stroke, Style, Theme, Ui};

pub fn card_style(t: &Theme) -> Style {
    Style::column()
        .w_fill()
        .p(16)
        .gap(10)
        .bg(t.surface)
        .border(1, t.border)
        .rounded(t.radius_lg)
}

/// Compact card used inside the right studio panel.
pub fn panel_card_style(t: &Theme) -> Style {
    Style::column()
        .w_fill()
        .p(10)
        .gap(8)
        .bg(t.surface)
        .border(1, t.border)
        .rounded(t.radius)
}

pub fn divider_h(ui: &mut Ui<'_>, border: Color) {
    ui.container(Style::row().w_fill().h(1).bg(border))
        .children(|_| {});
}

/// Section heading inside a card.
pub fn section_title(ui: &mut Ui<'_>, text: &str) {
    let t = ui.theme();
    ui.text(text)
        .text_size(t.font_size_sm)
        .text_color(t.muted_foreground)
        .font_semibold()
        .selectable();
}

/// A small label/value stat row.
pub fn stat_card(ui: &mut Ui<'_>, label: &str, value: &str) {
    ui.row().w_fill().justify_between().children(|ui| {
        ui.text(label).text_sm().muted().selectable();
        ui.text(value)
            .text_sm()
            .font_medium()
            .tabular_nums(true)
            .selectable();
    });
}

/// Pill-shaped badge with a custom dot color (engine status, tiers...).
fn badge_pill_inner(ui: &mut Ui<'_>, text: &str, color: Color, fg: Color, selectable: bool) {
    let t = ui.theme();
    ui.row()
        .px(8)
        .py(2)
        .gap(6)
        .items_center()
        .bg(color.alpha(0.16))
        .border(1, color.alpha(0.45))
        .rounded(t.radius_sm)
        .children(|ui| {
            ui.canvas(7, 7).pointer_events_none().paint(move |p| {
                p.circle((3.5, 3.5), 2.6, 1.4, color);
            });
            let txt = ui.text(text).text_sm().text_color(fg).font_medium();
            if selectable {
                txt.selectable();
            }
        });
}

pub fn badge_pill(ui: &mut Ui<'_>, text: &str, color: Color, fg: Color) {
    badge_pill_inner(ui, text, color, fg, true);
}

/// Non-selectable badge for activatable table rows so hover/double-click on
/// the badge passes straight through to the row hit target.
pub fn table_badge_pill(ui: &mut Ui<'_>, text: &str, color: Color, fg: Color) {
    badge_pill_inner(ui, text, color, fg, false);
}

/// Small pill button with a tooltip — the workhorse of the pill strips.
pub fn pill_button(ui: &mut Ui<'_>, label: &str, active: bool, tip: &str) -> bool {
    let mut btn = ui.button(label).small().ghost();
    if active {
        btn = btn.variant(cpui::ButtonVariant::Secondary);
    }
    btn.tooltip(tip).clicked()
}

/// Toggle pill that reflects (and mutates) a boolean.
pub fn toggle_pill(ui: &mut Ui<'_>, label: &str, value: &mut bool, tip: &str) {
    if pill_button(ui, label, *value, tip) {
        *value = !*value;
    }
}

/// Draw a 1px rectangle border directly on a [`Frame`].
pub fn draw_rect_border(frame: &mut Frame<'_>, rect: Rect, width: f32, color: Color) {
    let clip = frame.bounds();
    let outline = Stroke::rounded_rect(rect, 0.0);
    frame.stroke(&outline, width, color, clip);
}

/// Draw a dashed rectangle border directly on a [`Frame`].
pub fn draw_dashed_border(frame: &mut Frame<'_>, rect: Rect, color: Color) {
    let clip = frame.bounds();
    let dashes = [6.0, 4.0];
    let style = StrokeStyle::new(1.5).dash(&dashes, 0.0);
    frame.stroke_rounded(rect, 0.0, style, color, clip);
}

/// Parse a textual shortcut like `"mod-s"` / `"f5"` into a CPUI [`Shortcut`].
pub fn parse_shortcut(key: &str) -> Option<Shortcut> {
    Shortcut::parse(key)
}

/// Format seconds as m:ss for clocks.
pub fn format_clock(seconds: f64) -> String {
    let s = seconds.max(0.0);
    let whole = s.floor() as u64;
    let frac = (s.fract() * 10.0).floor() as u64;
    if s < 20.0 {
        format!("{}:{:02}.{}", whole / 60, whole % 60, frac)
    } else {
        format!("{}:{:02}", whole / 60, whole % 60)
    }
}
