//! Thin compatibility shim absorbing `cpui` version upgrades in one place.

use cpui::{Color, Style, Theme, Ui};

pub fn card_style(t: &Theme) -> Style {
    Style::column()
        .w_fill()
        .p(16)
        .gap(10)
        .bg(t.surface)
        .border(1, t.border)
        .rounded(t.radius_lg)
}

pub fn divider_h(ui: &mut Ui<'_>, border: Color) {
    ui.container(Style::row().w_fill().h(1).bg(border))
        .children(|_| {});
}
