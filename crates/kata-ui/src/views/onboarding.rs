//! Spotlight onboarding overlay & JSON-driven rich hover tooltip helpers.

use std::time::Duration;

use cpui::{Color, Place, Rect, Response, Sizing, Style, Ui};

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::badge_pill;
use crate::i18n::tr_ui;

/// Record a widget's screen rectangle as a named spotlight anchor for onboarding steps.
pub fn anchor(state: &mut AppUiState, id: &'static str, rect: Rect) {
    if rect.w > 0.0 && rect.h > 0.0 {
        state.onboarding_anchors.insert(id, rect);
    }
}

/// Attach a rich JSON-driven hover tooltip (title + optional shortcut + wrapped body).
/// Suppressed while the interactive onboarding tour is active.
pub fn tip(
    ui: &mut Ui<'_>,
    resp: &Response,
    ctrl: &AppController,
    id: &str,
    shortcut: &str,
) {
    if ctrl.onboarding.active || !resp.hovered() {
        return;
    }
    let lang = ctrl.config.general.parsed_lang();
    let Some((title, body)) = ctrl.onboarding.guide.tooltip(id, lang) else {
        if !shortcut.is_empty() {
            ui.tooltip(resp, shortcut);
        }
        return;
    };
    let aria = if shortcut.is_empty() {
        format!("{title}: {body}")
    } else {
        format!("{title} ({shortcut}): {body}")
    };
    let title_owned = title.into_owned();
    let body_owned = body.into_owned();
    let sc_owned = shortcut.to_string();
    ui.tooltip_with(resp, &aria)
        .delay(Duration::from_millis(260))
        .children(|ui| {
            let t = ui.theme();
            ui.container(Style::column().max_w(280.0).gap(3))
                .children(|ui| {
                    ui.row().gap(6).items_center().children(|ui| {
                        ui.text(title_owned)
                            .text_sm()
                            .font_semibold()
                            .text_color(t.foreground);
                        if !sc_owned.is_empty() {
                            ui.text(sc_owned)
                                .text_size(11.0)
                                .mono()
                                .muted();
                        }
                    });
                    ui.text(body_owned)
                        .text_size(11.5)
                        .text_color(t.foreground.alpha(0.88));
                });
        });
}

/// Convenience helper: record an onboarding spotlight anchor AND attach its JSON tooltip.
pub fn anchor_tip(
    ui: &mut Ui<'_>,
    resp: &Response,
    ctrl: &AppController,
    state: &mut AppUiState,
    id: &'static str,
    shortcut: &str,
) {
    anchor(state, id, resp.rect());
    tip(ui, resp, ctrl, id, shortcut);
}

fn rounded_rect_path(r: Rect, rad: f32) -> cpui::Path {
    let rad = rad.min(r.w * 0.5).min(r.h * 0.5).max(0.0);
    let mut path = cpui::Path::new();
    path.move_to(r.x + rad, r.y)
        .line_to(r.x + r.w - rad, r.y)
        .quad_to(r.x + r.w, r.y, r.x + r.w, r.y + rad)
        .line_to(r.x + r.w, r.y + r.h - rad)
        .quad_to(r.x + r.w, r.y + r.h, r.x + r.w - rad, r.y + r.h)
        .line_to(r.x + rad, r.y + r.h)
        .quad_to(r.x, r.y + r.h, r.x, r.y + r.h - rad)
        .line_to(r.x, r.y + rad)
        .quad_to(r.x, r.y, r.x + rad, r.y)
        .close();
    path
}

