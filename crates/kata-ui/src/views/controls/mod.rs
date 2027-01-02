//! Top bar (File dropdown, overlay quick toggles, analysis-options dropdown,
//! Play/Analyze switch, compact settings) and the bottom status bar.
//!
//! Split out of the former monolithic `controls.rs`: `playback.rs` holds the
//! board playback bar, `studio.rs` the right studio panel.

pub mod menu;
pub mod playback;
pub mod studio;

use cpui::{ButtonVariant, Color, IconName, Key, Shortcut, Style, Ui};
use kata_core::{AppMode, Lang};

use crate::actions::{ExtraAnalysisKind, OverlayKind, UserAction};
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::badge_pill;
use crate::i18n::{tr_inline, tr_key, tr_ui};
use crate::theme::{BOARD_THEMES, BoardTheme};
use crate::views::modals::ModalId;

/// Shared 6-mode move-number menu entries used by Display dropdown, playback
/// split-button upward dropdown, and playback right-click context menu.
pub(crate) fn move_number_menu_items(ui: &mut Ui<'_>, ctrl: &mut AppController, lang: Lang) {
    use crate::actions::MoveNumberMode as MNM;
    for (label_key, show, mode) in [
        ("mn:off", false, MNM::All),
        ("mn:last1", true, MNM::Last(1)),
        ("mn:last5", true, MNM::Last(5)),
        ("mn:last10", true, MNM::Last(10)),
        ("mn:branch", true, MNM::FromBranch),
        ("mn:all", true, MNM::All),
    ] {
        let checked = if !show {
            !ctrl.show_move_numbers
        } else {
            ctrl.show_move_numbers && ctrl.move_number_mode == mode
        };
        if ui
            .menu_item(tr_ui(lang, label_key))
            .checked(checked)
            .clicked()
        {
            ctrl.dispatch(UserAction::SetMoveNumberMode { show, mode });
        }
    }
}

