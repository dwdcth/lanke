//! Global keyboard shortcuts, 1:1 with KaTrain (`theme.py:163-230`,
//! `__main__.py:700-852`). All handlers are gated so that typing in a text
//! input or having a modal open never gets hijacked: CPUI's
//! `shortcut_pressed` / `key_pressed` already exclude keys claimed by the
//! focused widget, and we additionally skip everything while a modal is open.

use cpui::{Key, Shortcut, Ui};

use crate::actions::{ExtraAnalysisKind, OverlayKind, UserAction};
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::views::modals::settings::EngineDraft;
use crate::views::modals::{DLG_AI, DLG_CONTRIBUTE, DLG_ENGINE, DLG_TEACHER, DLG_TIMER, ModalId};

/// M9-33: the five settings-class dialogs with their F-key (F5-F9).
const FKEY_DIALOGS: [(Key, ModalId); 5] = [
    (Key::F5, ModalId::Timer),
    (Key::F6, ModalId::Teacher),
    (Key::F7, ModalId::Ai),
    (Key::F8, ModalId::Engine),
    (Key::F9, ModalId::Contribute),
];

fn fkey_dialog_id(id: ModalId) -> &'static str {
    match id {
        ModalId::Timer => DLG_TIMER,
        ModalId::Teacher => DLG_TEACHER,
        ModalId::Ai => DLG_AI,
        ModalId::Engine => DLG_ENGINE,
        ModalId::Contribute => DLG_CONTRIBUTE,
        _ => DLG_TIMER,
    }
}

