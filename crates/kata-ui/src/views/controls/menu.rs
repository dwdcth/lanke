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
        .title(match lang {
            Lang::ZhCn => "烂柯棋道",
            Lang::ZhTw => "爛柯棋道",
            _ => "LanKe",
        })
        .children(|ui| {
            let t = ui.theme();
            ui.column().w_fill().h_fill().gap(6).children(|ui| {
                ui.scroll().w_fill().h_fill().gap(4).children(|ui| {
                    player_setup_card(ui, ctrl, lang);
                    actions_section(ui, ctrl, state, lang);
                });
                ui.separator();
                pinned_appearance_and_lang(ui, ctrl, lang);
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
                                "https://github.com/dwdcth/lanke#readme",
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
                                "https://github.com/dwdcth/lanke/issues",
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
                        ui.text(tr_key(lang, "player:type")).selectable().text_size(11.0).muted();
                        ui.select(&mut next_ptype, &type_options).w_fill();
                    });

                    ui.column().w_fill().gap(2).children(|ui| {
                        if next_ptype == 1 {
                            ui.text(tr_key(lang, "aistrategy")).selectable().text_size(11.0).muted();
                            let valid = ai_metadata.iter().any(|m| m.key == next_subtype);
                            if !valid {
                                next_subtype = fallback_ai.clone();
                            }
                            if !ai_options.is_empty() {
                                ui.select(&mut next_subtype, &ai_options).w_fill();
                            }
                        } else {
                            ui.text(tr_key(lang, "gametype")).selectable().text_size(11.0).muted();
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
    let sc_map = ctrl.config.shortcuts.clone();
    let sc = |a| crate::shortcuts::shortcut_label_map(&sc_map, a);
    use crate::shortcuts::ShortcutAction as SA;
    ui.column().w_fill().gap(2).children(|ui| {
        // Section 1: Game & Files
        section_title(ui, &tr_ui(lang, "menu:sec_file"));
        if menu_action_row(
            ui,
            IconName::FilePlus,
            &tr_key(lang, "menu:newgame"),
            &sc(SA::NewGame),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::NewGame);
        }
        if menu_action_row(
            ui,
            IconName::Save,
            &tr_key(lang, "menu:save"),
            &sc(SA::SaveSgf),
        ) {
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
            &sc(SA::SaveSgfAs),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.file.save_request = true;
        }
        if menu_action_row(
            ui,
            IconName::FolderOpen,
            &tr_key(lang, "menu:load"),
            &sc(SA::OpenSgf),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.file.open_request = true;
        }
        if menu_action_row(ui, IconName::FileText, &tr_ui(lang, "game_info:menu"), "") {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::GameInfo);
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
        if ctrl.mode == kata_core::AppMode::Play
            && menu_action_row_danger(ui, IconName::Flag, &tr_key(lang, "resign"), "")
        {
            ui.close_dialog(DLG_MAIN_MENU);
            ctrl.dispatch(UserAction::Resign);
        }

        // Section 2: Study & Tools
        ui.separator();
        section_title(ui, &tr_ui(lang, "menu:sec_study"));
        if menu_action_row(
            ui,
            IconName::Archive,
            &tr_ui(lang, "records:title"),
            &sc(SA::OpenRecords),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Records);
        }
        if menu_action_row(
            ui,
            IconName::Bookmark,
            &tr_ui(lang, "joseki:title"),
            &sc(SA::OpenJoseki),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Joseki);
        }
        if menu_action_row(
            ui,
            IconName::Sparkle,
            &tr_ui(lang, "dojo:classroom_menu"),
            &sc(SA::OpenClassroom),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.dojo.topic_filter = 1;
            state.modals.request(ModalId::Dojo);
        }
        if menu_action_row(
            ui,
            IconName::Play,
            &tr_ui(lang, "dojo:guided_9x9"),
            &sc(SA::GuidedGame),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            ctrl.dispatch(UserAction::StartGuidedTeachingGame {
                board_size: 9,
                kyu_rank: 15.0,
            });
        }
        if menu_action_row(
            ui,
            IconName::FileText,
            &tr_ui(lang, "dojo:title"),
            &sc(SA::OpenDojo),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.dojo.topic_filter = 0;
            state.modals.request(ModalId::Dojo);
        }
        if menu_action_row(
            ui,
            IconName::Award,
            &tr_ui(lang, "rating:title"),
            &sc(SA::OpenRating),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Rating);
        }
        if menu_action_row(
            ui,
            IconName::Sparkle,
            &tr_ui(lang, "assess:title"),
            "",
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Assessment);
        }
        if menu_action_row(
            ui,
            IconName::Diagram,
            &tr_ui(lang, "battle_card:title"),
            &sc(SA::OpenBattleCard),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::BattleCard);
        }
        if menu_action_row(
            ui,
            IconName::Globe,
            &tr_ui(lang, "ogs:title"),
            &sc(SA::OpenOgs),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Ogs);
        }
        if menu_action_row(
            ui,
            IconName::MessageSquare,
            &tr_ui(lang, "coach:panel_title"),
            &sc(SA::OpenCoachPanel),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.set_info_tab_index(2);
            state.modals.request(ModalId::CoachPanel);
        }

        // Section 3: Settings & Logs
        ui.separator();
        section_title(ui, &tr_ui(lang, "menu:sec_settings"));
        if menu_action_row(
            ui,
            IconName::Settings,
            &tr_key(lang, "menu:settings"),
            &sc(SA::OpenEngineSettings),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Engine);
        }
        if menu_action_row(
            ui,
            IconName::Cpu,
            &tr_key(lang, "menu:aisettings"),
            &sc(SA::OpenAiSettings),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Ai);
        }
        if menu_action_row(
            ui,
            IconName::Award,
            &tr_key(lang, "menu:teachsettings"),
            &sc(SA::OpenTeacher),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Teacher);
        }
        if menu_action_row(
            ui,
            IconName::Timer,
            &tr_key(lang, "menu:clocksettings"),
            &sc(SA::OpenTimer),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Timer);
        }
        if menu_action_row(
            ui,
            IconName::MessageSquare,
            &tr_ui(lang, "coach:settings_title"),
            &sc(SA::OpenCoachSettings),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::CoachSettings);
        }
        if menu_action_row(
            ui,
            IconName::Keyboard,
            &tr_ui(lang, "shortcuts:title"),
            &sc(SA::OpenShortcuts),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Shortcuts);
        }
        if menu_action_row(ui, IconName::Terminal, &tr_ui(lang, "engine_log:menu"), "") {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::EngineLog);
        }
        // M9-10: F9 distributed self-play training entry.
        if menu_action_row(
            ui,
            IconName::Users,
            &tr_key(lang, "menu:distributed"),
            &sc(SA::OpenContribute),
        ) {
            ui.close_dialog(DLG_MAIN_MENU);
            state.modals.request(ModalId::Contribute);
        }
        if menu_action_row(ui, IconName::Sparkle, &tr_ui(lang, "onboarding:menu"), "") {
            ui.close_dialog(DLG_MAIN_MENU);
            ctrl.dispatch(UserAction::StartOnboardingTour);
        }
    });
}

