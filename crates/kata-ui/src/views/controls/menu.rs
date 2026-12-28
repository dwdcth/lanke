//! Upstream-aligned left navigation drawer (`HamburgerMenuContents`):
//! Player Setup (Black/White human/teach/AI selectors), game/settings actions
//! with shortcut hints, preferences, 10-language flag picker, and footer links.

use cpui::{Color, Font, IconName, Rect, Style, Ui};
use kata_core::{Color as GoColor, Lang, PlayerType};

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::section_title;
use crate::i18n::{tr_key, tr_ui};
use crate::views::modals::{DLG_MAIN_MENU, ModalId};

pub fn main_menu_sheet(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    ui.sheet(DLG_MAIN_MENU)
        .side(cpui::Side::Left)
        .size(356.0)
        .title("KaTrain RS")
        .children(|ui| {
            let t = ui.theme();
            ui.column().w_fill().h_fill().gap(6).children(|ui| {
                ui.scroll().w_fill().h_fill().gap(6).children(|ui| {
                    player_setup_card(ui, ctrl, lang);
                    actions_section(ui, ctrl, state, lang);
                    language_card(ui, ctrl, lang);
                });
                ui.separator();
                ui.row()
                    .w_fill()
                    .justify_between()
                    .items_center()
                    .children(|ui| {
                        if ui
                            .button(tr_key(lang, "menu:manual"))
                            .icon(IconName::ExternalLink)
                            .small()
                            .ghost()
                            .clicked()
                        {
                            super::open_external_url(
                                "https://github.com/sanderland/katrain#manual",
                            );
                        }
                        if ui
                            .button(tr_key(lang, "menu:support"))
                            .icon(IconName::Heart)
                            .small()
                            .ghost()
                            .clicked()
                        {
                            super::open_external_url(
                                "https://github.com/sanderland/katrain#contribute",
                            );
                        }
                    });
                let _ = t;
            });
        });
}

