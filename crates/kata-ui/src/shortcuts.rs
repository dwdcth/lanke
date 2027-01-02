//! Customizable global keyboard shortcut registry & dispatcher.
//!
//! Default keyboard shortcut bindings.
//! `__main__.py:700-852`) while adding convenient shortcuts for Dojo,
//! Classroom, Joseki, Records, Rating, Battle Card, OGS, AI Go Coach, and the
//! Shortcuts Settings sheet (`DLG_SHORTCUTS`).
//!
//! All handlers are gated so typing in a text input or having a modal open
//! never gets hijacked (except `F5`-`F9` cross-switching while one of those
//! five settings dialogs is open).

use std::collections::BTreeMap;

use cpui::{Key, Shortcut, Ui};
use kata_core::Config;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutCategory {
    Training,
    Coach,
    Navigation,
    Analysis,
    FileAndPopups,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutAction {
    // Training / Learning
    OpenDojo,
    OpenClassroom,
    OpenJoseki,
    OpenRecords,
    OpenRating,
    OpenBattleCard,
    OpenOgs,
    DojoToggleBoard,
    GuidedGame,
    // AI Go Coach
    OpenCoachPanel,
    ExplainSmart,
    ExplainTopPicks,
    BatchCoach,
    OpenCoachSettings,
    // Navigation & branches
    Undo1,
    Undo10,
    EditUndo,
    Redo1,
    Redo10,
    UndoToBranch,
    UndoToMainBranch,
    NextMistake,
    PrevMistake,
    PrevBlunder,
    NextBlunder,
    UndoDeleteBranch,
    ToggleCollapseBranch,
    DeleteBranch,
    ToggleAutoReplay,
    ToggleBookmark,
    NextBookmark,
    NextNote,
    PrevNote,
    // Analysis & overlays
    ToggleMode,
    TogglePonder,
    AiMove,
    PassOrPauseContrib,
    PauseTimers,
    AnalyzeExtra,
    AnalyzeEqualize,
    AnalyzeSweep,
    AnalyzeAlternative,
    SelectRoi,
    ToggleRoiZoom,
    TogglePvLock,
    ResetAnalysis,
    ToggleInsertMode,
    ToggleEditMode,
    ToggleGuessMode,
    JumpToMoveNumber,
    SelfplayToEnd,
    RotateBoard,
    FlipBoard180,
    ToggleDraftMode,
    ProgressiveHint,
    OverlayChildren,
    OverlayEval,
    OverlayHints,
    OverlayPolicy,
    OverlayOwnership,
    OverlayMoveNumbers,
    OverlayCoordinates,
    ZenMode,
    // File & Popups
    NewGame,
    OpenSgf,
    SaveSgf,
    SaveSgfAs,
    CopySgf,
    PasteSgf,
    OpenReanalyze,
    OpenReport,
    OpenTimer,
    OpenTeacher,
    OpenAiSettings,
    OpenEngineSettings,
    OpenContribute,
    OpenTsumego,
    OpenShortcuts,
}

#[derive(Debug, Clone, Copy)]
pub struct ShortcutSpec {
    pub action: ShortcutAction,
    pub id: &'static str,
    pub category: ShortcutCategory,
    pub label_key: &'static str,
    pub default_binding: &'static str,
}

pub const SHORTCUT_SPECS: &[ShortcutSpec] = &[
    // --- Training / Learning ---
    ShortcutSpec { action: ShortcutAction::OpenDojo, id: "open_dojo", category: ShortcutCategory::Training, label_key: "sc:open_dojo", default_binding: "shift-d" },
    ShortcutSpec { action: ShortcutAction::OpenClassroom, id: "open_classroom", category: ShortcutCategory::Training, label_key: "sc:open_classroom", default_binding: "shift-l" },
    ShortcutSpec { action: ShortcutAction::OpenJoseki, id: "open_joseki", category: ShortcutCategory::Training, label_key: "sc:open_joseki", default_binding: "shift-j" },
    ShortcutSpec { action: ShortcutAction::OpenRecords, id: "open_records", category: ShortcutCategory::Training, label_key: "sc:open_records", default_binding: "shift-r" },
    ShortcutSpec { action: ShortcutAction::OpenRating, id: "open_rating", category: ShortcutCategory::Training, label_key: "sc:open_rating", default_binding: "shift-g" },
    ShortcutSpec { action: ShortcutAction::OpenBattleCard, id: "open_battle_card", category: ShortcutCategory::Training, label_key: "sc:open_battle_card", default_binding: "shift-v" },
    ShortcutSpec { action: ShortcutAction::OpenOgs, id: "open_ogs", category: ShortcutCategory::Training, label_key: "sc:open_ogs", default_binding: "shift-o" },
    ShortcutSpec { action: ShortcutAction::DojoToggleBoard, id: "dojo_toggle_board", category: ShortcutCategory::Training, label_key: "sc:dojo_toggle_board", default_binding: "shift-m" },
    ShortcutSpec { action: ShortcutAction::GuidedGame, id: "guided_game", category: ShortcutCategory::Training, label_key: "sc:guided_game", default_binding: "shift-a" },
    // --- AI Go Coach ---
    ShortcutSpec { action: ShortcutAction::OpenCoachPanel, id: "open_coach_panel", category: ShortcutCategory::Coach, label_key: "sc:open_coach_panel", default_binding: "f4" },
    ShortcutSpec { action: ShortcutAction::ExplainSmart, id: "explain_smart", category: ShortcutCategory::Coach, label_key: "sc:explain_smart", default_binding: "shift-e" },
    ShortcutSpec { action: ShortcutAction::ExplainTopPicks, id: "explain_top_picks", category: ShortcutCategory::Coach, label_key: "sc:explain_top_picks", default_binding: "shift-p" },
    ShortcutSpec { action: ShortcutAction::BatchCoach, id: "batch_coach", category: ShortcutCategory::Coach, label_key: "sc:batch_coach", default_binding: "mod-shift-e" },
    ShortcutSpec { action: ShortcutAction::OpenCoachSettings, id: "open_coach_settings", category: ShortcutCategory::Coach, label_key: "sc:open_coach_settings", default_binding: "mod-shift-k" },
    // --- Navigation & branches ---
    ShortcutSpec { action: ShortcutAction::Undo1, id: "undo_1", category: ShortcutCategory::Navigation, label_key: "sc:undo_1", default_binding: "z" },
    ShortcutSpec { action: ShortcutAction::Undo10, id: "undo_10", category: ShortcutCategory::Navigation, label_key: "sc:undo_10", default_binding: "shift-z" },
    ShortcutSpec { action: ShortcutAction::EditUndo, id: "edit_undo", category: ShortcutCategory::Navigation, label_key: "sc:edit_undo", default_binding: "mod-z" },
    ShortcutSpec { action: ShortcutAction::Redo1, id: "redo_1", category: ShortcutCategory::Navigation, label_key: "sc:redo_1", default_binding: "x" },
    ShortcutSpec { action: ShortcutAction::Redo10, id: "redo_10", category: ShortcutCategory::Navigation, label_key: "sc:redo_10", default_binding: "shift-x" },
    ShortcutSpec { action: ShortcutAction::UndoToBranch, id: "undo_to_branch", category: ShortcutCategory::Navigation, label_key: "sc:undo_to_branch", default_binding: "b" },
    ShortcutSpec { action: ShortcutAction::UndoToMainBranch, id: "undo_to_main", category: ShortcutCategory::Navigation, label_key: "sc:undo_to_main", default_binding: "shift-b" },
    ShortcutSpec { action: ShortcutAction::NextMistake, id: "next_mistake", category: ShortcutCategory::Navigation, label_key: "sc:next_mistake", default_binding: "n" },
    ShortcutSpec { action: ShortcutAction::PrevMistake, id: "prev_mistake", category: ShortcutCategory::Navigation, label_key: "sc:prev_mistake", default_binding: "shift-n" },
    ShortcutSpec { action: ShortcutAction::PrevBlunder, id: "prev_blunder", category: ShortcutCategory::Navigation, label_key: "sc:prev_blunder", default_binding: "[" },
    ShortcutSpec { action: ShortcutAction::NextBlunder, id: "next_blunder", category: ShortcutCategory::Navigation, label_key: "sc:next_blunder", default_binding: "]" },
    ShortcutSpec { action: ShortcutAction::UndoDeleteBranch, id: "undo_delete_branch", category: ShortcutCategory::Navigation, label_key: "sc:undo_delete_branch", default_binding: "mod-shift-z" },
    ShortcutSpec { action: ShortcutAction::ToggleCollapseBranch, id: "collapse_branch", category: ShortcutCategory::Navigation, label_key: "sc:collapse_branch", default_binding: "c" },
    ShortcutSpec { action: ShortcutAction::DeleteBranch, id: "delete_branch", category: ShortcutCategory::Navigation, label_key: "sc:delete_branch", default_binding: "mod-delete" },
    ShortcutSpec { action: ShortcutAction::ToggleAutoReplay, id: "toggle_auto_replay", category: ShortcutCategory::Navigation, label_key: "sc:toggle_auto_replay", default_binding: "u" },
    ShortcutSpec { action: ShortcutAction::ToggleBookmark, id: "toggle_bookmark", category: ShortcutCategory::Navigation, label_key: "sc:toggle_bookmark", default_binding: "mod-b" },
    ShortcutSpec { action: ShortcutAction::NextBookmark, id: "next_bookmark", category: ShortcutCategory::Navigation, label_key: "sc:next_bookmark", default_binding: "y" },
    ShortcutSpec { action: ShortcutAction::NextNote, id: "next_note", category: ShortcutCategory::Navigation, label_key: "sc:next_note", default_binding: "j" },
    ShortcutSpec { action: ShortcutAction::PrevNote, id: "prev_note", category: ShortcutCategory::Navigation, label_key: "sc:prev_note", default_binding: "mod-j" },
    // --- Analysis & overlays ---
    ShortcutSpec { action: ShortcutAction::ToggleMode, id: "toggle_mode", category: ShortcutCategory::Analysis, label_key: "sc:toggle_mode", default_binding: "tab" },
    ShortcutSpec { action: ShortcutAction::TogglePonder, id: "toggle_ponder", category: ShortcutCategory::Analysis, label_key: "sc:toggle_ponder", default_binding: "space" },
    ShortcutSpec { action: ShortcutAction::AiMove, id: "ai_move", category: ShortcutCategory::Analysis, label_key: "sc:ai_move", default_binding: "enter" },
    ShortcutSpec { action: ShortcutAction::PassOrPauseContrib, id: "pass", category: ShortcutCategory::Analysis, label_key: "sc:pass", default_binding: "p" },
    ShortcutSpec { action: ShortcutAction::PauseTimers, id: "pause_timers", category: ShortcutCategory::Analysis, label_key: "sc:pause_timers", default_binding: "mod-p" },
    ShortcutSpec { action: ShortcutAction::AnalyzeExtra, id: "analyze_extra", category: ShortcutCategory::Analysis, label_key: "sc:analyze_extra", default_binding: "a" },
    ShortcutSpec { action: ShortcutAction::AnalyzeEqualize, id: "analyze_equalize", category: ShortcutCategory::Analysis, label_key: "sc:analyze_equalize", default_binding: "s" },
    ShortcutSpec { action: ShortcutAction::AnalyzeSweep, id: "analyze_sweep", category: ShortcutCategory::Analysis, label_key: "sc:analyze_sweep", default_binding: "d" },
    ShortcutSpec { action: ShortcutAction::AnalyzeAlternative, id: "analyze_alt", category: ShortcutCategory::Analysis, label_key: "sc:analyze_alt", default_binding: "f" },
    ShortcutSpec { action: ShortcutAction::SelectRoi, id: "select_roi", category: ShortcutCategory::Analysis, label_key: "sc:select_roi", default_binding: "g" },
    ShortcutSpec { action: ShortcutAction::ToggleRoiZoom, id: "toggle_roi_zoom", category: ShortcutCategory::Analysis, label_key: "sc:toggle_roi_zoom", default_binding: "mod-g" },
    ShortcutSpec { action: ShortcutAction::TogglePvLock, id: "toggle_pv_lock", category: ShortcutCategory::Analysis, label_key: "sc:toggle_pv_lock", default_binding: "v" },
    ShortcutSpec { action: ShortcutAction::ResetAnalysis, id: "reset_analysis", category: ShortcutCategory::Analysis, label_key: "sc:reset_analysis", default_binding: "mod-h" },
    ShortcutSpec { action: ShortcutAction::ToggleInsertMode, id: "toggle_insert", category: ShortcutCategory::Analysis, label_key: "sc:toggle_insert", default_binding: "i" },
    ShortcutSpec { action: ShortcutAction::ToggleEditMode, id: "toggle_edit_mode", category: ShortcutCategory::Analysis, label_key: "sc:toggle_edit_mode", default_binding: "mod-e" },
    ShortcutSpec { action: ShortcutAction::ToggleGuessMode, id: "toggle_guess_mode", category: ShortcutCategory::Analysis, label_key: "sc:toggle_guess_mode", default_binding: "shift-q" },
    ShortcutSpec { action: ShortcutAction::JumpToMoveNumber, id: "jump_to_move", category: ShortcutCategory::Navigation, label_key: "sc:jump_to_move", default_binding: "mod-shift-g" },
    ShortcutSpec { action: ShortcutAction::SelfplayToEnd, id: "selfplay_end", category: ShortcutCategory::Analysis, label_key: "sc:selfplay_end", default_binding: "l" },
    ShortcutSpec { action: ShortcutAction::RotateBoard, id: "rotate_board", category: ShortcutCategory::Analysis, label_key: "sc:rotate_board", default_binding: "o" },
    ShortcutSpec { action: ShortcutAction::FlipBoard180, id: "flip_board_180", category: ShortcutCategory::Analysis, label_key: "sc:flip_board_180", default_binding: "shift-f" },
    ShortcutSpec { action: ShortcutAction::ToggleDraftMode, id: "toggle_draft", category: ShortcutCategory::Analysis, label_key: "sc:toggle_draft", default_binding: "shift-t" },
    ShortcutSpec { action: ShortcutAction::ProgressiveHint, id: "progressive_hint", category: ShortcutCategory::Analysis, label_key: "sc:progressive_hint", default_binding: "h" },
    ShortcutSpec { action: ShortcutAction::OverlayChildren, id: "overlay_children", category: ShortcutCategory::Analysis, label_key: "sc:overlay_children", default_binding: "q" },
    ShortcutSpec { action: ShortcutAction::OverlayEval, id: "overlay_eval", category: ShortcutCategory::Analysis, label_key: "sc:overlay_eval", default_binding: "w" },
    ShortcutSpec { action: ShortcutAction::OverlayHints, id: "overlay_hints", category: ShortcutCategory::Analysis, label_key: "sc:overlay_hints", default_binding: "e" },
    ShortcutSpec { action: ShortcutAction::OverlayPolicy, id: "overlay_policy", category: ShortcutCategory::Analysis, label_key: "sc:overlay_policy", default_binding: "r" },
    ShortcutSpec { action: ShortcutAction::OverlayOwnership, id: "overlay_ownership", category: ShortcutCategory::Analysis, label_key: "sc:overlay_ownership", default_binding: "t" },
    ShortcutSpec { action: ShortcutAction::OverlayMoveNumbers, id: "overlay_move_numbers", category: ShortcutCategory::Analysis, label_key: "sc:overlay_move_numbers", default_binding: "m" },
    ShortcutSpec { action: ShortcutAction::OverlayCoordinates, id: "overlay_coords", category: ShortcutCategory::Analysis, label_key: "sc:overlay_coords", default_binding: "k" },
    ShortcutSpec { action: ShortcutAction::ZenMode, id: "zen_mode", category: ShortcutCategory::Analysis, label_key: "sc:zen_mode", default_binding: "f12" },
    // --- File & Popups ---
    ShortcutSpec { action: ShortcutAction::NewGame, id: "new_game", category: ShortcutCategory::FileAndPopups, label_key: "sc:new_game", default_binding: "mod-n" },
    ShortcutSpec { action: ShortcutAction::OpenSgf, id: "open_sgf", category: ShortcutCategory::FileAndPopups, label_key: "sc:open_sgf", default_binding: "mod-o" },
    ShortcutSpec { action: ShortcutAction::SaveSgf, id: "save_sgf", category: ShortcutCategory::FileAndPopups, label_key: "sc:save_sgf", default_binding: "mod-s" },
    ShortcutSpec { action: ShortcutAction::SaveSgfAs, id: "save_sgf_as", category: ShortcutCategory::FileAndPopups, label_key: "sc:save_sgf_as", default_binding: "mod-d" },
    ShortcutSpec { action: ShortcutAction::CopySgf, id: "copy_sgf", category: ShortcutCategory::FileAndPopups, label_key: "sc:copy_sgf", default_binding: "mod-c" },
    ShortcutSpec { action: ShortcutAction::PasteSgf, id: "paste_sgf", category: ShortcutCategory::FileAndPopups, label_key: "sc:paste_sgf", default_binding: "mod-v" },
    ShortcutSpec { action: ShortcutAction::OpenReanalyze, id: "open_reanalyze", category: ShortcutCategory::FileAndPopups, label_key: "sc:open_reanalyze", default_binding: "f2" },
    ShortcutSpec { action: ShortcutAction::OpenReport, id: "open_report", category: ShortcutCategory::FileAndPopups, label_key: "sc:open_report", default_binding: "f3" },
    ShortcutSpec { action: ShortcutAction::OpenTimer, id: "open_timer", category: ShortcutCategory::FileAndPopups, label_key: "sc:open_timer", default_binding: "f5" },
    ShortcutSpec { action: ShortcutAction::OpenTeacher, id: "open_teacher", category: ShortcutCategory::FileAndPopups, label_key: "sc:open_teacher", default_binding: "f6" },
    ShortcutSpec { action: ShortcutAction::OpenAiSettings, id: "open_ai_settings", category: ShortcutCategory::FileAndPopups, label_key: "sc:open_ai_settings", default_binding: "f7" },
    ShortcutSpec { action: ShortcutAction::OpenEngineSettings, id: "open_engine_settings", category: ShortcutCategory::FileAndPopups, label_key: "sc:open_engine_settings", default_binding: "f8" },
    ShortcutSpec { action: ShortcutAction::OpenContribute, id: "open_contribute", category: ShortcutCategory::FileAndPopups, label_key: "sc:open_contribute", default_binding: "f9" },
    ShortcutSpec { action: ShortcutAction::OpenTsumego, id: "open_tsumego", category: ShortcutCategory::FileAndPopups, label_key: "sc:open_tsumego", default_binding: "f10" },
    ShortcutSpec { action: ShortcutAction::OpenShortcuts, id: "open_shortcuts", category: ShortcutCategory::FileAndPopups, label_key: "sc:open_shortcuts", default_binding: "mod-/" },
];

pub fn spec_of(action: ShortcutAction) -> &'static ShortcutSpec {
    SHORTCUT_SPECS
        .iter()
        .find(|s| s.action == action)
        .expect("ShortcutAction present in SHORTCUT_SPECS")
}

