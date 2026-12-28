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

/// Top bar matching the KaTrain analysis screenshot: `[≡ 文件]` dropdown +
/// 5 overlay quick toggles + `[分析选项 ▾]` dropdown + right-aligned
/// `[对弈 | 分析]` segmented switch + compact settings/theme/lang/engine badge.
pub fn top_bar(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let bar = Style::row()
        .w_fill()
        .px(10)
        .py(4)
        .gap(6)
        .items_center()
        .bg(t.surface);
    ui.container(bar).children(|ui| {
        file_menu(ui, ctrl, state, lang);
        ui.vertical_separator();
        overlay_quick_toggles(ui, ctrl, lang);
        analysis_options_menu(ui, ctrl, state, lang);
        ui.spacer();
        // Phase B: progressive hint button (H: 0->1->2->3->0).
        let hint_tier = ctrl.hint.tier;
        let hint_label = if hint_tier > 0 {
            format!("{} {hint_tier}/3", tr_ui(lang, "hint:btn"))
        } else {
            tr_ui(lang, "hint:btn")
        };
        let mut hint_btn = ui.button(hint_label).icon(IconName::Sparkle).small();
        if hint_tier > 0 {
            hint_btn = hint_btn.variant(ButtonVariant::Secondary);
        } else {
            hint_btn = hint_btn.ghost();
        }
        if hint_btn.tooltip("H").clicked() {
            ctrl.dispatch(UserAction::RequestProgressiveHint);
        }
        // Draft (试下推演) toggle & emergency refresh.
        let in_draft = ctrl.game.is_in_draft();
        let mut draft_btn = ui
            .button(if in_draft {
                tr_ui(lang, "draft:active")
            } else {
                tr_ui(lang, "draft:toggle")
            })
            .icon(IconName::Flask)
            .small();
        if in_draft {
            draft_btn = draft_btn.variant(ButtonVariant::Secondary);
        } else {
            draft_btn = draft_btn.ghost();
        }
        if draft_btn.tooltip("Shift+T").clicked() {
            ctrl.dispatch(UserAction::ToggleDraftMode);
        }
        if ui
            .button("")
            .icon(IconName::Refresh)
            .small()
            .ghost()
            .tooltip(tr_ui(lang, "engine:refresh"))
            .clicked()
        {
            ctrl.dispatch(UserAction::RefreshEngine);
        }
        // Right: Play/Analyze segmented switch.
        let mut mode = if ctrl.mode == AppMode::Play {
            0usize
        } else {
            1usize
        };
        let changed = ui.segmented(&mut mode).small().children(|group| {
            group.item(0, tr_key(lang, "btn:Play"));
            group.item(1, tr_key(lang, "btn:Analysis"));
        });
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
        compact_settings(ui, ctrl, state, lang);
        engine_badge(ui, ctrl);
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
fn file_menu(ui: &mut Ui<'_>, _ctrl: &mut AppController, state: &mut AppUiState, lang: Lang) {
    let btn = ui
        .button(tr_ui(lang, "menu"))
        .icon(IconName::Menu)
        .small()
        .ghost()
        .response();
    state.file_menu_rect = btn.rect();
    if btn.clicked() {
        state.modals.request(ModalId::MainMenu);
    }
}

/// The 5 checkbox board overlay toggles matching upstream `gui.kv:857-881`.
fn overlay_quick_toggles(ui: &mut Ui<'_>, ctrl: &mut AppController, lang: Lang) {
    let overlays = match ctrl.mode {
        AppMode::Play => ctrl.config.ui_state.play_overlays.clone(),
        AppMode::Analyze => ctrl.config.ui_state.analyze_overlays.clone(),
    };
    ui.row().gap(10).items_center().children(|ui| {
        let mut children = overlays.show_children;
        ui.checkbox(&mut children, tr_inline(lang, "analysis:nextmoves"))
            .tooltip("Q");
        if children != overlays.show_children {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Children));
        }

        let mut eval = overlays.eval;
        ui.checkbox(&mut eval, tr_inline(lang, "analysis:dots"))
            .tooltip("W");
        if eval != overlays.eval {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Eval));
        }

        let mut hints = overlays.hints;
        ui.checkbox(&mut hints, tr_inline(lang, "analysis:topmoves"))
            .disabled(overlays.policy)
            .tooltip("E");
        if hints != overlays.hints {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Hints));
        }

        let mut policy = overlays.policy;
        ui.checkbox(&mut policy, tr_inline(lang, "analysis:policy"))
            .tooltip("R");
        if policy != overlays.policy {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Policy));
        }

        let mut ownership = overlays.ownership;
        ui.checkbox(&mut ownership, tr_inline(lang, "analysis:territory"))
            .tooltip("T");
        if ownership != overlays.ownership {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Ownership));
        }
    });
}