fn player_setup_card(ui: &mut Ui<'_>, ctrl: &mut AppController, lang: Lang) {
    let t = ui.theme();
    let ai_metadata = ctrl.ai_registry.list_metadata();
    let ai_options: Vec<(String, String)> = ai_metadata
        .iter()
        .map(|m| (m.key.to_string(), tr_key(lang, m.key)))
        .collect();
    let type_options = [
        (0usize, tr_key(lang, "player:human")),
        (1usize, tr_key(lang, "player:ai")),
    ];
    let game_options = [
        ("game:normal".to_string(), tr_key(lang, "game:normal")),
        ("game:teach".to_string(), tr_key(lang, "game:teach")),
    ];

    ui.container(
        Style::column()
            .w_fill()
            .p(10)
            .gap(8)
            .bg(t.background)
            .border(1, t.border)
            .rounded(t.radius_lg),
    )
    .children(|ui| {
        section_title(ui, &tr_key(lang, "menu:playersetup"));
        for (ix, color) in [GoColor::Black, GoColor::White].into_iter().enumerate() {
            // M9-06: swap-players shortcut between the two cards (upstream
            // gui.kv:931-936 clickable stone, panels.py:91-94 `swap_players`).
            if ix == 1 {
                ui.row().w_fill().py(2).children(|ui| {
                    if ui
                        .button(tr_ui(lang, "menu:swapplayers"))
                        .icon(IconName::ArrowLeftRight)
                        .small()
                        .variant(cpui::ButtonVariant::Secondary)
                        .w_fill()
                        .clicked()
                    {
                        let black = ctrl.game.player_info(GoColor::Black).clone();
                        let white = ctrl.game.player_info(GoColor::White).clone();
                        ctrl.dispatch(UserAction::UpdatePlayer {
                            color: GoColor::Black,
                            player_type: white.player_type,
                            subtype: white.subtype,
                        });
                        ctrl.dispatch(UserAction::UpdatePlayer {
                            color: GoColor::White,
                            player_type: black.player_type,
                            subtype: black.subtype,
                        });
                    }
                });
            }
            let info = ctrl.game.player_info(color).clone();
            let cur_ptype = if info.is_ai() { 1usize } else { 0usize };
            let mut next_ptype = cur_ptype;
            let mut next_subtype = info.subtype.clone();
            let fallback_ai = if !ctrl.config.ui_state.ai_strategy.is_empty()
                && ai_metadata
                    .iter()
                    .any(|m| m.key == ctrl.config.ui_state.ai_strategy)
            {
                ctrl.config.ui_state.ai_strategy.clone()
            } else {
                "ai:default".to_string()
            };

            ui.key(format!("menu-player-{}", color.as_str()), |ui| {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    let is_black = color == GoColor::Black;
                    let fill = if is_black {
                        Color::hex(0x1A1A1E)
                    } else {
                        Color::hex(0xF6F4EE)
                    };
                    let ring = if is_black {
                        Color::hex(0x475569)
                    } else {
                        Color::hex(0x64748B)
                    };
                    let text_col = if is_black {
                        Color::hex(0xF8FAFC)
                    } else {
                        Color::hex(0x0F172A)
                    };
                    let letter = if is_black { "B" } else { "W" };
                    ui.canvas(26, 26).pointer_events_none().paint(move |p| {
                        p.rounded(Rect::new(1.0, 1.0, 24.0, 24.0), 12.0, fill);
                        p.circle((13.0, 13.0), 12.0, 1.3, ring);
                        let font = Font::ui(12.0);
                        let tw = p.measure(font, letter);
                        p.text(font, ((26.0 - tw) * 0.5, 5.5), letter, text_col);
                    });

                    ui.column().w(92.0).gap(2).children(|ui| {
                        ui.text(tr_key(lang, "player:type")).text_size(11.0).muted();
                        ui.select(&mut next_ptype, &type_options).w_fill();
                    });

                    ui.column().w_fill().gap(2).children(|ui| {
                        if next_ptype == 1 {
                            ui.text(tr_key(lang, "aistrategy")).text_size(11.0).muted();
                            let valid = ai_metadata.iter().any(|m| m.key == next_subtype);
                            if !valid {
                                next_subtype = fallback_ai.clone();
                            }
                            if !ai_options.is_empty() {
                                ui.select(&mut next_subtype, &ai_options).w_fill();
                            }
                        } else {
                            ui.text(tr_key(lang, "gametype")).text_size(11.0).muted();
                            if next_subtype != "game:teach" && next_subtype != "game:normal" {
                                next_subtype = "game:normal".to_string();
                            }
                            ui.select(&mut next_subtype, &game_options).w_fill();
                        }
                    });
                });
            });

            if next_ptype != cur_ptype {
                let (player_type, subtype) = if next_ptype == 1 {
                    (PlayerType::Ai, fallback_ai)
                } else {
                    (PlayerType::Human, "game:normal".to_string())
                };
                ctrl.dispatch(UserAction::UpdatePlayer {
                    color,
                    player_type,
                    subtype,
                });
            } else if next_subtype != info.subtype {
                let player_type = if cur_ptype == 1 {
                    ctrl.config.ui_state.ai_strategy = next_subtype.clone();
                    ctrl.persist_config();
                    PlayerType::Ai
                } else {
                    PlayerType::Human
                };
                ctrl.dispatch(UserAction::UpdatePlayer {
                    color,
                    player_type,
                    subtype: next_subtype,
                });
            }
        }
    });
}

