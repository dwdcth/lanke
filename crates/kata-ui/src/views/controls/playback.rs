//! The compact KaTrain playback bar directly below the board:
//! `[虚着] [<<失误] [|<] [<<] [<] [AI 落子] [>] [>>] [>|] [失误>>] [旋转] [认输]`
//! plus an engine activity indicator.

use cpui::Ui;


use crate::actions::UserAction;
use crate::controller::AppController;
use crate::cpui_compat::badge_pill;
use crate::i18n::tr;

pub fn playback_bar(ui: &mut Ui<'_>, ctrl: &mut AppController) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    ui.container(
        cpui::Style::row()
            .w_fill()
            .px(8)
            .py(3)
            .gap(4)
            .items_center()
            .bg(t.surface),
    )
    .children(|ui| {
        if ui
            .button(tr(lang, "虚着", "Pass"))
            .small()
            .ghost()
            .tooltip("P")
            .clicked()
        {
            ctrl.dispatch(UserAction::Pass);
        }
        if ui
            .button(tr(lang, "<<失误", "<<Mistake"))
            .small()
            .ghost()
            .tooltip(tr(lang, "上一处失误 (Shift+N)", "Previous mistake (Shift+N)"))
            .clicked()
        {
            ctrl.dispatch(UserAction::PrevMistake);
        }
        if ui.button("|<").small().ghost().tooltip(tr(lang, "回到开局 (Home)", "Start (Home)")).clicked() {
            ctrl.dispatch(UserAction::JumpToNode(kata_core::NodeId(0)));
        }
        if ui.button("<<").small().ghost().tooltip(tr(lang, "后退 10 步 (Shift+←)", "Back 10 (Shift+Left)")).clicked() {
            ctrl.dispatch(UserAction::Undo(10));
        }
        if ui.button("<").small().ghost().tooltip(tr(lang, "后退一步 (←/Z)", "Back 1 (Left/Z)")).clicked() {
            ctrl.dispatch(UserAction::Undo(1));
        }
        if ui
            .button(tr(lang, "[AI 落子]", "[AI move]"))
            .small()
            .ghost()
            .tooltip(tr(lang, "让 AI 下一手 (Enter)", "AI plays one move (Enter)"))
            .clicked()
        {
            ctrl.dispatch(UserAction::RequestAiMove);
        }
        if ui.button(">").small().ghost().tooltip(tr(lang, "前进一步 (→/X)", "Forward 1 (Right/X)")).clicked() {
            ctrl.dispatch(UserAction::Redo(1));
        }
        if ui.button(">>").small().ghost().tooltip(tr(lang, "前进 10 步 (Shift+→)", "Forward 10 (Shift+Right)")).clicked() {
            ctrl.dispatch(UserAction::Redo(10));
        }
        if ui.button(">|").small().ghost().tooltip(tr(lang, "跳到最后 (End)", "End (End)")).clicked() {
            let mut node = ctrl.game.current;
            while let Some(&first) = ctrl.game.tree.ordered_children(node).first() {
                node = first;
            }
            ctrl.dispatch(UserAction::JumpToNode(node));
        }
        if ui
            .button(tr(lang, "失误>>", "Mistake>>"))
            .small()
            .ghost()
            .tooltip(tr(lang, "下一处失误 (N)", "Next mistake (N)"))
            .clicked()
        {
            ctrl.dispatch(UserAction::NextMistake);
        }
        if ui
            .button(tr(lang, "旋转", "Rotate"))
            .small()
            .ghost()
            .tooltip("O")
            .clicked()
        {
            ctrl.dispatch(UserAction::RotateBoard);
        }
        if ui
            .button(tr(lang, "认输", "Resign"))
            .small()
            .ghost()
            .danger()
            .clicked()
        {
            ctrl.dispatch(UserAction::Resign);
        }
        // Engine activity indicator.
        let busy = ctrl.queries_remaining > 0
            || ctrl.pondering
            || ctrl
                .engine
                .as_ref()
                .is_some_and(|e| !e.is_idle());
        let (label, color) = if ctrl.selfplaying {
            (tr(lang, "自弈中", "selfplay"), t.warning)
        } else if busy {
            (tr(lang, "引擎运行", "engine busy"), cpui::Color::hex(0xE6661A))
        } else {
            (String::new(), t.success)
        };
        if !label.is_empty() {
            badge_pill(ui, &label, color, t.foreground);
        }
    });
}
