//! The compact KaTrain playback bar directly below the board:
//! `[虚着] [<<失误] [|<] [<<] [<] [AI 落子] [>] [>>] [>|] [失误>>] [旋转] [认输]`
//! plus an engine activity indicator.

use cpui::Ui;


use crate::actions::UserAction;
use crate::controller::AppController;
use crate::cpui_compat::badge_pill;
use crate::i18n::{tr_key, tr_ui};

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
            .button(tr_key(lang, "pass-button-text"))
            .small()
            .ghost()
            .tooltip("P")
            .clicked()
        {
            ctrl.dispatch(UserAction::Pass);
        }
        if ui
            .button(tr_ui(lang, "prev_mistake"))
            .small()
            .ghost()
            .tooltip("Shift+N")
            .clicked()
        {
            ctrl.dispatch(UserAction::PrevMistake);
        }
        if ui.button("|<").small().ghost().tooltip("Home").clicked() {
            ctrl.dispatch(UserAction::JumpToNode(kata_core::NodeId(0)));
        }
        if ui.button("<<").small().ghost().tooltip("Shift+←").clicked() {
            ctrl.dispatch(UserAction::Undo(10));
        }
        if ui.button("<").small().ghost().tooltip("← / Z").clicked() {
            ctrl.dispatch(UserAction::Undo(1));
        }
        if ui
            .button(tr_key(lang, "analysis:aimove"))
            .small()
            .ghost()
            .tooltip("Enter")
            .clicked()
        {
            ctrl.dispatch(UserAction::RequestAiMove);
        }
        if ui.button(">").small().ghost().tooltip("→ / X").clicked() {
            ctrl.dispatch(UserAction::Redo(1));
        }
        if ui.button(">>").small().ghost().tooltip("Shift+→").clicked() {
            ctrl.dispatch(UserAction::Redo(10));
        }
        if ui.button(">|").small().ghost().tooltip("End").clicked() {
            let mut node = ctrl.game.current;
            while let Some(&first) = ctrl.game.tree.ordered_children(node).first() {
                node = first;
            }
            ctrl.dispatch(UserAction::JumpToNode(node));
        }
        if ui
            .button(tr_ui(lang, "next_mistake"))
            .small()
            .ghost()
            .tooltip("N")
            .clicked()
        {
            ctrl.dispatch(UserAction::NextMistake);
        }
        if ui
            .button(tr_ui(lang, "rotate"))
            .small()
            .ghost()
            .tooltip("O")
            .clicked()
        {
            ctrl.dispatch(UserAction::RotateBoard);
        }
        if ui
            .button(tr_key(lang, "resign"))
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
}
