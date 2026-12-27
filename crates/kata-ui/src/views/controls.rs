//! Top bar (File menu, Play/Analyze switch, settings buttons, engine badge)
//! and the right studio panel (player cards, navigation, overlay pills,
//! graph, move tree, analysis info / note tabs).

use cpui::{Color, Style, Ui};
use kata_core::{AppMode, Color as StoneColor};

use crate::actions::{ExtraAnalysisKind, OverlayKind, UserAction};
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::{badge_pill, format_clock, panel_card_style, pill_button, stat_card};
use crate::theme::{BOARD_THEMES, BoardTheme};
use crate::view_model::InfoViewModel;
use crate::views::modals::ModalId;

/// Top bar with the File menu, mode switch and settings buttons.
pub fn top_bar(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    let bar = Style::row()
        .w_fill()
        .px(10)
        .py(6)
        .gap(8)
        .items_center()
        .bg(t.surface);
    ui.container(bar).children(|ui| {
        ui.menu_bar().children(|ui| {
            ui.menu("文件").children(|ui| {
                if ui
                    .menu_item("新对局")
                    .shortcut(cpui::Shortcut::command('n'))
                    .clicked()
                {
                    state.modals.request(ModalId::NewGame);
                }
                if ui
                    .menu_item("打开 SGF…")
                    .shortcut(cpui::Shortcut::command('o'))
                    .clicked()
                {
                    state.file.open_request = true;
                }
                if ui
                    .menu_item("保存")
                    .shortcut(cpui::Shortcut::command('s'))
                    .clicked()
                {
                    match ctrl.game.sgf_filename.clone() {
                        Some(path) => ctrl.dispatch(UserAction::SaveSgf(path)),
                        None => state.file.save_request = true,
                    }
                }
                if ui.menu_item("另存为…").clicked() {
                    state.file.save_request = true;
                }
                ui.menu_separator();
                if ui
                    .menu_item("从剪贴板粘贴 SGF")
                    .shortcut(cpui::Shortcut::command('v'))
                    .clicked()
                    && let Some(text) = ui.clipboard_text()
                {
                    ctrl.dispatch(UserAction::LoadSgfContent(text));
                }
                if ui
                    .menu_item("复制 SGF")
                    .shortcut(cpui::Shortcut::command('c'))
                    .clicked()
                {
                    ui.copy_text(ctrl.sgf_string());
                }
            });
        });
        // Play / Analyze segmented switch.
        let mut mode = if ctrl.mode == AppMode::Play {
            0usize
        } else {
            1usize
        };
        let changed = ui.segmented(&mut mode).small().children(|group| {
            group.item(0, "对弈");
            group.item(1, "分析");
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
        ui.vertical_separator();
        settings_buttons(ui, ctrl, state);
        ui.spacer();
        engine_badge(ui, ctrl);
        if !ctrl.status_message.is_empty() {
            ui.text(ctrl.status_message.clone())
                .text_sm()
                .muted()
                .truncate();
        }
    });
}

fn settings_buttons(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    ui.flow().gap(4).children(|ui| {
        if ui.button("引擎设置").small().ghost().clicked() {
            state.modals.request(ModalId::Engine);
        }
        if ui.button("AI 设置").small().ghost().clicked() {
            state.modals.request(ModalId::Ai);
        }
        if ui.button("教学设置").small().ghost().clicked() {
            state.modals.request(ModalId::Teacher);
        }
        if ui.button("计时器").small().ghost().clicked() {
            state.modals.request(ModalId::Timer);
        }
        if ui.button("重新分析").small().ghost().clicked() {
            state.modals.request(ModalId::Reanalyze);
        }
        if ui.button("对局报告").small().ghost().clicked() {
            state.modals.request(ModalId::Report);
        }
        if ui.button("死活题").small().ghost().clicked() {
            state.modals.request(ModalId::Tsumego);
        }
        // Cycle the board visual theme.
        if ui.button("棋盘主题").small().ghost().clicked() {
            let current = BoardTheme::from_config(&ctrl.config.trainer.theme);
            let next = BOARD_THEMES
                .iter()
                .map(|(_, theme)| *theme)
                .cycle()
                .skip_while(|&t| t != current)
                .nth(1)
                .unwrap_or(BoardTheme::ClassicWood);
            ctrl.config.trainer.theme = next.key().to_string();
            ctrl.bump_board();
        }
        if ui.button("语言").small().ghost().clicked() {
            let lang = if ctrl.config.general.lang.starts_with("zh") {
                "en"
            } else {
                "zh-CN"
            };
            ctrl.config.general.lang = lang.to_string();
        }
        if ui
            .button(if ctrl.config.ui_state.dark_mode {
                "☀"
            } else {
                "☾"
            })
            .small()
            .ghost()
            .tooltip("切换浅色/深色主题")
            .clicked()
        {
            ctrl.dispatch(UserAction::ToggleDarkMode);
        }
    });
}

fn engine_badge(ui: &mut Ui<'_>, ctrl: &AppController) {
    let t = ui.theme();
    let pondering = ctrl.pondering;
    let (label, color) = match &ctrl.engine_status {
        kata_engine::EngineStatus::Ready => {
            if ctrl.queries_remaining > 0 || pondering {
                ("分析中", Color::hex(0xE6661A))
            } else {
                ("引擎就绪", t.success)
            }
        }
        kata_engine::EngineStatus::Error(_) => ("引擎错误", t.danger),
        kata_engine::EngineStatus::Stopped => ("引擎停止", t.muted_foreground),
        kata_engine::EngineStatus::Starting | kata_engine::EngineStatus::Connecting => {
            ("连接中", t.warning)
        }
        kata_engine::EngineStatus::Reconnecting { .. } => ("重连中", t.warning),
    };
    let text = if ctrl.queries_remaining > 0 {
        format!("{label} · {n}", n = ctrl.queries_remaining)
    } else {
        label.to_string()
    };
    badge_pill(ui, &text, color, t.foreground);
}

/// The right studio panel (fixed ~360px wide, scrollable).
pub fn studio_panel(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    // h_fill: the resizable pane hands us full height, the scroll below needs
    // a bounded parent or it collapses to zero
    ui.container(panel_card_style(&t).w_fill().h_fill()).children(|ui| {
        ui.scroll().w_fill().h_fill().gap(10).children(|ui| {
            player_card(ui, ctrl, StoneColor::Black);
            player_card(ui, ctrl, StoneColor::White);
            navigation_toolbar(ui, ctrl);
            overlay_pills(ui, ctrl);
            candidates_card(ui, ctrl);
            let graph_vm = crate::view_model::GraphViewModel::build(ctrl);
            crate::views::graph::declare(ui, ctrl, graph_vm, &mut state.graph);
            let tree_vm = crate::view_model::MoveTreeViewModel::build(ctrl);
            crate::views::movetree::declare(ui, ctrl, tree_vm);
            info_card(ui, ctrl, state);
        });
    });
}

fn player_card(ui: &mut Ui<'_>, ctrl: &mut AppController, color: StoneColor) {
    let t = ui.theme();
    let active = ctrl.game.next_player() == color;
    let card = Style::column()
        .w_fill()
        .p(10)
        .gap(6)
        .bg(if active {
            t.accent.alpha(0.10)
        } else {
            t.muted
        })
        .border(1, if active { t.accent } else { t.border })
        .rounded(t.radius);
    ui.container(card).children(|ui| {
        ui.row().gap(8).items_center().children(|ui| {
            let stone = match color {
                StoneColor::Black => Color::hex(0x1A1A1E),
                StoneColor::White => Color::hex(0xF4F2EC),
            };
            let ring = if active { t.accent } else { t.border_strong };
            ui.canvas(22, 22).pointer_events_none().paint(move |p| {
                p.circle((11.0, 11.0), 8.5, 2.2, ring);
                p.circle((11.0, 11.0), 6.5, 1.2, stone);
            });
            ui.text(if color == StoneColor::Black {
                "黑方"
            } else {
                "白方"
            })
            .font_semibold();
            let info = ctrl.game.player_info(color).clone();
            let kind_label = if info.is_being_taught() {
                "教学"
            } else if info.is_ai() {
                "AI"
            } else {
                "人类"
            };
            badge_pill(ui, kind_label, t.muted_foreground, t.foreground);
            ui.spacer();
            ui.text(ctrl.player_rank_label(color)).text_sm().muted();
        });
        // Type switch (dispatches player updates).
        let mut kind = kind_of(ctrl, color);
        let changed = ui.segmented(&mut kind).small().w_fill().children(|group| {
            group.item(0, "人类");
            group.item(1, "教学");
            group.item(2, "AI");
        });
        if changed && kind != kind_of(ctrl, color) {
            let (player_type, subtype) = match kind {
                1 => (kata_core::PlayerType::Human, "game:teach".to_string()),
                2 => (kata_core::PlayerType::Ai, "ai:default".to_string()),
                _ => (kata_core::PlayerType::Human, "game:normal".to_string()),
            };
            ctrl.dispatch(UserAction::UpdatePlayer {
                color,
                player_type,
                subtype,
            });
        }
        let clock = &ctrl.clocks[color.index()];
        let clock_text = if clock.main_left > 0.0 {
            format_clock(clock.main_left)
        } else {
            format!(
                "读秒 {} · {}",
                clock.byo_periods_left,
                format_clock(clock.byo_left)
            )
        };
        let prisoners = if color == StoneColor::Black {
            ctrl.game.board.prisoners_black
        } else {
            ctrl.game.board.prisoners_white
        };
        ui.row().gap(10).children(|ui| {
            ui.text(format!("提子 {prisoners}")).text_sm().muted();
            ui.spacer();
            ui.text(clock_text)
                .text_sm()
                .font_medium()
                .tabular_nums(true);
        });
    });
}

fn kind_of(ctrl: &AppController, color: StoneColor) -> usize {
    let info = ctrl.game.player_info(color);
    if info.is_being_taught() {
        1
    } else if info.is_ai() {
        2
    } else {
        0
    }
}

fn navigation_toolbar(ui: &mut Ui<'_>, ctrl: &mut AppController) {
    ui.flow().gap(4).children(|ui| {
        if ui
            .button("|<")
            .small()
            .ghost()
            .tooltip("回到开局")
            .clicked()
        {
            ctrl.dispatch(UserAction::JumpToNode(kata_core::NodeId(0)));
        }
        if ui
            .button("<<")
            .small()
            .ghost()
            .tooltip("后退 10 步")
            .clicked()
        {
            ctrl.dispatch(UserAction::Undo(10));
        }
        if ui.button("<").small().ghost().tooltip("后退一步").clicked() {
            ctrl.dispatch(UserAction::Undo(1));
        }
        if ui.button(">").small().ghost().tooltip("前进一步").clicked() {
            ctrl.dispatch(UserAction::Redo(1));
        }
        if ui
            .button(">>")
            .small()
            .ghost()
            .tooltip("前进 10 步")
            .clicked()
        {
            ctrl.dispatch(UserAction::Redo(10));
        }
        if ui
            .button(">|")
            .small()
            .ghost()
            .tooltip("跳到最后")
            .clicked()
        {
            let mut node = ctrl.game.current;
            loop {
                let children = ctrl.game.tree.ordered_children(node);
                match children.first() {
                    Some(&first) => node = first,
                    None => break,
                }
            }
            ctrl.dispatch(UserAction::JumpToNode(node));
        }
        if ui
            .button("<<失误")
            .small()
            .ghost()
            .tooltip("上一处失误")
            .clicked()
        {
            ctrl.dispatch(UserAction::PrevMistake);
        }
        if ui
            .button("失误>>")
            .small()
            .ghost()
            .tooltip("下一处失误")
            .clicked()
        {
            ctrl.dispatch(UserAction::NextMistake);
        }
        if ui
            .button("虚着")
            .small()
            .ghost()
            .tooltip("Pass (P)")
            .clicked()
        {
            ctrl.dispatch(UserAction::Pass);
        }
        if ui
            .button("AI 落子")
            .small()
            .ghost()
            .tooltip("让 AI 下一手 (Enter)")
            .clicked()
        {
            ctrl.dispatch(UserAction::RequestAiMove);
        }
        if ui.button("认输").small().ghost().danger().clicked() {
            ctrl.dispatch(UserAction::Resign);
        }
    });
}

fn overlay_pills(ui: &mut Ui<'_>, ctrl: &mut AppController) {
    let overlays = match ctrl.mode {
        AppMode::Play => ctrl.config.ui_state.play_overlays.clone(),
        AppMode::Analyze => ctrl.config.ui_state.analyze_overlays.clone(),
    };
    ui.flow().gap(4).children(|ui| {
        if pill_button(ui, "子节点", overlays.show_children, "显示下一手候选") {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Children));
        }
        if pill_button(ui, "评价", overlays.eval, "在棋子上显示失误标记") {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Eval));
        }
        if pill_button(ui, "提示", overlays.hints, "显示 AI 候选气泡") {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Hints));
        }
        if pill_button(ui, "Policy", overlays.policy, "显示策略热图") {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Policy));
        }
        if pill_button(ui, "领地", overlays.ownership, "显示领地归属") {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Ownership));
        }
        if pill_button(ui, "坐标", ctrl.show_coords, "显示坐标") {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Coordinates));
        }
        if pill_button(ui, "手数", ctrl.show_move_numbers, "显示手数") {
            ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::MoveNumbers));
        }
        if pill_button(ui, "旋转", false, "旋转棋盘 90°") {
            ctrl.dispatch(UserAction::RotateBoard);
        }
    });
    ui.flow().gap(4).children(|ui| {
        if pill_button(ui, "Ponder", ctrl.pondering, "连续后台分析 (Space)") {
            ctrl.dispatch(UserAction::TogglePonder);
        }
        if pill_button(ui, "Extra", false, "追加 visits 分析") {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Extra));
        }
        if pill_button(ui, "均衡", false, "把所有候选均衡到相同 visits") {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Equalize));
        }
        if pill_button(ui, "扫描", false, "快速扫描所有着点") {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Sweep));
        }
        if pill_button(ui, "替代", false, "寻找未探索的替代着法") {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Alternative));
        }
        if pill_button(ui, "停止", false, "停止所有分析") {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Stop));
        }
        if pill_button(ui, "ROI", ctrl.selecting_roi, "框选分析区域（拖拽选择）") {
            ctrl.selecting_roi = !ctrl.selecting_roi;
        }
        if pill_button(ui, "插入", ctrl.game.insert_mode, "插入模式：移动分支位置") {
            ctrl.dispatch(UserAction::ToggleInsertMode);
        }
        if pill_button(ui, "重置", false, "重置当前节点分析") {
            ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::ResetCurrent));
        }
    });
}