/// Effective serialized binding string (`""` means explicitly unbound).
pub fn effective_binding_text_from_map(
    overrides: &BTreeMap<String, String>,
    action: ShortcutAction,
) -> String {
    let spec = spec_of(action);
    overrides
        .get(spec.id)
        .cloned()
        .unwrap_or_else(|| spec.default_binding.to_string())
}

pub fn effective_binding_text(cfg: &Config, action: ShortcutAction) -> String {
    effective_binding_text_from_map(&cfg.shortcuts, action)
}

/// Resolve an action's active CPUI [`Shortcut`] from overrides map, or `None` when unbound/invalid.
pub fn resolve_shortcut_map(
    overrides: &BTreeMap<String, String>,
    action: ShortcutAction,
) -> Option<Shortcut> {
    let raw = effective_binding_text_from_map(overrides, action);
    if raw.trim().is_empty() {
        return None;
    }
    Shortcut::parse(&raw)
}

/// Resolve an action's active CPUI [`Shortcut`], or `None` when unbound/invalid.
pub fn resolve_shortcut(cfg: &Config, action: ShortcutAction) -> Option<Shortcut> {
    resolve_shortcut_map(&cfg.shortcuts, action)
}

/// Platform-native human-readable shortcut badge from overrides map, or `""` when unbound.
pub fn shortcut_label_map(overrides: &BTreeMap<String, String>, action: ShortcutAction) -> String {
    let raw = effective_binding_text_from_map(overrides, action);
    if raw.trim().is_empty() {
        return String::new();
    }
    Shortcut::parse(&raw)
        .map(|sc| sc.to_string())
        .unwrap_or_default()
}

