//! Global keyboard shortcuts, 1:1 with KaTrain (`theme.py:163-230`,
//! `__main__.py:700-852`). All handlers are gated so that typing in a text
//! input or having a modal open never gets hijacked: CPUI's
//! `shortcut_pressed` / `key_pressed` already exclude keys claimed by the
//! focused widget, and we additionally skip everything while a modal is open.

use cpui::{Key, Shortcut, Ui};

use crate::actions::{ExtraAnalysisKind, OverlayKind, UserAction};
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::views::modals::ModalId;

/// Handle all global shortcuts. `modal_was_open` must be captured BEFORE the
/// modals are declared this frame (so Escape closes the modal, not the board).
pub fn handle(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    modal_was_open: bool,
) {
    if modal_was_open {
        return;
    }
    let shift = ui.input().shift;
    let command = ui.input().command;

    // --- Navigation & branches --------------------------------------------
    // Left/Right/Z/X: ±1, Shift ±10, Ctrl start/end (upstream KEY_NAV_*).
    if ui.key_pressed(Key::Left) {
        if command {
            ctrl.dispatch(UserAction::JumpToNode(kata_core::NodeId(0)));
        } else {
            ctrl.dispatch(UserAction::Undo(1 + usize::from(shift) * 9));
        }
    } else if ui.shortcut_pressed(Shortcut::new('z')) {
        ctrl.dispatch(UserAction::Undo(1 + usize::from(shift) * 9));
    }
    if ui.key_pressed(Key::Right) {
        if command {
            let mut node = ctrl.game.current;
            while let Some(&first) = ctrl.game.tree.ordered_children(node).first() {
                node = first;
            }
            ctrl.dispatch(UserAction::JumpToNode(node));
        } else {
            ctrl.dispatch(UserAction::Redo(1 + usize::from(shift) * 9));
        }
    } else if ui.shortcut_pressed(Shortcut::new('x')) {
        ctrl.dispatch(UserAction::Redo(1 + usize::from(shift) * 9));
    }
    if ui.key_pressed(Key::Home) {
        ctrl.dispatch(UserAction::JumpToNode(kata_core::NodeId(0)));
    }
    if ui.key_pressed(Key::End) {
        let mut node = ctrl.game.current;
        while let Some(&first) = ctrl.game.tree.ordered_children(node).first() {
            node = first;
        }
        ctrl.dispatch(UserAction::JumpToNode(node));
    }
    // Up/Down: switch between sibling branches.
    if ui.key_pressed(Key::Up) {
        ctrl.dispatch(UserAction::SwitchBranch(-1));
    }
    if ui.key_pressed(Key::Down) {
        ctrl.dispatch(UserAction::SwitchBranch(1));
    }
    // B: undo to branch; Shift+B: undo to main branch.
    if ui.shortcut_pressed(Shortcut::new('b')) {
        if shift {
            ctrl.dispatch(UserAction::UndoToMainBranch);
        } else {
            ctrl.dispatch(UserAction::UndoToBranch);
        }
    }
    // N / Shift+N: next / previous mistake.
    if ui.shortcut_pressed(Shortcut::new('n')) {
        if shift {
            ctrl.dispatch(UserAction::PrevMistake);
        } else {
            ctrl.dispatch(UserAction::NextMistake);
        }
    }
    // PageUp: make the current node mainline.
    if ui.key_pressed(Key::PageUp) {
        ctrl.dispatch(UserAction::MakeMainline(ctrl.game.current));
    }
    // C: collapse / expand the current branch; Ctrl+Delete: delete it.
    if ui.shortcut_pressed(Shortcut::new('c')) {
        ctrl.dispatch(UserAction::ToggleCollapseBranch(ctrl.game.current));
    }
    if command && ui.key_pressed(Key::Delete) {
        ctrl.dispatch(UserAction::DeleteBranch(ctrl.game.current));
    }

    // --- Analysis & game ------------------------------------------------------
    // Tab switches Play/Analyze (never fires while a text input has focus:
    // claimed keys are excluded by CPUI before we see them).
    if ui.key_pressed(Key::Tab) {
        ctrl.dispatch(UserAction::ToggleMode);
    }
    if ui.key_pressed(Key::Space) {
        ctrl.dispatch(UserAction::TogglePonder);
    }
    if ui.key_pressed(Key::Enter) {
        ctrl.dispatch(UserAction::RequestAiMove);
    }
    if ui.shortcut_pressed(Shortcut::new('p')) {
        ctrl.dispatch(UserAction::Pass);
    }
    if ui.shortcut_pressed(Shortcut::new('a')) {
        ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Extra));
    }
    if ui.shortcut_pressed(Shortcut::new('s')) {
        ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Equalize));
    }
    if ui.shortcut_pressed(Shortcut::new('d')) {
        ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Sweep));
    }
    if ui.shortcut_pressed(Shortcut::new('f')) {
        ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Alternative));
    }
    // G: ROI select-box mode.
    if ui.shortcut_pressed(Shortcut::new('g')) {
        ctrl.selecting_roi = !ctrl.selecting_roi;
        ctrl.bump_board();
    }
    // Ctrl+H: reset the current analysis.
    if ui.shortcut_pressed(Shortcut::command('h')) {
        ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::ResetCurrent));
    }
    if ui.shortcut_pressed(Shortcut::new('i')) {
        ctrl.dispatch(UserAction::ToggleInsertMode);
    }
    // L: selfplay to the end.
    if ui.shortcut_pressed(Shortcut::new('l')) {
        ctrl.dispatch(UserAction::SelfplayToEnd);
    }
    // O: rotate the board.
    if ui.shortcut_pressed(Shortcut::new('o')) {
        ctrl.dispatch(UserAction::RotateBoard);
    }
    // Escape: stop all analysis when no modal is open.
    if ui.key_pressed(Key::Escape) {
        ctrl.stop_pv_animation();
        if ctrl.game.region_of_interest.is_some() {
            ctrl.dispatch(UserAction::SelectRoi(None));
        }
        ctrl.selecting_roi = false;
        ctrl.dispatch(UserAction::StopAnalysis);
    }

    // --- Board overlays (Q/W/E/R/T + M/K) ------------------------------------
    if ui.shortcut_pressed(Shortcut::new('q')) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Children));
    }
    if ui.shortcut_pressed(Shortcut::new('w')) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Eval));
    }
    if ui.shortcut_pressed(Shortcut::new('e')) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Hints));
    }
    if ui.shortcut_pressed(Shortcut::new('r')) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Policy));
    }
    if ui.shortcut_pressed(Shortcut::new('t')) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Ownership));
    }
    if ui.shortcut_pressed(Shortcut::new('m')) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::MoveNumbers));
    }
    if ui.shortcut_pressed(Shortcut::new('k')) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Coordinates));
    }

    // --- File & popups ----------------------------------------------------------
    if ui.shortcut_pressed(Shortcut::command('n')) {
        state.modals.request(ModalId::NewGame);
    }
    if ui.shortcut_pressed(Shortcut::command('o')) || ui.shortcut_pressed(Shortcut::command('l')) {
        state.file.open_request = true;
    }
    if ui.shortcut_pressed(Shortcut::command('s')) {
        match ctrl.game.sgf_filename.clone() {
            Some(path) => ctrl.dispatch(UserAction::SaveSgf(path)),
            None => state.file.save_request = true,
        }
    }
    if ui.shortcut_pressed(Shortcut::command('d')) {
        state.file.save_request = true;
    }
    if ui.shortcut_pressed(Shortcut::command('c')) {
        ui.copy_text(ctrl.sgf_string());
    }
    if ui.shortcut_pressed(Shortcut::command('v'))
        && let Some(text) = ui.clipboard_text()
        && text.contains("(;")
    {
        ctrl.dispatch(UserAction::LoadSgfContent(text));
    }
    // F-keys aligned 1:1 with upstream KaTrain (`gui.kv`):
    // F2 Full-game analysis, F3 Performance report, F5 Timer & sound,
    // F6 Teacher, F7 AI, F8 General & engine, F10 Tsumego frame.
    if ui.key_pressed(Key::F2) {
        state.modals.request(ModalId::Reanalyze);
    }
    if ui.key_pressed(Key::F3) {
        state.modals.request(ModalId::Report);
    }
    if ui.key_pressed(Key::F5) {
        state.modals.request(ModalId::Timer);
    }
    if ui.key_pressed(Key::F6) {
        state.modals.request(ModalId::Teacher);
    }
    if ui.key_pressed(Key::F7) {
        state.modals.request(ModalId::Ai);
    }
    if ui.key_pressed(Key::F8) {
        state.modals.request(ModalId::Engine);
    }
    if ui.key_pressed(Key::F10) {
        state.modals.request(ModalId::Tsumego);
    }
}