fn actions_section(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState, lang: Lang) {
    let t = ui.theme();
    ui.column().w_fill().gap(2).children(|ui| {
        if menu_action_row(
            ui,
            IconName::FilePlus,
            &tr_key(lang, "menu:newgame"),
            "Ctrl-N",
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::NewGame);
        }
        if menu_action_row(ui, IconName::Save, &tr_key(lang, "menu:save"), "Ctrl-S") {
            ui.close_dialog(DLG_MAIN_MENU);
            match ctrl.game.sgf_filename.clone() {
                Some(path) => ctrl.dispatch(UserAction::SaveSgf(path)),
                None => state.file.save_request = true,
            }
        }
        if menu_action_row(
            ui,
            IconName::Download,
            &tr_key(lang, "menu:save-as"),
            "Ctrl-D",
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.file.save_request = true;
        }
        if menu_action_row(
            ui,
            IconName::FolderOpen,
            &tr_key(lang, "menu:load"),
            "Ctrl-L",
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.file.open_request = true;
        }
        if menu_action_row(ui, IconName::Archive, &tr_ui(lang, "records:title"), "") {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Records);
        }
        if menu_action_row(ui, IconName::Bookmark, &tr_ui(lang, "joseki:title"), "") {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Joseki);
        }
        if menu_action_row(ui, IconName::Sparkle, &tr_ui(lang, "dojo:classroom_menu"), "") {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.dojo.topic_filter = 1;
            state.modals.request(ModalId::Dojo);
        }
        if menu_action_row(ui, IconName::Play, &tr_ui(lang, "dojo:guided_9x9"), "") {
            ui.close_dialog(DLG_MAIN_MENU);
            ctrl.dispatch(UserAction::StartGuidedTeachingGame {
                board_size: 9,
                kyu_rank: 15.0,
            });
        }
        if menu_action_row(ui, IconName::FileText, &tr_ui(lang, "dojo:title"), "") {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.dojo.topic_filter = 0;
            state.modals.request(ModalId::Dojo);
        }
        if menu_action_row(ui, IconName::Award, &tr_ui(lang, "rating:title"), "") {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Rating);
        }
        if menu_action_row(ui, IconName::Globe, &tr_ui(lang, "ogs:title"), "") {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Ogs);
        }
        ui.row().w_fill().gap(6).py(4).children(|ui| {
            if ui
                .button(tr_ui(lang, "copy_sgf"))
                .icon(IconName::Copy)
                .small()
                .variant(cpui::ButtonVariant::Secondary)
                .w_fill()
                .clicked()
            {
                ui.copy_text(ctrl.sgf_string());
                ui.close_dialog(DLG_MAIN_MENU);
            }
            if ui
                .button(tr_ui(lang, "paste_sgf"))
                .icon(IconName::Clipboard)
                .small()
                .variant(cpui::ButtonVariant::Secondary)
                .w_fill()
                .clicked()
            {
                // Only clipboard text that actually looks like an SGF tree
                // (same heuristic as the global Ctrl+V shortcut).
                if let Some(text) = ui.clipboard_text().filter(|t| t.contains("(;")) {
                    ctrl.dispatch(UserAction::LoadSgfContent(text));
                }
                ui.close_dialog(DLG_MAIN_MENU);
            }
        });
        ui.separator();
        if menu_action_row(
            ui,
            IconName::Timer,
            &tr_key(lang, "menu:clocksettings"),
            "F5",
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Timer);
        }
        if menu_action_row(
            ui,
            IconName::Award,
            &tr_key(lang, "menu:teachsettings"),
            "F6",
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Teacher);
        }
        if menu_action_row(ui, IconName::Cpu, &tr_key(lang, "menu:aisettings"), "F7") {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Ai);
        }
        if menu_action_row(ui, IconName::Settings, &tr_key(lang, "menu:settings"), "F8") {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Engine);
        }
        if menu_action_row(
            ui,
            IconName::MessageSquare,
            &tr_ui(lang, "coach:settings_title"),
            "",
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::CoachSettings);
        }
        // M9-10: F9 distributed self-play training entry (upstream
        // gui.kv:1048-1052 `menu:distributed` → contribute popup).
        if menu_action_row(ui, IconName::Users, &tr_key(lang, "menu:distributed"), "F9") {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Contribute);
        }
        ui.separator();
        ui.row()
            .w_fill()
            .px(8)
            .py(4)
            .justify_between()
            .items_center()
            .children(|ui| {
                let mut sound_on = ctrl.config.general.stone_sound;
                ui.switch(&mut sound_on, tr_ui(lang, "stone_sound"));
                if sound_on != ctrl.config.general.stone_sound {
                    ctrl.dispatch(UserAction::ToggleStoneSound);
                }
                let mut dark_on = ctrl.config.ui_state.dark_mode;
                ui.switch(&mut dark_on, tr_ui(lang, "dark_mode"));
                if dark_on != ctrl.config.ui_state.dark_mode {
                    ctrl.dispatch(UserAction::ToggleDarkMode);
                }
            });
        let _ = t;
    });
}