/// Handle all global shortcuts. `modal_was_open` must be captured BEFORE the
/// modals are declared this frame (so Escape closes the modal, not the board).
pub fn handle(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    modal_was_open: bool,
) {
    // M9-33 pre-gate (upstream `__main__.py:747-768`): while one of the five
    // settings dialogs is open, another F5-F9 closes it and opens its target;
    // the same key just closes it (upstream only dismisses — RS additionally
    // requests the target). Must run BEFORE the modal guard so the closing
    // `close_dialog` also skips this frame's declaration of that dialog.
    let pressed_fkey = FKEY_DIALOGS
        .iter()
        .find(|(key, _)| ui.key_pressed(*key))
        .map(|(_, id)| *id);
    if let Some(target) = pressed_fkey
        && let Some(current) = FKEY_DIALOGS
            .iter()
            .find(|(_, id)| ui.is_dialog_open(fkey_dialog_id(*id)))
            .map(|(_, id)| *id)
    {
        ui.close_dialog(fkey_dialog_id(current));
        if current == ModalId::Engine {
            // Leaving the engine dialog without Save/Cancel (F-key switch)
            // must drop the abandoned edits too: the dialog's own cancel
            // reset path never runs, so re-opening would show stale values.
            state.modals.settings.engine = EngineDraft::default();
        }
        if current != target {
            state.modals.request(target);
        }
        return;
    }

    if modal_was_open {
        return;
    }
    let shift = ui.input().shift;
    let command = ui.input().command;

    // --- M9-47 Zen mode -------------------------------------------------------
    // Upstream KEY_ZEN = ["`", "~", "f12"] (theme.py:230): cycle 0 -> 1 -> 2.
    // cpui's shortcut matching is mods-exact: the shifted backtick arrives as
    // `{shift, '`'}` (the char is the unmodified key), so both the bare and
    // the explicit Shift variants must be probed — plus a literal '~' key for
    // layouts that have one.
    if ui.key_pressed(Key::F12)
        || ui.shortcut_pressed(Shortcut::new('`'))
        || ui.shortcut_pressed(Shortcut::new('`').shift())
        || ui.shortcut_pressed(Shortcut::new('~'))
        || ui.shortcut_pressed(Shortcut::new('~').shift())
    {
        state.zen_mode = (state.zen_mode + 1) % 3;
        ctrl.bump_board();
    }

    // --- Navigation & branches --------------------------------------------
    // Left/Right/Z/X: ±1, Shift ±10, Ctrl start/end (upstream KEY_NAV_*).
    // Named keys (Left/Right) surface through `key_pressed` regardless of the
    // held Shift, but character shortcuts are mods-exact, so Shift+Z / X / B
    // / N need their explicit `.shift()` variants (the `ui.input().shift`
    // flag alone never makes `Shortcut::new('z')` match a Shift+Z press).
    if ui.key_pressed(Key::Left) {
        if command {
            ctrl.dispatch(UserAction::JumpToNode(kata_core::NodeId(0)));
        } else {
            ctrl.dispatch(UserAction::Undo(1 + usize::from(shift) * 9));
        }
    } else if ui.shortcut_pressed(Shortcut::new('z')) {
        ctrl.dispatch(UserAction::Undo(1));
    } else if ui.shortcut_pressed(Shortcut::new('z').shift()) {
        ctrl.dispatch(UserAction::Undo(10));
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
        ctrl.dispatch(UserAction::Redo(1));
    } else if ui.shortcut_pressed(Shortcut::new('x').shift()) {
        ctrl.dispatch(UserAction::Redo(10));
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
        ctrl.dispatch(UserAction::UndoToBranch);
    }
    if ui.shortcut_pressed(Shortcut::new('b').shift()) {
        ctrl.dispatch(UserAction::UndoToMainBranch);
    }
    // N / Shift+N: next / previous mistake.
    if ui.shortcut_pressed(Shortcut::new('n')) {
        ctrl.dispatch(UserAction::NextMistake);
    }
    if ui.shortcut_pressed(Shortcut::new('n').shift()) {
        ctrl.dispatch(UserAction::PrevMistake);
    }
    // Phase A: [ / ] jump to previous / next blunder turning point.
    if ui.shortcut_pressed(Shortcut::new('[')) {
        ctrl.dispatch(UserAction::PrevBlunder);
    }
    if ui.shortcut_pressed(Shortcut::new(']')) {
        ctrl.dispatch(UserAction::NextBlunder);
    }
    // Phase A: Ctrl+Shift+Z restores the most recently deleted branch.
    if ui.shortcut_pressed(Shortcut::command('z').shift()) {
        ctrl.dispatch(UserAction::UndoDeleteBranch);
    }
    // Phase A: Shift+T toggles isolated Draft (试下推演) mode.
    if ui.shortcut_pressed(Shortcut::new('t').shift()) {
        ctrl.dispatch(UserAction::ToggleDraftMode);
    }
    // Phase B: bare H cycles 3-tier progressive hints (0->1->2->3->0).
    if ui.shortcut_pressed(Shortcut::new('h')) {
        ctrl.dispatch(UserAction::RequestProgressiveHint);
    }
    // PageUp: make the current node mainline.
    if ui.key_pressed(Key::PageUp) {
        ctrl.dispatch(UserAction::MakeMainline(ctrl.game.current));
    }
    // C: collapse / expand the current branch; Ctrl+Delete: delete it.
    if ui.shortcut_pressed(Shortcut::new('c')) {
        ctrl.dispatch(UserAction::ToggleCollapseBranch(ctrl.game.current));
    }
    if command && ui.key_pressed(Key::Delete) && ctrl.game.current != ctrl.game.tree.root {
        let node = ctrl.game.current;
        let subtree_count = crate::views::modals::tree_zoom::subtree_node_count(ctrl, node);
        state.modals.pending_confirm =
            Some(crate::views::modals::tree_zoom::ConfirmAction::DeleteBranch {
                node,
                subtree_count,
            });
        state.modals.request(ModalId::Confirm);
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
        // M9-20: while contributing the GUI is locked and Pass can never
        // fire, so bare P pauses/resumes the contribute engine instead
        // (upstream KEY_PAUSE_CONTRIBUTE shares the pause keys).
        if ctrl.contribute_status().is_some() {
            ctrl.dispatch(UserAction::ToggleContributePause);
        } else {
            ctrl.dispatch(UserAction::Pass);
        }
    }
    // M9-48: pause the play clocks. Upstream binds Pause/Break/F15
    // (theme.py:228); cpui 0.4.3's `Key` enum has no Pause variant, so only
    // Ctrl+P is bound here.
    if ui.shortcut_pressed(Shortcut::command('p')) {
        ctrl.dispatch(UserAction::ToggleTimerPause);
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
    // M5-54: contribute dialog on F9 (upstream KEY_CONTRIBUTE_POPUP).
    if ui.key_pressed(Key::F9) {
        state.modals.request(ModalId::Contribute);
    }
    if ui.key_pressed(Key::F10) {
        state.modals.request(ModalId::Tsumego);
    }
}
