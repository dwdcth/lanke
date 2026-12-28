//! Top bar (File dropdown, overlay quick toggles, analysis-options dropdown,
//! Play/Analyze switch, compact settings) and the bottom status bar.
//!
//! Split out of the former monolithic `controls.rs`: `playback.rs` holds the
//! board playback bar, `studio.rs` the right studio panel.

pub mod playback;
pub mod studio;

use cpui::{ButtonVariant, Color, IconName, Key, Shortcut, Style, Ui};
use kata_core::{AppMode, Lang};

use crate::actions::{ExtraAnalysisKind, OverlayKind, UserAction};
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::badge_pill;
use crate::i18n::tr;
use crate::theme::{BOARD_THEMES, BoardTheme};
use crate::views::modals::ModalId;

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
        // Right: Play/Analyze segmented switch.
        let mut mode = if ctrl.mode == AppMode::Play {
            0usize
        } else {
            1usize
        };
        let changed = ui.segmented(&mut mode).small().children(|group| {
            group.item(0, tr(lang, "下棋", "Play"));
            group.item(1, tr(lang, "分析", "Analyze"));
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

/// Left main menu (`菜单`) matching upstream KaTrain's navigation drawer
/// items with vector icons, section labels, checkboxes, and F5-F8 shortcuts.
fn file_menu(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState, lang: Lang) {
    let btn = ui
        .button(tr(lang, "菜单", "Menu"))
        .icon(IconName::Menu)
        .small()
        .ghost()
        .response();
    state.file_menu_rect = btn.rect();
    ui.dropdown_menu(&btn).children(|ui| {
        ui.menu_label(tr(lang, "对局与棋谱", "Game & SGF"));
        if ui
            .menu_item(tr(lang, "新对局", "New game"))
            .icon(IconName::FilePlus)
            .shortcut(Shortcut::command('n'))
            .clicked()
        {
            state.modals.request(ModalId::NewGame);
        }
        if ui
            .menu_item(tr(lang, "加载对局…", "Load game…"))
            .icon(IconName::FolderOpen)
            .shortcut(Shortcut::command('l'))
            .clicked()
        {
            state.file.open_request = true;
        }
        if ui
            .menu_item(tr(lang, "保存对局", "Save game"))
            .icon(IconName::Save)
            .shortcut(Shortcut::command('s'))
            .clicked()
        {
            match ctrl.game.sgf_filename.clone() {
                Some(path) => ctrl.dispatch(UserAction::SaveSgf(path)),
                None => state.file.save_request = true,
            }
        }
        if ui
            .menu_item(tr(lang, "另存为…", "Save as…"))
            .icon(IconName::Download)
            .shortcut(Shortcut::command('d'))
            .clicked()
        {
            state.file.save_request = true;
        }
        if ui
            .menu_item(tr(lang, "复制 SGF", "Copy SGF"))
            .icon(IconName::Copy)
            .shortcut(Shortcut::command('c'))
            .clicked()
        {
            ui.copy_text(ctrl.sgf_string());
        }
        if ui
            .menu_item(tr(lang, "粘贴 SGF", "Paste SGF"))
            .icon(IconName::Clipboard)
            .shortcut(Shortcut::command('v'))
            .clicked()
            && let Some(text) = ui.clipboard_text()
        {
            ctrl.dispatch(UserAction::LoadSgfContent(text));
        }
        ui.menu_separator();
        ui.menu_label(tr(lang, "设置", "Settings"));
        if ui
            .menu_item(tr(lang, "用时与音效设置", "Timer & sound"))
            .icon(IconName::Timer)
            .shortcut(Shortcut::new(Key::F5))
            .clicked()
        {
            state.modals.request(ModalId::Timer);
        }
        if ui
            .menu_item(tr(lang, "指导棋设置", "Teaching settings"))
            .icon(IconName::Award)
            .shortcut(Shortcut::new(Key::F6))
            .clicked()
        {
            state.modals.request(ModalId::Teacher);
        }
        if ui
            .menu_item(tr(lang, "AI 设置", "AI settings"))
            .icon(IconName::Cpu)
            .shortcut(Shortcut::new(Key::F7))
            .clicked()
        {
            state.modals.request(ModalId::Ai);
        }
        if ui
            .menu_item(tr(lang, "通用和引擎设置", "General & engine"))
            .icon(IconName::Settings)
            .shortcut(Shortcut::new(Key::F8))
            .clicked()
        {
            state.modals.request(ModalId::Engine);
        }
        ui.menu_separator();
        ui.menu_label(tr(lang, "偏好", "Preferences"));
        let sound_on = ctrl.config.general.stone_sound;
        if ui
            .menu_item(tr(lang, "下棋落子音效", "Stone sound"))
            .icon(if sound_on {
                IconName::VolumeHigh
            } else {
                IconName::VolumeOff
            })
            .checked(sound_on)
            .clicked()
        {
            ctrl.dispatch(UserAction::ToggleStoneSound);
        }
        let dark_on = ctrl.config.ui_state.dark_mode;
        if ui
            .menu_item(tr(lang, "深色模式", "Dark mode"))
            .icon(if dark_on {
                IconName::Moon
            } else {
                IconName::Sun
            })
            .checked(dark_on)
            .clicked()
        {
            ctrl.dispatch(UserAction::ToggleDarkMode);
        }
    });
}

/// The 5 checkbox board overlay toggles matching upstream `gui.kv:857-881`.
fn overlay_quick_toggles(ui: &mut Ui<'_>, ctrl: &mut AppController, lang: Lang) {
    let overlays = match ctrl.mode {
        AppMode::Play => ctrl.config.ui_state.play_overlays.clone(),
        AppMode::Analyze => ctrl.config.ui_state.analyze_overlays.clone(),
    };
    ui.row().gap(10).items_center().children(|ui| {
        let mut children = overlays.show_children;
        ui.checkbox(&mut children, tr(lang, "下一手", "Next moves"))
            .tooltip(tr(lang, "显示下一手候选 (Q)", "Show next moves (Q)"));
        if children != overlays.show_children {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Children));
        }

        let mut eval = overlays.eval;
        ui.checkbox(&mut eval, tr(lang, "显示选点", "Show dots"))
            .tooltip(tr(lang, "在棋子上显示失误评价点 (W)", "Show evaluation dots (W)"));
        if eval != overlays.eval {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Eval));
        }

        let mut hints = overlays.hints;
        ui.checkbox(&mut hints, tr(lang, "最佳选点", "Top moves"))
            .disabled(overlays.policy)
            .tooltip(tr(lang, "显示 AI 候选气泡 (E)", "Show AI top moves (E)"));
        if hints != overlays.hints {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Hints));
        }

        let mut policy = overlays.policy;
        ui.checkbox(&mut policy, tr(lang, "直觉选点", "Policy"))
            .tooltip(tr(lang, "显示直觉策略热图 (R)", "Policy heatmap (R)"));
        if policy != overlays.policy {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Policy));
        }

        let mut ownership = overlays.ownership;
        ui.checkbox(&mut ownership, tr(lang, "形势判断", "Territory"))
            .tooltip(tr(lang, "显示领地归属 (T)", "Expected territory (T)"));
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
        .button(tr(lang, "分析选项", "Analysis options"))
        .icon(IconName::More)
        .small()
        .variant(ButtonVariant::Secondary)
        .response();
    state.analysis_menu_rect = btn.rect();
    ui.dropdown_menu(&btn).children(|ui| {
        if ui
            .menu_item(tr(lang, "深度分析", "Deeper analysis"))
            .icon(IconName::ZoomIn)
            .shortcut(Shortcut::new('a'))
            .clicked()
        {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Extra));
        }
        if ui
            .menu_item(tr(lang, "选点平均", "Equalize visits"))
            .icon(IconName::Compare)
            .shortcut(Shortcut::new('s'))
            .clicked()
        {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Equalize));
        }
        if ui
            .menu_item(tr(lang, "快速全盘分析", "Fast sweep"))
            .icon(IconName::Move)
            .shortcut(Shortcut::new('d'))
            .clicked()
        {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Sweep));
        }
        if ui
            .menu_item(tr(lang, "寻找其他走法", "Find alternatives"))
            .icon(IconName::GitFork)
            .shortcut(Shortcut::new('f'))
            .clicked()
        {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Alternative));
        }
        if ui
            .menu_item(tr(lang, "选择局部", "Select region"))
            .icon(IconName::Crop)
            .shortcut(Shortcut::new('g'))
            .clicked()
        {
            ctrl.selecting_roi = !ctrl.selecting_roi;
            ctrl.bump_board();
        }
        if ui
            .menu_item(tr(lang, "重设分析", "Reset analysis"))
            .icon(IconName::RotateCcw)
            .shortcut(Shortcut::command('h'))
            .clicked()
        {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::ResetCurrent));
        }
        if ui
            .menu_item(tr(lang, "嵌入", "Insert moves"))
            .icon(IconName::PlusCircle)
            .shortcut(Shortcut::new('i'))
            .clicked()
        {
            ctrl.dispatch(UserAction::ToggleInsertMode);
        }
        if ui
            .menu_item(tr(lang, "自动下完", "Fast playout to end"))
            .icon(IconName::Flag)
            .shortcut(Shortcut::new('l'))
            .clicked()
        {
            ctrl.dispatch(UserAction::SelfplayToEnd);
        }
        ui.menu_separator();
        if ui
            .menu_item(tr(lang, "深入全盘分析", "Full game analysis"))
            .icon(IconName::FileSearch)
            .shortcut(Shortcut::new(Key::F2))
            .clicked()
        {
            state.modals.request(ModalId::Reanalyze);
        }
        if ui
            .menu_item(tr(lang, "表现报告", "Performance report"))
            .icon(IconName::Diagram)
            .shortcut(Shortcut::new(Key::F3))
            .clicked()
        {
            state.modals.request(ModalId::Report);
        }
        if ui
            .menu_item(tr(lang, "死活题外框", "Tsumego frame"))
            .icon(IconName::Table)
            .shortcut(Shortcut::new(Key::F10))
            .clicked()
        {
            state.modals.request(ModalId::Tsumego);
        }
        ui.menu_separator();
        if ui
            .menu_item(tr(lang, "开启/关闭持续分析", "Continuous analysis"))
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
            .menu_item(tr(lang, "AI支招", "Force AI move"))
            .icon(IconName::Cpu)
            .shortcut(Shortcut::new(Key::Enter))
            .clicked()
        {
            ctrl.dispatch(UserAction::RequestAiMove);
        }
        ui.menu_separator();
        if ui
            .menu_item(tr(lang, "停止分析", "Stop analysis"))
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
        if ui
            .button(tr(lang, "引擎", "Engine"))
            .icon(IconName::Settings)
            .small()
            .ghost()
            .tooltip("F8")
            .clicked()
        {
            state.modals.request(ModalId::Engine);
        }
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
        if snd_btn
            .tooltip(tr(lang, "开关下棋落子与提子音效", "Toggle stone placement sound"))
            .clicked()
        {
            ctrl.dispatch(UserAction::ToggleStoneSound);
        }
        // Cycle the board visual theme.
        if ui
            .button("")
            .icon(IconName::Palette)
            .small()
            .ghost()
            .tooltip(tr(lang, "切换棋盘主题", "Cycle board theme"))
            .clicked()
        {
            let current = BoardTheme::from_config(&ctrl.config.trainer.theme);
            let next = BOARD_THEMES
                .iter()
                .map(|(_, theme)| *theme)
                .cycle()
                .skip_while(|&t| t != current)
                .nth(1)
                .unwrap_or(BoardTheme::ClassicWood);
            ctrl.config.trainer.theme = next.key().to_string();
            ctrl.persist_config();
            ctrl.bump_board();
        }
        // Language toggle: Chinese <-> English (wired through tr()).
        let lang_label = match lang {
            Lang::ZhCn => "EN",
            Lang::En => "中文",
        };
        if ui
            .button(lang_label)
            .small()
            .ghost()
            .tooltip(tr(lang, "切换语言", "Switch language"))
            .clicked()
        {
            ctrl.config.general.lang = match lang {
                Lang::ZhCn => "en".to_string(),
                Lang::En => "zh-CN".to_string(),
            };
            ctrl.persist_config();
            ctrl.bump_board();
        }
        if ui
            .button("")
            .icon(if ctrl.config.ui_state.dark_mode {
                IconName::Sun
            } else {
                IconName::Moon
            })
            .small()
            .ghost()
            .tooltip(tr(lang, "切换浅色/深色主题", "Toggle light/dark theme"))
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
                (tr(lang, "分析中", "Analyzing"), Color::hex(0xE6661A))
            } else {
                (tr(lang, "引擎就绪", "Ready"), t.success)
            }
        }
        kata_engine::EngineStatus::Error(_) => (tr(lang, "引擎错误", "Error"), t.danger),
        kata_engine::EngineStatus::Stopped => (tr(lang, "引擎停止", "Stopped"), t.muted_foreground),
        kata_engine::EngineStatus::Starting | kata_engine::EngineStatus::Connecting => {
            (tr(lang, "连接中", "Starting"), t.warning)
        }
        kata_engine::EngineStatus::Reconnecting { .. } => {
            (tr(lang, "重连中", "Reconnecting"), t.warning)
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
/// total visits + v/s, ruleset & komi.
pub fn status_bar(ui: &mut Ui<'_>, ctrl: &AppController) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let status_text = match &ctrl.engine_status {
        kata_engine::EngineStatus::Stopped => tr(lang, "引擎未启动", "Engine stopped"),
        kata_engine::EngineStatus::Starting => tr(
            lang,
            "引擎启动中（首次可能需要 GPU 调优）",
            "Starting engine (first run may tune GPU)",
        ),
        kata_engine::EngineStatus::Ready => tr(lang, "引擎就绪", "Engine ready"),
        kata_engine::EngineStatus::Connecting => tr(lang, "连接引擎中", "Connecting"),
        kata_engine::EngineStatus::Reconnecting { attempt } => match lang {
            Lang::ZhCn => format!("重连中（第 {attempt} 次）"),
            Lang::En => format!("Reconnecting (#{attempt})"),
        },
        kata_engine::EngineStatus::Error(msg) => match lang {
            Lang::ZhCn => format!("引擎错误: {msg}"),
            Lang::En => format!("Engine error: {msg}"),
        },
    };
    let visits = ctrl.game.tree.node(ctrl.game.current).analysis.root_visits();
    let visits_text = if visits > 0 {
        format!(
            "{} {}",
            tr(lang, "总计算量", "Visits"),
            kata_core::format_visits(visits)
        )
    } else {
        String::new()
    };
    let rate_text = ctrl
        .visits_per_second
        .map(|r| format!("{:.0} {}", r.max(0.0), tr(lang, "次/秒", "v/s")))
        .unwrap_or_default();
    let ruleset_label = kata_core::tr(lang, &ctrl.game.tree.ruleset.as_canonical_str());
    let rules = format!(
        "{ruleset_label} · {} {:.1}",
        tr(lang, "贴目", "Komi"),
        ctrl.game.tree.komi
    );
    let queue_text = if ctrl.queries_remaining > 0 {
        format!("{} {}", tr(lang, "队列", "Queue"), ctrl.queries_remaining)
    } else {
        String::new()
    };
    ui.container(
        Style::row()
            .w_fill()
            .px(10)
            .py(3)
            .gap(12)
            .bg(t.muted)
            .border(1, t.border),
    )
    .children(|ui| {
        ui.text(status_text).text_sm();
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