/// Platform-native human-readable shortcut badge (e.g. `⇧D`, `⌘/`, `F4`), or `""` when unbound.
pub fn shortcut_label(cfg: &Config, action: ShortcutAction) -> String {
    shortcut_label_map(&cfg.shortcuts, action)
}

fn is_edit_mode_only(action: ShortcutAction) -> bool {
    matches!(action, ShortcutAction::EditUndo)
}

fn is_shortcut_bound_in_scope(
    overrides: &BTreeMap<String, String>,
    target: Shortcut,
    edit_only: bool,
) -> bool {
    SHORTCUT_SPECS.iter().any(|spec| {
        if is_edit_mode_only(spec.action) != edit_only {
            return false;
        }
        resolve_shortcut_map(overrides, spec.action).is_some_and(|sc| sc == target)
    })
}

/// Detect conflicting bindings across `SHORTCUT_SPECS` within the same mode
/// scope (normal vs edit-mode-only) under the given overrides map.
pub fn find_conflicts(
    overrides: &BTreeMap<String, String>,
) -> Vec<(ShortcutAction, ShortcutAction, String)> {
    let mut seen_normal: Vec<(Shortcut, ShortcutAction, String)> = Vec::new();
    let mut seen_edit: Vec<(Shortcut, ShortcutAction, String)> = Vec::new();
    let mut conflicts = Vec::new();
    for spec in SHORTCUT_SPECS {
        let raw = effective_binding_text_from_map(overrides, spec.action);
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(sc) = Shortcut::parse(trimmed) else {
            continue;
        };
        let seen = if is_edit_mode_only(spec.action) {
            &mut seen_edit
        } else {
            &mut seen_normal
        };
        if let Some((_, other, _)) = seen.iter().find(|(s, _, _)| *s == sc) {
            conflicts.push((*other, spec.action, sc.to_string()));
        } else {
            seen.push((sc, spec.action, sc.to_string()));
        }
    }
    conflicts
}