fn info_card(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    ui.container(panel_card_style(&t)).children(|ui| {
        let mut tab = state.info_tab_index();
        let changed = ui.segmented(&mut tab).small().w_fill().children(|group| {
            group.item(0, "分析信息");
            group.item(1, "棋谱批注");
        });
        if changed {
            state.set_info_tab_index(tab);
        }
        match tab {
            1 => note_tab(ui, ctrl, state),
            _ => info_tab(ui, ctrl),
        }
    });
}

fn info_tab(ui: &mut Ui<'_>, ctrl: &mut AppController) {
    let info = InfoViewModel::build(ctrl);
    ui.column().gap(6).children(|ui| {
        ui.row().w_fill().justify_between().children(|ui| {
            ui.text(format!(
                "第 {} 手 · {} 方行棋",
                info.move_number,
                if info.next_player == StoneColor::Black {
                    "黑"
                } else {
                    "白"
                }
            ))
            .text_sm()
            .font_semibold();
            if info.engine_busy || info.queries_remaining > 0 {
                let t = ui.theme();
                badge_pill(ui, "分析中…", t.warning, t.foreground);
            }
        });
        stat_card(
            ui,
            "目数领先",
            &info
                .score_lead
                .map(|s| format!("{s:+.1}"))
                .unwrap_or_else(|| "-".into()),
        );
        stat_card(
            ui,
            "黑方胜率",
            &info
                .winrate
                .map(|w| format!("{:.1}%", w * 100.0))
                .unwrap_or_else(|| "-".into()),
        );
        stat_card(ui, "visits", &kata_core::format_visits(info.visits));
        if !info.status.is_empty() {
            ui.text(info.status.clone()).text_sm().muted();
        }
        if !info.candidates.is_empty() {
            crate::cpui_compat::section_title(ui, "候选着法");
            for cand in &info.candidates {
                ui.row().w_fill().gap(6).children(|ui| {
                    let dot = crate::theme::eval_class_color(cand.eval_class);
                    let dot_color = dot;
                    ui.canvas(10, 10).pointer_events_none().paint(move |p| {
                        p.circle((5.0, 5.0), 3.4, 1.6, dot_color);
                    });
                    ui.text(cand.label.clone()).text_sm().font_medium().w(44.0);
                    ui.text(cand.score.clone()).text_sm().w(56.0);
                    ui.text(cand.visits.clone()).text_sm().muted().w(56.0);
                    ui.text(cand.pv.clone()).text_sm().muted().truncate();
                });
            }
        }
        if !info.ai_thoughts.is_empty() {
            crate::cpui_compat::section_title(ui, "AI 思路");
            ui.text(info.ai_thoughts.clone()).text_sm().muted();
        }
        // PV animation step controls.
        if ctrl.animating_pv.is_some() {
            ui.row().gap(6).children(|ui| {
                if ui
                    .button("‹")
                    .small()
                    .ghost()
                    .tooltip("PV 上一步")
                    .clicked()
                {
                    ctrl.pv_step(false);
                }
                ui.text(format!(
                    "PV {}/{}",
                    ctrl.pv_index + 1,
                    ctrl.animating_pv.as_ref().map(|p| p.len()).unwrap_or(0)
                ))
                .text_sm();
                if ui
                    .button("›")
                    .small()
                    .ghost()
                    .tooltip("PV 下一步")
                    .clicked()
                {
                    ctrl.pv_step(true);
                }
            });
        }
    });
}