/// Open a URL with the platform browser. CPUI 0.4.3 has no hyperlink /
/// open-url widget, so this is the single shared spawner for the main menu
/// drawer, the contribute dialog and the engine recovery dialog (tests stay
/// inert). Desktop platforms use their opener; other unixes fall back to
/// `xdg-open`, and remaining platforms are a no-op.
pub(crate) fn open_external_url(url: &str) {
    #[cfg(test)]
    {
        let _ = url;
    }
    #[cfg(all(not(test), target_os = "macos"))]
    {
        let _ = std::process::Command::new("open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(all(not(test), target_os = "linux"))]
    {
        let _ = std::process::Command::new("xdg-open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(all(not(test), target_os = "windows"))]
    {
        // The empty "" title keeps URLs with scheme separators from being
        // swallowed as the window title by `start`.
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(all(
        not(test),
        all(unix, not(any(target_os = "macos", target_os = "linux")))
    ))]
    {
        // BSD & friends: xdg-open is the de-facto standard opener.
        let _ = std::process::Command::new("xdg-open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

/// Top bar: left cluster (`[≡ Menu]`, `[Display ▾]` + wide-screen quick
/// overlays, `[Analysis ▾]`, Hint / Draft / Guess / Edit) and right cluster
/// (`Library`, `[Play | Analysis]`, `[Settings ▾]`, dark mode, engine badge).
/// Wraps cleanly into two balanced rows on narrow windows.
fn top_bar_left_items(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    lang: Lang,
    narrow: bool,
) {
    file_menu(ui, ctrl, state, lang);
    if !narrow {
        ui.vertical_separator();
    }
    display_and_quick_overlays(ui, ctrl, state, lang);
    analysis_options_menu(ui, ctrl, state, lang);
    if !narrow {
        ui.vertical_separator();
    }
    // Progressive hint button (H: 0->1->2->3->0).
    let hint_tier = ctrl.hint.tier;
    let hint_label = if hint_tier > 0 {
        if narrow {
            format!("{hint_tier}/3")
        } else {
            format!("{} {hint_tier}/3", tr_ui(lang, "hint:btn"))
        }
    } else {
        tr_ui(lang, "hint:btn")
    };
    let mut hint_btn = ui.button(hint_label).icon(IconName::Sparkle).small();
    hint_btn = if hint_tier > 0 {
        hint_btn.variant(ButtonVariant::Secondary)
    } else {
        hint_btn.ghost()
    };
    let hint_tip = crate::shortcuts::shortcut_label_map(
        &ctrl.config.shortcuts,
        crate::shortcuts::ShortcutAction::ProgressiveHint,
    );
    let hint_resp = hint_btn.response();
    crate::views::onboarding::anchor_tip(ui, &hint_resp, ctrl, state, "hint", &hint_tip);
    if hint_resp.clicked() {
        ctrl.dispatch(UserAction::RequestProgressiveHint);
    }
    // Draft (试下推演) toggle.
    let in_draft = ctrl.game.is_in_draft();
    let mut draft_btn = ui
        .button(if in_draft && !narrow {
            tr_ui(lang, "draft:active")
        } else {
            tr_ui(lang, "draft:toggle")
        })
        .icon(IconName::Flask)
        .small()
        .disabled(ctrl.assessment.board_exam_active);
    draft_btn = if in_draft {
        draft_btn.variant(ButtonVariant::Secondary)
    } else {
        draft_btn.ghost()
    };
    let draft_tip = crate::shortcuts::shortcut_label_map(
        &ctrl.config.shortcuts,
        crate::shortcuts::ShortcutAction::ToggleDraftMode,
    );
    let draft_resp = draft_btn.response();
    crate::views::onboarding::anchor_tip(ui, &draft_resp, ctrl, state, "draft", &draft_tip);
    if draft_resp.clicked() {
        ctrl.dispatch(UserAction::ToggleDraftMode);
    }
    // Guess-the-Move mode toggle (moved out of Analysis options).
    let in_guess = ctrl.guess.active;
    let mut guess_btn = ui
        .button(tr_ui(lang, "guess:short_btn"))
        .icon(IconName::Compass)
        .small()
        .disabled(ctrl.assessment.board_exam_active);
    guess_btn = if in_guess {
        guess_btn.variant(ButtonVariant::Secondary)
    } else {
        guess_btn.ghost()
    };
    let guess_resp = guess_btn.response();
    crate::views::onboarding::anchor_tip(ui, &guess_resp, ctrl, state, "guess", "");
    if guess_resp.clicked() {
        if in_guess {
            ctrl.dispatch(UserAction::StopGuessMode);
        } else {
            ctrl.dispatch(UserAction::StartGuessMode(ctrl.guess.side));
        }
    }
    // Edit mode toggle.
    let in_edit = ctrl.edit.active;
    let mut edit_btn = ui
        .button(tr_ui(lang, "edit:btn"))
        .icon(IconName::Edit)
        .small()
        .disabled(ctrl.assessment.board_exam_active);
    edit_btn = if in_edit {
        edit_btn.variant(ButtonVariant::Secondary)
    } else {
        edit_btn.ghost()
    };
    let edit_resp = edit_btn.response();
    crate::views::onboarding::anchor_tip(ui, &edit_resp, ctrl, state, "edit", "");
    if edit_resp.clicked() {
        ctrl.dispatch(UserAction::ToggleEditMode);
    }
}

fn top_bar_right_items(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    lang: Lang,
    compact_sidebar: bool,
) {
    let rec_sc = crate::shortcuts::shortcut_label_map(
        &ctrl.config.shortcuts,
        crate::shortcuts::ShortcutAction::OpenRecords,
    );
    let rec_resp = ui
        .button(tr_ui(lang, "records:short_btn"))
        .icon(IconName::Archive)
        .small()
        .ghost()
        .response();
    crate::views::onboarding::anchor_tip(ui, &rec_resp, ctrl, state, "records", &rec_sc);
    if rec_resp.clicked() {
        state.modals.request(ModalId::Records);
    }
    let mut mode = if ctrl.mode == AppMode::Play {
        0usize
    } else {
        1usize
    };
    let (changed, mode_resp) = ui
        .row()
        .gap(0)
        .items_center()
        .children_with_response(|ui| {
            ui.segmented(&mut mode).small().children(|group| {
                group.item(0, tr_key(lang, "btn:Play"));
                group.item(1, tr_key(lang, "btn:Analysis"));
            })
        });
    let mode_sc = crate::shortcuts::shortcut_label_map(
        &ctrl.config.shortcuts,
        crate::shortcuts::ShortcutAction::ToggleMode,
    );
    crate::views::onboarding::anchor_tip(ui, &mode_resp, ctrl, state, "mode_switch", &mode_sc);
    if changed {
        let target = if mode == 0 {
            AppMode::Play
        } else {
            AppMode::Analyze
        };
        if target != ctrl.mode {
            ctrl.dispatch(UserAction::ToggleMode);
        }
    }
    settings_menu(ui, ctrl, state, lang);
    let dark_resp = ui
        .button("")
        .icon(if ctrl.config.ui_state.dark_mode {
            IconName::Sun
        } else {
            IconName::Moon
        })
        .small()
        .ghost()
        .response();
    crate::views::onboarding::anchor_tip(ui, &dark_resp, ctrl, state, "dark_mode", "");
    if dark_resp.clicked() {
        ctrl.dispatch(UserAction::ToggleDarkMode);
    }
    if compact_sidebar {
        let sheet_open = ui.is_dialog_open(crate::views::modals::DLG_COMPACT_STUDIO);
        let mut panel_btn = ui
            .button("")
            .icon(if sheet_open {
                IconName::PanelRight
            } else {
                IconName::PanelRightCollapsed
            })
            .small()
            .tooltip(tr_ui(
                lang,
                if sheet_open {
                    "panel:hide_studio"
                } else {
                    "panel:show_studio"
                },
            ));
        panel_btn = if sheet_open {
            panel_btn.variant(ButtonVariant::Secondary)
        } else {
            panel_btn.ghost()
        };
        let panel_resp = panel_btn.response();
        state.compact_studio_btn_rect = panel_resp.rect();
        if panel_resp.clicked() {
            if sheet_open {
                ui.close_dialog(crate::views::modals::DLG_COMPACT_STUDIO);
            } else {
                ui.open_dialog(crate::views::modals::DLG_COMPACT_STUDIO);
            }
        }
    } else {
        state.compact_studio_btn_rect = cpui::Rect::default();
    }
    engine_badge(ui, ctrl, state);
}

pub fn top_bar(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let win_w = ui.window_size().0;
    let is_cjk = matches!(lang, Lang::ZhCn | Lang::ZhTw | Lang::Jp | Lang::Ko);
    let is_verbose_locale = matches!(lang, Lang::De | Lang::Fr | Lang::Ru | Lang::Ua | Lang::Tr);
    let narrow = win_w < 1120.0;
    let compact_sidebar = win_w < crate::app::COMPACT_SIDEBAR_BREAKPOINT && state.zen_mode == 0;
    let top_two_row_threshold = if is_cjk {
        860.0
    } else if is_verbose_locale {
        1160.0
    } else {
        980.0
    };
    let top_two_row = win_w < top_two_row_threshold;

    if top_two_row {
        let top_reserved_h = if is_verbose_locale && win_w < 740.0 {
            t.control_height_sm * 3.0 + 16.0
        } else {
            t.control_height_sm * 2.0 + 12.0
        };
        let bar = Style::column()
            .w_fill()
            .min_h(top_reserved_h)
            .px(6)
            .py(4)
            .gap(4)
            .bg(t.surface);
        ui.container(bar).children(|ui| {
            ui.container(
                Style::row()
                    .flex_wrap()
                    .w_fill()
                    .min_h(t.control_height_sm)
                    .gap(2)
                    .items_center(),
            )
            .children(|ui| {
                top_bar_left_items(ui, ctrl, state, lang, true);
            });
            ui.container(
                Style::row()
                    .flex_wrap()
                    .w_fill()
                    .min_h(t.control_height_sm)
                    .gap(2)
                    .justify_between()
                    .items_center(),
            )
            .children(|ui| {
                top_bar_right_items(ui, ctrl, state, lang, compact_sidebar);
            });
        });
        return;
    }

    let bar = Style::row()
        .flex_wrap()
        .w_fill()
        .min_h(t.control_height_sm + 8.0)
        .px(if narrow { 6 } else { 10 })
        .py(4)
        .gap(if narrow { 4 } else { 6 })
        .justify_between()
        .items_center()
        .bg(t.surface);
    ui.container(bar).children(|ui| {
        ui.row()
            .gap(if narrow { 2 } else { 4 })
            .items_center()
            .children(|ui| {
                top_bar_left_items(ui, ctrl, state, lang, narrow);
            });
        ui.row()
            .gap(if narrow { 2 } else { 4 })
            .items_center()
            .children(|ui| {
                top_bar_right_items(ui, ctrl, state, lang, compact_sidebar);
            });
    });
}

/// M5-55: compact pause/stop quick controls shown next to the lock badge in
/// the status bar while contributing (upstream esc stop / P pause,
/// __main__.py:770-776,784-785).
fn contribute_quick_buttons(ui: &mut Ui<'_>, ctrl: &mut AppController) {
    let lang = ctrl.config.general.parsed_lang();
    let paused = ctrl
        .contribute
        .engine
        .as_ref()
        .is_some_and(|e| e.is_paused());
    let mut pause_btn = ui
        .button("")
        .icon(if paused {
            IconName::Play
        } else {
            IconName::Pause
        })
        .small()
        .ghost();
    if paused {
        pause_btn = pause_btn.variant(ButtonVariant::Secondary);
    }
    let tip = if paused {
        tr_ui(lang, "timer:resume")
    } else {
        tr_ui(lang, "timer:pause")
    };
    if pause_btn.tooltip(tip).clicked() {
        ctrl.dispatch(UserAction::ToggleContributePause);
    }
    if ui
        .button("")
        .icon(IconName::Stop)
        .small()
        .ghost()
        .tooltip(tr_ui(lang, "contrib:stop"))
        .clicked()
    {
        ctrl.dispatch(UserAction::StopContribute);
    }
}

/// Left main menu trigger opening the upstream-aligned slide-out drawer.
fn file_menu(ui: &mut Ui<'_>, ctrl: &AppController, state: &mut AppUiState, lang: Lang) {
    let btn = ui
        .button(tr_ui(lang, "menu"))
        .icon(IconName::Menu)
        .small()
        .ghost()
        .response();
    state.file_menu_rect = btn.rect();
    crate::views::onboarding::anchor_tip(ui, &btn, ctrl, state, "menu", "");
    if btn.clicked() {
        state.modals.request(ModalId::MainMenu);
    }
}

/// Unified `[Display ▾]` dropdown (5 overlays, board themes, mini eval
/// board, memory display mode, move numbers) plus the 2 highest-frequency
/// quick checkboxes (`Top Moves` & `Territory`) when the window is wide.
fn display_and_quick_overlays(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    lang: Lang,
) {
    let shortcuts = ctrl.config.shortcuts.clone();
    let sc = |a| crate::shortcuts::shortcut_label_map(&shortcuts, a);
    let sc_res = |a| crate::shortcuts::resolve_shortcut_map(&shortcuts, a);
    use crate::shortcuts::ShortcutAction as SA;
    let overlays = match ctrl.mode {
        AppMode::Play => ctrl.config.ui_state.play_overlays.clone(),
        AppMode::Analyze => ctrl.config.ui_state.analyze_overlays.clone(),
    };
    let is_cjk = matches!(lang, Lang::ZhCn | Lang::ZhTw | Lang::Jp | Lang::Ko);
    let quick_pair_min_w = if is_cjk { 1240.0 } else { 1340.0 };
    let show_quick_pair = ui.window_size().0 >= quick_pair_min_w;
    let (_, row_resp) = ui
        .row()
        .gap(8)
        .items_center()
        .children_with_response(|ui| {
            let disp_btn = ui
                .button(tr_ui(lang, "menu:display_btn"))
                .icon(IconName::Eye)
                .small()
                .ghost()
                .response();
            state.display_menu_rect = disp_btn.rect();
            crate::views::onboarding::anchor_tip(ui, &disp_btn, ctrl, state, "display_menu", "");
            let cur_theme = BoardTheme::from_config(&ctrl.config.ui_state.board_theme);
            state.popup_menu_open |= ui.dropdown_menu(&disp_btn).children(|ui| {
                // Group 1: Analysis Overlays
                ui.menu_label(tr_ui(lang, "display:grp_overlays"));
                let mut item = ui
                    .menu_item(tr_key(lang, "analysis:nextmoves"))
                    .checked(overlays.show_children);
                if let Some(s) = sc_res(SA::OverlayChildren) {
                    item = item.shortcut(s);
                }
                if item.clicked() {
                    ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Children));
                }
                let mut item = ui
                    .menu_item(tr_key(lang, "analysis:dots"))
                    .checked(overlays.eval);
                if let Some(s) = sc_res(SA::OverlayEval) {
                    item = item.shortcut(s);
                }
                if item.clicked() {
                    ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Eval));
                }
                let mut item = ui
                    .menu_item(tr_key(lang, "analysis:topmoves"))
                    .checked(overlays.hints)
                    .disabled(overlays.policy);
                if let Some(s) = sc_res(SA::OverlayHints) {
                    item = item.shortcut(s);
                }
                if item.clicked() {
                    ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Hints));
                }
                let mut item = ui
                    .menu_item(tr_key(lang, "analysis:policy"))
                    .checked(overlays.policy);
                if let Some(s) = sc_res(SA::OverlayPolicy) {
                    item = item.shortcut(s);
                }
                if item.clicked() {
                    ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Policy));
                }
                let mut item = ui
                    .menu_item(tr_key(lang, "analysis:territory"))
                    .checked(overlays.ownership);
                if let Some(s) = sc_res(SA::OverlayOwnership) {
                    item = item.shortcut(s);
                }
                if item.clicked() {
                    ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Ownership));
                }
                let mut item = ui
                    .menu_item(tr_ui(lang, "top_move:menu_customize"))
                    .icon(IconName::Settings);
                if let Some(s) = sc_res(SA::OpenTeacher) {
                    item = item.shortcut(s);
                }
                if item.clicked() {
                    state.modals.request(ModalId::Teacher);
                }

                // Group 2: Board Appearance
                ui.menu_separator();
                ui.menu_label(tr_ui(lang, "display:grp_board"));
                for (_, theme) in BOARD_THEMES {
                    if ui
                        .menu_item(tr_ui(lang, theme.i18n_key()))
                        .checked(cur_theme == theme)
                        .clicked()
                    {
                        ctrl.config.ui_state.board_theme = theme.key().to_string();
                        ctrl.persist_config();
                        ctrl.bump_board();
                    }
                }
                if ui
                    .menu_item(tr_ui(lang, "mini_eval:menu_toggle"))
                    .icon(IconName::Diagram)
                    .checked(ctrl.config.ui_state.show_mini_eval_board)
                    .clicked()
                {
                    ctrl.dispatch(UserAction::ToggleMiniEvalBoard);
                }

                // Group 3: Memory Display (One-color / Blindfold)
                ui.menu_separator();
                ui.menu_label(tr_ui(lang, "display:section"));
                use crate::actions::BoardDisplayMode as BDM;
                for (label_key, mode) in [
                    ("display:normal", BDM::Normal),
                    ("display:one_color_b", BDM::OneColorBlack),
                    ("display:one_color_w", BDM::OneColorWhite),
                    ("display:blind_5", BDM::Blindfold(5)),
                    ("display:blind_3", BDM::Blindfold(3)),
                    ("display:blind_0", BDM::Blindfold(0)),
                ] {
                    if ui
                        .menu_item(tr_ui(lang, label_key))
                        .checked(ctrl.display_mode == mode)
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::SetBoardDisplayMode(mode));
                    }
                }

                // Group 4: Move Numbers
                ui.menu_separator();
                ui.menu_label(tr_ui(lang, "display:grp_move_nums"));
                move_number_menu_items(ui, ctrl, lang);
            }).is_some();

            if show_quick_pair {
                let mut hints = overlays.hints;
                let r = ui
                    .checkbox(&mut hints, tr_inline(lang, "analysis:topmoves"))
                    .disabled(overlays.policy)
                    .response();
                crate::views::onboarding::anchor_tip(
                    ui,
                    &r,
                    ctrl,
                    state,
                    "overlay_hints",
                    &sc(SA::OverlayHints),
                );
                if hints != overlays.hints {
                    ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Hints));
                }

                let mut ownership = overlays.ownership;
                let r = ui
                    .checkbox(&mut ownership, tr_inline(lang, "analysis:territory"))
                    .response();
                crate::views::onboarding::anchor_tip(
                    ui,
                    &r,
                    ctrl,
                    state,
                    "overlay_ownership",
                    &sc(SA::OverlayOwnership),
                );
                if ownership != overlays.ownership {
                    ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Ownership));
                }
            }
        });
    crate::views::onboarding::anchor(state, "overlays", row_resp.rect());
}

