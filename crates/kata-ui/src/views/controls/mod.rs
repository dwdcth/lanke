//! Top bar (File dropdown, overlay quick toggles, analysis-options dropdown,
//! Play/Analyze switch, compact settings) and the bottom status bar.
//!
//! Split out of the former monolithic `controls.rs`: `playback.rs` holds the
//! board playback bar, `studio.rs` the right studio panel.

pub mod playback;
pub mod studio;

use cpui::{Color, Style, Ui};
use kata_core::{AppMode, Lang};

use crate::actions::{ExtraAnalysisKind, OverlayKind, UserAction};
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::{badge_pill, pill_button};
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
            group.item(0, tr(lang, "对弈", "Play"));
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

/// `[≡ 文件 ▾]` compact dropdown replacing the old full-width menu bar
/// (P0-5: no more 250px empty rectangle).
fn file_menu(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState, lang: Lang) {
    let btn = ui
        .button(tr(lang, "≡ 文件", "≡ File"))
        .small()
        .ghost()
        .response();
    ui.dropdown_menu(&btn).children(|ui| {
        if ui
            .menu_item(tr(lang, "新对局", "New game"))
            .shortcut(cpui::Shortcut::command('n'))
            .clicked()
        {
            state.modals.request(ModalId::NewGame);
        }
        if ui
            .menu_item(tr(lang, "打开 SGF…", "Open SGF…"))
            .shortcut(cpui::Shortcut::command('o'))
            .clicked()
        {
            state.file.open_request = true;
        }
        if ui
            .menu_item(tr(lang, "保存", "Save"))
            .shortcut(cpui::Shortcut::command('s'))
            .clicked()
        {
            match ctrl.game.sgf_filename.clone() {
                Some(path) => ctrl.dispatch(UserAction::SaveSgf(path)),
                None => state.file.save_request = true,
            }
        }
        if ui
            .menu_item(tr(lang, "另存为…", "Save as…"))
            .shortcut(cpui::Shortcut::command('d'))
            .clicked()
        {
            state.file.save_request = true;
        }
        ui.menu_separator();
        if ui
            .menu_item(tr(lang, "复制 SGF", "Copy SGF"))
            .shortcut(cpui::Shortcut::command('c'))
            .clicked()
        {
            ui.copy_text(ctrl.sgf_string());
        }
        if ui
            .menu_item(tr(lang, "从剪贴板粘贴 SGF", "Paste SGF"))
            .shortcut(cpui::Shortcut::command('v'))
            .clicked()
            && let Some(text) = ui.clipboard_text()
        {
            ctrl.dispatch(UserAction::LoadSgfContent(text));
        }
        ui.menu_separator();
        if ui
            .menu_item(tr(lang, "引擎设置", "Engine settings"))
            .shortcut(cpui::Shortcut::new(cpui::Key::F8))
            .clicked()
        {
            state.modals.request(ModalId::Engine);
        }
        if ui
            .menu_item(tr(lang, "AI 设置", "AI settings"))
            .shortcut(cpui::Shortcut::new(cpui::Key::F3))
            .clicked()
        {
            state.modals.request(ModalId::Ai);
        }
        if ui
            .menu_item(tr(lang, "教学设置", "Teacher settings"))
            .shortcut(cpui::Shortcut::new(cpui::Key::F2))
            .clicked()
        {
            state.modals.request(ModalId::Teacher);
        }
        if ui
            .menu_item(tr(lang, "计时与音效", "Timer & sound"))
            .shortcut(cpui::Shortcut::new(cpui::Key::F5))
            .clicked()
        {
            state.modals.request(ModalId::Timer);
        }
        if ui
            .menu_item(tr(lang, "重新分析", "Re-analyze game"))
            .clicked()
        {
            state.modals.request(ModalId::Reanalyze);
        }
        if ui
            .menu_item(tr(lang, "对局报告", "Game report"))
            .clicked()
        {
            state.modals.request(ModalId::Report);
        }
        if ui
            .menu_item(tr(lang, "死活题框架", "Tsumego frame"))
            .clicked()
        {
            state.modals.request(ModalId::Tsumego);
        }
    });
}

