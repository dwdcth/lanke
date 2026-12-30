//! Customizable Keyboard Shortcuts right sheet (`DLG_SHORTCUTS`, 720px wide).

use std::collections::BTreeMap;

use cpui::{IconName, Key, Shortcut, Style, Ui};
use kata_core::Config;

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::badge_pill;
use crate::i18n::tr_ui;
use crate::shortcuts::{
    SHORTCUT_SPECS, ShortcutCategory, effective_binding_text_from_map, find_conflicts,
    find_hardcoded_conflicts,
};

use super::DLG_SHORTCUTS;

#[derive(Debug, Clone, Default)]
pub struct ShortcutsDraft {
    pub overrides: BTreeMap<String, String>,
    pub search: String,
    /// 0 = All, 1 = Training, 2 = Coach, 3 = Navigation, 4 = Analysis, 5 = File & Popups.
    pub category_filter: usize,
    pub recording_id: Option<&'static str>,
    pub record_error: Option<String>,
}

impl ShortcutsDraft {
    pub fn from_config(cfg: &Config) -> Self {
        Self {
            overrides: cfg.shortcuts.clone(),
            search: String::new(),
            category_filter: 0,
            recording_id: None,
            record_error: None,
        }
    }
}

pub fn sync_from_config(ctrl: &AppController, state: &mut AppUiState) {
    state.modals.shortcuts = ShortcutsDraft::from_config(&ctrl.config);
}