fn note_tab(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    // Sync the draft when the current node changes.
    if state.note_node != Some(ctrl.game.current) {
        state.note_node = Some(ctrl.game.current);
        state.note_draft = ctrl.current_note();
    }
    ui.column().gap(6).children(|ui| {
        ui.textarea(&mut state.note_draft)
            .h(120.0)
            .placeholder("给这一手写点批注…");
        ui.row().gap(6).justify_end().children(|ui| {
            if ui.button("保存批注").small().primary().clicked() {
                ctrl.dispatch(UserAction::SetNote(state.note_draft.clone()));
            }
        });
    });
}


/// Candidate-moves table for the current node (move / winrate / score delta /
/// visits / PV). Rendered via `ui.table` so it scrolls and aligns cleanly.
fn candidates_card(ui: &mut Ui<'_>, ctrl: &AppController) {
    let t = ui.theme();
    let cands = ctrl.game.tree.candidate_moves(ctrl.game.current);
    if cands.is_empty() {
        return;
    }
    let next = ctrl.game.next_player();
    let size = ctrl.game.tree.board_size;
    let thresholds = &ctrl.config.trainer.eval_thresholds;
    let rows_data: Vec<(String, String, String, String, String)> = cands
        .iter()
        .take(12)
        .map(|c| {
            let mv = c.info.move_gtp.clone();
            let wr = format!("{:.1}%", c.info.winrate * 100.0);
            let delta = format!("{:+.1}", -c.points_lost * next.sign());
            let visits = kata_core::format_visits(c.info.visits);
            let pv = c
                .info
                .pv
                .iter()
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
                .join(",");
            let _ = (size, thresholds);
            (mv, wr, delta, visits, pv)
        })
        .collect();
    ui.container(panel_card_style(&t)).children(|ui| {
        ui.text("候选着法").text_sm().font_semibold();
        let columns = [
            cpui::TableColumn::new("选点").w(52.0),
            cpui::TableColumn::new("胜率").w(58.0),
            cpui::TableColumn::new("目差").w(56.0),
            cpui::TableColumn::new("计算量").w(56.0),
            cpui::TableColumn::new("PV"),
        ];
        ui.table(&columns, rows_data.len())
            .row_height(22)
            .show(|row, i| {
                let (mv, wr, delta, visits, pv) = &rows_data[i];
                row.text(mv.clone());
                row.text(wr.clone());
                row.text(delta.clone()).muted();
                row.text(visits.clone()).muted();
                row.text(pv.clone()).muted();
            });
    });
}