/// `[⋮ Analysis]` dropdown organized into 4 labeled sections:
/// Compute / Region & Candidates / Study Modes / Tools (+ Stop Analysis).
fn analysis_options_menu(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    lang: Lang,
) {
    let btn = ui
        .button(tr_key(lang, "btn:Analyze"))
        .icon(IconName::More)
        .small()
        .variant(ButtonVariant::Secondary)
        .response();
    state.analysis_menu_rect = btn.rect();
    crate::views::onboarding::anchor_tip(ui, &btn, ctrl, state, "analysis_menu", "");
    let shortcuts = ctrl.config.shortcuts.clone();
    state.popup_menu_open |= ui.dropdown_menu(&btn).children(|ui| {
        let sc = |a| crate::shortcuts::resolve_shortcut_map(&shortcuts, a);
        use crate::shortcuts::ShortcutAction as SA;

        // 1. Compute actions
        ui.menu_label(tr_ui(lang, "analysis:grp_compute"));
        let mut item = ui.menu_item(tr_key(lang, "analysis:extra")).icon(IconName::ZoomIn);
        if let Some(s) = sc(SA::AnalyzeExtra) { item = item.shortcut(s); }
        if item.clicked() {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Extra));
        }
        let mut item = ui.menu_item(tr_key(lang, "analysis:equalize")).icon(IconName::Compare);
        if let Some(s) = sc(SA::AnalyzeEqualize) { item = item.shortcut(s); }
        if item.clicked() {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Equalize));
        }
        let mut item = ui.menu_item(tr_key(lang, "analysis:sweep")).icon(IconName::Move);
        if let Some(s) = sc(SA::AnalyzeSweep) { item = item.shortcut(s); }
        if item.clicked() {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Sweep));
        }
        let mut item = ui.menu_item(tr_key(lang, "analysis:alternatives")).icon(IconName::GitFork);
        if let Some(s) = sc(SA::AnalyzeAlternative) { item = item.shortcut(s); }
        if item.clicked() {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Alternative));
        }
        if let Some(sec_prof_id) = ctrl
            .secondary_engine_profile("")
            .map(|p| p.id.clone())
            && ui
                .menu_item(tr_ui(lang, "crosscheck:run"))
                .icon(IconName::Compare)
                .disabled(ctrl.cross_check.running)
                .clicked()
        {
            ctrl.dispatch(UserAction::RequestCrossCheck(sec_prof_id));
        }
        let mut item = ui
            .menu_item(tr_key(lang, "analysis:continuous"))
            .icon(if ctrl.pondering {
                IconName::Pause
            } else {
                IconName::Play
            });
        if let Some(s) = sc(SA::TogglePonder) { item = item.shortcut(s); }
        if item.clicked() {
            ctrl.dispatch(UserAction::TogglePonder);
        }
        let mut item = ui.menu_item(tr_key(lang, "analysis:aimove")).icon(IconName::Cpu);
        if let Some(s) = sc(SA::AiMove) { item = item.shortcut(s); }
        if item.clicked() {
            ctrl.dispatch(UserAction::RequestAiMove);
        }
        let mut item = ui
            .menu_item(tr_key(lang, "analysis:reset"))
            .icon(IconName::RotateCcw);
        if let Some(s) = sc(SA::ResetAnalysis) { item = item.shortcut(s); }
        if item.clicked() {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::ResetCurrent));
        }

        // 2. Region & candidate display / filtering
        ui.menu_separator();
        ui.menu_label(tr_ui(lang, "analysis:grp_filter"));
        let mut item = ui
            .menu_item(tr_key(lang, "analysis:region"))
            .icon(IconName::Crop)
            .checked(ctrl.selecting_roi);
        if let Some(s) = sc(SA::SelectRoi) { item = item.shortcut(s); }
        if item.clicked() {
            ctrl.selecting_roi = !ctrl.selecting_roi;
            ctrl.bump_board();
        }
        let mut item = ui
            .menu_item(tr_ui(lang, "analysis:roi_zoom"))
            .icon(IconName::ZoomIn)
            .checked(ctrl.zoom_to_roi);
        if let Some(s) = sc(SA::ToggleRoiZoom) { item = item.shortcut(s); }
        if item.clicked() {
            ctrl.dispatch(UserAction::ToggleRoiZoom);
        }
        let mut item = ui
            .menu_item(tr_ui(lang, "pv:lock"))
            .icon(if ctrl.pv_locked { IconName::Lock } else { IconName::Unlock })
            .checked(ctrl.pv_locked);
        if let Some(s) = sc(SA::TogglePvLock) { item = item.shortcut(s); }
        if item.clicked() {
            ctrl.dispatch(UserAction::TogglePvLock);
        }
        let max_c = ctrl.config.ui_state.candidate_max_count;
        let max_lbl = if max_c == 0 {
            tr_ui(lang, "cand:filter_all")
        } else {
            max_c.to_string()
        };
        if ui
            .menu_item(tr_ui(lang, "cand:max_count").replace("{val}", &max_lbl))
            .icon(IconName::Layers)
            .clicked()
        {
            ctrl.dispatch(UserAction::CycleCandidateMaxCount);
        }
        let (pl, wl) = (
            ctrl.config.ui_state.candidate_max_point_loss,
            ctrl.config.ui_state.candidate_max_winrate_loss,
        );
        let loss_lbl = if pl > 0.0 {
            format!("≤{pl:.0}")
        } else if wl > 0.0 {
            format!("≤{:.0}%", wl * 100.0)
        } else {
            tr_ui(lang, "cand:filter_off")
        };
        if ui
            .menu_item(tr_ui(lang, "cand:loss_filter").replace("{val}", &loss_lbl))
            .icon(IconName::Filter)
            .clicked()
        {
            ctrl.dispatch(UserAction::CycleCandidateLossFilter);
        }
        let active_displays = ctrl.config.trainer.active_top_move_displays();
        let display_summary = if active_displays.is_empty() {
            tr_key(lang, "top_move_nothing")
        } else {
            active_displays
                .iter()
                .map(|d| match d {
                    kata_core::TopMoveDisplay::Winrate => tr_key(lang, "top_move_winrate"),
                    kata_core::TopMoveDisplay::Score => tr_key(lang, "top_move_score"),
                    kata_core::TopMoveDisplay::DeltaScore => tr_key(lang, "top_move_delta_score"),
                    kata_core::TopMoveDisplay::DeltaWinrate => {
                        tr_key(lang, "top_move_delta_winrate")
                    }
                    kata_core::TopMoveDisplay::Visits => tr_key(lang, "top_move_visits"),
                    kata_core::TopMoveDisplay::Nothing => tr_key(lang, "top_move_nothing"),
                })
                .collect::<Vec<_>>()
                .join("/")
        };
        if ui
            .menu_item(tr_ui(lang, "top_move:menu_cycle").replace("{val}", &display_summary))
            .icon(IconName::Diagram)
            .tooltip(tr_ui(lang, "top_move:menu_cycle_tip"))
            .clicked()
        {
            ctrl.dispatch(UserAction::CycleTopMoveDisplayPreset);
        }
        let mut item = ui
            .menu_item(tr_ui(lang, "top_move:menu_customize"))
            .icon(IconName::Settings);
        if let Some(s) = sc(SA::OpenTeacher) { item = item.shortcut(s); }
        if item.clicked() {
            state.modals.request(ModalId::Teacher);
        }

        // 3. Study modes
        ui.menu_separator();
        ui.menu_label(tr_ui(lang, "analysis:grp_modes"));
        let item = ui
            .menu_item(tr_ui(lang, "guess:start"))
            .icon(IconName::Compass)
            .checked(ctrl.guess.active);
        if item.clicked() {
            if ctrl.guess.active {
                ctrl.dispatch(UserAction::StopGuessMode);
            } else {
                ctrl.dispatch(UserAction::StartGuessMode(ctrl.guess.side));
            }
        }
        let mut item = ui
            .menu_item(tr_key(lang, "analysis:insert"))
            .icon(IconName::PlusCircle)
            .checked(ctrl.game.insert_mode);
        if let Some(s) = sc(SA::ToggleInsertMode) { item = item.shortcut(s); }
        if item.clicked() {
            ctrl.dispatch(UserAction::ToggleInsertMode);
        }
        let mut item = ui.menu_item(tr_key(lang, "analysis:playtoend")).icon(IconName::Flag);
        if let Some(s) = sc(SA::SelfplayToEnd) { item = item.shortcut(s); }
        if item.clicked() {
            ctrl.dispatch(UserAction::SelfplayToEnd);
        }

        // 4. Review tools
        ui.menu_separator();
        ui.menu_label(tr_ui(lang, "analysis:grp_tools"));
        let mut item = ui.menu_item(tr_key(lang, "analysis:game")).icon(IconName::FileSearch);
        if let Some(s) = sc(SA::OpenReanalyze) { item = item.shortcut(s); }
        if item.clicked() {
            state.modals.request(ModalId::Reanalyze);
        }
        let mut item = ui.menu_item(tr_key(lang, "analysis:report")).icon(IconName::Diagram);
        if let Some(s) = sc(SA::OpenReport) { item = item.shortcut(s); }
        if item.clicked() {
            state.modals.request(ModalId::Report);
        }
        let mut item = ui.menu_item(tr_key(lang, "analysis:tsumegoframe")).icon(IconName::Table);
        if let Some(s) = sc(SA::OpenTsumego) { item = item.shortcut(s); }
        if item.clicked() {
            state.modals.request(ModalId::Tsumego);
        }
        if ui
            .menu_item(tr_ui(lang, "engine:terminal_score"))
            .icon(IconName::Flag)
            .clicked()
        {
            ctrl.dispatch(UserAction::RequestTerminalScore);
        }

        // Emergency stop
        ui.menu_separator();
        if ui
            .menu_item(tr_ui(lang, "stop_analysis"))
            .icon(IconName::Stop)
            .shortcut(Shortcut::new(Key::Escape))
            .danger()
            .clicked()
        {
            ctrl.dispatch(UserAction::StopAnalysis);
        }
    }).is_some();
}