/// `[⋮ 分析选项]` dropdown 1:1 with upstream KaTrain v1.21.0
/// (`gui.kv:773-841`): vector icons + clean labels + right-aligned shortcuts.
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
    ui.dropdown_menu(&btn).children(|ui| {
        if ui
            .menu_item(tr_key(lang, "analysis:extra"))
            .icon(IconName::ZoomIn)
            .shortcut(Shortcut::new('a'))
            .clicked()
        {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Extra));
        }
        if ui
            .menu_item(tr_key(lang, "analysis:equalize"))
            .icon(IconName::Compare)
            .shortcut(Shortcut::new('s'))
            .clicked()
        {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Equalize));
        }
        if ui
            .menu_item(tr_key(lang, "analysis:sweep"))
            .icon(IconName::Move)
            .shortcut(Shortcut::new('d'))
            .clicked()
        {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Sweep));
        }
        if ui
            .menu_item(tr_key(lang, "analysis:alternatives"))
            .icon(IconName::GitFork)
            .shortcut(Shortcut::new('f'))
            .clicked()
        {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Alternative));
        }
        if ui
            .menu_item(tr_key(lang, "analysis:region"))
            .icon(IconName::Crop)
            .shortcut(Shortcut::new('g'))
            .clicked()
        {
            ctrl.selecting_roi = !ctrl.selecting_roi;
            ctrl.bump_board();
        }
        if ui
            .menu_item(tr_key(lang, "analysis:reset"))
            .icon(IconName::RotateCcw)
            .shortcut(Shortcut::command('h'))
            .clicked()
        {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::ResetCurrent));
        }
        if ui
            .menu_item(tr_key(lang, "analysis:insert"))
            .icon(IconName::PlusCircle)
            .shortcut(Shortcut::new('i'))
            .clicked()
        {
            ctrl.dispatch(UserAction::ToggleInsertMode);
        }
        if ui
            .menu_item(tr_key(lang, "analysis:playtoend"))
            .icon(IconName::Flag)
            .shortcut(Shortcut::new('l'))
            .clicked()
        {
            ctrl.dispatch(UserAction::SelfplayToEnd);
        }
        ui.menu_separator();
        if ui
            .menu_item(tr_key(lang, "analysis:game"))
            .icon(IconName::FileSearch)
            .shortcut(Shortcut::new(Key::F2))
            .clicked()
        {
            state.modals.request(ModalId::Reanalyze);
        }
        if ui
            .menu_item(tr_key(lang, "analysis:report"))
            .icon(IconName::Diagram)
            .shortcut(Shortcut::new(Key::F3))
            .clicked()
        {
            state.modals.request(ModalId::Report);
        }
        if ui
            .menu_item(tr_key(lang, "analysis:tsumegoframe"))
            .icon(IconName::Table)
            .shortcut(Shortcut::new(Key::F10))
            .clicked()
        {
            state.modals.request(ModalId::Tsumego);
        }
        ui.menu_separator();
        if ui
            .menu_item(tr_key(lang, "analysis:continuous"))
            .icon(if ctrl.pondering {
                IconName::Pause
            } else {
                IconName::Play
            })
            .shortcut(Shortcut::new(Key::Space))
            .clicked()
        {
            ctrl.dispatch(UserAction::TogglePonder);
        }
        if ui
            .menu_item(tr_key(lang, "analysis:aimove"))
            .icon(IconName::Cpu)
            .shortcut(Shortcut::new(Key::Enter))
            .clicked()
        {
            ctrl.dispatch(UserAction::RequestAiMove);
        }
        ui.menu_separator();
        if ui
            .menu_item(tr_ui(lang, "stop_analysis"))
            .icon(IconName::Stop)
            .shortcut(Shortcut::new(Key::Escape))
            .clicked()
        {
            ctrl.dispatch(UserAction::StopAnalysis);
        }
    });
}