/// Bottom status bar: engine status (incl. warm-up / tuning notices), total
/// visits of the current analysis, rolling v/s rate, rules and komi.
pub fn status_bar(ui: &mut Ui<'_>, ctrl: &AppController) {
    let t = ui.theme();
    let status_text = match &ctrl.engine_status {
        kata_engine::EngineStatus::Stopped => "引擎未启动".to_string(),
        kata_engine::EngineStatus::Starting => "引擎启动中（首次可能需要 GPU 调优）".to_string(),
        kata_engine::EngineStatus::Ready => "引擎就绪".to_string(),
        kata_engine::EngineStatus::Connecting => "连接引擎中".to_string(),
        kata_engine::EngineStatus::Reconnecting { attempt } => format!("重连中（第 {attempt} 次）"),
        kata_engine::EngineStatus::Error(msg) => format!("引擎错误: {msg}"),
    };
    let visits = ctrl.game.tree.node(ctrl.game.current).analysis.root_visits();
    let visits_text = if visits > 0 {
        format!("总计算量 {}", kata_core::format_visits(visits))
    } else {
        String::new()
    };
    let rate_text = ctrl
        .visits_per_second
        .map(|r| format!("{:.0} v/s", r.max(0.0)))
        .unwrap_or_default();
    let rules = format!(
        "{} · 贴目 {:.1}",
        ctrl.game.tree.ruleset.as_canonical_str(),
        ctrl.game.tree.komi
    );
    let queue_text = if ctrl.queries_remaining > 0 {
        format!("队列 {}", ctrl.queries_remaining)
    } else {
        String::new()
    };
    ui.container(
        Style::row()
            .w_fill()
            .px(10)
            .py(4)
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
    });
}