/// Focused `[Settings ▾]` dropdown: configuration dialogs, engine profiles,
/// engine controls & logs, and onboarding tour (no duplicated study modules).
fn settings_menu(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState, lang: Lang) {
    let eng_tip = crate::shortcuts::shortcut_label_map(
        &ctrl.config.shortcuts,
        crate::shortcuts::ShortcutAction::OpenEngineSettings,
    );
    let eng_btn = ui
        .button(tr_ui(lang, "menu:settings_btn"))
        .icon(IconName::Settings)
        .small()
        .ghost()
        .response();
    state.settings_menu_rect = eng_btn.rect();
    crate::views::onboarding::anchor_tip(ui, &eng_btn, ctrl, state, "engine_menu", &eng_tip);
    state.popup_menu_open |= ui.dropdown_menu(&eng_btn).children(|ui| {
        let sc = |a| crate::shortcuts::resolve_shortcut(&ctrl.config, a);
        use crate::shortcuts::ShortcutAction as SA;

        // 1. Settings dialogs
        ui.menu_label(tr_ui(lang, "settings:grp_dialogs"));
        let mut item = ui.menu_item(tr_key(lang, "menu:settings")).icon(IconName::Settings);
        if let Some(s) = sc(SA::OpenEngineSettings) { item = item.shortcut(s); }
        if item.clicked() {
            state.modals.request(ModalId::Engine);
        }
        let mut item = ui.menu_item(tr_key(lang, "menu:aisettings")).icon(IconName::Cpu);
        if let Some(s) = sc(SA::OpenAiSettings) { item = item.shortcut(s); }
        if item.clicked() {
            state.modals.request(ModalId::Ai);
        }
        let mut item = ui.menu_item(tr_key(lang, "menu:teachsettings")).icon(IconName::Award);
        if let Some(s) = sc(SA::OpenTeacher) { item = item.shortcut(s); }
        if item.clicked() {
            state.modals.request(ModalId::Teacher);
        }
        let mut item = ui.menu_item(tr_key(lang, "menu:clocksettings")).icon(IconName::Timer);
        if let Some(s) = sc(SA::OpenTimer) { item = item.shortcut(s); }
        if item.clicked() {
            state.modals.request(ModalId::Timer);
        }
        let mut item = ui
            .menu_item(tr_ui(lang, "coach:settings_title"))
            .icon(IconName::MessageSquare);
        if let Some(s) = sc(SA::OpenCoachSettings) { item = item.shortcut(s); }
        if item.clicked() {
            state.modals.request(ModalId::CoachSettings);
        }
        let mut item = ui.menu_item(tr_ui(lang, "shortcuts:title")).icon(IconName::Keyboard);
        if let Some(s) = sc(SA::OpenShortcuts) { item = item.shortcut(s); }
        if item.clicked() {
            state.modals.request(ModalId::Shortcuts);
        }
        let mut item = ui.menu_item(tr_key(lang, "menu:distributed")).icon(IconName::Users);
        if let Some(s) = sc(SA::OpenContribute) { item = item.shortcut(s); }
        if item.clicked() {
            state.modals.request(ModalId::Contribute);
        }

        // 2. Engine profiles
        if !ctrl.config.engine.profiles.is_empty() {
            ui.menu_separator();
            ui.menu_label(tr_ui(lang, "settings:grp_profiles"));
            let active_id = ctrl.config.engine.active_profile_id.clone();
            let profiles: Vec<(String, String)> = ctrl
                .config
                .engine
                .profiles
                .iter()
                .map(|p| {
                    let backend_lbl = match p.backend.trim().to_ascii_lowercase().as_str() {
                        "remote" => "remote",
                        "custom" => "custom",
                        _ => "local",
                    };
                    (
                        p.id.clone(),
                        format!("{} · {backend_lbl} {}v", p.name, p.max_visits),
                    )
                })
                .collect();
            for (pid, label) in profiles {
                if ui.menu_item(label).checked(pid == active_id).clicked() {
                    ctrl.dispatch(UserAction::SwitchEngineProfile(pid));
                }
            }
            if ui
                .menu_item(tr_ui(lang, "engine:manage_profiles"))
                .icon(IconName::Settings)
                .clicked()
            {
                state.modals.request(ModalId::Engine);
            }
        }

        // 3. Engine control & logs
        ui.menu_separator();
        ui.menu_label(tr_ui(lang, "settings:grp_engine_ctrl"));
        if ui
            .menu_item(tr_ui(lang, "engine_log:menu"))
            .icon(IconName::Terminal)
            .clicked()
        {
            state.modals.request(ModalId::EngineLog);
        }
        if ui
            .menu_item(tr_ui(lang, "restart_engine"))
            .icon(IconName::RotateCcw)
            .clicked()
        {
            ctrl.dispatch(UserAction::RestartEngine);
        }
        if ui
            .menu_item(tr_ui(lang, "engine:refresh"))
            .icon(IconName::Refresh)
            .clicked()
        {
            ctrl.dispatch(UserAction::RefreshEngine);
        }
        if ui
            .menu_item(tr_ui(lang, "engine:unload"))
            .icon(IconName::Power)
            .clicked()
        {
            ctrl.dispatch(UserAction::UnloadEngine);
        }

        ui.menu_separator();
        if ui
            .menu_item(tr_ui(lang, "onboarding:menu"))
            .icon(IconName::Sparkle)
            .clicked()
        {
            ctrl.dispatch(UserAction::StartOnboardingTour);
        }
        if ui
            .menu_item(tr_ui(lang, "onboarding:reset_all"))
            .icon(IconName::RotateCcw)
            .clicked()
        {
            ctrl.dispatch(UserAction::ResetAllOnboarding);
        }
    }).is_some();
}