fn menu_action_row(ui: &mut Ui<'_>, icon: IconName, label: &str, shortcut: &str) -> bool {
    let t = ui.theme();
    let (_, resp) = ui
        .container(
            Style::row()
                .w_fill()
                .px(8)
                .py(4)
                .gap(8)
                .items_center()
                .rounded(t.radius_sm),
        )
        .hover(|s| s.bg(t.muted))
        .children_with_response(|ui| {
            ui.icon(icon).size(15).text_color(t.muted_foreground);
            ui.text(label).text_sm().truncate();
            ui.spacer();
            ui.text(shortcut).text_size(11.0).mono().muted();
        });
    resp.clicked()
}

fn language_card(ui: &mut Ui<'_>, ctrl: &mut AppController, lang: Lang) {
    let t = ui.theme();
    let mut picked: Option<Lang> = None;
    ui.container(
        Style::column()
            .w_fill()
            .p(8)
            .gap(6)
            .bg(t.background)
            .border(1, t.border)
            .rounded(t.radius_lg),
    )
    .children(|ui| {
        ui.row().w_fill().items_center().children(|ui| {
            section_title(ui, &tr_key(lang, "menu:lang"));
            ui.spacer();
            ui.text(lang.native_name()).text_size(11.0).muted();
        });
        for pair in Lang::ALL.chunks(2) {
            ui.row().w_fill().gap(5).children(|ui| {
                for &item in pair {
                    let active = item == lang;
                    let border = if active { t.accent } else { t.border };
                    let bg = if active {
                        t.accent.alpha(0.14)
                    } else {
                        t.surface
                    };
                    let clicked = ui.key(item.code(), |ui| {
                        let (_, resp) = ui
                            .container(
                                Style::row()
                                    .w_fill()
                                    .px(8)
                                    .py(4)
                                    .gap(8)
                                    .items_center()
                                    .bg(bg)
                                    .border(1, border)
                                    .rounded(t.radius_sm),
                            )
                            .hover(|s| {
                                if active {
                                    s
                                } else {
                                    s.bg(t.muted).border(1, t.border_strong)
                                }
                            })
                            .children_with_response(|ui| {
                                ui.container(
                                    Style::row()
                                        .w(20)
                                        .h(14)
                                        .rounded(3)
                                        .overflow_hidden()
                                        .border(1, t.border),
                                )
                                .children(|ui| {
                                    draw_flag(ui, item);
                                });
                                ui.text(item.native_name())
                                    .text_size(12.0)
                                    .font_medium()
                                    .truncate();
                            });
                        resp.clicked()
                    });
                    if clicked {
                        picked = Some(item);
                    }
                }
            });
        }
    });
    if let Some(new_lang) = picked
        && new_lang != lang
    {
        ctrl.config.general.lang = new_lang.code().to_string();
        ctrl.persist_config();
        ctrl.bump_board();
    }
}

