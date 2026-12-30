//! The compact KaTrain playback bar directly below the board:
//! `[虚着] [<<失误] [|<] [<<] [<] [AI 落子] [>] [>>] [>|] [失误>>] [旋转] [认输]`
//! plus an engine activity indicator.

use cpui::Ui;

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::badge_pill;
use crate::i18n::{tr_key, tr_ui};

pub fn playback_bar(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let shortcuts = ctrl.config.shortcuts.clone();
    let sc = |a| crate::shortcuts::shortcut_label_map(&shortcuts, a);
    use crate::shortcuts::ShortcutAction as SA;
    let cur_move = ctrl.game.tree.node(ctrl.game.current).depth;
    let total_moves = ctrl.game.tree.line_end_depth(ctrl.game.current);
    let (_, bar_resp) = ui
        .container(
            cpui::Style::row()
                .w_fill()
                .px(8)
                .py(3)
                .gap(4)
                .items_center()
                .bg(t.surface),
        )
        .children_with_response(|ui| {
        if ctrl.edit.active {
            use crate::actions::EditTool;
            badge_pill(ui, &tr_ui(lang, "edit:active_badge"), t.accent, t.foreground);
            let active_tool = ctrl.edit.tool;
            let quick = [
                (
                    EditTool::BlackStone,
                    format!("● {}", tr_key(lang, "short color B")),
                    "1 / Space",
                ),
                (
                    EditTool::WhiteStone,
                    format!("○ {}", tr_key(lang, "short color W")),
                    "2 / Space",
                ),
                (EditTool::AutoMove, tr_ui(lang, "edit:tool_auto"), "3"),
                (EditTool::Eraser, tr_ui(lang, "edit:tool_eraser"), "4"),
            ];
            for (tool, label, tip) in quick {
                let mut btn = ui.button(label).small().tooltip(tip);
                if tool == active_tool {
                    btn = btn.primary();
                } else {
                    btn = btn.ghost();
                }
                if btn.clicked() {
                    ctrl.dispatch(UserAction::SetEditTool(tool));
                }
            }
            if ui
                .button("↺")
                .small()
                .ghost()
                .disabled(!ctrl.edit.can_undo())
                .tooltip(format!("{} (Ctrl+Z)", tr_ui(lang, "edit:undo")))
                .clicked()
            {
                ctrl.dispatch(UserAction::EditUndo);
            }
            if ui
                .button("↻")
                .small()
                .ghost()
                .disabled(!ctrl.edit.can_redo())
                .tooltip(format!("{} (Ctrl+Y)", tr_ui(lang, "edit:redo")))
                .clicked()
            {
                ctrl.dispatch(UserAction::EditRedo);
            }
            if ui
                .button("<")
                .small()
                .ghost()
                .tooltip("←")
                .clicked()
            {
                ctrl.dispatch(UserAction::Undo(1));
            }
            if ui
                .button(">")
                .small()
                .ghost()
                .tooltip("→")
                .clicked()
            {
                ctrl.dispatch(UserAction::Redo(1));
            }
            if ui
                .button(tr_ui(lang, "rotate"))
                .small()
                .ghost()
                .tooltip(sc(SA::RotateBoard))
                .clicked()
            {
                ctrl.dispatch(UserAction::RotateBoard);
            }
            if ui.button(tr_ui(lang, "edit:exit")).small().ghost().clicked() {
                ctrl.dispatch(UserAction::SetEditMode(false));
            }
            ui.spacer();
            ui.text(format!("{cur_move}/{total_moves}"))
                .selectable()
                .text_sm()
                .mono()
                .tabular_nums(true)
                .muted();
            return;
        }
        if ctrl.assessment.board_exam_active {
            badge_pill(ui, &tr_ui(lang, "assess:badge"), t.accent, t.foreground);
            if ui
                .button(tr_ui(lang, "rotate"))
                .small()
                .ghost()
                .tooltip(sc(SA::RotateBoard))
                .clicked()
            {
                ctrl.dispatch(UserAction::RotateBoard);
            }
            if ui
                .button(tr_ui(lang, "assess:exit_exam"))
                .small()
                .ghost()
                .clicked()
            {
                ctrl.dispatch(UserAction::ExitAssessmentExam);
            }
            return;
        }
        if ctrl.dojo.board_mode {
            badge_pill(ui, &tr_ui(lang, "dojo:studio_badge"), t.accent, t.foreground);
            if ui.button(tr_ui(lang, "dojo:reset")).small().ghost().clicked() {
                ctrl.dispatch(UserAction::ResetDojoProblem);
            }
            if ui
                .button(tr_ui(lang, "rotate"))
                .small()
                .ghost()
                .tooltip(sc(SA::RotateBoard))
                .clicked()
            {
                ctrl.dispatch(UserAction::RotateBoard);
            }
            if ui.button(tr_ui(lang, "dojo:exit")).small().ghost().clicked() {
                ctrl.dispatch(UserAction::SetDojoBoardMode(false));
            }
            if ctrl.dojo.judging {
                badge_pill(ui, &tr_ui(lang, "dojo:judging"), t.warning, t.foreground);
            }
            return;
        }
        if ctrl.joseki.drill.is_some() {
            badge_pill(
                ui,
                &tr_ui(lang, "joseki:drill_badge"),
                t.accent,
                t.foreground,
            );
            if ui
                .button(tr_ui(lang, "joseki:drill_hint_btn"))
                .small()
                .ghost()
                .clicked()
            {
                ctrl.dispatch(UserAction::ShowJosekiDrillHint);
            }
            if ui
                .button(tr_ui(lang, "rotate"))
                .small()
                .ghost()
                .tooltip(sc(SA::RotateBoard))
                .clicked()
            {
                ctrl.dispatch(UserAction::RotateBoard);
            }
            if ui
                .button(tr_ui(lang, "joseki:drill_stop"))
                .small()
                .ghost()
                .clicked()
            {
                ctrl.dispatch(UserAction::StopJosekiDrill);
            }
            return;
        }
        let undo1 = sc(SA::Undo1);
        let redo1 = sc(SA::Redo1);
        let undo10 = sc(SA::Undo10);
        let redo10 = sc(SA::Redo10);
        let pass_r = ui.button(tr_key(lang, "pass-button-text")).small().ghost().response();
        crate::views::onboarding::tip(ui, &pass_r, ctrl, "pb_pass", &sc(SA::PassOrPauseContrib));
        if pass_r.clicked() {
            ctrl.dispatch(UserAction::Pass);
        }
        let pm_r = ui.button(tr_ui(lang, "prev_mistake")).small().ghost().response();
        crate::views::onboarding::tip(ui, &pm_r, ctrl, "pb_prev_mistake", &sc(SA::PrevMistake));
        if pm_r.clicked() {
            ctrl.dispatch(UserAction::PrevMistake);
        }
        let first_r = ui.button("|<").small().ghost().response();
        crate::views::onboarding::tip(ui, &first_r, ctrl, "pb_first", "Home");
        if first_r.clicked() {
            ctrl.dispatch(UserAction::JumpToNode(kata_core::NodeId(0)));
        }
        let back10_r = ui.button("<<").small().ghost().response();
        let b10_sc = if undo10.is_empty() { "Shift+←".into() } else { format!("Shift+← / {undo10}") };
        crate::views::onboarding::tip(ui, &back10_r, ctrl, "pb_back10", &b10_sc);
        if back10_r.clicked() {
            ctrl.dispatch(UserAction::Undo(10));
        }
        let back1_r = ui.button("<").small().ghost().response();
        let b1_sc = if undo1.is_empty() { "←".into() } else { format!("← / {undo1}") };
        crate::views::onboarding::tip(ui, &back1_r, ctrl, "pb_back1", &b1_sc);
        if back1_r.clicked() {
            ctrl.dispatch(UserAction::Undo(1));
        }
        let ai_r = ui.button(tr_key(lang, "analysis:aimove")).small().ghost().response();
        crate::views::onboarding::tip(ui, &ai_r, ctrl, "pb_aimove", &sc(SA::AiMove));
        if ai_r.clicked() {
            ctrl.dispatch(UserAction::RequestAiMove);
        }
        let fwd1_r = ui.button(">").small().ghost().response();
        let f1_sc = if redo1.is_empty() { "→".into() } else { format!("→ / {redo1}") };
        crate::views::onboarding::tip(ui, &fwd1_r, ctrl, "pb_fwd1", &f1_sc);
        if fwd1_r.clicked() {
            ctrl.dispatch(UserAction::Redo(1));
        }
        let fwd10_r = ui.button(">>").small().ghost().response();
        let f10_sc = if redo10.is_empty() { "Shift+→".into() } else { format!("Shift+→ / {redo10}") };
        crate::views::onboarding::tip(ui, &fwd10_r, ctrl, "pb_fwd10", &f10_sc);
        if fwd10_r.clicked() {
            ctrl.dispatch(UserAction::Redo(10));
        }
        let last_r = ui.button(">|").small().ghost().response();
        crate::views::onboarding::tip(ui, &last_r, ctrl, "pb_last", "End");
        if last_r.clicked() {
            let mut node = ctrl.game.current;
            while let Some(&first) = ctrl.game.tree.ordered_children(node).first() {
                node = first;
            }
            ctrl.dispatch(UserAction::JumpToNode(node));
        }
        let nm_r = ui.button(tr_ui(lang, "next_mistake")).small().ghost().response();
        crate::views::onboarding::tip(ui, &nm_r, ctrl, "pb_next_mistake", &sc(SA::NextMistake));
        if nm_r.clicked() {
            ctrl.dispatch(UserAction::NextMistake);
        }
        let rot_r = ui.button(tr_ui(lang, "rotate")).small().ghost().response();
        crate::views::onboarding::tip(ui, &rot_r, ctrl, "pb_rotate", &sc(SA::RotateBoard));
        if rot_r.clicked() {
            ctrl.dispatch(UserAction::RotateBoard);
        }
        let (mn_label, mn_active) = if !ctrl.show_move_numbers {
            (tr_ui(lang, "pb:mn_off"), false)
        } else if ctrl.move_number_mode == crate::actions::MoveNumberMode::Last(10) {
            (tr_ui(lang, "pb:mn_last10"), true)
        } else {
            (tr_ui(lang, "pb:mn_all"), true)
        };
        let mut mn_btn = ui.button(mn_label).small();
        if mn_active {
            mn_btn = mn_btn.variant(cpui::ButtonVariant::Secondary);
        } else {
            mn_btn = mn_btn.ghost();
        }
        let mn_r = mn_btn.response();
        crate::views::onboarding::tip(
            ui,
            &mn_r,
            ctrl,
            "pb_move_numbers",
            &sc(SA::OverlayMoveNumbers),
        );
        if mn_r.clicked() {
            ctrl.dispatch(UserAction::CycleMoveNumbers);
        }
        let res_r = ui.button(tr_key(lang, "resign")).small().ghost().danger().response();
        crate::views::onboarding::tip(ui, &res_r, ctrl, "pb_resign", "");
        if res_r.clicked() {
            ctrl.dispatch(UserAction::Resign);
        }
        if ctrl.active_board_crop().is_some()
            && ui
                .button(tr_ui(lang, "analysis:zoom_reset"))
                .icon(cpui::IconName::ZoomOut)
                .small()
                .variant(cpui::ButtonVariant::Secondary)
                .clicked()
        {
            ctrl.dispatch(UserAction::ToggleRoiZoom);
        }
        ui.spacer();
        ui.text(format!("{cur_move}/{total_moves}"))
            .selectable()
            .text_sm()
            .mono()
            .tabular_nums(true)
            .muted();
        // Engine activity indicator.
        let busy = ctrl.queries_remaining > 0
            || ctrl.pondering
            || ctrl.engine.as_ref().is_some_and(|e| !e.is_idle());
        let (label, color) = if ctrl.selfplaying {
            (tr_ui(lang, "selfplay"), t.warning)
        } else if busy {
            (tr_ui(lang, "engine_busy"), cpui::Color::hex(0xE6661A))
        } else {
            (String::new(), t.success)
        };
        if !label.is_empty() {
            badge_pill(ui, &label, color, t.foreground);
        }
    });
    crate::views::onboarding::anchor(state, "playback_bar", bar_resp.rect());
}
