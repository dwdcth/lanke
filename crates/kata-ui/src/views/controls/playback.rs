//! The compact playback bar directly below the board:
//! thin interactive move scrubber + `[虚着] [<<失误] [|<] [<<] [<] [AI 落子] [▶/⏸] [>] [>>] [>|] [失误>>] [旋转] [认输]`
//! plus clickable `{cur}/{total}` move-number jump editor and engine activity indicator.

use cpui::{ButtonVariant, IconName, Key, Rect, Sizing, Ui};

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::{AppController, GuessFeedbackKind, GuessSide};
use crate::cpui_compat::badge_pill;
use crate::i18n::{tr_key, tr_ui};

const SCRUBBER_PAD_X: f32 = 10.0;
const SCRUBBER_H: f32 = 14.0;

pub fn playback_bar(
    ui: &mut Ui<'_>,
    ctrl: &mut AppController,
    state: &mut AppUiState,
    left_pane_w: f32,
) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let shortcuts = ctrl.config.shortcuts.clone();
    let sc = |a| crate::shortcuts::shortcut_label_map(&shortcuts, a);
    use crate::shortcuts::ShortcutAction as SA;
    let cur_move = ctrl.game.tree.node(ctrl.game.current).depth;
    let total_moves = ctrl.game.tree.line_end_depth(ctrl.game.current);

    let in_isolated_bar = ctrl.edit.active
        || ctrl.assessment.board_exam_active
        || ctrl.dojo.board_mode
        || ctrl.joseki.drill.is_some()
        || ctrl.guess.active;
    let show_scrubber = !in_isolated_bar && total_moves > 0;

    let control_h = t.control_height_sm;
    let pad_y = 3.0;
    let row_gap = 4.0;
    let single_row_h = control_h + pad_y * 2.0;
    let two_row_h = control_h * 2.0 + row_gap + pad_y * 2.0;
    let is_cjk = matches!(
        lang,
        kata_core::Lang::ZhCn
            | kata_core::Lang::ZhTw
            | kata_core::Lang::Jp
            | kata_core::Lang::Ko
    );
    let wrap_threshold = if is_cjk { 840.0 } else { 940.0 };
    let reserved_btn_h = if left_pane_w < wrap_threshold {
        two_row_h
    } else {
        single_row_h
    };

    let (_, bar_resp) = ui
        .container(cpui::Style::column().w_fill().bg(t.surface))
        .children_with_response(|ui| {
            // Always reserve SCRUBBER_H so the board never jumps vertically
            // when moves are played or when switching into/out of Guess, Edit,
            // Dojo, Joseki Drill, or Assessment Exam modes.
            if show_scrubber {
                let ratio = (cur_move as f32 / total_moves as f32).clamp(0.0, 1.0);
                let accent = t.accent;
                let track = t.border;
                let thumb_bg = t.surface;
                let canvas = ui
                    .canvas(Sizing::FILL, SCRUBBER_H)
                    .track_pointer()
                    .paint(move |p| {
                        let w = p.size().0;
                        let h = p.size().1;
                        let usable = (w - SCRUBBER_PAD_X * 2.0).max(1.0);
                        let cy = h * 0.5;
                        let track_h = 3.0;
                        p.rounded(
                            Rect::new(SCRUBBER_PAD_X, cy - track_h * 0.5, usable, track_h),
                            1.5,
                            track,
                        );
                        let fill_w = usable * ratio;
                        if fill_w > 0.5 {
                            p.rounded(
                                Rect::new(SCRUBBER_PAD_X, cy - track_h * 0.5, fill_w, track_h),
                                1.5,
                                accent,
                            );
                        }
                        let tx = SCRUBBER_PAD_X + fill_w;
                        p.rounded(Rect::new(tx - 4.5, cy - 4.5, 9.0, 9.0), 4.5, accent);
                        p.rounded(Rect::new(tx - 2.0, cy - 2.0, 4.0, 4.0), 2.0, thumb_bg);
                    });
                let rect = canvas.rect();
                let pointer_down = canvas.hovered() && ui.input().down;
                if (canvas.clicked() || pointer_down)
                    && let Some((px, _py)) = ui.pointer()
                {
                    let usable = (rect.w - SCRUBBER_PAD_X * 2.0).max(1.0);
                    let target_ratio = ((px - rect.x - SCRUBBER_PAD_X) / usable).clamp(0.0, 1.0);
                    let target = (target_ratio * total_moves as f32).round() as usize;
                    if target != cur_move {
                        ctrl.dispatch(UserAction::JumpToMoveNumber(target));
                    }
                }
                if canvas.hovered() {
                    ui.set_cursor(cpui::CursorIcon::Pointer);
                }
            } else if !in_isolated_bar {
                // Empty new game: render a muted non-interactive track so the
                // thumb appears on move 1 with 0px layout shift.
                let track = t.border.alpha(0.45);
                ui.canvas(Sizing::FILL, SCRUBBER_H).paint(move |p| {
                    let w = p.size().0;
                    let h = p.size().1;
                    let usable = (w - SCRUBBER_PAD_X * 2.0).max(1.0);
                    let cy = h * 0.5;
                    let track_h = 3.0;
                    p.rounded(
                        Rect::new(SCRUBBER_PAD_X, cy - track_h * 0.5, usable, track_h),
                        1.5,
                        track,
                    );
                });
            } else {
                // Isolated modes (Guess / Edit / Dojo / Drill / Exam): keep the
                // same 14px height with only a subtle top hairline (no spoilers).
                let hairline = t.border.alpha(0.35);
                ui.canvas(Sizing::FILL, SCRUBBER_H).paint(move |p| {
                    let w = p.size().0;
                    p.rect(Rect::new(0.0, 0.0, w, 1.0), hairline);
                });
            }

            ui.container(
                cpui::Style::row()
                    .flex_wrap()
                    .w_fill()
                    .min_h(reserved_btn_h)
                    .px(8)
                    .py(pad_y)
                    .gap(row_gap)
                    .items_center()
                    .bg(t.surface),
            )
            .children(|ui| {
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
                    if ui.button("<").small().ghost().tooltip("←").clicked() {
                        ctrl.dispatch(UserAction::Undo(1));
                    }
                    if ui.button(">").small().ghost().tooltip("→").clicked() {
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
                if ctrl.guess.active {
                    badge_pill(ui, &tr_ui(lang, "guess:badge"), t.accent, t.foreground);
                    if ctrl.guess.rewound_from_end
                        && cur_move == 0
                        && ctrl.guess.entry_depth > 0
                    {
                        ui.text(
                            tr_ui(lang, "guess:rewound_notice")
                                .replace("{n}", &ctrl.guess.entry_depth.to_string()),
                        )
                        .text_size(11.0)
                        .muted();
                    }
                    let mut side_idx = match ctrl.guess.side {
                        GuessSide::Both => 0usize,
                        GuessSide::Black => 1usize,
                        GuessSide::White => 2usize,
                    };
                    if ui.segmented(&mut side_idx).small().children(|g| {
                        g.item(0, tr_ui(lang, "guess:side_both"));
                        g.item(1, tr_key(lang, "short color B"));
                        g.item(2, tr_key(lang, "short color W"));
                    }) {
                        let next = match side_idx {
                            1 => GuessSide::Black,
                            2 => GuessSide::White,
                            _ => GuessSide::Both,
                        };
                        ctrl.dispatch(UserAction::SetGuessSide(next));
                    }
                    let acc = if ctrl.guess.attempts > 0 {
                        ctrl.guess.hits as f64 * 100.0 / ctrl.guess.attempts as f64
                    } else {
                        0.0
                    };
                    ui.text(format!(
                        "{}/{} · {:.0}%",
                        ctrl.guess.hits, ctrl.guess.attempts, acc
                    ))
                    .text_sm()
                    .mono()
                    .tabular_nums(true);
                    if ctrl.guess.streak >= 2 {
                        badge_pill(
                            ui,
                            &format!("×{}", ctrl.guess.streak),
                            t.success,
                            t.foreground,
                        );
                    }
                    if let Some((_, kind)) = ctrl.guess.last_guess {
                        let (lbl_key, col) = match kind {
                            GuessFeedbackKind::Exact => ("guess:fb_exact", t.success),
                            GuessFeedbackKind::VeryWarm => ("guess:fb_very_warm", t.danger),
                            GuessFeedbackKind::Warm => ("guess:fb_warm", t.warning),
                            GuessFeedbackKind::Cool => ("guess:fb_cool", t.accent),
                            GuessFeedbackKind::Cold => ("guess:fb_cold", t.muted),
                        };
                        badge_pill(ui, &tr_ui(lang, lbl_key), col, t.foreground);
                    }
                    if ui
                        .button(tr_ui(lang, "guess:hint_btn"))
                        .small()
                        .ghost()
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::GuessHintRegion);
                    }
                    if ui
                        .button(tr_ui(lang, "guess:reveal_btn"))
                        .small()
                        .ghost()
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::GuessRevealNext);
                    }
                    if ui
                        .button(tr_ui(lang, "guess:exit_btn"))
                        .small()
                        .ghost()
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::StopGuessMode);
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

                let undo1 = sc(SA::Undo1);
                let redo1 = sc(SA::Redo1);
                let undo10 = sc(SA::Undo10);
                let redo10 = sc(SA::Redo10);
                let pass_r = ui
                    .button(tr_key(lang, "pass-button-text"))
                    .small()
                    .ghost()
                    .response();
                crate::views::onboarding::tip(
                    ui,
                    &pass_r,
                    ctrl,
                    "pb_pass",
                    &sc(SA::PassOrPauseContrib),
                );
                if pass_r.clicked() {
                    ctrl.dispatch(UserAction::Pass);
                }
                ui.vertical_separator();
                let pm_r = ui
                    .button(tr_ui(lang, "prev_mistake"))
                    .small()
                    .ghost()
                    .response();
                crate::views::onboarding::tip(
                    ui,
                    &pm_r,
                    ctrl,
                    "pb_prev_mistake",
                    &sc(SA::PrevMistake),
                );
                if pm_r.clicked() {
                    ctrl.dispatch(UserAction::PrevMistake);
                }
                let first_r = ui.button("|<").small().ghost().response();
                crate::views::onboarding::tip(ui, &first_r, ctrl, "pb_first", "Home");
                if first_r.clicked() {
                    ctrl.dispatch(UserAction::JumpToNode(kata_core::NodeId(0)));
                }
                let back10_r = ui.button("<<").small().ghost().response();
                let b10_sc = if undo10.is_empty() {
                    "Shift+←".into()
                } else {
                    format!("Shift+← / {undo10}")
                };
                crate::views::onboarding::tip(ui, &back10_r, ctrl, "pb_back10", &b10_sc);
                if back10_r.clicked() {
                    ctrl.dispatch(UserAction::Undo(10));
                }
                let back1_r = ui.button("<").small().ghost().response();
                let b1_sc = if undo1.is_empty() {
                    "←".into()
                } else {
                    format!("← / {undo1}")
                };
                crate::views::onboarding::tip(ui, &back1_r, ctrl, "pb_back1", &b1_sc);
                if back1_r.clicked() {
                    ctrl.dispatch(UserAction::Undo(1));
                }
                let ai_r = ui
                    .button(tr_key(lang, "analysis:aimove"))
                    .small()
                    .ghost()
                    .response();
                crate::views::onboarding::tip(ui, &ai_r, ctrl, "pb_aimove", &sc(SA::AiMove));
                if ai_r.clicked() {
                    ctrl.dispatch(UserAction::RequestAiMove);
                }
                // Stage 2: compact auto-replay toggle & speed/options dropdown.
                let mut play_btn = ui
                    .button("")
                    .icon(if ctrl.replay.playing {
                        IconName::Pause
                    } else {
                        IconName::Play
                    })
                    .small()
                    .tooltip(if sc(SA::ToggleAutoReplay).is_empty() {
                        tr_ui(lang, "replay:toggle_tip")
                    } else {
                        format!(
                            "{} ({})",
                            tr_ui(lang, "replay:toggle_tip"),
                            sc(SA::ToggleAutoReplay)
                        )
                    });
                play_btn = if ctrl.replay.playing {
                    play_btn.primary()
                } else {
                    play_btn.ghost()
                };
                if play_btn.clicked() {
                    ctrl.dispatch(UserAction::ToggleAutoReplay);
                }
                let speed_r = ui
                    .button(format!("{:.1}s", ctrl.replay.interval_secs))
                    .small()
                    .ghost()
                    .tooltip(tr_ui(lang, "replay:speed_tip"))
                    .response();
                state.popup_menu_open |= ui.dropdown_menu(&speed_r)
                    .side(cpui::Side::Top)
                    .children(|ui| {
                    for secs in [0.5_f64, 1.0, 2.0, 3.0] {
                        let active = (ctrl.replay.interval_secs - secs).abs() < 0.05;
                        if ui
                            .menu_item(format!("{secs:.1}s"))
                            .checked(active)
                            .clicked()
                        {
                            ctrl.dispatch(UserAction::SetAutoReplayInterval(secs));
                        }
                    }
                    ui.menu_separator();
                    if ui
                        .menu_item(tr_ui(lang, "replay:pause_comment"))
                        .checked(ctrl.replay.pause_on_comment)
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::ToggleAutoReplayPauseOnComment);
                    }
                    if ui
                        .menu_item(tr_ui(lang, "replay:pause_branch"))
                        .checked(ctrl.replay.pause_on_branch)
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::ToggleAutoReplayPauseOnBranch);
                    }
                }).is_some();
                let fwd1_r = ui.button(">").small().ghost().response();
                let f1_sc = if redo1.is_empty() {
                    "→".into()
                } else {
                    format!("→ / {redo1}")
                };
                crate::views::onboarding::tip(ui, &fwd1_r, ctrl, "pb_fwd1", &f1_sc);
                if fwd1_r.clicked() {
                    ctrl.dispatch(UserAction::Redo(1));
                }
                let fwd10_r = ui.button(">>").small().ghost().response();
                let f10_sc = if redo10.is_empty() {
                    "Shift+→".into()
                } else {
                    format!("Shift+→ / {redo10}")
                };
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
                let nm_r = ui
                    .button(tr_ui(lang, "next_mistake"))
                    .small()
                    .ghost()
                    .response();
                crate::views::onboarding::tip(
                    ui,
                    &nm_r,
                    ctrl,
                    "pb_next_mistake",
                    &sc(SA::NextMistake),
                );
                if nm_r.clicked() {
                    ctrl.dispatch(UserAction::NextMistake);
                }
                ui.vertical_separator();
                let rot_r = ui
                    .button("")
                    .icon(IconName::RotateCcw)
                    .small()
                    .ghost()
                    .response();
                crate::views::onboarding::tip(ui, &rot_r, ctrl, "pb_rotate", &sc(SA::RotateBoard));
                if rot_r.clicked() {
                    ctrl.dispatch(UserAction::RotateBoard);
                }
                state.popup_menu_open |= ui
                    .context_menu(&rot_r)
                    .children(|ui| {
                        let mut item = ui
                            .menu_item(tr_ui(lang, "sc:rotate_board"))
                            .icon(IconName::RotateCcw);
                        if let Some(s) = crate::shortcuts::resolve_shortcut(&ctrl.config, SA::RotateBoard) {
                            item = item.shortcut(s);
                        }
                        if item.clicked() {
                            ctrl.dispatch(UserAction::RotateBoard);
                        }
                        let mut item180 = ui
                            .menu_item(tr_ui(lang, "sc:flip_board_180"))
                            .icon(IconName::ArrowLeftRight);
                        if let Some(s) = crate::shortcuts::resolve_shortcut(&ctrl.config, SA::FlipBoard180) {
                            item180 = item180.shortcut(s);
                        }
                        if item180.clicked() {
                            ctrl.dispatch(UserAction::FlipBoard180);
                        }
                    })
                    .is_some();
                let (mn_label, mn_active) = if !ctrl.show_move_numbers {
                    (tr_ui(lang, "pb:mn_off"), false)
                } else {
                    match ctrl.move_number_mode {
                        crate::actions::MoveNumberMode::Last(1) => (tr_ui(lang, "mn:last1"), true),
                        crate::actions::MoveNumberMode::Last(5) => (tr_ui(lang, "mn:last5"), true),
                        crate::actions::MoveNumberMode::Last(10) => {
                            (tr_ui(lang, "pb:mn_last10"), true)
                        }
                        crate::actions::MoveNumberMode::FromBranch => {
                            (tr_ui(lang, "mn:branch"), true)
                        }
                        _ => (tr_ui(lang, "pb:mn_all"), true),
                    }
                };
                let mn_sc = sc(SA::OverlayMoveNumbers);
                ui.row().gap(0).items_center().children(|ui| {
                    let mut mn_btn = ui.button(mn_label).small();
                    if mn_active {
                        mn_btn = mn_btn.variant(ButtonVariant::Secondary);
                    } else {
                        mn_btn = mn_btn.ghost();
                    }
                    let mn_r = mn_btn.response();
                    crate::views::onboarding::tip(ui, &mn_r, ctrl, "pb_move_numbers", &mn_sc);
                    if mn_r.clicked() {
                        ctrl.dispatch(UserAction::CycleMoveNumbers);
                    }
                    state.popup_menu_open |= ui.context_menu(&mn_r).children(|ui| {
                        ui.menu_label(tr_ui(lang, "display:grp_move_nums"));
                        super::move_number_menu_items(ui, ctrl, lang);
                    }).is_some();

                    let mut mn_arrow_btn = ui.button("").icon(IconName::ChevronUp).small();
                    if mn_active {
                        mn_arrow_btn = mn_arrow_btn.variant(ButtonVariant::Secondary);
                    } else {
                        mn_arrow_btn = mn_arrow_btn.ghost();
                    }
                    let mn_arrow_r = mn_arrow_btn.response();
                    state.move_numbers_menu_rect = mn_arrow_r.rect();
                    crate::views::onboarding::tip(ui, &mn_arrow_r, ctrl, "pb_move_numbers", &mn_sc);
                    state.popup_menu_open |= ui.dropdown_menu(&mn_arrow_r)
                        .side(cpui::Side::Top)
                        .align(cpui::Align::End)
                        .children(|ui| {
                            ui.menu_label(tr_ui(lang, "display:grp_move_nums"));
                            super::move_number_menu_items(ui, ctrl, lang);
                        }).is_some();
                });
                if ctrl.display_mode != crate::actions::BoardDisplayMode::Normal {
                    let dm_key = match ctrl.display_mode {
                        crate::actions::BoardDisplayMode::OneColorBlack => "display:one_color_b",
                        crate::actions::BoardDisplayMode::OneColorWhite => "display:one_color_w",
                        crate::actions::BoardDisplayMode::Blindfold(3) => "display:blind_3",
                        crate::actions::BoardDisplayMode::Blindfold(0) => "display:blind_0",
                        _ => "display:blind_5",
                    };
                    if ui
                        .button(tr_ui(lang, dm_key))
                        .small()
                        .variant(ButtonVariant::Secondary)
                        .tooltip(tr_ui(lang, "display:reset_tip"))
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::SetBoardDisplayMode(
                            crate::actions::BoardDisplayMode::Normal,
                        ));
                    }
                }
                if let Some(parent_id) = ctrl.game.tree.node(ctrl.game.current).parent {
                    let sibs = ctrl.game.tree.ordered_children(parent_id);
                    if sibs.len() > 1
                        && let Some(pos) = sibs.iter().position(|&id| id == ctrl.game.current)
                        && ui
                            .button(format!("⎇ {}/{}", pos + 1, sibs.len()))
                            .small()
                            .variant(ButtonVariant::Secondary)
                            .tooltip(tr_ui(lang, "playback:cycle_branch_tip"))
                            .clicked()
                    {
                        let next_sib = sibs[(pos + 1) % sibs.len()];
                        ctrl.dispatch(UserAction::JumpToNode(next_sib));
                    }
                }
                if ctrl.collection.is_multi() {
                    if ui
                        .button("‹")
                        .small()
                        .ghost()
                        .tooltip(tr_ui(lang, "collection:prev"))
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::SwitchCollectionGame(-1));
                    }
                    ui.text(format!(
                        "{}/{}",
                        ctrl.collection.index + 1,
                        ctrl.collection.len()
                    ))
                    .text_size(11.0)
                    .mono()
                    .tabular_nums(true)
                    .muted();
                    if ui
                        .button("›")
                        .small()
                        .ghost()
                        .tooltip(tr_ui(lang, "collection:next"))
                        .clicked()
                    {
                        ctrl.dispatch(UserAction::SwitchCollectionGame(1));
                    }
                }
                if ctrl.mode == kata_core::AppMode::Play {
                    let res_r = ui
                        .button(tr_key(lang, "resign"))
                        .small()
                        .ghost()
                        .danger()
                        .response();
                    crate::views::onboarding::tip(ui, &res_r, ctrl, "pb_resign", "");
                    if res_r.clicked() {
                        state.modals.pending_confirm =
                            Some(crate::views::modals::tree_zoom::ConfirmAction::Resign);
                        state.modals.request(crate::views::modals::ModalId::Confirm);
                    }
                }
                if ctrl.active_board_crop().is_some()
                    && ui
                        .button(tr_ui(lang, "analysis:zoom_reset"))
                        .icon(IconName::ZoomOut)
                        .small()
                        .variant(ButtonVariant::Secondary)
                        .clicked()
                {
                    ctrl.dispatch(UserAction::ToggleRoiZoom);
                }
                ui.spacer();
                if state.move_jump_editing {
                    ui.key("pb-move-jump", |ui| {
                        let submitted = ui
                            .text_input(&mut state.move_jump_draft)
                            .small()
                            .w(46.0)
                            .autofocus()
                            .submitted();
                        if ui.take_key(Key::Escape) {
                            state.move_jump_editing = false;
                            ui.request_repaint();
                        } else if submitted {
                            if let Ok(target) = state.move_jump_draft.trim().parse::<usize>() {
                                ctrl.dispatch(UserAction::JumpToMoveNumber(target));
                            }
                            state.move_jump_editing = false;
                            ui.request_repaint();
                        }
                    });
                    ui.text(format!("/{total_moves}"))
                        .text_sm()
                        .mono()
                        .tabular_nums(true)
                        .muted();
                } else if ui
                    .button(format!("{cur_move}/{total_moves}"))
                    .small()
                    .ghost()
                    .tooltip(tr_ui(lang, "replay:jump_tip"))
                    .clicked()
                {
                    state.move_jump_editing = true;
                    state.move_jump_draft = cur_move.to_string();
                }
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
        });
    crate::views::onboarding::anchor(state, "playback_bar", bar_resp.rect());
}