fn engine_badge(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let pondering = ctrl.pondering;
    let is_stopped = matches!(ctrl.engine_status, kata_engine::EngineStatus::Stopped);
    let is_error = matches!(ctrl.engine_status, kata_engine::EngineStatus::Error(_));
    let is_ready = matches!(ctrl.engine_status, kata_engine::EngineStatus::Ready);
    let (label, color) = match &ctrl.engine_status {
        kata_engine::EngineStatus::Ready => {
            if ctrl.queries_remaining > 0 || pondering {
                (tr_ui(lang, "engine_analyzing"), Color::hex(0xE6661A))
            } else {
                (tr_ui(lang, "engine_ready"), t.success)
            }
        }
        kata_engine::EngineStatus::Error(_) => (tr_ui(lang, "engine_error"), t.danger),
        kata_engine::EngineStatus::Stopped => (tr_ui(lang, "engine_stopped"), t.muted_foreground),
        kata_engine::EngineStatus::Starting => (tr_ui(lang, "engine_starting"), t.warning),
        kata_engine::EngineStatus::Connecting => (tr_ui(lang, "engine_connecting"), t.warning),
        kata_engine::EngineStatus::Reconnecting { .. } => {
            (tr_ui(lang, "engine_reconnecting"), t.warning)
        }
    };
    let text = if ctrl.queries_remaining > 0 && ui.window_size().0 >= 1120.0 {
        format!("{label} · {n}", n = ctrl.queries_remaining)
    } else {
        label
    };
    if is_stopped || is_error {
        let eng_key = crate::shortcuts::shortcut_label_map(
            &ctrl.config.shortcuts,
            crate::shortcuts::ShortcutAction::OpenEngineSettings,
        );
        let badge_resp = ui.button(text).small().ghost().response();
        crate::views::onboarding::anchor_tip(ui, &badge_resp, ctrl, state, "engine_badge", &eng_key);
        if badge_resp.clicked() {
            state.modals.request(ModalId::Engine);
        }
    } else if is_ready {
        let (_, badge_resp) = ui
            .row()
            .gap(0)
            .h(t.control_height_sm)
            .items_center()
            .children_with_response(|ui| {
                badge_pill(ui, &text, color, t.foreground);
            });
        if badge_resp.hovered() {
            ui.set_cursor(cpui::CursorIcon::Pointer);
        }
        crate::views::onboarding::anchor_tip(ui, &badge_resp, ctrl, state, "engine_badge", "");
        if badge_resp.clicked() {
            ctrl.dispatch(UserAction::RefreshEngine);
        }
    } else {
        let (_, badge_resp) = ui
            .row()
            .gap(0)
            .h(t.control_height_sm)
            .items_center()
            .children_with_response(|ui| {
                badge_pill(ui, &text, color, t.foreground);
            });
        crate::views::onboarding::anchor_tip(ui, &badge_resp, ctrl, state, "engine_badge", "");
    }
}