pub fn shortcuts_sheet(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    let t = ui.theme();
    let is_open = ui.is_dialog_open(DLG_SHORTCUTS);

    // Live key capture runs AFTER the search input is rendered so typing into
    // the search box is never hijacked as a shortcut binding.
    let mut pending_capture: Option<&'static str> = None;
    let mut pending_cancel_record = false;
    if is_open && state.modals.shortcuts.recording_id.is_some() && ui.take_key(Key::Escape) {
        pending_cancel_record = true;
    }

    ui.sheet(DLG_SHORTCUTS)
        .side(cpui::Side::Right)
        .size(720.0)
        .title(tr_ui(lang, "shortcuts:title"))
        .children(|ui| {
            ui.column().w_fill().h_fill().gap(10).children(|ui| {
                // Toolbar: search + category filter.
                let mut search_focused = false;
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    let resp = ui
                        .text_input(&mut state.modals.shortcuts.search)
                        .w_fill()
                        .placeholder(tr_ui(lang, "shortcuts:search_hint"))
                        .response();
                    search_focused = resp.focused();
                });
                if is_open
                    && !pending_cancel_record
                    && !search_focused
                    && let Some(rec_id) = state.modals.shortcuts.recording_id
                    && let Some(text) = ui.input().shortcuts.iter().find_map(|sc| sc.to_text())
                {
                    let lower = text.trim().to_ascii_lowercase();
                    let reserved_bare = matches!(
                        lower.as_str(),
                        "escape" | "esc" | "enter" | "return" | "tab" | "backspace" | "delete"
                    );
                    if reserved_bare {
                        state.modals.shortcuts.record_error = Some(crate::i18n::tr_bi(
                            lang,
                            &format!("保留键 {text} 不可绑定，请按其他按键或组合键"),
                            &format!("Reserved key {text} cannot be bound; press another key"),
                        ));
                    } else {
                        state.modals.shortcuts.overrides.insert(rec_id.to_string(), text);
                        state.modals.shortcuts.recording_id = None;
                        state.modals.shortcuts.record_error = None;
                    }
                }
                if pending_cancel_record {
                    state.modals.shortcuts.recording_id = None;
                    state.modals.shortcuts.record_error = None;
                }
                if let Some(err) = state.modals.shortcuts.record_error.clone() {
                    ui.text(err).selectable().text_sm().text_color(t.danger);
                }
                let mut cat = state.modals.shortcuts.category_filter;
                if ui.segmented(&mut cat).small().w_fill().children(|g| {
                    g.item(0, tr_ui(lang, "shortcuts:cat_all"));
                    g.item(1, tr_ui(lang, "shortcuts:cat_training"));
                    g.item(2, tr_ui(lang, "shortcuts:cat_coach"));
                    g.item(3, tr_ui(lang, "shortcuts:cat_nav"));
                    g.item(4, tr_ui(lang, "shortcuts:cat_analysis"));
                    g.item(5, tr_ui(lang, "shortcuts:cat_file"));
                }) {
                    state.modals.shortcuts.category_filter = cat;
                }

                // Active recording banner.
                if let Some(rec_id) = state.modals.shortcuts.recording_id {
                    let action_name = SHORTCUT_SPECS
                        .iter()
                        .find(|s| s.id == rec_id)
                        .map(|s| tr_ui(lang, s.label_key))
                        .unwrap_or_else(|| rec_id.to_string());
                    ui.container(
                        Style::row()
                            .w_fill()
                            .px(10)
                            .py(8)
                            .gap(8)
                            .items_center()
                            .bg(t.accent.alpha(0.14))
                            .border(1, t.accent)
                            .rounded(t.radius_sm),
                    )
                    .children(|ui| {
                        ui.text(
                            tr_ui(lang, "shortcuts:recording_banner")
                                .replace("{action}", &action_name),
                        )
                        .text_sm()
                        .font_medium()
                        .text_color(t.accent)
                        .selectable()
                        .w_fill();
                        if ui.button(tr_ui(lang, "shortcuts:cancel_record")).small().clicked() {
                            state.modals.shortcuts.recording_id = None;
                        }
                    });
                }

                // Conflict warnings (configurable-vs-configurable + hardcoded reserved keys).
                let conflicts = find_conflicts(&state.modals.shortcuts.overrides);
                let hardcoded_conflicts =
                    find_hardcoded_conflicts(&state.modals.shortcuts.overrides);
                if !conflicts.is_empty() || !hardcoded_conflicts.is_empty() {
                    let mut parts: Vec<String> = conflicts
                        .iter()
                        .take(3)
                        .map(|(a, b, key)| {
                            let la = SHORTCUT_SPECS
                                .iter()
                                .find(|s| s.action == *a)
                                .map(|s| tr_ui(lang, s.label_key))
                                .unwrap_or_default();
                            let lb = SHORTCUT_SPECS
                                .iter()
                                .find(|s| s.action == *b)
                                .map(|s| tr_ui(lang, s.label_key))
                                .unwrap_or_default();
                            format!("{key}: {la} / {lb}")
                        })
                        .collect();
                    for (a, reserved, key) in hardcoded_conflicts.iter().take(3) {
                        let la = SHORTCUT_SPECS
                            .iter()
                            .find(|s| s.action == *a)
                            .map(|s| tr_ui(lang, s.label_key))
                            .unwrap_or_default();
                        parts.push(format!("{key}: {la} / [{reserved}]"));
                    }
                    let summary = parts.join(" · ");
                    ui.container(
                        Style::row()
                            .w_fill()
                            .px(10)
                            .py(6)
                            .bg(t.warning.alpha(0.14))
                            .border(1, t.warning.alpha(0.55))
                            .rounded(t.radius_sm),
                    )
                    .children(|ui| {
                        ui.text(format!("{} {summary}", tr_ui(lang, "shortcuts:conflict_warn")))
                            .text_sm()
                            .text_color(t.warning)
                            .selectable();
                    });
                }

                // Scrollable shortcut list.
                let q = state.modals.shortcuts.search.trim().to_ascii_lowercase();
                let filter_cat = state.modals.shortcuts.category_filter;
                ui.scroll().w_fill().h_fill().gap(4).children(|ui| {
                    for spec in SHORTCUT_SPECS {
                        let cat_ok = match filter_cat {
                            1 => spec.category == ShortcutCategory::Training,
                            2 => spec.category == ShortcutCategory::Coach,
                            3 => spec.category == ShortcutCategory::Navigation,
                            4 => spec.category == ShortcutCategory::Analysis,
                            5 => spec.category == ShortcutCategory::FileAndPopups,
                            _ => true,
                        };
                        if !cat_ok {
                            continue;
                        }
                        let label = tr_ui(lang, spec.label_key);
                        let raw = effective_binding_text_from_map(
                            &state.modals.shortcuts.overrides,
                            spec.action,
                        );
                        let display_key = if raw.trim().is_empty() {
                            tr_ui(lang, "shortcuts:unbound")
                        } else {
                            Shortcut::parse(&raw)
                                .map(|sc| sc.to_string())
                                .unwrap_or_else(|| raw.clone())
                        };
                        if !q.is_empty() {
                            let hit = label.to_ascii_lowercase().contains(&q)
                                || raw.to_ascii_lowercase().contains(&q)
                                || display_key.to_ascii_lowercase().contains(&q)
                                || spec.id.contains(&q);
                            if !hit {
                                continue;
                            }
                        }
                        let is_recording = state.modals.shortcuts.recording_id == Some(spec.id);
                        let is_modified = state.modals.shortcuts.overrides.contains_key(spec.id);
                        let is_conflict = conflicts
                            .iter()
                            .any(|(a, b, _)| *a == spec.action || *b == spec.action);
                        let badge_color = if is_recording {
                            t.accent
                        } else if is_conflict {
                            t.warning
                        } else if raw.trim().is_empty() {
                            t.muted_foreground
                        } else if is_modified {
                            t.success
                        } else {
                            t.accent
                        };
                        ui.key(format!("sc-row-{}", spec.id), |ui| {
                            ui.container(
                                Style::row()
                                    .w_fill()
                                    .px(10)
                                    .py(6)
                                    .gap(8)
                                    .items_center()
                                    .bg(if is_recording {
                                        t.accent.alpha(0.10)
                                    } else {
                                        t.muted
                                    })
                                    .border(1, if is_recording { t.accent } else { t.border })
                                    .rounded(t.radius_sm),
                            )
                            .children(|ui| {
                                ui.text(label)
                                    .text_sm()
                                    .font_medium()
                                    .selectable()
                                    .w_fill();
                                badge_pill(ui, &display_key, badge_color, t.foreground);
                                if ui
                                    .button(tr_ui(lang, "shortcuts:record"))
                                    .icon(IconName::Keyboard)
                                    .small()
                                    .clicked()
                                {
                                    pending_capture = Some(spec.id);
                                }
                                if ui
                                    .button(tr_ui(lang, "shortcuts:clear"))
                                    .small()
                                    .ghost()
                                    .clicked()
                                {
                                    state
                                        .modals
                                        .shortcuts
                                        .overrides
                                        .insert(spec.id.to_string(), String::new());
                                    if is_recording {
                                        state.modals.shortcuts.recording_id = None;
                                    }
                                }
                                if is_modified
                                    && ui
                                        .button(tr_ui(lang, "shortcuts:reset_one"))
                                        .small()
                                        .ghost()
                                        .clicked()
                                {
                                    state.modals.shortcuts.overrides.remove(spec.id);
                                }
                            });
                        });
                    }
                });

                // Pinned footer outside scroll.
                ui.separator();
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    if ui
                        .button(tr_ui(lang, "shortcuts:reset_all"))
                        .icon(IconName::RotateCcw)
                        .clicked()
                    {
                        state.modals.shortcuts.overrides.clear();
                        state.modals.shortcuts.recording_id = None;
                        state.modals.shortcuts.record_error = None;
                    }
                    ui.spacer();
                    if ui.button(tr_ui(lang, "close")).clicked() {
                        sync_from_config(ctrl, state);
                        ui.close_dialog(DLG_SHORTCUTS);
                    }
                    if ui.button(tr_ui(lang, "save")).primary().clicked() {
                        let map = state.modals.shortcuts.overrides.clone();
                        state.modals.shortcuts.recording_id = None;
                        state.modals.shortcuts.record_error = None;
                        ctrl.dispatch(UserAction::UpdateShortcuts(map));
                        ui.close_dialog(DLG_SHORTCUTS);
                    }
                });
                if let Some(id) = pending_capture {
                    state.modals.shortcuts.recording_id = Some(id);
                    state.modals.shortcuts.record_error = None;
                }
            });
        });
    if ui.dialog_dismissed(DLG_SHORTCUTS) {
        sync_from_config(ctrl, state);
    }
}