/// Crisp 20x14 pure-CPU vector flags for all 10 supported KaTrain locales.
fn draw_flag(ui: &mut Ui<'_>, lang: Lang) {
    ui.canvas(20, 14).pointer_events_none().paint(move |p| {
        let w = 20.0_f32;
        let h = 14.0_f32;
        match lang {
            Lang::En => {
                // Simplified UK Union Jack.
                p.rect(Rect::new(0.0, 0.0, w, h), Color::hex(0x012169));
                p.line((0.0, 0.0), (w, h), 2.8, Color::hex(0xFFFFFF));
                p.line((w, 0.0), (0.0, h), 2.8, Color::hex(0xFFFFFF));
                p.line((0.0, 0.0), (w, h), 1.3, Color::hex(0xC8102E));
                p.line((w, 0.0), (0.0, h), 1.3, Color::hex(0xC8102E));
                p.rect(Rect::new(0.0, 4.8, w, 4.4), Color::hex(0xFFFFFF));
                p.rect(Rect::new(7.8, 0.0, 4.4, h), Color::hex(0xFFFFFF));
                p.rect(Rect::new(0.0, 5.7, w, 2.6), Color::hex(0xC8102E));
                p.rect(Rect::new(8.7, 0.0, 2.6, h), Color::hex(0xC8102E));
            }
            Lang::De => {
                p.rect(Rect::new(0.0, 0.0, w, h / 3.0), Color::hex(0x111111));
                p.rect(Rect::new(0.0, h / 3.0, w, h / 3.0), Color::hex(0xDD0000));
                p.rect(
                    Rect::new(0.0, 2.0 * h / 3.0, w, h / 3.0 + 0.5),
                    Color::hex(0xFFCE00),
                );
            }
            Lang::Fr => {
                p.rect(Rect::new(0.0, 0.0, w / 3.0, h), Color::hex(0x0055A4));
                p.rect(Rect::new(w / 3.0, 0.0, w / 3.0, h), Color::hex(0xFFFFFF));
                p.rect(
                    Rect::new(2.0 * w / 3.0, 0.0, w / 3.0 + 0.5, h),
                    Color::hex(0xEF4135),
                );
            }
            Lang::Ua => {
                p.rect(Rect::new(0.0, 0.0, w, h * 0.5), Color::hex(0x0057B7));
                p.rect(Rect::new(0.0, h * 0.5, w, h * 0.5), Color::hex(0xFFD700));
            }
            Lang::Ru => {
                p.rect(Rect::new(0.0, 0.0, w, h / 3.0), Color::hex(0xFFFFFF));
                p.rect(Rect::new(0.0, h / 3.0, w, h / 3.0), Color::hex(0x0039A6));
                p.rect(
                    Rect::new(0.0, 2.0 * h / 3.0, w, h / 3.0 + 0.5),
                    Color::hex(0xD52B1E),
                );
            }
            Lang::ZhCn => {
                p.rect(Rect::new(0.0, 0.0, w, h), Color::hex(0xDE2910));
                let gold = Color::hex(0xFFDE00);
                p.rounded(Rect::new(2.8, 2.4, 3.6, 3.6), 1.8, gold);
                for (x, y) in [(7.4, 1.5), (8.6, 3.1), (8.6, 5.2), (7.4, 6.7)] {
                    p.rounded(Rect::new(x, y, 1.5, 1.5), 0.75, gold);
                }
            }
            Lang::ZhTw => {
                p.rect(Rect::new(0.0, 0.0, w, h), Color::hex(0xFE0000));
                p.rect(Rect::new(0.0, 0.0, w * 0.5, h * 0.5), Color::hex(0x000095));
                p.rounded(Rect::new(3.0, 1.5, 4.0, 4.0), 2.0, Color::hex(0xFFFFFF));
            }
            Lang::Ko => {
                p.rect(Rect::new(0.0, 0.0, w, h), Color::hex(0xFFFFFF));
                // Taegeuk circle (red top, blue bottom).
                p.rounded(Rect::new(6.8, 3.8, 6.4, 6.4), 3.2, Color::hex(0xCD2E3A));
                p.rect(Rect::new(6.8, 7.0, 6.4, 3.2), Color::hex(0x0047A0));
                p.rounded(Rect::new(6.8, 7.0, 6.4, 3.2), 1.6, Color::hex(0x0047A0));
                // Four black corner trigram marks.
                let ink = Color::hex(0x111111);
                p.line((2.5, 3.8), (4.6, 1.9), 1.1, ink);
                p.line((15.4, 1.9), (17.5, 3.8), 1.1, ink);
                p.line((2.5, 10.2), (4.6, 12.1), 1.1, ink);
                p.line((15.4, 12.1), (17.5, 10.2), 1.1, ink);
            }
            Lang::Jp => {
                p.rect(Rect::new(0.0, 0.0, w, h), Color::hex(0xFFFFFF));
                p.rounded(Rect::new(6.2, 3.2, 7.6, 7.6), 3.8, Color::hex(0xBC002D));
            }
            Lang::Tr => {
                let red = Color::hex(0xE30A17);
                let white = Color::hex(0xFFFFFF);
                p.rect(Rect::new(0.0, 0.0, w, h), red);
                p.rounded(Rect::new(4.2, 3.0, 8.0, 8.0), 4.0, white);
                p.rounded(Rect::new(5.8, 3.8, 6.4, 6.4), 3.2, red);
                p.rounded(Rect::new(12.2, 5.6, 2.8, 2.8), 1.4, white);
            }
        }
    });
}

// External links go through the shared `controls::open_external_url`.