/// Bottom status bar: engine status (with GPU tuning notice), queue count,
/// total visits + v/s, ruleset & komi; M5-53: live contribute status string
/// plus the M5-55 lock badge while contributing.
pub fn status_bar(ui: &mut Ui<'_>, ctrl: &mut AppController) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let status_text = match &ctrl.engine_status {
        kata_engine::EngineStatus::Stopped => tr_ui(lang, "engine_stopped_long"),
        kata_engine::EngineStatus::Starting => tr_ui(lang, "starting_hint"),
        kata_engine::EngineStatus::Ready => tr_ui(lang, "engine_ready"),
        kata_engine::EngineStatus::Connecting => tr_ui(lang, "engine_connecting"),
        kata_engine::EngineStatus::Reconnecting { attempt } => {
            format!("{} (#{attempt})", tr_ui(lang, "engine_reconnecting"))
        }
        kata_engine::EngineStatus::Error(msg) => {
            format!("{}: {msg}", tr_ui(lang, "engine_error"))
        }
    };
    let visits = ctrl
        .game
        .tree
        .node(ctrl.game.current)
        .analysis
        .root_visits();
    let visits_text = if visits > 0 {
        format!(
            "{} {}",
            tr_ui(lang, "total_visits"),
            kata_core::format_visits(visits)
        )
    } else {
        String::new()
    };
    let rate_text = ctrl
        .visits_per_second
        .map(|r| format!("{:.0} {}", r.max(0.0), tr_ui(lang, "visits_per_sec")))
        .unwrap_or_default();
    let ruleset_label = kata_core::tr(lang, &ctrl.game.tree.ruleset.as_canonical_str());
    let rules = format!(
        "{ruleset_label} · {} {:.1}",
        tr_key(lang, "komi"),
        ctrl.game.tree.komi
    );
    let queue_text = if ctrl.queries_remaining > 0 {
        format!("{} {}", tr_ui(lang, "queue"), ctrl.queries_remaining)
    } else {
        String::new()
    };
    // M5-53: the contribute engine's live status line (uploaded / in buffer /
    // shown / moves / visits, upstream contribute_engine.py:142-143). The
    // engine string is multi-line with a trailing newline; the status bar is
    // a single-line row, so fold whitespace and let it truncate.
    let contribute_text = ctrl
        .contribute_status()
        .map(|status| status.split_whitespace().collect::<Vec<_>>().join(" "));
    let locked = ctrl.contribute.gui_locked();
    ui.container(
        Style::row()
            .w_fill()
            .h(t.control_height_sm + 4.0)
            .px(10)
            .gap(12)
            .items_center()
            .bg(t.muted)
            .border(1, t.border),
    )
    .children(|ui| {
        ui.text(status_text).selectable().text_sm().truncate();
        if let Some(contribute) = contribute_text {
            ui.text(contribute).selectable()
                .text_sm()
                .text_color(t.warning)
                .truncate();
        }
        if locked {
            // Short badge word — the full "gui-locked" upstream template
            // carries an {action} placeholder and never fits the bar.
            badge_pill(
                ui,
                &tr_ui(lang, "contrib:locked_badge"),
                t.danger,
                t.foreground,
            );
            contribute_quick_buttons(ui, ctrl);
        }
        if !queue_text.is_empty() {
            ui.text(queue_text).selectable().text_sm().muted().truncate();
        }
        if !visits_text.is_empty() {
            ui.text(visits_text).selectable().text_sm().muted().truncate();
        }
        if !rate_text.is_empty() {
            ui.text(rate_text).selectable().text_sm().muted().truncate();
        }
        ui.text(rules).selectable().text_sm().muted().truncate();
        if let Some(coord) = ctrl.hover_coord {
            let gtp = kata_core::Move::play(kata_core::Color::Black, coord.x, coord.y).to_gtp();
            badge_pill(ui, &gtp, t.accent, t.foreground);
        }
        if !ctrl.status_message.is_empty() {
            ui.spacer();
            ui.text(ctrl.status_message.clone()).selectable()
                .text_sm()
                .muted()
                .truncate();
        } else if ui.window_size().0 >= 1180.0 {
            ui.spacer();
            ui.text(tr_ui(lang, "status:pv_hint"))
                .text_size(11.0)
                .muted()
                .truncate();
        }
    });
}