fn reserved_hardcoded_shortcuts() -> Vec<(Shortcut, &'static str)> {
    // Only hardcoded keys NOT already in SHORTCUT_SPECS defaults (avoid false positives).
    vec![
        (Shortcut::new(Key::Left), "←"),
        (Shortcut::new(Key::Right), "→"),
        (Shortcut::new(Key::Up), "↑"),
        (Shortcut::new(Key::Down), "↓"),
        (Shortcut::new(Key::Home), "Home"),
        (Shortcut::new(Key::End), "End"),
        (Shortcut::new(Key::PageUp), "PgUp"),
        (Shortcut::new(Key::Escape), "Esc"),
        (Shortcut::command('l'), "Cmd/Ctrl+L"),
        (Shortcut::new('`'), "`"),
        (Shortcut::new('`').shift(), "Shift+`"),
        (Shortcut::new('~'), "~"),
        (Shortcut::new('~').shift(), "Shift+~"),
        (Shortcut::new('1'), "1 (Edit)"),
        (Shortcut::new('2'), "2 (Edit)"),
        (Shortcut::new('3'), "3 (Edit)"),
        (Shortcut::new('4'), "4 (Edit)"),
        (Shortcut::command('y'), "Cmd/Ctrl+Y (Edit)"),
    ]
}

/// Detect custom bindings that collide with hardcoded built-in keys.
pub fn find_hardcoded_conflicts(
    overrides: &BTreeMap<String, String>,
) -> Vec<(ShortcutAction, &'static str, String)> {
    let reserved = reserved_hardcoded_shortcuts();
    let mut conflicts = Vec::new();
    for spec in SHORTCUT_SPECS {
        let raw = effective_binding_text_from_map(overrides, spec.action);
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(sc) = Shortcut::parse(trimmed) else {
            continue;
        };
        if let Some((_, reserved_label)) = reserved.iter().find(|(rsc, _)| *rsc == sc) {
            conflicts.push((spec.action, *reserved_label, sc.to_string()));
        }
    }
    conflicts
}

fn triggered(ui: &Ui<'_>, overrides: &BTreeMap<String, String>, action: ShortcutAction) -> bool {
    let raw = effective_binding_text_from_map(overrides, action);
    !raw.trim().is_empty()
        && Shortcut::parse(&raw).is_some_and(|sc| ui.shortcut_pressed(sc))
}

fn jump_to_end(ctrl: &mut AppController) {
    let mut node = ctrl.game.current;
    while let Some(&first) = ctrl.game.tree.ordered_children(node).first() {
        node = first;
    }
    ctrl.dispatch(UserAction::JumpToNode(node));
}