/// Render the spotlight scrim + glowing highlight ring + callout card when onboarding is active.
pub fn overlay(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    if !ctrl.onboarding.active {
        return;
    }
    let Some(step) = ctrl.onboarding.current_step().cloned() else {
        return;
    };
    let lang = ctrl.config.general.parsed_lang();
    let t = ui.theme();
    let total = ctrl.onboarding.total_steps();
    let idx = ctrl.onboarding.step_index.min(total.saturating_sub(1));
    let (win_w, win_h) = ui.window_size();
    let accent = t.accent;

    let is_contextual = ctrl.onboarding.is_contextual();
    let spot = step
        .anchor
        .as_deref()
        .and_then(|k| state.onboarding_anchors.get(k).copied())
        .filter(|r| {
            r.w >= 12.0
                && r.h >= 12.0
                && r.x >= -4.0
                && r.y >= -4.0
                && r.x + r.w <= win_w + 4.0
                && r.y + r.h <= win_h + 4.0
        })
        .map(|r| {
            let pad = 4.0;
            let x0 = (r.x - pad).max(0.0);
            let y0 = (r.y - pad).max(0.0);
            let x1 = (r.x + r.w + pad).min(win_w);
            let y1 = (r.y + r.h + pad).min(win_h);
            Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
        })
        .filter(|r| r.w > 1.0 && r.h > 1.0);

    // Layer 1: full-window spotlight scrim with clear cutout over `spot`.
    ui.overlay(Place::Fill).children(|ui| {
        ui.canvas(Sizing::FILL, Sizing::FILL)
            .track_pointer()
            .paint(move |p| {
                let scrim = Color::hex(0x0B1120).alpha(0.56);
                if let Some(s) = spot {
                    if s.y > 0.0 {
                        p.rect(Rect::new(0.0, 0.0, win_w, s.y), scrim);
                    }
                    let sy1 = s.y + s.h;
                    if sy1 < win_h {
                        p.rect(Rect::new(0.0, sy1, win_w, win_h - sy1), scrim);
                    }
                    if s.x > 0.0 {
                        p.rect(Rect::new(0.0, s.y, s.x, s.h), scrim);
                    }
                    let sx1 = s.x + s.w;
                    if sx1 < win_w {
                        p.rect(Rect::new(sx1, s.y, win_w - sx1, s.h), scrim);
                    }
                    // Outer soft halo + crisp accent frame.
                    let halo = Rect::new(s.x - 3.0, s.y - 3.0, s.w + 6.0, s.h + 6.0);
                    p.stroke_path(
                        &rounded_rect_path(halo, 10.0),
                        cpui::StrokeStyle::new(4.0),
                        accent.alpha(0.32),
                    );
                    p.stroke_path(
                        &rounded_rect_path(s, 8.0),
                        cpui::StrokeStyle::new(2.2),
                        accent,
                    );
                } else {
                    p.rect(Rect::new(0.0, 0.0, win_w, win_h), scrim);
                }
            });
    });

    // Layer 2: interactive coach callout card.
    let card_w = (win_w - 32.0).clamp(260.0, 388.0);
    let tip_text = ctrl.onboarding.guide.step_tip(&step, lang).into_owned();
    let badge_text = ctrl.onboarding.guide.step_badge(&step, lang).into_owned();
    let title_text = ctrl.onboarding.guide.step_title(&step, lang).into_owned();
    let body_text = ctrl.onboarding.guide.step_body(&step, lang).into_owned();
    let est_h = if tip_text.is_empty() {
        245.0
    } else {
        315.0
    };
    let margin = 14.0;
    let place = match spot {
        None => Place::Center,
        Some(_) if step.placement == "center" => Place::Center,
        Some(s) => {
            let (raw_x, raw_y) = match step.placement.as_str() {
                "above" => (s.x + s.w * 0.5 - card_w * 0.5, s.y - est_h - margin),
                "left" => (s.x - card_w - margin, s.y + s.h * 0.5 - est_h * 0.45),
                "right" => (s.x + s.w + margin, s.y + s.h * 0.5 - est_h * 0.45),
                _ => (s.x + s.w * 0.5 - card_w * 0.5, s.y + s.h + margin),
            };
            let cx = raw_x.clamp(16.0, (win_w - card_w - 16.0).max(16.0));
            let cy = raw_y.clamp(16.0, (win_h - est_h - 16.0).max(16.0));
            Place::At(cx, cy)
        }
    };

    let frac = if total == 0 {
        1.0
    } else {
        ((idx + 1) as f32 / total as f32).clamp(0.0, 1.0)
    };
    let is_first = idx == 0;
    let is_last = idx + 1 >= total;

    ui.overlay(place)
        .w(card_w)
        .p(16)
        .gap(10)
        .bg(t.surface)
        .border(1.5, t.accent)
        .rounded_lg()
        .shadow_lg()
        .children(|ui| {
            // Header row: badge | (once caption) | spacer | step counter | close ×.
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                if !badge_text.is_empty() {
                    badge_pill(ui, &badge_text, t.accent, t.foreground);
                }
                if is_contextual {
                    ui.text(tr_ui(lang, "onboarding:shown_once"))
                        .text_size(11.0)
                        .muted();
                }
                ui.spacer();
                if total > 1 {
                    ui.text(format!("{} / {total}", idx + 1))
                        .text_size(11.5)
                        .mono()
                        .muted();
                }
                if ui
                    .button("×")
                    .small()
                    .ghost()
                    .tooltip(tr_ui(lang, "onboarding:skip"))
                    .clicked()
                {
                    ctrl.dispatch(UserAction::OnboardingSkip);
                }
            });

            // Thin progress bar.
            let bar_w = (card_w - 32.0).max(40.0);
            let track_col = t.muted;
            ui.canvas(Sizing::Fixed(bar_w), 4u32).paint(move |p| {
                p.rounded(Rect::new(0.0, 0.0, bar_w, 4.0), 2.0, track_col);
                p.rounded(Rect::new(0.0, 0.0, (bar_w * frac).max(6.0), 4.0), 2.0, accent);
            });

            // Title & body.
            ui.text(title_text)
                .text_size(15.0)
                .font_bold()
                .text_color(t.foreground);
            ui.text(body_text)
                .text_sm()
                .text_color(t.foreground.alpha(0.9));

            // Optional tip box.
            if !tip_text.is_empty() {
                ui.container(
                    Style::row()
                        .w_fill()
                        .p(8)
                        .bg(t.muted)
                        .border(1, t.border)
                        .rounded(t.radius_sm),
                )
                .children(|ui| {
                    ui.text(tip_text).text_size(11.5).muted();
                });
            }

            // Footer buttons: Skip | spacer | Prev | Next / Finish / Got it.
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                if !(is_contextual && total <= 1)
                    && ui
                        .button(tr_ui(lang, "onboarding:skip"))
                        .small()
                        .ghost()
                        .clicked()
                {
                    ctrl.dispatch(UserAction::OnboardingSkip);
                }
                ui.spacer();
                if !(is_contextual && total <= 1)
                    && ui
                        .button(tr_ui(lang, "onboarding:prev"))
                        .small()
                        .disabled(is_first)
                        .clicked()
                {
                    ctrl.dispatch(UserAction::OnboardingPrev);
                }
                let next_lbl = if is_last {
                    if is_contextual {
                        tr_ui(lang, "onboarding:got_it")
                    } else {
                        tr_ui(lang, "onboarding:finish")
                    }
                } else {
                    tr_ui(lang, "onboarding:next")
                };
                if ui.button(next_lbl).small().primary().clicked() {
                    ctrl.dispatch(UserAction::OnboardingNext);
                }
            });
        });
}