/// The 5 quick board overlay toggles of the analysis screenshot.
fn overlay_quick_toggles(ui: &mut Ui<'_>, ctrl: &mut AppController, lang: Lang) {
    let overlays = match ctrl.mode {
        AppMode::Play => ctrl.config.ui_state.play_overlays.clone(),
        AppMode::Analyze => ctrl.config.ui_state.analyze_overlays.clone(),
    };
    ui.flow().gap(3).children(|ui| {
        if pill_button(
            ui,
            &tr(lang, "子节点", "Next moves"),
            overlays.show_children,
            &tr(lang, "显示下一手候选 (Q)", "Show candidate next moves (Q)"),
        ) {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Children));
        }
        if pill_button(
            ui,
            &tr(lang, "评价", "Show dots"),
            overlays.eval,
            &tr(lang, "在棋子上显示失误标记 (W)", "Mistake dots on stones (W)"),
        ) {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Eval));
        }
        if pill_button(
            ui,
            &tr(lang, "提示", "Top moves"),
            overlays.hints,
            &tr(lang, "显示 AI 候选气泡 (E)", "AI top-move bubbles (E)"),
        ) {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Hints));
        }
        if pill_button(
            ui,
            &tr(lang, "直觉", "Policy"),
            overlays.policy,
            &tr(lang, "显示策略热图 (R)", "Policy heatmap (R)"),
        ) {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Policy));
        }
        if pill_button(
            ui,
            &tr(lang, "领地", "Territory"),
            overlays.ownership,
            &tr(lang, "显示领地归属 (T)", "Expected territory (T)"),
        ) {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Ownership));
        }
    });
}

/// `[分析选项 ▾]` dropdown: Extra / Equalize / Sweep / Alt / ROI / Insert /
/// Reset / Re-analyze / Report / Tsumego.
fn analysis_options_menu(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState, lang: Lang) {
    let btn = ui
        .button(tr(lang, "分析选项 ▾", "Analysis options ▾"))
        .small()
        .ghost()
        .response();
    ui.dropdown_menu(&btn).children(|ui| {
        if ui.menu_item(tr(lang, "追加分析 (A)", "Extra analysis (A)")).clicked() {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Extra));
        }
        if ui.menu_item(tr(lang, "均衡分析 (S)", "Equalize (S)")).clicked() {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Equalize));
        }
        if ui.menu_item(tr(lang, "扫描分析 (D)", "Sweep (D)")).clicked() {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Sweep));
        }
        if ui.menu_item(tr(lang, "替代着法 (F)", "Find alternatives (F)")).clicked() {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Alternative));
        }
        if ui.menu_item(tr(lang, "框选区域 (G)", "Select region (G)")).clicked() {
            ctrl.selecting_roi = !ctrl.selecting_roi;
            ctrl.bump_board();
        }
        if ui.menu_item(tr(lang, "插入模式 (I)", "Insert mode (I)")).clicked() {
            ctrl.dispatch(UserAction::ToggleInsertMode);
        }
        if ui.menu_item(tr(lang, "重置当前分析 (Ctrl+H)", "Reset analysis (Ctrl+H)")).clicked() {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::ResetCurrent));
        }
        ui.menu_separator();
        if ui.menu_item(tr(lang, "自弈到底 (L)", "Selfplay to end (L)")).clicked() {
            ctrl.dispatch(UserAction::SelfplayToEnd);
        }
        if ui.menu_item(tr(lang, "停止分析 (Esc)", "Stop analysis (Esc)")).clicked() {
            ctrl.dispatch(UserAction::StopAnalysis);
        }
        ui.menu_separator();
        if ui.menu_item(tr(lang, "整局重新分析…", "Re-analyze game…")).clicked() {
            state.modals.request(ModalId::Reanalyze);
        }
        if ui.menu_item(tr(lang, "对局报告…", "Game report…")).clicked() {
            state.modals.request(ModalId::Report);
        }
        if ui.menu_item(tr(lang, "死活题框架…", "Tsumego frame…")).clicked() {
            state.modals.request(ModalId::Tsumego);
        }
    });
}

/// Compact right-side settings cluster: engine / theme / language / dark mode.
fn compact_settings(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState, lang: Lang) {
    ui.flow().gap(3).children(|ui| {
        if ui
            .button(tr(lang, "引擎", "Engine"))
            .small()
            .ghost()
            .tooltip("F8")
            .clicked()
        {
            state.modals.request(ModalId::Engine);
        }
        if pill_button(
            ui,
            &tr(lang, "落子音", "Sound"),
            ctrl.config.general.stone_sound,
            &tr(lang, "开关下棋落子与提子音效", "Toggle stone placement sound"),
        ) {
            ctrl.dispatch(UserAction::ToggleStoneSound);
        }
        // Cycle the board visual theme.
        if ui
            .button(tr(lang, "主题", "Theme"))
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
            .button(if ctrl.config.ui_state.dark_mode {
                "☀"
            } else {
                "☾"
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