/// Handle all global shortcuts. `modal_was_open` must be captured BEFORE the
/// modals are declared this frame (so Escape closes the modal, not the board).
pub fn handle(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    modal_was_open: bool,
) {
    // Active onboarding (global OR contextual overlay above modals) consumes navigation keys first.
    if ctrl.onboarding.active {
        let _ = ui.take_key(Key::Tab);
        if ui.take_key(Key::Escape) {
            ctrl.dispatch(UserAction::OnboardingSkip);
        } else if ui.take_key(Key::Right) || ui.take_key(Key::Enter) {
            ctrl.dispatch(UserAction::OnboardingNext);
        } else if ui.take_key(Key::Left) {
            ctrl.dispatch(UserAction::OnboardingPrev);
        }
        return;
    }

    // M9-33 pre-gate: while one of F5-F9 settings dialogs is open, another F5-F9 switches to it.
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
    if ctrl.edit.active {
        use crate::actions::EditTool;
        if ui.shortcut_pressed(Shortcut::command('z').shift())
            || ui.shortcut_pressed(Shortcut::command('y'))
        {
            ctrl.dispatch(UserAction::EditRedo);
            return;
        }
        let edit_cfg = &ctrl.config.shortcuts;
        let default_edit_undo_fallback = !edit_cfg.contains_key("edit_undo")
            && (ui.shortcut_pressed(Shortcut::new(Key::Delete))
                || ui.shortcut_pressed(Shortcut::new(Key::Backspace)));
        if triggered(ui, edit_cfg, ShortcutAction::EditUndo) || default_edit_undo_fallback {
            ctrl.dispatch(UserAction::EditUndo);
            return;
        }
        if ui.shortcut_pressed(Shortcut::new(Key::Delete))
            || ui.shortcut_pressed(Shortcut::new(Key::Backspace))
        {
            return;
        }
        if ui.key_pressed(Key::Space) {
            ctrl.dispatch(UserAction::EditToggleManualStoneColor);
            return;
        }
        if ui.shortcut_pressed(Shortcut::new('1')) {
            ctrl.dispatch(UserAction::SetEditTool(EditTool::BlackStone));
            return;
        }
        if ui.shortcut_pressed(Shortcut::new('2')) {
            ctrl.dispatch(UserAction::SetEditTool(EditTool::WhiteStone));
            return;
        }
        if ui.shortcut_pressed(Shortcut::new('3')) {
            ctrl.dispatch(UserAction::SetEditTool(EditTool::AutoMove));
            return;
        }
        if ui.shortcut_pressed(Shortcut::new('4')) {
            ctrl.dispatch(UserAction::SetEditTool(EditTool::Eraser));
            return;
        }
    }
    let shift = ui.input().shift;
    let command = ui.input().command;
    // Fast path: when no key event occurred this frame, skip cloning & ~60 Shortcut::parse calls.
    if ui.input().keys.is_empty() && !ui.input().pressed {
        return;
    }
    let cfg = ctrl.config.shortcuts.clone();

    // --- Zen mode (configurable key + upstream `/~ fallback) ---------------
    if triggered(ui, &cfg, ShortcutAction::ZenMode)
        || ui.shortcut_pressed(Shortcut::new('`'))
        || ui.shortcut_pressed(Shortcut::new('`').shift())
        || ui.shortcut_pressed(Shortcut::new('~'))
        || ui.shortcut_pressed(Shortcut::new('~').shift())
    {
        state.zen_mode = (state.zen_mode + 1) % 3;
        ctrl.bump_board();
    }

    // --- Training / Learning ------------------------------------------------
    if triggered(ui, &cfg, ShortcutAction::OpenDojo) {
        state.modals.dojo.topic_filter = 0;
        state.modals.request(ModalId::Dojo);
    }
    if triggered(ui, &cfg, ShortcutAction::OpenClassroom) {
        state.modals.dojo.topic_filter = 1;
        state.modals.request(ModalId::Dojo);
    }
    if triggered(ui, &cfg, ShortcutAction::OpenJoseki) {
        state.modals.request(ModalId::Joseki);
    }
    if triggered(ui, &cfg, ShortcutAction::OpenRecords) {
        state.modals.request(ModalId::Records);
    }
    if triggered(ui, &cfg, ShortcutAction::OpenRating) {
        state.modals.request(ModalId::Rating);
    }
    if triggered(ui, &cfg, ShortcutAction::OpenBattleCard) {
        state.modals.request(ModalId::BattleCard);
    }
    if triggered(ui, &cfg, ShortcutAction::OpenOgs) {
        state.modals.request(ModalId::Ogs);
    }
    if triggered(ui, &cfg, ShortcutAction::DojoToggleBoard) {
        if ctrl.dojo.board_mode {
            state.dojo_hint_problem = None;
            ctrl.dispatch(UserAction::SetDojoBoardMode(false));
        } else {
            ctrl.dispatch(UserAction::SetDojoBoardMode(true));
            if !ctrl.dojo.board_mode {
                state.modals.dojo.topic_filter = 0;
                state.modals.request(ModalId::Dojo);
            }
        }
    }
    if triggered(ui, &cfg, ShortcutAction::GuidedGame) {
        ctrl.dispatch(UserAction::StartGuidedTeachingGame {
            board_size: 9,
            kyu_rank: 15.0,
        });
    }

    // --- AI Go Coach --------------------------------------------------------
    if triggered(ui, &cfg, ShortcutAction::OpenCoachPanel) {
        state.set_info_tab_index(2);
        state.modals.request(ModalId::CoachPanel);
    }
    if triggered(ui, &cfg, ShortcutAction::ExplainSmart) {
        let in_dojo = ctrl.dojo.board_mode && ctrl.dojo.active_problem.is_some();
        ctrl.dispatch(UserAction::ExplainContextSmart);
        if !in_dojo {
            state.set_info_tab_index(2);
            state.modals.request(ModalId::CoachPanel);
        }
    }
    if triggered(ui, &cfg, ShortcutAction::ExplainTopPicks) {
        ctrl.dispatch(UserAction::ExplainTopPicks);
        state.set_info_tab_index(2);
        state.modals.request(ModalId::CoachPanel);
    }
    if triggered(ui, &cfg, ShortcutAction::BatchCoach) {
        ctrl.dispatch(UserAction::RequestBatchCoach);
    }
    if triggered(ui, &cfg, ShortcutAction::OpenCoachSettings) {
        state.modals.request(ModalId::CoachSettings);
    }

    // --- Navigation & branches ----------------------------------------------
    let default_undo_delete = !ctrl.edit.active
        && !cfg.contains_key("undo_1")
        && ((ui.shortcut_pressed(Shortcut::new(Key::Delete))
            && !is_shortcut_bound_in_scope(&cfg, Shortcut::new(Key::Delete), false))
            || (ui.shortcut_pressed(Shortcut::new(Key::Backspace))
                && !is_shortcut_bound_in_scope(&cfg, Shortcut::new(Key::Backspace), false)));
    if ui.key_pressed(Key::Left) {
        if command {
            ctrl.dispatch(UserAction::JumpToNode(kata_core::NodeId(0)));
        } else {
            ctrl.dispatch(UserAction::Undo(1 + usize::from(shift) * 9));
        }
        return;
    } else if triggered(ui, &cfg, ShortcutAction::Undo1) || default_undo_delete {
        ctrl.dispatch(UserAction::Undo(1));
        return;
    } else if triggered(ui, &cfg, ShortcutAction::Undo10) {
        ctrl.dispatch(UserAction::Undo(10));
        return;
    }
    if ui.key_pressed(Key::Right) {
        if command {
            jump_to_end(ctrl);
        } else {
            ctrl.dispatch(UserAction::Redo(1 + usize::from(shift) * 9));
        }
        return;
    } else if triggered(ui, &cfg, ShortcutAction::Redo1) {
        ctrl.dispatch(UserAction::Redo(1));
        return;
    } else if triggered(ui, &cfg, ShortcutAction::Redo10) {
        ctrl.dispatch(UserAction::Redo(10));
        return;
    }
    if ui.key_pressed(Key::Home) {
        ctrl.dispatch(UserAction::JumpToNode(kata_core::NodeId(0)));
    }
    if ui.key_pressed(Key::End) {
        jump_to_end(ctrl);
    }
    if ui.key_pressed(Key::Up) {
        ctrl.dispatch(UserAction::SwitchBranch(-1));
    }
    if ui.key_pressed(Key::Down) {
        ctrl.dispatch(UserAction::SwitchBranch(1));
    }
    if triggered(ui, &cfg, ShortcutAction::UndoToBranch) {
        ctrl.dispatch(UserAction::UndoToBranch);
    }
    if triggered(ui, &cfg, ShortcutAction::UndoToMainBranch) {
        ctrl.dispatch(UserAction::UndoToMainBranch);
    }
    if triggered(ui, &cfg, ShortcutAction::NextMistake) {
        ctrl.dispatch(UserAction::NextMistake);
    }
    if triggered(ui, &cfg, ShortcutAction::PrevMistake) {
        ctrl.dispatch(UserAction::PrevMistake);
    }
    if triggered(ui, &cfg, ShortcutAction::PrevBlunder) {
        ctrl.dispatch(UserAction::PrevBlunder);
    }
    if triggered(ui, &cfg, ShortcutAction::NextBlunder) {
        ctrl.dispatch(UserAction::NextBlunder);
    }
    if triggered(ui, &cfg, ShortcutAction::UndoDeleteBranch) {
        ctrl.dispatch(UserAction::UndoDeleteBranch);
    }
    if triggered(ui, &cfg, ShortcutAction::ToggleAutoReplay) {
        ctrl.dispatch(UserAction::ToggleAutoReplay);
    }
    if triggered(ui, &cfg, ShortcutAction::ToggleBookmark) {
        ctrl.dispatch(UserAction::ToggleBookmark);
    }
    if triggered(ui, &cfg, ShortcutAction::NextBookmark) {
        ctrl.dispatch(UserAction::JumpBookmark(1));
    }
    if triggered(ui, &cfg, ShortcutAction::NextNote) {
        ctrl.dispatch(UserAction::JumpNote(1));
    }
    if triggered(ui, &cfg, ShortcutAction::PrevNote) {
        ctrl.dispatch(UserAction::JumpNote(-1));
    }
    if ui.key_pressed(Key::PageUp) {
        ctrl.dispatch(UserAction::MakeMainline(ctrl.game.current));
    }
    if triggered(ui, &cfg, ShortcutAction::ToggleCollapseBranch) {
        ctrl.dispatch(UserAction::ToggleCollapseBranch(ctrl.game.current));
    }
    if triggered(ui, &cfg, ShortcutAction::DeleteBranch) && ctrl.game.current != ctrl.game.tree.root
    {
        let node = ctrl.game.current;
        let subtree_count = crate::views::modals::tree_zoom::subtree_node_count(ctrl, node);
        state.modals.pending_confirm =
            Some(crate::views::modals::tree_zoom::ConfirmAction::DeleteBranch {
                node,
                subtree_count,
            });
        state.modals.request(ModalId::Confirm);
    }

    // --- Analysis & game ----------------------------------------------------
    if triggered(ui, &cfg, ShortcutAction::ToggleMode) {
        ctrl.dispatch(UserAction::ToggleMode);
    }
    if triggered(ui, &cfg, ShortcutAction::TogglePonder) {
        ctrl.dispatch(UserAction::TogglePonder);
    }
    if triggered(ui, &cfg, ShortcutAction::AiMove) {
        ctrl.dispatch(UserAction::RequestAiMove);
    }
    if triggered(ui, &cfg, ShortcutAction::PassOrPauseContrib) {
        if ctrl.contribute_status().is_some() {
            ctrl.dispatch(UserAction::ToggleContributePause);
        } else {
            ctrl.dispatch(UserAction::Pass);
        }
    }
    if triggered(ui, &cfg, ShortcutAction::PauseTimers) {
        ctrl.dispatch(UserAction::ToggleTimerPause);
    }
    if triggered(ui, &cfg, ShortcutAction::AnalyzeExtra) {
        ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Extra));
    }
    if triggered(ui, &cfg, ShortcutAction::AnalyzeEqualize) {
        ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Equalize));
    }
    if triggered(ui, &cfg, ShortcutAction::AnalyzeSweep) {
        ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Sweep));
    }
    if triggered(ui, &cfg, ShortcutAction::AnalyzeAlternative) {
        ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Alternative));
    }
    if triggered(ui, &cfg, ShortcutAction::SelectRoi) {
        ctrl.selecting_roi = !ctrl.selecting_roi;
        ctrl.bump_board();
    }
    if triggered(ui, &cfg, ShortcutAction::ResetAnalysis) {
        ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::ResetCurrent));
    }
    if triggered(ui, &cfg, ShortcutAction::ToggleInsertMode) {
        ctrl.dispatch(UserAction::ToggleInsertMode);
    }
    if triggered(ui, &cfg, ShortcutAction::SelfplayToEnd) {
        ctrl.dispatch(UserAction::SelfplayToEnd);
    }
    if triggered(ui, &cfg, ShortcutAction::RotateBoard) {
        ctrl.dispatch(UserAction::RotateBoard);
    }
    if triggered(ui, &cfg, ShortcutAction::FlipBoard180) {
        ctrl.dispatch(UserAction::FlipBoard180);
    }
    if triggered(ui, &cfg, ShortcutAction::ToggleEditMode) {
        ctrl.dispatch(UserAction::ToggleEditMode);
    }
    if triggered(ui, &cfg, ShortcutAction::ToggleGuessMode) {
        if ctrl.guess.active {
            ctrl.dispatch(UserAction::StopGuessMode);
        } else {
            ctrl.dispatch(UserAction::StartGuessMode(ctrl.guess.side));
        }
    }
    if triggered(ui, &cfg, ShortcutAction::JumpToMoveNumber) {
        state.move_jump_editing = true;
        let cur_depth = ctrl.game.tree.node(ctrl.game.current).depth;
        state.move_jump_draft = cur_depth.to_string();
    }
    if triggered(ui, &cfg, ShortcutAction::ToggleDraftMode) {
        ctrl.dispatch(UserAction::ToggleDraftMode);
    }
    if triggered(ui, &cfg, ShortcutAction::ProgressiveHint) {
        ctrl.dispatch(UserAction::RequestProgressiveHint);
    }
    if triggered(ui, &cfg, ShortcutAction::ToggleRoiZoom) {
        ctrl.dispatch(UserAction::ToggleRoiZoom);
    }
    if triggered(ui, &cfg, ShortcutAction::TogglePvLock) {
        ctrl.dispatch(UserAction::TogglePvLock);
    }
    if ctrl.pv_locked && ctrl.animating_pv.is_some() {
        if ui.shortcut_pressed(Shortcut::new(',')) {
            ctrl.pv_step(false);
            return;
        }
        if ui.shortcut_pressed(Shortcut::new('.')) {
            ctrl.pv_step(true);
            return;
        }
    }
    if ui.key_pressed(Key::Escape) {
        if state.move_jump_editing {
            state.move_jump_editing = false;
            let _ = ui.take_key(Key::Escape);
            return;
        }
        if ctrl.replay.playing {
            ctrl.stop_auto_replay();
            return;
        }
        if ctrl.pv_locked && ctrl.animating_pv.is_some() {
            ctrl.stop_pv_animation();
            return;
        }
        ctrl.stop_pv_animation();
        if ctrl.game.region_of_interest.is_some() {
            ctrl.dispatch(UserAction::SelectRoi(None));
        }
        ctrl.selecting_roi = false;
        ctrl.dispatch(UserAction::StopAnalysis);
    }

    // --- Board overlays -----------------------------------------------------
    if triggered(ui, &cfg, ShortcutAction::OverlayChildren) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Children));
    }
    if triggered(ui, &cfg, ShortcutAction::OverlayEval) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Eval));
    }
    if triggered(ui, &cfg, ShortcutAction::OverlayHints) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Hints));
    }
    if triggered(ui, &cfg, ShortcutAction::OverlayPolicy) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Policy));
    }
    if triggered(ui, &cfg, ShortcutAction::OverlayOwnership) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Ownership));
    }
    if triggered(ui, &cfg, ShortcutAction::OverlayMoveNumbers) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::MoveNumbers));
    }
    if triggered(ui, &cfg, ShortcutAction::OverlayCoordinates) {
        ctrl.dispatch(UserAction::ToggleOverlay(OverlayKind::Coordinates));
    }

    // --- File & popups ------------------------------------------------------
    if triggered(ui, &cfg, ShortcutAction::NewGame) {
        state.modals.request(ModalId::NewGame);
    }
    if triggered(ui, &cfg, ShortcutAction::OpenSgf) || ui.shortcut_pressed(Shortcut::command('l')) {
        state.file.open_request = true;
    }
    if triggered(ui, &cfg, ShortcutAction::SaveSgf) {
        match ctrl.game.sgf_filename.clone() {
            Some(path) => ctrl.dispatch(UserAction::SaveSgf(path)),
            None => state.file.save_request = true,
        }
    }
    if triggered(ui, &cfg, ShortcutAction::SaveSgfAs) {
        state.file.save_request = true;
    }
    if triggered(ui, &cfg, ShortcutAction::CopySgf) {
        ui.copy_text(ctrl.sgf_string());
    }
    if triggered(ui, &cfg, ShortcutAction::PasteSgf)
        && let Some(text) = ui.clipboard_text()
        && text.contains("(;")
    {
        ctrl.dispatch(UserAction::LoadSgfContent(text));
    }
    if triggered(ui, &cfg, ShortcutAction::OpenReanalyze) {
        state.modals.request(ModalId::Reanalyze);
    }
    if triggered(ui, &cfg, ShortcutAction::OpenReport) {
        state.modals.request(ModalId::Report);
    }
    if triggered(ui, &cfg, ShortcutAction::OpenTimer) {
        state.modals.request(ModalId::Timer);
    }
    if triggered(ui, &cfg, ShortcutAction::OpenTeacher) {
        state.modals.request(ModalId::Teacher);
    }
    if triggered(ui, &cfg, ShortcutAction::OpenAiSettings) {
        state.modals.request(ModalId::Ai);
    }
    if triggered(ui, &cfg, ShortcutAction::OpenEngineSettings) {
        state.modals.request(ModalId::Engine);
    }
    if triggered(ui, &cfg, ShortcutAction::OpenContribute) {
        state.modals.request(ModalId::Contribute);
    }
    if triggered(ui, &cfg, ShortcutAction::OpenTsumego) {
        state.modals.request(ModalId::Tsumego);
    }
    if triggered(ui, &cfg, ShortcutAction::OpenShortcuts) {
        state.modals.request(ModalId::Shortcuts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_shortcuts_parse_and_have_zero_conflicts() {
        let mut seen_ids = std::collections::HashSet::new();
        for spec in SHORTCUT_SPECS {
            assert!(seen_ids.insert(spec.id), "duplicate id: {}", spec.id);
            assert!(
                Shortcut::parse(spec.default_binding).is_some(),
                "invalid default binding `{}` for `{}`",
                spec.default_binding,
                spec.id
            );
        }
        let conflicts = find_conflicts(&BTreeMap::new());
        assert!(conflicts.is_empty(), "default conflicts: {conflicts:?}");
        let hc = find_hardcoded_conflicts(&BTreeMap::new());
        assert!(hc.is_empty(), "default hardcoded conflicts: {hc:?}");
    }

    #[test]
    fn override_unbind_and_conflict_detection() {
        let mut overrides = BTreeMap::new();
        overrides.insert("open_dojo".into(), "f11".into());
        overrides.insert("open_joseki".into(), String::new());
        assert!(find_conflicts(&overrides).is_empty());

        let cfg = Config {
            shortcuts: overrides.clone(),
            ..Config::default()
        };
        assert_eq!(resolve_shortcut(&cfg, ShortcutAction::OpenDojo), Shortcut::parse("f11"));
        assert_eq!(resolve_shortcut(&cfg, ShortcutAction::OpenJoseki), None);

        // Force conflict between OpenDojo and OpenClassroom.
        overrides.insert("open_classroom".into(), "f11".into());
        let conflicts = find_conflicts(&overrides);
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].0, ShortcutAction::OpenDojo);
        assert_eq!(conflicts[0].1, ShortcutAction::OpenClassroom);

        // Hardcoded reserved key conflicts (navigation, zen fallback, edit-mode keys).
        overrides.insert("open_dojo".into(), "left".into());
        overrides.insert("open_joseki".into(), "escape".into());
        overrides.insert("open_classroom".into(), "`".into());
        overrides.insert("open_coach_panel".into(), "1".into());
        overrides.insert("open_report".into(), "mod-y".into());
        let hc = find_hardcoded_conflicts(&overrides);
        assert!(hc.iter().any(|(a, _, _)| *a == ShortcutAction::OpenDojo));
        assert!(hc.iter().any(|(a, _, _)| *a == ShortcutAction::OpenJoseki));
        assert!(hc.iter().any(|(a, _, _)| *a == ShortcutAction::OpenClassroom));
        assert!(hc.iter().any(|(a, _, _)| *a == ShortcutAction::OpenCoachPanel));
        assert!(hc.iter().any(|(a, _, _)| *a == ShortcutAction::OpenReport));
    }

    #[test]
    fn delete_and_backspace_parse_and_scope_conflicts_allow_edit_undo_sharing() {
        assert_eq!(Shortcut::parse("delete"), Some(Shortcut::new(Key::Delete)));
        assert_eq!(
            Shortcut::parse("backspace"),
            Some(Shortcut::new(Key::Backspace))
        );

        let mut shared = BTreeMap::new();
        shared.insert("undo_1".into(), "delete".into());
        shared.insert("edit_undo".into(), "delete".into());
        assert!(
            find_conflicts(&shared).is_empty(),
            "normal Undo1 and edit-mode EditUndo should share delete without conflict"
        );

        shared.insert("undo_1".into(), "backspace".into());
        shared.insert("edit_undo".into(), "backspace".into());
        assert!(
            find_conflicts(&shared).is_empty(),
            "normal Undo1 and edit-mode EditUndo should share backspace without conflict"
        );

        let mut same_scope = BTreeMap::new();
        same_scope.insert("undo_1".into(), "delete".into());
        same_scope.insert("redo_1".into(), "delete".into());
        let conflicts = find_conflicts(&same_scope);
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].0, ShortcutAction::Undo1);
        assert_eq!(conflicts[0].1, ShortcutAction::Redo1);

        assert!(is_shortcut_bound_in_scope(
            &same_scope,
            Shortcut::new(Key::Delete),
            false
        ));
        assert!(!is_shortcut_bound_in_scope(
            &same_scope,
            Shortcut::new(Key::Delete),
            true
        ));
    }

    #[test]
    fn delete_backspace_undo_respects_mode_overrides_and_unbind() {
        use cpui::{Context, Offscreen, Theme};

        struct PressApp {
            ctrl: AppController,
            state: AppUiState,
        }
        impl cpui::App for PressApp {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                handle(ui, &mut self.ctrl, &mut self.state, false);
            }
        }
        let press = |app: &mut PressApp, sc: Shortcut| {
            let mut target = Offscreen::new(800.0, 600.0, 1.0).expect("offscreen");
            let mut ctx = Context::new(Theme::light());
            ctx.input.push_shortcut(sc);
            ctx.frame(&mut target, app);
        };

        let mut app = PressApp {
            ctrl: AppController::new(Config::default()),
            state: AppUiState::default(),
        };
        app.ctrl
            .dispatch(UserAction::PlayIntersection(kata_core::Coord::new(3, 3)));
        assert_eq!(app.ctrl.game.tree.node(app.ctrl.game.current).depth, 1);

        // 1. Normal mode: default Delete -> Undo(1).
        press(&mut app, Shortcut::new(Key::Delete));
        assert_eq!(app.ctrl.game.tree.node(app.ctrl.game.current).depth, 0);

        // 2. Normal mode: default Backspace -> Undo(1).
        app.ctrl
            .dispatch(UserAction::PlayIntersection(kata_core::Coord::new(3, 3)));
        assert_eq!(app.ctrl.game.tree.node(app.ctrl.game.current).depth, 1);
        press(&mut app, Shortcut::new(Key::Backspace));
        assert_eq!(app.ctrl.game.tree.node(app.ctrl.game.current).depth, 0);

        // 3. Normal mode: explicit DeleteBranch = "delete" overrides Undo fallback.
        app.ctrl
            .dispatch(UserAction::PlayIntersection(kata_core::Coord::new(3, 3)));
        app.ctrl
            .config
            .shortcuts
            .insert("delete_branch".into(), "delete".into());
        press(&mut app, Shortcut::new(Key::Delete));
        assert_eq!(app.ctrl.game.tree.node(app.ctrl.game.current).depth, 1);
        assert!(app.state.modals.pending_confirm.is_some());
        app.state.modals.pending_confirm = None;
        app.ctrl.config.shortcuts.remove("delete_branch");

        // 4. Normal mode: explicit undo_1 = "" disables Delete/Backspace fallback.
        app.ctrl
            .config
            .shortcuts
            .insert("undo_1".into(), String::new());
        press(&mut app, Shortcut::new(Key::Delete));
        assert_eq!(app.ctrl.game.tree.node(app.ctrl.game.current).depth, 1);
        app.ctrl.config.shortcuts.remove("undo_1");

        // 5. Edit mode: default Delete -> EditUndo.
        app.ctrl.dispatch(UserAction::SetEditMode(true));
        let depth_before = app.ctrl.game.tree.node(app.ctrl.game.current).depth;
        app.ctrl.dispatch(UserAction::EditApplyAt {
            coord: kata_core::Coord::new(5, 5),
            right_click: false,
        });
        assert!(!app.ctrl.edit.undo_stack.is_empty());
        let undo_len_before = app.ctrl.edit.undo_stack.len();
        press(&mut app, Shortcut::new(Key::Delete));
        assert_eq!(app.ctrl.edit.undo_stack.len(), undo_len_before - 1);
        assert_eq!(
            app.ctrl.game.tree.node(app.ctrl.game.current).depth,
            depth_before
        );

        // 6. Edit mode with rebound edit_undo: bare Delete/Backspace must NOT
        // bleed through into normal Undo(1).
        app.ctrl
            .config
            .shortcuts
            .insert("edit_undo".into(), "mod-u".into());
        app.ctrl.dispatch(UserAction::EditApplyAt {
            coord: kata_core::Coord::new(6, 6),
            right_click: false,
        });
        let edit_undo_after = app.ctrl.edit.undo_stack.len();
        let depth_edit = app.ctrl.game.tree.node(app.ctrl.game.current).depth;
        press(&mut app, Shortcut::new(Key::Delete));
        press(&mut app, Shortcut::new(Key::Backspace));
        assert_eq!(app.ctrl.edit.undo_stack.len(), edit_undo_after);
        assert_eq!(
            app.ctrl.game.tree.node(app.ctrl.game.current).depth,
            depth_edit
        );
    }
}