/// Compact right-side settings cluster: engine / sound / theme / language / dark mode.
fn compact_settings(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState, lang: Lang) {
    ui.row().gap(3).items_center().children(|ui| {
        let eng_btn = ui
            .button(tr_ui(lang, "engine"))
            .icon(IconName::Settings)
            .small()
            .ghost()
            .tooltip("F8")
            .response();
        ui.dropdown_menu(&eng_btn).children(|ui| {
            if ui
                .menu_item(tr_key(lang, "menu:settings"))
                .icon(IconName::Settings)
                .shortcut(Shortcut::new(Key::F8))
                .clicked()
            {
                state.modals.request(ModalId::Engine);
            }
            if ui
                .menu_item(tr_ui(lang, "coach:settings_title"))
                .icon(IconName::MessageSquare)
                .clicked()
            {
                state.modals.request(ModalId::CoachSettings);
            }
            if ui
                .menu_item(tr_ui(lang, "records:title"))
                .icon(IconName::Archive)
                .clicked()
            {
                state.modals.request(ModalId::Records);
            }
            if ui
                .menu_item(tr_ui(lang, "joseki:title"))
                .icon(IconName::Bookmark)
                .clicked()
            {
                state.modals.request(ModalId::Joseki);
            }
            if ui
                .menu_item(tr_ui(lang, "dojo:classroom_menu"))
                .icon(IconName::Sparkle)
                .clicked()
            {
                state.modals.dojo.topic_filter = 1;
                state.modals.request(ModalId::Dojo);
            }
            if ui
                .menu_item(tr_ui(lang, "dojo:title"))
                .icon(IconName::FileText)
                .clicked()
            {
                state.modals.dojo.topic_filter = 0;
                state.modals.request(ModalId::Dojo);
            }
            if ui
                .menu_item(tr_ui(lang, "rating:title"))
                .icon(IconName::Award)
                .clicked()
            {
                state.modals.request(ModalId::Rating);
            }
            if ui
                .menu_item(tr_ui(lang, "ogs:title"))
                .icon(IconName::Globe)
                .clicked()
            {
                state.modals.request(ModalId::Ogs);
            }
            ui.menu_separator();
            if ui
                .menu_item(tr_ui(lang, "engine:terminal_score"))
                .icon(IconName::Flag)
                .clicked()
            {
                ctrl.dispatch(UserAction::RequestTerminalScore);
            }
            ui.menu_separator();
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
        });
        let sound_on = ctrl.config.general.stone_sound;
        let mut snd_btn = ui
            .button("")
            .icon(if sound_on {
                IconName::VolumeHigh
            } else {
                IconName::VolumeOff
            })
            .small()
            .ghost();
        if sound_on {
            snd_btn = snd_btn.variant(ButtonVariant::Secondary);
        }
        if snd_btn.tooltip(tr_ui(lang, "toggle_sound")).clicked() {
            ctrl.dispatch(UserAction::ToggleStoneSound);
        }
        // Cycle the board visual theme.
        if ui
            .button("")
            .icon(IconName::Palette)
            .small()
            .ghost()
            .tooltip(tr_ui(lang, "board_theme"))
            .clicked()
        {
            let current = BoardTheme::from_config(&ctrl.config.ui_state.board_theme);
            let next = BOARD_THEMES
                .iter()
                .map(|(_, theme)| *theme)
                .cycle()
                .skip_while(|&t| t != current)
                .nth(1)
                .unwrap_or(BoardTheme::ClassicWood);
            ctrl.config.ui_state.board_theme = next.key().to_string();
            ctrl.persist_config();
            ctrl.bump_board();
        }
        // 10-language dropdown selector (synced with main menu drawer).
        let lang_btn = ui
            .button(lang.short_code())
            .icon(IconName::Globe)
            .small()
            .ghost()
            .tooltip(tr_key(lang, "menu:lang"))
            .response();
        ui.dropdown_menu(&lang_btn).children(|ui| {
            for item in Lang::ALL {
                if ui
                    .menu_item(format!("{}  {}", item.short_code(), item.native_name()))
                    .checked(item == lang)
                    .clicked()
                {
                    ctrl.config.general.lang = item.code().to_string();
                    ctrl.persist_config();
                    ctrl.bump_board();
                }
            }
        });
        if ui
            .button("")
            .icon(if ctrl.config.ui_state.dark_mode {
                IconName::Sun
            } else {
                IconName::Moon
            })
            .small()
            .ghost()
            .tooltip(tr_ui(lang, "toggle_theme"))
            .clicked()
        {
            ctrl.dispatch(UserAction::ToggleDarkMode);
        }
    });
}

fn engine_badge(ui: &mut Ui<'_>, ctrl: &AppController) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let pondering = ctrl.pondering;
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
    let text = if ctrl.queries_remaining > 0 {
        format!("{label} · {n}", n = ctrl.queries_remaining)
    } else {
        label
    };
    badge_pill(ui, &text, color, t.foreground);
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
            .px(10)
            .py(3)
            .gap(12)
            .items_center()
            .bg(t.muted)
            .border(1, t.border),
    )
    .children(|ui| {
        ui.text(status_text).text_sm();
        if let Some(contribute) = contribute_text {
            ui.text(contribute)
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
            ui.text(queue_text).text_sm().muted();
        }
        if !visits_text.is_empty() {
            ui.text(visits_text).text_sm().muted();
        }
        if !rate_text.is_empty() {
            ui.text(rate_text).text_sm().muted();
        }
        ui.text(rules).text_sm().muted();
        if !ctrl.status_message.is_empty() {
            ui.spacer();
            ui.text(ctrl.status_message.clone())
                .text_sm()
                .muted()
                .truncate();
        }
    });
}
