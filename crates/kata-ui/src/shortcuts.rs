//! Global keyboard shortcuts. All handlers are gated so that typing in a
//! text input or having a modal open never gets hijacked: CPUI's
//! `shortcut_pressed` / `key_pressed` already exclude keys claimed by the
//! focused widget, and we additionally skip everything while a modal is open.

use cpui::{Key, Shortcut, Ui};
use kata_core::NodeId;

use crate::actions::{ExtraAnalysisKind, OverlayKind, UserAction};
use crate::app::AppUiState;
use crate::controller::AppController;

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

    // --- Arrow navigation --------------------------------------------------
    if ui.key_pressed(Key::Left) {
        ctrl.dispatch(UserAction::Undo(1));
    }
    if ui.key_pressed(Key::Right) {
        ctrl.dispatch(UserAction::Redo(1));
    }
    if ui.key_pressed(Key::Up) {
        ctrl.dispatch(UserAction::UndoToMainBranch);
    }
    if ui.key_pressed(Key::Down) {
        ctrl.dispatch(UserAction::UndoToBranch);
    }
    if ui.key_pressed(Key::Home) {
        ctrl.dispatch(UserAction::JumpToNode(NodeId(0)));
    }
    if ui.key_pressed(Key::End) {
        let mut node = ctrl.game.current;
        loop {
            match ctrl.game.tree.ordered_children(node).first() {
                Some(&first) => node = first,
                None => break,
            }
        }
        ctrl.dispatch(UserAction::JumpToNode(node));
    }

    // --- Named-key actions ---------------------------------------------------
    if ui.key_pressed(Key::Space) {
        ctrl.dispatch(UserAction::TogglePonder);
    }
    if ui.key_pressed(Key::Tab) {
        ctrl.dispatch(UserAction::ToggleMode);
    }
    if ui.key_pressed(Key::Enter) {
        ctrl.dispatch(UserAction::RequestAiMove);
    }
    if ui.key_pressed(Key::Escape) {
        // No modal open (guarded above): clear hover / ROI instead.
        ctrl.stop_pv_animation();
        if ctrl.game.region_of_interest.is_some() {
            ctrl.dispatch(UserAction::SelectRoi(None));
        }
        ctrl.selecting_roi = false;
    }

    // --- Plain-letter shortcuts (never fire while typing in an input) ---------
    if ui.shortcut_pressed(Shortcut::new('p')) {
        ctrl.dispatch(UserAction::Pass);
    }
    // Overlay toggles: Q/W/E/R/T.
    if ui.shortcut_pressed(Shortcut::new('q')) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Eval));
    }
    if ui.shortcut_pressed(Shortcut::new('w')) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Hints));
    }
    if ui.shortcut_pressed(Shortcut::new('e')) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Policy));
    }
    if ui.shortcut_pressed(Shortcut::new('r')) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Ownership));
    }
    if ui.shortcut_pressed(Shortcut::new('t')) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::MoveNumbers));
    }
    // Extra analyses: A/S/D/F/G.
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
    if ui.shortcut_pressed(Shortcut::new('g')) {
        ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Stop));
    }

    // --- Command shortcuts -----------------------------------------------------
    if ui.shortcut_pressed(Shortcut::command('n')) {
        state.modals.request(crate::views::modals::ModalId::NewGame);
    }
    if ui.shortcut_pressed(Shortcut::command('o')) {
        state.file.open_request = true;
    }
    if ui.shortcut_pressed(Shortcut::command('s')) {
        match ctrl.game.sgf_filename.clone() {
            Some(path) => ctrl.dispatch(UserAction::SaveSgf(path)),
            None => state.file.save_request = true,
        }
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
}