/// Pinned footer panel keeping sound, dark mode, board theme, and language
/// (`简体中文` first) visible immediately without scrolling the drawer.
fn pinned_appearance_and_lang(ui: &mut Ui<'_>, ctrl: &mut AppController, lang: Lang) {
    let t = ui.theme();
    ui.container(
        Style::column()
            .w_fill()
            .p(8)
            .gap(6)
            .bg(t.background)
            .border(1, t.border)
            .rounded(t.radius),
    )
    .children(|ui| {
        ui.row()
            .w_fill()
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
        let current_board_theme =
            crate::theme::BoardTheme::from_config(&ctrl.config.ui_state.board_theme);
        let theme_opts: Vec<(usize, String)> = crate::theme::BOARD_THEMES
            .iter()
            .enumerate()
            .map(|(idx, (_, theme))| (idx, tr_ui(lang, theme.i18n_key())))
            .collect();
        let current_theme_idx = crate::theme::BOARD_THEMES
            .iter()
            .position(|(_, theme)| *theme == current_board_theme)
            .unwrap_or(0);
        let mut selected_theme = current_theme_idx;
        let lang_opts: Vec<(usize, String)> = Lang::ALL
            .iter()
            .enumerate()
            .map(|(idx, l)| (idx, l.native_name().to_string()))
            .collect();
        let current_lang_idx = Lang::ALL.iter().position(|&l| l == lang).unwrap_or(0);
        let mut selected_lang = current_lang_idx;
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.column().w_fill().gap(2).children(|ui| {
                ui.text(tr_ui(lang, "board_theme"))
                    .selectable()
                    .text_size(11.0)
                    .muted();
                ui.select(&mut selected_theme, &theme_opts).w_fill();
            });
            ui.column().w_fill().gap(2).children(|ui| {
                ui.text(tr_key(lang, "menu:lang"))
                    .selectable()
                    .text_size(11.0)
                    .muted();
                ui.select(&mut selected_lang, &lang_opts).w_fill();
            });
        });
        if selected_theme != current_theme_idx
            && let Some((_, next_theme)) = crate::theme::BOARD_THEMES.get(selected_theme)
        {
            ctrl.config.ui_state.board_theme = next_theme.key().to_string();
            ctrl.persist_config();
            ctrl.bump_board();
        }
        if selected_lang != current_lang_idx
            && let Some(&next_lang) = Lang::ALL.get(selected_lang)
        {
            ctrl.config.general.lang = next_lang.code().to_string();
            ctrl.persist_config();
            ctrl.bump_board();
        }
    });
}

fn menu_action_row(ui: &mut Ui<'_>, icon: IconName, label: &str, shortcut: &str) -> bool {
    menu_action_row_inner(ui, icon, label, shortcut, false)
}

fn menu_action_row_danger(
    ui: &mut Ui<'_>,
    icon: IconName,
    label: &str,
    shortcut: &str,
) -> bool {
    menu_action_row_inner(ui, icon, label, shortcut, true)
}

fn menu_action_row_inner(
    ui: &mut Ui<'_>,
    icon: IconName,
    label: &str,
    shortcut: &str,
    danger: bool,
) -> bool {
    let t = ui.theme();
    let icon_col = if danger { t.danger } else { t.muted_foreground };
    let text_col = if danger { t.danger } else { t.foreground };
    let (_, resp) = ui
        .container(
            Style::row()
                .w_fill()
                .px(8)
                .py(3)
                .gap(8)
                .items_center()
                .rounded(t.radius_sm),
        )
        .hover(|s| s.bg(t.muted))
        .children_with_response(|ui| {
            ui.icon(icon).size(15).text_color(icon_col);
            ui.text(label).text_sm().text_color(text_col).truncate();
            ui.spacer();
            ui.text(shortcut).text_size(11.0).mono().muted();
        });
    resp.clicked()
}

// External links go through the shared `controls::open_external_url`.
