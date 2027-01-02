//! The `UserAction` dispatch table: game / navigation / overlay / file and
//! settings intents, split out of `controller.rs` to keep both files focused
//! (child module of `controller`, so it reaches the controller's private
//! helpers).

use kata_core::{
    AppMode, Game, MistakeNavigation, Move, NodeId, PRIORITY_DEFAULT, Ruleset, SgfSaveOptions,
    tsumego_frame_nodes,
};

use crate::actions::{ExtraAnalysisKind, NewGameParams, OverlayKind, UserAction};
use crate::controller::{AppController, SetupPositionState, SoundEffect, apply_player_info};
use kata_engine::EngineStatus;
use std::path::Path;

impl AppController {
    // ------------------------------------------------------------------
    // User actions
    // ------------------------------------------------------------------

    /// While a UI frame is being laid out, dispatches are queued instead of
    /// executed (CPUI may re-run layout within a frame; running game logic in
    /// the middle of it risks double side effects). `KataApp::ui` drains the
    /// queue once the frame is complete.
    pub fn begin_deferred_frame(&mut self) {
        self.defer_actions = true;
    }

    /// Execute everything queued during the frame. Returns the action count.
    pub fn end_deferred_frame(&mut self) -> usize {
        self.defer_actions = false;
        let queued = std::mem::take(&mut self.deferred_actions);
        let n = queued.len();
        for action in queued {
            self.dispatch(action);
        }
        n
    }

    pub fn dispatch(&mut self, action: UserAction) {
        if self.defer_actions {
            self.deferred_actions.push(action);
            return;
        }
        // M5-55 GUI lock: while contributing, only whitelisted messages run
        // (upstream `_message_loop_thread`, __main__.py:335-365: only
        // katago_contribute / redo / undo / update_state / save_game /
        // find_mistake pass through; everything else is dropped with a
        // "gui-locked" status).
        if self.contribute.gui_locked() && !allowed_during_contribute(&action) {
            self.set_status_bi("贡献模式已锁定", "Locked while contributing");
            self.push_toast_bi(
                Some("mode-guard"),
                crate::controller::ToastTone::Warning,
                "贡献模式已锁定",
                "Locked while contributing",
                None,
                None,
                Some(3),
            );
            return;
        }
        if self.assessment.board_exam_active && blocked_during_dojo_board(&action) {
            self.set_status_bi(
                "当前处于水平测评作答模式，请先完成或退出测评",
                "In assessment exam mode; finish or exit exam first",
            );
            self.push_toast_bi(
                Some("mode-guard"),
                crate::controller::ToastTone::Warning,
                "当前处于水平测评作答模式，请先完成或退出测评",
                "In assessment exam mode; finish or exit exam first",
                None,
                None,
                Some(3),
            );
            return;
        }
        if self.dojo.board_mode && blocked_during_dojo_board(&action) {
            self.set_status_bi(
                "当前处于死活道场作答模式，请先退出做题再操作主对局",
                "In Dojo solving mode; exit Dojo before modifying the main game",
            );
            self.push_toast_bi(
                Some("mode-guard"),
                crate::controller::ToastTone::Warning,
                "当前处于死活道场作答模式，请先退出做题再操作主对局",
                "In Dojo solving mode; exit Dojo before modifying the main game",
                None,
                None,
                Some(3),
            );
            return;
        }
        if self.joseki.drill.is_some() && blocked_during_joseki_drill(&action) {
            self.set_status_bi(
                "当前处于定式闯关模式，请先退出闯关再执行此操作",
                "In Joseki drill mode; exit drill before running this action",
            );
            self.push_toast_bi(
                Some("mode-guard"),
                crate::controller::ToastTone::Warning,
                "当前处于定式闯关模式，请先退出闯关再执行此操作",
                "In Joseki drill mode; exit drill before running this action",
                None,
                None,
                Some(3),
            );
            return;
        }
        if self.edit.active && blocked_during_edit(&action) {
            self.set_status_bi(
                "当前处于棋谱编辑模式，请先退出编辑再执行此操作",
                "In Edit Mode; exit Edit Mode before running this action",
            );
            self.push_toast_bi(
                Some("mode-guard"),
                crate::controller::ToastTone::Warning,
                "当前处于棋谱编辑模式，请先退出编辑再执行此操作",
                "In Edit Mode; exit Edit Mode before running this action",
                None,
                None,
                Some(3),
            );
            return;
        }
        if self.guess.active && blocked_during_guess_mode(&action) {
            self.set_status_bi(
                "猜棋模式中已禁用此操作以免剧透",
                "Disabled during Guess Mode to avoid spoilers",
            );
            self.push_toast_bi(
                Some("mode-guard"),
                crate::controller::ToastTone::Warning,
                "猜棋模式中已禁用此操作以免剧透",
                "Disabled during Guess Mode to avoid spoilers",
                None,
                None,
                Some(3),
            );
            return;
        }
        match action {
            UserAction::PlayIntersection(coord) => {
                self.stop_auto_replay();
                if self.assessment.board_exam_active {
                    self.submit_assessment_move(coord);
                } else if self.dojo.board_mode && self.dojo.active_problem.is_some() {
                    self.play_dojo_move(coord);
                } else if self.joseki.drill.is_some() {
                    self.play_joseki_branch(coord);
                } else if self.edit.active {
                    self.edit_apply_at(coord, false);
                } else {
                    self.play_intersection(coord);
                }
            }
            UserAction::Pass => {
                self.stop_auto_replay();
                if self.mode == AppMode::Play
                    && !self.game.tree.ordered_children(self.game.current).is_empty()
                {
                    self.set_status_bi(
                        "正在回看历史手数，请先回到最新局面再停一手",
                        "Reviewing history; return to latest position before passing",
                    );
                    return;
                }
                if self.reject_move_too_fast() {
                    return;
                }
                self.clear_pending_ai();
                let prev_was_pass = self
                    .game
                    .tree
                    .node(self.game.current)
                    .primary_move()
                    .is_some_and(Move::is_pass);
                let game_was_running = self.game.end_result().is_none();
                let player = self.game.next_player();
                match self.game.play(Move::pass(player), false) {
                    Ok(node) => {
                        self.after_move_played(node);
                        if prev_was_pass && game_was_running {
                            if !self.is_ogs_analysis_blocked() && self.ensure_engine() {
                                let mut opts = self.base_options(false);
                                opts.visits = Some(2000);
                                opts.priority = kata_core::PRIORITY_EXTRA_ANALYSIS;
                                if self.request_node_analysis(node, opts) {
                                    self.set_status_bi(
                                        "双方连续停一手，正在进行 2000 探索终局数子结算…",
                                        "Both players passed; running 2000-visit terminal scoring…",
                                    );
                                }
                            }
                        } else if !self.game.player_info(player).is_being_taught() {
                            // A taught human's AI opponent waits for the teaching
                            // verdict (see `on_analysis_result`).
                            self.maybe_trigger_ai_turn();
                        }
                    }
                    Err(e) => self.set_status_bi(
                        format!("非法虚着: {e}"),
                        format!("Illegal pass: {e}"),
                    ),
                }
            }
            UserAction::Resign => {
                self.stop_auto_replay();
                self.clear_pending_ai();
                let player = self.game.next_player();
                self.game.resign(player);
                if self.assessment.placement_active {
                    let human_color = self
                        .assessment
                        .placement
                        .as_ref()
                        .map(|s| s.human_color_for_round());
                    let human_score = if human_color == Some(player) {
                        0.0
                    } else {
                        1.0
                    };
                    self.finish_placement_round(Some(human_score));
                    return;
                }
                let lang = self.config.general.parsed_lang();
                let winner = player.opponent();
                let result = crate::i18n::format_end_result(lang, &format!("{}+R", winner.as_str()));
                let loser_label = match lang {
                    kata_core::Lang::ZhCn | kata_core::Lang::ZhTw => {
                        if player == kata_core::Color::Black {
                            "黑方"
                        } else {
                            "白方"
                        }
                    }
                    _ => player.as_str(),
                };
                self.set_status(format!("{loser_label}认输 · {result}"));
                self.bump_board();
            }
            UserAction::Undo(n) => {
                self.stop_auto_replay();
                self.clear_pending_ai();
                self.stop_pv_animation();
                self.teaching_loss_grid = None;
                self.setup_position = None;
                self.game.undo(n);
                // Smart 2-ply undo in Play vs AI: land on the human's turn.
                self.undo_extra_ai_moves();
                self.after_board_change();
                self.bump_board();
            }
            UserAction::Redo(n) => {
                self.stop_auto_replay();
                self.clear_pending_ai();
                self.stop_pv_animation();
                self.teaching_loss_grid = None;
                self.setup_position = None;
                self.game.redo(n);
                self.after_board_change();
                self.bump_board();
            }
            UserAction::SwitchBranch(dir) => {
                self.stop_auto_replay();
                self.clear_pending_ai();
                self.stop_pv_animation();
                self.teaching_loss_grid = None;
                self.setup_position = None;
                self.switch_branch(dir);
                self.after_board_change();
                self.bump_board();
            }
            UserAction::ToggleCollapseBranch(id) => {
                self.toggle_collapse_branch(id);
                self.bump_board();
            }
            UserAction::SelfplayToEnd => {
                self.engine_missing_prompt_suppressed = false;
                self.selfplay_to_end();
            }
            UserAction::StopAnalysis => {
                self.stop_all_analysis();
            }
            UserAction::UndoToBranch => {
                self.stop_auto_replay();
                self.clear_pending_ai();
                self.stop_pv_animation();
                self.teaching_loss_grid = None;
                self.setup_position = None;
                self.game.undo_to_branch();
                self.after_board_change();
                self.bump_board();
            }
            UserAction::UndoToMainBranch => {
                self.stop_auto_replay();
                self.clear_pending_ai();
                self.stop_pv_animation();
                self.teaching_loss_grid = None;
                self.setup_position = None;
                self.game.undo_to_main_branch();
                self.after_board_change();
                self.bump_board();
            }
            UserAction::JumpToNode(id) => {
                if let Err(e) = self.game.set_current_node(id) {
                    self.set_status_bi(
                        format!("无法跳转: {e}"),
                        format!("Cannot jump to node: {e}"),
                    );
                } else {
                    self.stop_auto_replay();
                    self.clear_pending_ai();
                    self.stop_pv_animation();
                    self.teaching_loss_grid = None;
                    self.setup_position = None;
                    self.after_board_change();
                    self.bump_board();
                }
            }
            UserAction::PrevMistake => {
                self.stop_auto_replay();
                self.clear_pending_ai();
                self.stop_pv_animation();
                self.teaching_loss_grid = None;
                self.setup_position = None;
                let threshold = self.mistake_threshold();
                self.game
                    .find_mistake(MistakeNavigation::Previous, threshold);
                self.after_board_change();
                self.bump_board();
            }
            UserAction::NextMistake => {
                self.stop_auto_replay();
                self.clear_pending_ai();
                self.stop_pv_animation();
                self.teaching_loss_grid = None;
                self.setup_position = None;
                let threshold = self.mistake_threshold();
                self.game.find_mistake(MistakeNavigation::Next, threshold);
                self.after_board_change();
                self.bump_board();
            }
            UserAction::MakeMainline(id) => {
                self.game.tree.make_mainline(id);
                self.game.tree_gen += 1;
                self.bump_board();
            }
            UserAction::DeleteBranch(id) => self.delete_branch_undoable(id),
            UserAction::RequestAiMove => {
                self.engine_missing_prompt_suppressed = false;
                self.request_ai_move(self.game.current);
            }
            UserAction::ToggleMode => self.toggle_mode(),
            UserAction::TogglePonder => {
                if self.is_ogs_analysis_blocked() {
                    self.set_status(self.ogs_lock_message());
                    return;
                }
                self.pondering = !self.pondering;
                if self.pondering {
                    // M7-12: enabling continuous analysis switches the current
                    // mode's hints overlay on (upstream schedules
                    // `analysis_controls.hints.activate`, __main__.py:185-194).
                    match self.mode {
                        AppMode::Play => self.config.ui_state.play_overlays.hints = true,
                        AppMode::Analyze => self.config.ui_state.analyze_overlays.hints = true,
                    }
                    self.persist_config();
                    self.engine_missing_prompt_suppressed = false;
                    self.ensure_engine();
                    self.request_ponder();
                } else {
                    self.set_status("");
                    if let Some(engine) = &self.engine {
                        engine.stop_pondering();
                    }
                }
                self.bump_board();
            }
            UserAction::AnalyzeExtra(kind) => {
                self.engine_missing_prompt_suppressed = false;
                self.analyze_extra(kind);
            }
            UserAction::ReAnalyzeGame {
                visits,
                mistakes_only,
                move_range,
            } => {
                self.engine_missing_prompt_suppressed = false;
                self.reanalyze_game(visits, mistakes_only, move_range);
            }
            UserAction::SelectRoi(roi) => {
                self.game.region_of_interest = roi;
                self.selecting_roi = false;
                if roi.is_none() {
                    self.zoom_to_roi = false;
                }
                self.set_status("");
                self.bump_board();
            }
            UserAction::TogglePvLock => self.toggle_pv_lock(),
            UserAction::PlayLockedPv => self.play_locked_pv(),
            UserAction::CycleCandidateMaxCount => {
                let next = match self.config.ui_state.candidate_max_count {
                    0 => 1,
                    1 => 3,
                    3 => 5,
                    _ => 0,
                };
                self.config.ui_state.candidate_max_count = next;
                self.persist_config();
                self.bump_board();
            }
            UserAction::CycleCandidateLossFilter => {
                let (pl, wl) = (
                    self.config.ui_state.candidate_max_point_loss,
                    self.config.ui_state.candidate_max_winrate_loss,
                );
                let (npl, nwl) = if pl <= 0.0 && wl <= 0.0 {
                    (2.0, 0.0)
                } else if (pl - 2.0).abs() < 0.01 && wl <= 0.0 {
                    (5.0, 0.0)
                } else if (pl - 5.0).abs() < 0.01 && wl <= 0.0 {
                    (0.0, 0.05)
                } else if pl <= 0.0 && (wl - 0.05).abs() < 0.001 {
                    (0.0, 0.10)
                } else {
                    (0.0, 0.0)
                };
                self.config.ui_state.candidate_max_point_loss = npl;
                self.config.ui_state.candidate_max_winrate_loss = nwl;
                self.persist_config();
                self.bump_board();
            }
            UserAction::CycleTopMoveDisplayPreset => {
                use kata_core::TopMoveDisplay as T;
                let cur = self.config.trainer.active_top_move_displays();
                let next: &[T] = match cur.as_slice() {
                    [T::Winrate, T::Visits] => &[T::Winrate, T::Score, T::Visits],
                    [T::Winrate, T::Score, T::Visits] => &[T::Winrate, T::DeltaScore, T::Visits],
                    [T::Winrate, T::DeltaScore, T::Visits] => &[T::DeltaScore, T::Visits],
                    [T::DeltaScore, T::Visits] => &[T::Winrate, T::Visits],
                    _ => {
                        self.set_status_bi(
                            "当前为自定义选点组合，请在「指导与分析」(F6) 中调整",
                            "Custom candidate metrics active — adjust in Teaching & Analysis (F6)",
                        );
                        return;
                    }
                };
                self.config.trainer.set_top_move_displays(next);
                self.persist_config();
                self.bump_board();
            }
            UserAction::ToggleRoiZoom => {
                if self.zoom_to_roi {
                    self.zoom_to_roi = false;
                    self.bump_board();
                } else {
                    let size = self.game.tree.board_size;
                    let has_region = self.game.region_of_interest.is_some()
                        || crate::board_geometry::parse_sgf_view_region(
                            self.game.tree.node(self.game.current),
                            size,
                        )
                        .is_some()
                        || crate::board_geometry::parse_sgf_view_region(
                            self.game.tree.node(self.game.tree.root),
                            size,
                        )
                        .is_some();
                    if has_region {
                        self.zoom_to_roi = true;
                        self.bump_board();
                    } else {
                        self.selecting_roi = true;
                        self.set_status_bi(
                            "请先在棋盘上拖拽框选局部区域",
                            "Drag on the board to select a region first",
                        );
                    }
                }
            }
            UserAction::RequestCrossCheck(profile_id) => {
                if self.is_ogs_analysis_blocked() {
                    self.set_status(self.ogs_lock_message());
                    return;
                }
                self.start_cross_check(&profile_id);
            }
            UserAction::ClearCrossCheck => {
                self.cross_check.epoch = self.cross_check.epoch.wrapping_add(1);
                self.cross_check.running = false;
                self.cross_check.pending_job = None;
                self.cross_check.node_id = None;
                self.cross_check.winrate = None;
                self.cross_check.score_lead = None;
                self.cross_check.top_moves.clear();
                self.cross_check.error = None;
            }
            UserAction::ToggleInsertMode => {
                if self.is_ogs_analysis_blocked() {
                    self.set_status(self.ogs_lock_message());
                    return;
                }
                self.stop_pv_animation();
                match self.game.toggle_insert_mode() {
                    Ok(copied) => {
                        if self.game.insert_mode {
                            self.set_status_bi("进入插入模式", "Entered insert mode");
                        } else if let Some(n) = copied {
                            self.set_status_bi(
                                format!("插入模式结束，复制 {n} 手"),
                                format!("Finished insert mode ({n} move(s) copied)"),
                            );
                        } else {
                            self.set_status("");
                        }
                        if self.mode != AppMode::Analyze {
                            self.mode = AppMode::Analyze;
                        }
                    }
                    Err(e) => self.set_status_bi(
                        format!("插入模式失败: {e}"),
                        format!("Insert mode failed: {e}"),
                    ),
                }
                self.after_board_change();
                self.bump_board();
            }
            UserAction::RotateBoard => {
                self.rotation = (self.rotation + 1) % 4;
                self.bump_board();
            }
            UserAction::FlipBoard180 => {
                self.rotation = (self.rotation + 2) % 4;
                self.bump_board();
            }
            UserAction::ToggleOverlay(kind) => self.toggle_overlay(kind),
            UserAction::SetNote(note) => {
                let node = self.game.current;
                self.game.tree.node_mut(node).note = note;
                self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
                self.clear_stale_active_translation();
            }
            UserAction::NewGame(params) => {
                if self.is_ogs_analysis_blocked() {
                    self.set_status(self.ogs_lock_message());
                    return;
                }
                self.new_game(params);
            }
            UserAction::LoadSgfFile(path) => {
                if self.is_ogs_analysis_blocked() {
                    self.set_status(self.ogs_lock_message());
                    return;
                }
                if let Err(e) = self.load_sgf_file(&path) {
                    self.set_status_bi(
                        format!("读取 SGF 失败: {e}"),
                        format!("Failed to load SGF: {e}"),
                    );
                }
            }
            UserAction::LoadSgfContent(content) => {
                if self.is_ogs_analysis_blocked() {
                    self.set_status(self.ogs_lock_message());
                    return;
                }
                if let Err(e) = self.load_sgf_content(&content) {
                    self.set_status_bi(
                        format!("解析 SGF 失败: {e}"),
                        format!("Failed to parse SGF: {e}"),
                    );
                }
            }
            UserAction::SaveSgf(path) => match self.save_sgf(&path) {
                Ok(()) => self.set_status_bi(
                    format!("已保存棋谱：{}", path.display()),
                    format!("Saved SGF: {}", path.display()),
                ),
                Err(e) => self.set_status_bi(
                    format!("保存 SGF 失败: {e}"),
                    format!("Failed to save SGF: {e}"),
                ),
            },
            UserAction::ApplyTsumegoFrame { ko, margin } => {
                if self.is_ogs_analysis_blocked() {
                    self.set_status(self.ogs_lock_message());
                    return;
                }
                self.apply_tsumego_frame(ko, margin);
            }
            UserAction::UpdateEngineConfig(config) => self.update_engine_config(config),
            UserAction::RestartEngine => {
                if self.is_ogs_analysis_blocked() {
                    self.set_status(self.ogs_lock_message());
                    return;
                }
                // M5-45: full rebuild — the old engine may be half-dead, so
                // tear it down and go through `create_engine` again (possibly
                // with a different backend), then redo any missing analyses
                // (upstream `restart_engine`, __main__.py:224-236).
                self.set_status_bi("正在重启引擎…", "Restarting engine…");
                self.engine_missing_prompt_suppressed = false;
                self.teardown_engine();
                if self.ensure_engine() {
                    self.set_status_bi("引擎已重启", "Engine restarted");
                    self.analyze_all_nodes(true, false);
                }
            }
            UserAction::ToggleTimerPause => {
                // M8-38/M9-48: freeze / resume the play clocks.
                self.timer_paused = !self.timer_paused;
                self.set_status_bi(
                    if self.timer_paused { "计时已暂停" } else { "计时已恢复" },
                    if self.timer_paused { "Timer paused" } else { "Timer resumed" },
                );
            }
            UserAction::PruneBranch(id) => {
                // M2-13: drop every branch below `id`'s path (upstream
                // prune_branch sets current to `id` and refreshes the board).
                if self.game.prune_branch(id) {
                    self.teaching_loss_grid = None;
                    self.setup_position = None;
                    self.after_board_change();
                    self.bump_board();
                    self.set_status_bi("已剪枝", "Branch pruned");
                } else {
                    self.set_status_bi(
                        "剪枝失败：无法剪枝根节点",
                        "Cannot prune root node",
                    );
                }
            }
            UserAction::PlayPvSequence(moves) => self.play_pv_sequence(moves),
            UserAction::UpdatePlayer {
                color,
                player_type,
                subtype,
            } => {
                let info = self.game.player_info_mut(color);
                info.player_type = player_type;
                info.subtype = subtype;
                self.bump_board();
                self.maybe_trigger_ai_turn();
            }
            UserAction::ToggleDarkMode => {
                self.config.ui_state.dark_mode = !self.config.ui_state.dark_mode;
                self.persist_config();
            }
            UserAction::ToggleStoneSound => {
                self.config.general.stone_sound = !self.config.general.stone_sound;
                self.persist_config();
            }
            UserAction::LoadSgfFileWithOptions {
                path,
                fast_analysis,
                rewind,
            } => {
                if self.is_ogs_analysis_blocked() {
                    self.set_status(self.ogs_lock_message());
                    return;
                }
                if let Err(e) = self.load_sgf_file_with_options(&path, fast_analysis, rewind) {
                    self.set_status_bi(
                        format!("读取棋谱失败: {e}"),
                        format!("Failed to load game file: {e}"),
                    );
                }
            }
            UserAction::EditGameRules {
                komi,
                handicap,
                ruleset,
                black_name,
                white_name,
                clear_cache,
            } => {
                if self.is_ogs_analysis_blocked() {
                    self.set_status(self.ogs_lock_message());
                    return;
                }
                self.edit_game_rules(komi, handicap, ruleset, black_name, white_name, clear_cache);
            }
            UserAction::SetupPosition {
                until_move,
                target_b_advantage,
            } => self.start_setup_position(until_move, target_b_advantage),
            UserAction::StartContribute => self.start_contribute(),
            UserAction::StopContribute => self.stop_contribute(),
            UserAction::ToggleContributePause => self.toggle_contribute_pause(),
            // --- Phase A (RapaceGo + Zen fusion) ---
            UserAction::UnloadEngine => {
                self.teardown_engine();
                self.set_status_bi(
                    "已卸载 KataGo 引擎，显存已释放",
                    "KataGo engine unloaded; VRAM released",
                );
                self.bump_board();
            }
            UserAction::RefreshEngine => {
                if self.is_ogs_analysis_blocked() {
                    self.set_status(self.ogs_lock_message());
                    return;
                }
                self.set_status_bi(
                    "急救刷新：正在重建引擎并恢复分析…",
                    "Refreshing engine and resuming analysis…",
                );
                self.engine_missing_prompt_suppressed = false;
                self.teardown_engine();
                if self.ensure_engine() {
                    self.set_status_bi("引擎已刷新恢复", "Engine refreshed");
                    self.analyze_current(false);
                }
                self.bump_board();
            }
            UserAction::RequestTerminalScore => {
                if self.is_ogs_analysis_blocked() {
                    self.set_status(self.ogs_lock_message());
                    return;
                }
                self.engine_missing_prompt_suppressed = false;
                self.ensure_engine();
                let node = self.game.current;
                let mut opts = self.base_options(false);
                opts.visits = Some(2000);
                opts.priority = kata_core::PRIORITY_EXTRA_ANALYSIS;
                if self.request_node_analysis(node, opts) {
                    self.set_status_bi(
                        "正在进行 2000 探索终局数子结算…",
                        "Running 2000-visit terminal scoring…",
                    );
                }
            }
            UserAction::ToggleDraftMode => {
                let was_draft = self.game.is_in_draft();
                self.stop_auto_replay();
                self.toggle_draft_mode();
                if !was_draft && self.game.is_in_draft() {
                    self.trigger_contextual_onboarding("ctx_draft");
                }
            }
            UserAction::UndoDeleteBranch => self.undo_delete_branch(),
            UserAction::PrevBlunder => self.jump_blunder(false),
            UserAction::NextBlunder => self.jump_blunder(true),
            UserAction::RefreshRecords => self.refresh_records(),
            UserAction::OpenRecord(name) => {
                if self.is_ogs_analysis_blocked() {
                    self.set_status(self.ogs_lock_message());
                    return;
                }
                self.open_record(&name);
            }
            UserAction::SaveCurrentToRecords(name) => self.save_current_to_records(name),
            UserAction::ImportRecords(paths) => self.import_paths_to_db(&paths),
            UserAction::RenameRecord { old_name, new_name } => {
                self.rename_record(&old_name, &new_name);
            }
            UserAction::DeleteRecord(name) => self.delete_record(&name),
            UserAction::SetRecordNote { name, note } => self.set_record_note(&name, &note),
            UserAction::SetRecordPlayers { name, black, white } => {
                self.set_record_players(&name, &black, &white);
            }
            UserAction::SaveCommentAtCurrent(comment) => self.save_comment_at_current(comment),
            UserAction::ExplainCurrentMove => self.explain_current_move(),
            UserAction::ExplainTopPicks => self.explain_top_picks(),
            UserAction::ExplainDojoProblem => self.explain_dojo_problem(),
            UserAction::ExplainJosekiContext => self.explain_joseki_context(),
            UserAction::ExplainGameSummary => self.explain_game_summary(),
            UserAction::ExplainDraftComparison => self.explain_draft_comparison(),
            UserAction::ExplainContextSmart => self.explain_context_smart(),
            UserAction::CancelCoach => {
                self.cancel_coach();
                self.set_status_bi("已停止讲棋生成", "Stopped coach generation");
            }
            UserAction::UpdateCoachConfig(cfg) => {
                self.cancel_coach();
                self.config.coach = cfg;
                self.coach.last_error = None;
                self.coach.probe_status = None;
                self.coach.probe_is_error = false;
                self.persist_config();
                self.set_status_bi("讲棋配置已保存", "Coach settings saved");
            }
            UserAction::UpdateShortcuts(map) => {
                self.config.shortcuts = map;
                self.persist_config();
                self.set_status_bi("快捷键配置已保存", "Shortcuts saved");
            }
            // --- Phase B (Joseki + Dojo + 3-tier Progressive Hints) ---
            UserAction::RequestProgressiveHint => {
                self.request_progressive_hint();
                if self.hint.tier == 1 {
                    self.trigger_contextual_onboarding("ctx_hint");
                }
            }
            UserAction::ClearProgressiveHint => self.clear_progressive_hint(),
            UserAction::RefreshJoseki => self.refresh_joseki(),
            UserAction::PlayJosekiBranch(coord) => self.play_joseki_branch(coord),
            UserAction::ExploreJosekiOpening {
                family,
                label,
                moves,
            } => self.explore_joseki_opening(family, label, moves),
            UserAction::StopJosekiExplore => self.stop_joseki_explore(),
            UserAction::StartJosekiDrill(family) => self.start_joseki_drill(family),
            UserAction::ShowJosekiDrillHint => self.show_joseki_drill_hint(),
            UserAction::StopJosekiDrill => self.stop_joseki_drill(),
            UserAction::LoadJosekiSgf(path) => self.load_joseki_sgf(&path),
            UserAction::RefreshDojo => self.refresh_dojo(),
            UserAction::OpenDojoProblem(id) => self.open_dojo_problem(&id),
            UserAction::ExtractCurrentMistakeToDojo => self.extract_current_mistake_to_dojo(),
            UserAction::PlayDojoMove(coord) => self.play_dojo_move(coord),
            UserAction::ResetDojoProblem => self.reset_dojo_problem(),
            UserAction::RateDojoProblem(rating) => self.rate_dojo_problem(rating),
            // --- Phase C (Glicko-2 rating, campaigns, battle card, OGS guard) ---
            UserAction::RefreshRatingProfile => self.refresh_rating_profile(),
            UserAction::RecordRatedGame {
                player_color,
                score,
                opponent_name,
                opponent_rating,
            } => self.record_rated_game(player_color, score, opponent_name, opponent_rating),
            UserAction::StartCampaignStage { campaign_id } => {
                self.start_campaign_stage(&campaign_id);
            }
            UserAction::StartSelfplayPreset(preset_id) => self.start_selfplay_preset(&preset_id),
            UserAction::FetchOgsSpectatorGame(game_id) => self.request_ogs_spectator_fetch(game_id),
            UserAction::EnterOgsActiveGame {
                game_id,
                player_color,
                opponent_name,
            } => self.enter_ogs_active_game(game_id, player_color, opponent_name),
            UserAction::LeaveOgsActiveGame => self.leave_ogs_active_game(),
            UserAction::UpdateOgsConfig(cfg) => self.update_ogs_config(cfg),
            // --- Phase D (full-loop closures) ---
            UserAction::RequestBatchCoach => self.request_batch_coach(),
            UserAction::ConfirmBatchReviewChoice { run_review_first } => {
                self.confirm_batch_review_choice(run_review_first);
            }
            UserAction::StartBatchCoach { resume } => self.start_batch_coach(resume),
            UserAction::StopBatchCoach => self.stop_batch_coach(),
            UserAction::MigrateRecordsDir(dir) => self.migrate_records_dir(&dir),
            UserAction::RenamePlayer { color, name } => {
                let trimmed = name.trim().to_string();
                self.game.player_info_mut(color).name = trimmed.clone();
                let root = self.game.tree.root;
                let key = if color == kata_core::Color::Black {
                    "PB"
                } else {
                    "PW"
                };
                let root_node = self.game.tree.node_mut(root);
                if trimmed.is_empty() {
                    root_node.properties.remove(key);
                } else {
                    root_node.set_property(key, trimmed);
                }
                self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
                self.set_status_bi("棋手名称已更新", "Player name updated");
                self.bump_board();
            }
            UserAction::SetDojoBoardMode(enabled) => {
                if enabled {
                    self.stop_auto_replay();
                }
                self.set_dojo_board_mode(enabled);
            }
            UserAction::ImportDojoSgf { paths, topic } => self.import_dojo_sgf(&paths, topic),
            UserAction::SetDojoDir(dir) => self.set_dojo_dir(dir),
            UserAction::LoadBuiltinClassicPack(pack_id) => self.load_builtin_classic_pack(&pack_id),
            UserAction::StartDueDojoReview => self.start_due_dojo_review(),
            UserAction::MasterAndNextDojoProblem => self.master_and_next_dojo_problem(),
            UserAction::ExtractAllMistakesToDojo => self.extract_all_mistakes_to_dojo(),
            UserAction::StartGuidedTeachingGame {
                board_size,
                kyu_rank,
            } => self.start_guided_teaching_game(board_size, kyu_rank),
            UserAction::RestoreTrashedRecord(name) => self.restore_trashed_record(&name),
            UserAction::PurgeTrashedRecord(name) => self.purge_trashed_record(&name),
            UserAction::EmptyRecordsTrash => self.empty_records_trash(),
            UserAction::AnalyzeJosekiBranches => self.analyze_joseki_branches(),
            UserAction::DownloadJosekiPack(pack_id) => self.request_joseki_pack_download(pack_id),
            UserAction::StartOgsOAuthLogin => self.start_ogs_oauth_login(),
            UserAction::CancelOgsOAuthLogin => self.cancel_ogs_oauth_login(),
            UserAction::FetchOgsActiveGames => self.request_ogs_active_games(),
            // --- Phase E (Qidao Batch 1+2 & Clean-Room FoxWQ) ---
            UserAction::ToggleEditMode => {
                let was_edit = self.edit.active;
                let next = !was_edit;
                self.set_edit_mode(next);
                if !was_edit && self.edit.active {
                    self.trigger_contextual_onboarding("ctx_edit");
                }
            }
            UserAction::SetEditMode(active) => {
                let was_edit = self.edit.active;
                if active {
                    self.stop_auto_replay();
                }
                self.set_edit_mode(active);
                if active && !was_edit && self.edit.active {
                    self.trigger_contextual_onboarding("ctx_edit");
                }
            }
            UserAction::SetEditTool(tool) => {
                self.edit.tool = tool;
                match tool {
                    crate::actions::EditTool::BlackStone => {
                        self.edit.manual_color = kata_core::Color::Black;
                    }
                    crate::actions::EditTool::WhiteStone => {
                        self.edit.manual_color = kata_core::Color::White;
                    }
                    _ => {}
                }
                self.bump_board();
            }
            UserAction::SetEditLabel(label) => {
                self.edit.next_label = label;
            }
            UserAction::EditApplyAt { coord, right_click } => {
                self.edit_apply_at(coord, right_click);
            }
            UserAction::EditBeginStroke => self.edit_begin_stroke(),
            UserAction::EditToggleManualStoneColor => self.edit_toggle_manual_color(),
            UserAction::EditPaintStone { coord, color } => self.edit_paint_stone(coord, color),
            UserAction::EditUndo => self.edit_undo(),
            UserAction::EditRedo => self.edit_redo(),
            UserAction::EditSetNodeName(name) => self.edit_set_node_name(name),
            UserAction::EditToggleAnnotation(ann) => self.edit_toggle_annotation(ann),
            UserAction::EditToggleMoveNumberReset => self.edit_toggle_move_number_reset(),
            UserAction::SetMoveNumberMode { show, mode } => self.set_move_number_mode(show, mode),
            UserAction::CycleMoveNumbers => self.cycle_move_numbers(),
            UserAction::EditTransformBoard(t) => self.edit_transform_board(t),
            UserAction::EditTruncateToSetup => self.edit_truncate_to_setup(),
            UserAction::JumpNote(delta) => self.jump_note(delta),
            UserAction::ToggleAutoReplay => self.toggle_auto_replay(),
            UserAction::StopAutoReplay => self.stop_auto_replay(),
            UserAction::SetAutoReplayInterval(secs) => {
                self.replay.interval_secs = secs.clamp(0.2, 10.0);
                self.replay.timer = 0.0;
            }
            UserAction::ToggleAutoReplayPauseOnComment => {
                self.replay.pause_on_comment = !self.replay.pause_on_comment;
            }
            UserAction::ToggleAutoReplayPauseOnBranch => {
                self.replay.pause_on_branch = !self.replay.pause_on_branch;
            }
            UserAction::JumpToMoveNumber(depth) => self.jump_to_move_number(depth),
            UserAction::JumpToStoneMove(coord) => self.jump_to_stone_move(coord),
            UserAction::StartGuessMode(side) => {
                let was_guess = self.guess.active;
                self.start_guess_mode(side);
                if !was_guess && self.guess.active {
                    self.trigger_contextual_onboarding("ctx_guess");
                }
            }
            UserAction::StopGuessMode => self.stop_guess_mode(),
            UserAction::SetGuessSide(side) => self.set_guess_side(side),
            UserAction::SubmitGuessMove(coord) => self.submit_guess_move(coord),
            UserAction::GuessHintRegion => self.guess_hint_region(),
            UserAction::GuessRevealNext => self.guess_reveal_next(),
            UserAction::ToggleBookmark => self.toggle_current_bookmark(),
            UserAction::JumpBookmark(delta) => self.jump_bookmark(delta),
            UserAction::SetBoardDisplayMode(mode) => self.set_board_display_mode(mode),
            UserAction::SwitchCollectionGame(delta) => self.switch_collection_game(delta),
            UserAction::SelectCollectionGame(idx) => self.select_collection_game(idx),
            UserAction::ExportKifuFigures {
                dir,
                moves_per_figure,
            } => {
                match crate::views::board::export::export_kifu_figures_to_dir(
                    self,
                    &dir,
                    moves_per_figure,
                ) {
                    Ok(summary) => {
                        let extra = if summary.overlap_notes.is_empty() {
                            String::new()
                        } else {
                            format!(" ({} overlaps)", summary.overlap_notes.len())
                        };
                        self.set_status_bi(
                            format!(
                                "已导出 {} 张图谱到 {}{extra}",
                                summary.figures_written,
                                dir.display()
                            ),
                            format!(
                                "Exported {} kifu figures to {}{extra}",
                                summary.figures_written,
                                dir.display()
                            ),
                        );
                    }
                    Err(e) => {
                        self.set_status_bi(
                            format!("导出图谱失败：{e}"),
                            format!("Failed to export kifu figures: {e}"),
                        );
                    }
                }
            }
            UserAction::SaveEditedToDojo {
                title,
                topic,
                rank_label,
                open_after,
            } => self.save_edited_to_dojo(title, topic, rank_label, open_after),
            UserAction::StartOnboardingTour => {
                let warning = self.onboarding.reload_guide();
                if self.onboarding.start_global() {
                    self.bump_board();
                }
                if let Some((zh, en)) = warning {
                    self.set_status_bi(zh, en);
                }
            }
            UserAction::TriggerContextualOnboarding(topic) => {
                self.trigger_contextual_onboarding(topic);
            }
            UserAction::ResetAllOnboarding => {
                self.reset_all_onboarding();
            }
            UserAction::OnboardingNext => {
                let total = self.onboarding.total_steps();
                if self.onboarding.step_index + 1 < total {
                    self.onboarding.step_index += 1;
                } else {
                    self.complete_onboarding(false);
                }
            }
            UserAction::OnboardingPrev => {
                self.onboarding.step_index = self.onboarding.step_index.saturating_sub(1);
            }
            UserAction::OnboardingSkip => self.complete_onboarding(true),
            UserAction::OnboardingFinish => self.complete_onboarding(false),
            UserAction::EditClearBoard => self.edit_clear_board(),
            UserAction::EditClearAllMarks => {
                self.push_edit_undo_snapshot();
                self.game.edit_clear_all_marks();
                self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
                self.bump_board();
                self.set_status_bi("已清除当前节点全部标记", "Cleared all marks on current node");
            }
            UserAction::EditSetNextPlayer(color) => {
                self.push_edit_undo_snapshot();
                self.game.edit_set_next_player(color);
                if let Some(engine) = &self.engine {
                    engine.on_new_game();
                }
                self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
                self.bump_board();
            }
            UserAction::UpdateGameMetadata(meta) => self.update_game_metadata(meta),
            UserAction::SaveEngineProfile { name, profile } => {
                let trimmed = name.trim();
                if trimmed.is_empty() {
                    self.set_status_bi("请输入引擎方案名称", "Enter a profile name");
                    return;
                }
                let mut entry = profile.unwrap_or_else(|| {
                    self.config
                        .engine
                        .snapshot_profile(String::new(), trimmed.to_string())
                });
                entry.name = trimmed.to_string();
                if let Some(existing) = self
                    .config
                    .engine
                    .profiles
                    .iter_mut()
                    .find(|p| (!entry.id.is_empty() && p.id == entry.id) || p.name == entry.name)
                {
                    let keep_id = existing.id.clone();
                    entry.id = keep_id.clone();
                    *existing = entry;
                    self.config.engine.active_profile_id = keep_id;
                } else {
                    let mut n = self.config.engine.profiles.len() + 1;
                    let id = loop {
                        let candidate = format!("prof-{n}");
                        if !self
                            .config
                            .engine
                            .profiles
                            .iter()
                            .any(|p| p.id == candidate)
                        {
                            break candidate;
                        }
                        n += 1;
                    };
                    entry.id = id.clone();
                    self.config.engine.profiles.push(entry);
                    self.config.engine.active_profile_id = id;
                }
                self.persist_config();
                self.engine_log.push(
                    crate::controller::EngineLogCategory::Info,
                    format!("Saved engine profile: {trimmed}"),
                    None,
                );
                self.set_status_bi(
                    format!("已保存引擎方案：{trimmed}"),
                    format!("Saved engine profile: {trimmed}"),
                );
            }
            UserAction::SwitchEngineProfile(id) => {
                let Some(profile) = self
                    .config
                    .engine
                    .profiles
                    .iter()
                    .find(|p| p.id == id)
                    .cloned()
                else {
                    return;
                };
                self.config.engine.apply_profile(&profile);
                self.config.engine.active_profile_id = profile.id.clone();
                self.eigen_fallback_attempted = false;
                self.persist_config();
                self.engine_log.push(
                    crate::controller::EngineLogCategory::Info,
                    format!("Switched engine profile: {}", profile.name),
                    None,
                );
                if (self.engine.is_some() || !self.config.engine.lazy_start)
                    && !self.is_ogs_analysis_blocked()
                {
                    self.engine_missing_prompt_suppressed = false;
                    self.teardown_engine();
                    if self.ensure_engine() {
                        self.analyze_current(true);
                    }
                }
                self.set_status_bi(
                    format!("已切换引擎方案：{}", profile.name),
                    format!("Switched engine profile: {}", profile.name),
                );
                self.bump_board();
            }
            UserAction::DeleteEngineProfile(id) => {
                let was_active = self.config.engine.active_profile_id == id;
                self.config.engine.profiles.retain(|p| p.id != id);
                if was_active {
                    self.config.engine.active_profile_id.clear();
                }
                self.persist_config();
                if was_active {
                    self.set_status_bi(
                        "已删除当前方案（引擎仍保持旧参数，切换或重启后生效）",
                        "Deleted active profile (engine keeps current settings until switched/restarted)",
                    );
                } else {
                    self.set_status_bi("已删除引擎方案", "Deleted engine profile");
                }
            }
            UserAction::ClearEngineLogs => {
                self.engine_log.clear();
            }
            UserAction::ToggleRawEngineLogs => {
                self.engine_log.show_raw = !self.engine_log.show_raw;
            }
            UserAction::ToggleWinratePerspective => {
                self.config.ui_state.winrate_perspective_current =
                    !self.config.ui_state.winrate_perspective_current;
                self.persist_config();
                self.bump_board();
            }
            UserAction::ToggleMiniEvalBoard => {
                self.config.ui_state.show_mini_eval_board =
                    !self.config.ui_state.show_mini_eval_board;
                self.persist_config();
                self.bump_board();
            }
            UserAction::FoxStartSearch {
                query,
                opponent,
                full_history,
            } => self.fox_start_search(query, opponent, full_history),
            UserAction::FoxCancelSearch => self.fox_cancel_search(),
            UserAction::FoxToggleSelect(chessid) => self.fox_toggle_select(&chessid),
            UserAction::FoxSelectAllFiltered(select) => self.fox_select_all(select),
            UserAction::FoxDownloadSelected => {
                let entries: Vec<_> = self
                    .fox
                    .results
                    .iter()
                    .filter(|e| self.fox.selected_ids.contains(&e.chessid))
                    .cloned()
                    .collect();
                self.fox_start_download(entries, false);
            }
            UserAction::FoxDownloadSingle {
                chessid,
                open_after,
            } => {
                if let Some(entry) = self
                    .fox
                    .results
                    .iter()
                    .find(|e| e.chessid == chessid)
                    .cloned()
                {
                    self.fox_start_download(vec![entry], open_after);
                }
            }
            UserAction::FoxCancelDownload => self.fox_cancel_download(),
            UserAction::RefreshDb => {
                if self.records.db_aux_dirty {
                    self.refresh_db();
                } else {
                    self.refresh_db_games_only();
                }
            }
            UserAction::RefreshDbTrash => self.refresh_db_trash_only(),
            UserAction::OpenDbGame {
                game_id,
                edition_id,
            } => {
                if self.is_ogs_analysis_blocked() {
                    self.set_status(self.ogs_lock_message());
                    return;
                }
                self.open_db_game(game_id, edition_id);
            }
            UserAction::SwitchDbEdition(ed) => {
                if self.is_ogs_analysis_blocked() {
                    self.set_status(self.ogs_lock_message());
                    return;
                }
                self.switch_db_edition(ed);
            }
            UserAction::SaveCurrentToDb {
                collection_name,
                label,
            } => self.save_current_to_db(collection_name, label),
            UserAction::ImportPathsToDb(paths) => self.import_paths_to_db(&paths),
            UserAction::MigrateLegacyRecordsToDb => self.migrate_legacy_records_to_db(),
            UserAction::MergeBundledSeedDb => self.merge_bundled_seed_db(),
            UserAction::SelectExternalDbSource(path) => self.select_external_db_source(&path),
            UserAction::CancelExternalDbSource => {
                self.records.pending_db_source = None;
            }
            UserAction::OpenDbDirInPlace(path) => self.open_db_dir_in_place(&path),
            UserAction::ImportExternalDbToDefault(path) => {
                self.import_external_db_to_default(&path);
            }
            UserAction::ResetDbToDefaultDir => self.reset_db_to_default_dir(),
            UserAction::TrashDbGame(id) => self.trash_db_game(id),
            UserAction::RestoreDbGame(id) => self.restore_db_game(id),
            UserAction::PurgeDbGame(id) => self.purge_db_game(id),
            UserAction::EmptyDbTrash => self.empty_db_trash(),
            UserAction::ExportDbGameSgf {
                game_id,
                edition_id,
                path,
            } => self.export_db_game_sgf(game_id, edition_id, &path),
            UserAction::UpdateDbGameMeta {
                game_id,
                game_name,
                pb,
                pw,
                event,
            } => self.update_db_game_meta(game_id, game_name, pb, pw, event),
            UserAction::RefreshDbPlayers => self.refresh_db_players(),
            UserAction::SelectDbPlayer(pid) => self.select_db_player(pid),
            UserAction::CompareDbPlayer(pid) => self.compare_db_player(pid),
            UserAction::FilterDbByPlayer(pid) => self.filter_db_by_player(pid),
            UserAction::BindDbPlayerAlias { alias, player_id } => {
                self.bind_db_player_alias(&alias, player_id);
            }
            UserAction::RemoveDbPlayerAlias { player_id, alias } => {
                self.remove_db_player_alias(player_id, &alias);
            }
            UserAction::CreateDbCollection(name) => self.create_db_collection(&name),
            UserAction::RenameDbCollection { id, name } => self.rename_db_collection(id, &name),
            UserAction::DeleteDbCollection(id) => self.delete_db_collection(id),
            UserAction::AddGameToDbCollection {
                game_id,
                edition_id,
                collection_id,
            } => self.add_game_to_db_collection(game_id, edition_id, collection_id),
            UserAction::RemoveGameFromDbCollection {
                game_id,
                collection_id,
            } => self.remove_game_from_db_collection(game_id, collection_id),
            UserAction::ExportDbCollectionZip { collection_id, path } => {
                self.export_db_collection_zip(collection_id, &path);
            }
            UserAction::CompactDb => self.compact_db(),
            UserAction::ToggleDbGameSelection(gid) => {
                if !self.records.selected_db_game_ids.remove(&gid) {
                    self.records.selected_db_game_ids.insert(gid);
                }
            }
            UserAction::SelectDbGameIds { ids, selected } => {
                for id in ids {
                    if selected {
                        self.records.selected_db_game_ids.insert(id);
                    } else {
                        self.records.selected_db_game_ids.remove(&id);
                    }
                }
            }
            UserAction::SelectAllFilteredDbGames { only_trashed } => {
                self.select_all_filtered_db_games(only_trashed);
            }
            UserAction::SelectPlayerFilteredDbGames(pid) => {
                self.select_player_filtered_db_games(pid);
            }
            UserAction::ClearDbGameSelection => {
                self.records.selected_db_game_ids.clear();
            }
            UserAction::BatchExportDbGames {
                game_ids,
                path,
                as_zip,
            } => self.batch_export_db_games(&game_ids, &path, as_zip),
            UserAction::ToggleDbCollectionSelection(cid) => {
                if !self.records.selected_db_collection_ids.remove(&cid) {
                    self.records.selected_db_collection_ids.insert(cid);
                }
            }
            UserAction::ClearDbCollectionSelection => {
                self.records.selected_db_collection_ids.clear();
            }
            UserAction::BatchExportDbCollections {
                collection_ids,
                path,
                as_zip,
            } => self.batch_export_db_collections(&collection_ids, &path, as_zip),
            UserAction::SelectLegacyRecordNames { names, selected } => {
                for name in names {
                    if selected {
                        self.records.selected_legacy_names.insert(name);
                    } else {
                        self.records.selected_legacy_names.remove(&name);
                    }
                }
            }
            UserAction::ClearLegacyRecordSelection => {
                self.records.selected_legacy_names.clear();
            }
            UserAction::BatchExportLegacyRecords {
                names,
                path,
                as_zip,
            } => self.batch_export_legacy_records(&names, &path, as_zip),
            UserAction::BatchExportFoxDownloaded {
                chessids,
                path,
                as_zip,
            } => self.batch_export_fox_downloaded(&chessids, &path, as_zip),
            UserAction::SelectDojoProblemIds { ids, selected } => {
                for id in ids {
                    if selected {
                        self.dojo.selected_dojo_ids.insert(id);
                    } else {
                        self.dojo.selected_dojo_ids.remove(&id);
                    }
                }
            }
            UserAction::ClearDojoProblemSelection => {
                self.dojo.selected_dojo_ids.clear();
            }
            UserAction::BatchExportLocalDojo { ids, path, as_zip } => {
                self.batch_export_local_dojo(&ids, &path, as_zip);
            }
            UserAction::SelectDbDojoIds { ids, selected } => {
                for id in ids {
                    if selected {
                        self.dojo.selected_db_dojo_ids.insert(id);
                    } else {
                        self.dojo.selected_db_dojo_ids.remove(&id);
                    }
                }
            }
            UserAction::SelectAllFilteredDbDojo => self.select_all_filtered_db_dojo(),
            UserAction::ClearDbDojoSelection => {
                self.dojo.selected_db_dojo_ids.clear();
            }
            UserAction::BatchExportDbDojo { ids, path, as_zip } => {
                self.batch_export_db_dojo(&ids, &path, as_zip);
            }
            UserAction::SelectJosekiCatalogKeys { keys, selected } => {
                for k in keys {
                    if selected {
                        self.joseki.selected_catalog_keys.insert(k);
                    } else {
                        self.joseki.selected_catalog_keys.remove(&k);
                    }
                }
            }
            UserAction::ClearJosekiCatalogSelection => {
                self.joseki.selected_catalog_keys.clear();
            }
            UserAction::BatchExportJosekiCatalog { keys, path, as_zip } => {
                self.batch_export_joseki_catalog(&keys, &path, as_zip);
            }
            UserAction::TranslateCurrentGame => self.start_game_translation(),
            UserAction::CancelGameTranslation => {
                self.cancel_game_translation();
                self.set_status_bi("已取消翻译", "Translation cancelled");
            }
            UserAction::SetTranslationViewMode(mode) => {
                self.records.translation_view_mode = mode;
            }
            UserAction::ExportTranslatedSgf(path) => self.export_translated_sgf(&path),
            UserAction::SetDojoUseDb(use_db) => self.set_dojo_use_db(use_db),
            UserAction::SetDojoDbFilter {
                pack_id,
                topic,
                page,
            } => self.set_dojo_db_filter(pack_id, topic, page),
            UserAction::OpenDbDojoProblem(dojo_id) => self.open_db_dojo_problem(dojo_id),
            UserAction::ImportPathsToDbDojo(paths) => self.import_paths_to_db_dojo(&paths),
            UserAction::StartDueDbDojoReview => self.start_due_db_dojo_review(),
            UserAction::SetDbFilterOpening(op) => {
                self.records.db_filter_opening = op;
                self.records.db_page = 0;
                self.refresh_db_games_only();
            }
            UserAction::SetDbPlayerStyleFilters {
                filter_white,
                era,
                std19_only,
            } => self.set_db_player_style_filters(filter_white, era, std19_only),
            UserAction::CalibrateDbStyleBaseline => self.calibrate_db_style_baseline(),
            UserAction::StartDbL2Backfill {
                player_id,
                limit,
                visits,
            } => self.start_db_l2_backfill(player_id, limit, visits),
            UserAction::StopDbL2Backfill => self.stop_db_l2_backfill(),
            UserAction::StartAdaptiveAssessment {
                start_kyu,
                question_count,
            } => self.start_adaptive_assessment(start_kyu, question_count),
            UserAction::SubmitAssessmentMove(coord) => self.submit_assessment_move(coord),
            UserAction::NextAssessmentItem => self.next_assessment_item(),
            UserAction::SkipAssessmentItem => self.skip_assessment_item(),
            UserAction::ExitAssessmentExam => self.exit_assessment_exam(false),
            UserAction::AddAssessmentWrongToDojo => self.add_assessment_wrong_to_dojo(),
            UserAction::SyncAssessmentToGlicko => self.sync_assessment_to_glicko(),
            UserAction::ToggleAssessmentCheckupGame(gid) => {
                self.toggle_assessment_checkup_game(gid);
            }
            UserAction::StartBatchGameCheckup {
                game_ids,
                player_name_hint,
                visits,
            } => self.start_batch_game_checkup(game_ids, player_name_hint, visits),
            UserAction::StopAssessmentScan => self.stop_assessment_scan(),
            UserAction::StartPlacementMatch {
                start_kyu,
                board_size,
                total_games,
            } => self.start_placement_match(start_kyu, board_size, total_games),
            UserAction::FinishPlacementRound(sc) => self.finish_placement_round(sc),
            UserAction::CancelPlacementMatch => self.cancel_placement_match(),
            UserAction::RequestAssessmentCoachDiagnosis => self.request_assessment_coach_diagnosis(),
            UserAction::SelectAssessmentReport(id) => self.select_assessment_report(&id),
            UserAction::UpdateAiStrategySettings { strategy, settings } => {
                if self.is_ogs_analysis_blocked() {
                    self.set_status(self.ogs_lock_message());
                    return;
                }
                let entry = self
                    .config
                    .ai
                    .strategies
                    .entry(strategy.clone())
                    .or_insert_with(|| serde_json::json!({}));
                if !entry.is_object() {
                    *entry = serde_json::json!({});
                }
                if let (Some(dst), Some(src)) = (entry.as_object_mut(), settings.as_object()) {
                    for (k, v) in src {
                        dst.insert(k.clone(), v.clone());
                    }
                }
                self.config.ui_state.ai_strategy = strategy;
                self.persist_config();
                self.bump_board();
            }
        }
    }

    /// In Play vs AI (exactly one AI side), Undo should land on the human's turn:
    /// keep stepping back while it is the AI's turn and we have not reached root.
    fn undo_extra_ai_moves(&mut self) {
        if self.mode != AppMode::Play {
            return;
        }
        let b_ai = self.game.player_info(kata_core::Color::Black).is_ai();
        let w_ai = self.game.player_info(kata_core::Color::White).is_ai();
        if b_ai == w_ai {
            return;
        }
        while self.game.current != self.game.tree.root
            && self.game.player_info(self.game.next_player()).is_ai()
        {
            self.game.undo(1);
        }
    }

    /// Move between sibling branches at the same depth (upstream
    /// `MoveTree.switch_branch`, movetree.py:121-132).
    fn switch_branch(&mut self, dir: i32) {
        let cur = self.game.current;
        let depth = self.game.tree.node(cur).depth;
        if depth == 0 {
            return;
        }
        // DFS order = the move tree's visual order.
        let mut stack = vec![self.game.tree.root];
        let mut same_depth: Vec<NodeId> = Vec::new();
        while let Some(nid) = stack.pop() {
            if self.game.tree.node(nid).depth == depth {
                same_depth.push(nid);
            }
            for &cid in self.game.tree.ordered_children(nid).iter().rev() {
                stack.push(cid);
            }
        }
        let Some(index) = same_depth.iter().position(|&n| n == cur) else {
            return;
        };
        let new_index = index as i32 + dir;
        if new_index < 0 || new_index as usize >= same_depth.len() {
            return;
        }
        let target = same_depth[new_index as usize];
        if self.game.set_current_node(target).is_ok() {
            self.set_status("");
        }
    }

    /// Collapse / expand the branch leading to `id` into a shortcut (upstream
    /// `toggle_selected_node_collapse`, movetree.py:107-119).
    fn toggle_collapse_branch(&mut self, id: NodeId) {
        let tree = &mut self.game.tree;
        if tree.node(id).shortcut_from.is_some() {
            tree.remove_shortcut(id);
            self.bump_board();
            return;
        }
        let Some(mut node) = tree.node(id).parent else {
            return;
        };
        // Walk up to the branching point (or root) that the shortcut folds.
        loop {
            let n = tree.node(node);
            if n.parent.is_none() || n.children.len() != 1 || n.shortcut_from.is_some() {
                break;
            }
            node = n.parent.expect("checked above");
        }
        tree.add_shortcut(node, id);
        self.bump_board();
    }

    /// AI-vs-AI selfplay until the game ends (`L`).
    pub(crate) fn selfplay_to_end(&mut self) {
        if self.is_ogs_analysis_blocked() {
            self.set_status(crate::controller::OGS_LOCK_MESSAGE);
            return;
        }
        self.selfplaying = true;
        if self.game.end_result().is_none() {
            self.request_ai_move(self.game.current);
        }
    }

    /// M10-04: in Play mode a human may not play faster than
    /// `timer/minimal_use` seconds (upstream badukpan.py:186-194 "move too
    /// fast"; the first move of a game is never blocked and a paused timer
    /// disables the gate, matching `not self.controls.timer.paused`).
    fn move_too_fast(&self) -> bool {
        let minimal_use = self.config.timer.minimal_use as f64;
        minimal_use > 0.0
            && !self.timer_paused
            && !self.in_isolated_board_mode()
            && self.mode == AppMode::Play
            && self.turn_start.is_some()
            && !self.game.player_info(self.game.next_player()).is_ai()
            && self.move_start_elapsed < minimal_use
    }

    /// Gate + feedback: returns true (status + boing) when the move must be
    /// rejected for coming too fast.
    fn reject_move_too_fast(&mut self) -> bool {
        if !self.move_too_fast() {
            return false;
        }
        // upstream: "Please use at least {num} seconds for your move"
        self.set_status_bi(
            format!("请思考 {} 秒再下棋", self.config.timer.minimal_use),
            format!("Please think at least {}s before moving", self.config.timer.minimal_use),
        );
        self.push_sound(SoundEffect::Boing);
        true
    }

    pub(crate) fn play_intersection(&mut self, coord: kata_core::Coord) {
        if self.reject_move_too_fast() {
            return;
        }
        self.clear_pending_ai();
        let player = self.game.next_player();
        let before_prisoners = self.game.board.prisoners_black + self.game.board.prisoners_white;
        match self.game.play(Move::play(player, coord.x, coord.y), false) {
            Ok(node) => {
                let after_prisoners =
                    self.game.board.prisoners_black + self.game.board.prisoners_white;
                self.push_sound(if after_prisoners > before_prisoners {
                    SoundEffect::Capture
                } else {
                    SoundEffect::Stone
                });
                self.after_move_played(node);
                // P0-6: a taught human's move must survive the auto-undo
                // verdict before the AI opponent takes its turn.
                let is_new_leaf = self.game.tree.ordered_children(node).is_empty();
                let is_taught = self.game.player_info(player).is_being_taught();
                if !is_taught {
                    if is_new_leaf {
                        self.maybe_trigger_ai_turn();
                    } else if self.mode == AppMode::Play
                        && !self.in_isolated_board_mode()
                        && !self.is_ogs_analysis_blocked()
                        && self.setup_position.is_none()
                        && self.game.end_result().is_none()
                        && self.game.player_info(self.game.next_player()).is_ai()
                    {
                        self.request_ai_move(node);
                    }
                } else if !is_new_leaf
                    && self.mode == AppMode::Play
                    && !self.in_isolated_board_mode()
                    && !self.is_ogs_analysis_blocked()
                    && self.setup_position.is_none()
                    && self.game.end_result().is_none()
                    && self.game.player_info(self.game.next_player()).is_ai()
                    && self.game.tree.node(node).analysis.is_complete()
                {
                    self.request_ai_move(node);
                }
            }
            Err(e) => self.set_status_bi(
                format!("非法落子: {e}"),
                format!("Illegal move: {e}"),
            ),
        }
    }

    fn toggle_mode(&mut self) {
        if self.mode == AppMode::Play && self.is_ogs_analysis_blocked() {
            self.set_status(crate::controller::OGS_LOCK_MESSAGE);
            return;
        }
        if self.dojo.board_mode {
            self.dojo.board_mode = false;
        }
        self.selfplaying = false;
        self.mode = match self.mode {
            AppMode::Play => AppMode::Analyze,
            AppMode::Analyze => AppMode::Play,
        };
        match self.mode {
            AppMode::Analyze => {
                self.analyze_current(false);
                if self.pondering {
                    self.request_ponder();
                }
            }
            AppMode::Play => {
                self.pondering = false;
                if let Some(engine) = &self.engine {
                    engine.stop_pondering();
                }
            }
        }
        self.bump_board();
        self.maybe_trigger_ai_turn();
    }

    fn analyze_extra(&mut self, kind: ExtraAnalysisKind) {
        if self.is_ogs_analysis_blocked() && !matches!(kind, ExtraAnalysisKind::Stop) {
            self.set_status(crate::controller::OGS_LOCK_MESSAGE);
            return;
        }
        match kind {
            ExtraAnalysisKind::Stop => self.stop_all_analysis(),
            ExtraAnalysisKind::ResetCurrent => self.reset_current_analysis(),
            ExtraAnalysisKind::Extra => self.analyze_extra_visits(),
            ExtraAnalysisKind::Equalize => self.analyze_equalize(),
            ExtraAnalysisKind::Sweep => self.analyze_sweep(),
            ExtraAnalysisKind::Alternative => self.analyze_alternatives(),
        }
        self.bump_board();
    }

    fn cycle_move_numbers(&mut self) {
        use crate::actions::MoveNumberMode;
        let (next_show, next_mode, zh, en) = if !self.show_move_numbers {
            (
                true,
                MoveNumberMode::Last(1),
                "手数显示：近 1 手",
                "Move numbers: last 1 move",
            )
        } else {
            match self.move_number_mode {
                MoveNumberMode::Last(1) => (
                    true,
                    MoveNumberMode::Last(5),
                    "手数显示：近 5 手",
                    "Move numbers: last 5 moves",
                ),
                MoveNumberMode::Last(5) => (
                    true,
                    MoveNumberMode::Last(10),
                    "手数显示：近 10 手",
                    "Move numbers: last 10 moves",
                ),
                MoveNumberMode::Last(10) => (
                    true,
                    MoveNumberMode::FromBranch,
                    "手数显示：从分支起",
                    "Move numbers: from branch",
                ),
                MoveNumberMode::FromBranch => (
                    true,
                    MoveNumberMode::All,
                    "手数显示：全部",
                    "Move numbers: all",
                ),
                _ => (
                    false,
                    MoveNumberMode::All,
                    "手数显示：已关闭",
                    "Move numbers: off",
                ),
            }
        };
        self.set_move_number_mode(next_show, next_mode);
        self.set_status_bi(zh, en);
    }

    fn toggle_overlay(&mut self, kind: OverlayKind) {
        if matches!(kind, OverlayKind::MoveNumbers) {
            self.cycle_move_numbers();
            return;
        }
        let ui = &mut self.config.ui_state;
        let overlays = match self.mode {
            AppMode::Play => &mut ui.play_overlays,
            AppMode::Analyze => &mut ui.analyze_overlays,
        };
        match kind {
            OverlayKind::Children => overlays.show_children = !overlays.show_children,
            OverlayKind::Eval => overlays.eval = !overlays.eval,
            OverlayKind::Hints => overlays.hints = !overlays.hints,
            OverlayKind::Policy => overlays.policy = !overlays.policy,
            OverlayKind::Ownership => overlays.ownership = !overlays.ownership,
            OverlayKind::Coordinates => self.show_coords = !self.show_coords,
            OverlayKind::MoveNumbers => unreachable!(),
        }
        // Saved overlay toggles must survive a restart (P0-9).
        self.persist_config();
        self.bump_board();
    }

    fn new_game(&mut self, params: NewGameParams) {
        self.cancel_coach();
        self.config.game.size = params.board_size.to_sgf();
        let is_ancient = matches!(params.ruleset, Ruleset::AncientArea);
        let komi = if is_ancient { 0.0 } else { params.komi };
        let handicap = if is_ancient { 0 } else { params.handicap };
        self.config.game.komi = komi;
        self.config.game.handicap = handicap;
        self.config.game.rules = params.ruleset.as_canonical_str();
        let mut game = Game::new(params.board_size, komi, params.ruleset, handicap);
        if is_ancient {
            // Ming/Qing ancient rules (座子制): Black NE/SW, White NW/SE,
            // White to play first, komi 0.0 (verified against RapaceGo app.js).
            let seats = kata_core::seat_stones(params.board_size);
            let root = game.tree.root;
            let size = game.tree.board_size;
            {
                let root_node = game.tree.node_mut(root);
                root_node.placements = seats.clone();
                for mv in &seats {
                    let key = if mv.player == kata_core::Color::Black {
                        "AB"
                    } else {
                        "AW"
                    };
                    root_node
                        .properties
                        .entry(key.to_string())
                        .or_default()
                        .push(mv.to_sgf(size));
                }
                root_node.set_property("PL", "W");
            }
            game.tree.initial_player = kata_core::Color::White;
            let mut rebuilt = kata_core::BoardState::new(size);
            let _ = rebuilt.rebuild_from_path(&game.tree, root);
            game.board = rebuilt;
            game.invalidate_board_cache();
        }
        apply_player_info(
            &mut game,
            kata_core::Color::Black,
            params.black_type,
            &params.black_subtype,
        );
        apply_player_info(
            &mut game,
            kata_core::Color::White,
            params.white_type,
            &params.white_subtype,
        );
        // Player names: mirror into the root `PB`/`PW` properties and
        // `players_info` (upstream NewGamePopup names, popups.py:293-296).
        // `None` keeps the `Game::new` defaults.
        for (color, name, key) in [
            (kata_core::Color::Black, params.black_name, "PB"),
            (kata_core::Color::White, params.white_name, "PW"),
        ] {
            if let Some(name) = name.filter(|n| !n.trim().is_empty()) {
                let root = game.tree.root;
                game.tree.node_mut(root).set_property(key, name.clone());
                game.player_info_mut(color).name = name;
            }
        }
        self.persist_config();
        self.collection.clear();
        self.start_game(game, None, AppMode::Play);
        self.records.active_name = None;
        self.records.active_db_game = None;
        self.records.active_editions.clear();
        self.records.last_l2_backfilled = None;
        self.records.db_edition_sig = None;
        self.records.active_translation = None;
        self.records.translation_view_mode = kata_db::TranslationViewMode::Original;
        self.cancel_game_translation();
        self.records.loaded_sig = None;
        self.maybe_trigger_ai_turn();
    }

    pub(crate) fn suspend_main_game_background(&mut self) {
        self.clear_pending_ai();
        self.selfplaying = false;
        if self.pondering {
            self.pondering = false;
            if let Some(engine) = &self.engine {
                engine.stop_pondering();
            }
        }
        self.animating_pv = None;
        self.pv_index = 0;
        self.pv_locked = false;
        self.teaching_loss_grid = None;
        self.setup_position = None;
    }

    /// Cleanly exit every transient/isolated board mode in strict order so the
    /// user's true main game is always restored before another mode enters or
    /// captures a snapshot.
    pub(crate) fn exit_all_isolated_modes(&mut self) {
        self.stop_auto_replay();
        self.stop_pv_animation();
        self.hover_coord = None;
        if self.guess.active {
            self.stop_guess_mode();
        }
        if self.assessment.board_exam_active {
            self.exit_assessment_exam(false);
        }
        if self.joseki.drill.is_some() {
            self.stop_joseki_drill();
        }
        if self.joseki.explore_mode {
            self.stop_joseki_explore();
        }
        if self.game.is_in_draft() {
            if let Some(engine) = &self.engine {
                engine.terminate_all();
            }
            self.queries_remaining = 0;
            self.force_overwrite_nodes.clear();
            let _ = self.game.exit_draft();
            self.after_board_change();
        }
        self.dojo.board_mode = false;
        self.edit.active = false;
        if self.game.insert_mode {
            let _ = self.game.toggle_insert_mode();
        }
    }

    pub(crate) fn start_game(
        &mut self,
        game: Game,
        sgf_filename: Option<std::path::PathBuf>,
        mode: AppMode,
    ) {
        self.suspend_main_game_background();
        self.mode = mode;
        self.rotation = 0;
        self.hover_coord = None;
        self.zoom_to_roi = false;
        self.stop_auto_replay();
        self.guess = crate::controller::GuessState::default();
        if let Some((qid, _, _, _)) = self.assessment.pending_choice_query.take()
            && let Some(engine) = &self.engine
        {
            engine.terminate_query(&qid);
        }
        self.assessment.board_exam_active = false;
        self.assessment.current_item = None;
        self.assessment.cat = None;
        self.assessment.item_started_at = None;
        if !self.assessment.placement_active {
            self.assessment.saved_game_snapshot = None;
        }
        self.stop_pv_animation();
        self.cross_check.epoch = self.cross_check.epoch.wrapping_add(1);
        self.cross_check.running = false;
        self.cross_check.pending_job = None;
        self.cross_check.node_id = None;
        self.cross_check.winrate = None;
        self.cross_check.score_lead = None;
        self.cross_check.top_moves.clear();
        self.cross_check.error = None;
        // Reset in-flight coach state when replacing the active game.
        self.cancel_coach();
        // Reset the turn timer / play clocks / pause state.
        self.turn_start = None;
        self.move_start_elapsed = 0.0;
        self.timer_paused = false;
        self.reset_clocks();
        self.force_overwrite_nodes.clear();
        self.rating.campaign_ai_kyu_override = None;
        self.rating.campaign_human_profile_override = None;
        self.clear_progressive_hint();
        self.joseki.drill = None;
        self.joseki.drill_entered_draft = false;
        self.joseki.drill_hint_coord = None;
        self.joseki.explore_mode = false;
        self.joseki.explore_entered_draft = false;
        self.joseki.explore_title.clear();
        self.dojo.board_mode = false;
        self.edit.active = false;
        self.edit.clear_history();
        self.edit.history_rev = self.edit.history_rev.wrapping_add(1);
        self.records.active_name = None;
        self.records.active_db_game = None;
        self.records.active_editions.clear();
        self.records.last_l2_backfilled = None;
        self.records.db_edition_sig = None;
        self.records.active_translation = None;
        self.records.translation_view_mode = kata_db::TranslationViewMode::Original;
        self.cancel_game_translation();
        self.records.loaded_sig = None;
        self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
        self.game = game;
        self.refresh_joseki();
        self.game.sgf_filename = sgf_filename;
        if let Some(engine) = &self.engine {
            engine.on_new_game();
        }
        self.bump_board();
    }

    pub(crate) fn start_guided_teaching_game(&mut self, board_size: u8, kyu_rank: f64) {
        let size = kata_core::BoardSize::square(board_size.clamp(9, 19));
        let mut game = Game::new(size, 7.5, Ruleset::Chinese, 0);
        {
            let black = game.player_info_mut(kata_core::Color::Black);
            black.player_type = kata_core::PlayerType::Human;
            black.subtype = "game:teach".to_string();
        }
        {
            let white = game.player_info_mut(kata_core::Color::White);
            white.player_type = kata_core::PlayerType::Ai;
            white.subtype = "ai:p:rank".to_string();
        }
        self.config.ui_state.play_overlays.eval = true;
        self.config.ui_state.play_overlays.hints = true;
        self.start_game(game, None, AppMode::Play);
        // Set after `start_game` (which clears campaign overrides) so persisted `config.ai` stays untouched.
        self.rating.campaign_ai_kyu_override = Some(kyu_rank);
        self.set_status_bi(
            format!("已开启 {board_size} 路教学指导棋（恶手自动撤回，按 H 获取三阶提示）"),
            format!("Started {board_size}x{board_size} guided teaching game (auto-undo blunders, H for hints)"),
        );
    }

    pub fn load_sgf_file(&mut self, path: &Path) -> Result<(), kata_core::CoreError> {
        // M4-03: the plain action consumes the persisted load options.
        let fast = self.config.general.load_fast_analysis;
        let rewind = self.config.general.load_sgf_rewind;
        self.load_sgf_file_with_options(path, fast, rewind)
    }

    /// M3-09/M9-26/M10-26: load a game file with explicit options. Parsing is
    /// delegated to kata-core's extension-dispatching loader (encoding
    /// detection for SGF, dedicated `.ngf`/`.gib` parsers) with the
    /// configured ruleset as the default when the file carries none (upstream
    /// `parse_game_file` + `load_sgf_file`).
    pub fn load_sgf_file_with_options(
        &mut self,
        path: &Path,
        fast: bool,
        rewind: bool,
    ) -> Result<(), kata_core::CoreError> {
        let is_sgf = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("sgf"));
        let fname = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("SGF")
            .to_string();
        let (tree, multi_games) = if is_sgf {
            let bytes = std::fs::read(path)?;
            let text = kata_core::sgf::decode_sgf_bytes(&bytes);
            let split: Vec<String> = kata_core::sgf::patch::split_root_trees(&text)
                .into_iter()
                .map(str::to_string)
                .collect();
            if split.len() > 1 {
                let first = kata_core::parse_sgf_with_default_ruleset(
                    &split[0],
                    self.config.game.ruleset(),
                )?;
                (first, split)
            } else {
                let t = kata_core::parse_sgf_with_default_ruleset(
                    &text,
                    self.config.game.ruleset(),
                )?;
                (t, Vec::new())
            }
        } else {
            let t = kata_core::sgf::formats::parse_game_file_with_default_ruleset(
                path,
                self.config.game.ruleset(),
            )?;
            (t, Vec::new())
        };
        // Detach source path on multi-game SGFs so Ctrl+S cannot silently
        // overwrite the whole collection with a single game tree.
        let sgf_path = if multi_games.len() > 1 {
            None
        } else {
            Some(path.to_path_buf())
        };
        let game = Game::from_tree(tree, sgf_path.clone())?;
        self.start_game(game, sgf_path, AppMode::Analyze);
        if multi_games.len() > 1 {
            self.collection = crate::controller::GameCollectionState {
                sgf_games: multi_games,
                db_game_ids: Vec::new(),
                source_label: fname.clone(),
                index: 0,
            };
        } else {
            self.collection.clear();
        }
        self.records.active_name = None;
        self.records.active_db_game = None;
        self.records.active_editions.clear();
        self.records.last_l2_backfilled = None;
        self.records.db_edition_sig = None;
        self.records.active_translation = None;
        self.records.translation_view_mode = kata_db::TranslationViewMode::Original;
        self.cancel_game_translation();
        self.records.loaded_sig = None;
        self.after_sgf_load_impl(fast, rewind);
        let cur_move = self.game.tree.node(self.game.current).depth;
        let total_moves = self.game.tree.line_end_depth(self.game.current);
        if self.collection.is_multi() {
            let n = self.collection.len();
            self.set_status_bi(
                format!("已载入棋谱合集：{fname}（第 1/{n} 局 · 第 {cur_move}/{total_moves} 手）"),
                format!("Loaded collection: {fname} (game 1/{n} · move {cur_move}/{total_moves})"),
            );
        } else {
            self.set_status_bi(
                format!("已载入棋谱：{fname}（第 {cur_move}/{total_moves} 手）"),
                format!("Loaded game: {fname} (move {cur_move}/{total_moves})"),
            );
        }
        // Remember the folder for the next load (upstream readfile callback,
        // __main__.py:611-614).
        if let Some(parent) = path.parent() {
            let parent = parent.to_string_lossy().into_owned();
            if self.config.general.sgf_load != parent && !parent.is_empty() {
                self.config.general.sgf_load = parent;
                self.persist_config();
            }
        }
        Ok(())
    }

    pub fn load_sgf_content(&mut self, content: &str) -> Result<(), kata_core::CoreError> {
        let split: Vec<String> = kata_core::sgf::patch::split_root_trees(content)
            .into_iter()
            .map(str::to_string)
            .collect();
        let tree = if split.len() > 1 {
            kata_core::parse_sgf_with_default_ruleset(&split[0], self.config.game.ruleset())?
        } else {
            kata_core::parse_sgf(content)?
        };
        let game = Game::from_tree(tree, None)?;
        self.start_game(game, None, AppMode::Analyze);
        if split.len() > 1 {
            self.collection = crate::controller::GameCollectionState {
                sgf_games: split,
                db_game_ids: Vec::new(),
                source_label: "SGF".into(),
                index: 0,
            };
        } else {
            self.collection.clear();
        }
        self.records.active_name = None;
        self.records.active_db_game = None;
        self.records.active_editions.clear();
        self.records.last_l2_backfilled = None;
        self.records.db_edition_sig = None;
        self.records.active_translation = None;
        self.records.translation_view_mode = kata_db::TranslationViewMode::Original;
        self.cancel_game_translation();
        self.records.loaded_sig = None;
        self.after_sgf_load();
        Ok(())
    }

    /// Shared SGF post-load: decode stored `KT` analysis payloads, restore the
    /// root player metadata (`PB`/`PW`/`BR`/`WR`), honor the rewind option,
    /// then queue whole-game analysis for anything still missing.
    fn after_sgf_load(&mut self) {
        let fast = self.config.general.load_fast_analysis;
        let rewind = self.config.general.load_sgf_rewind;
        self.after_sgf_load_impl(fast, rewind);
    }

    pub(crate) fn after_sgf_load_impl_pub(&mut self, fast: bool, rewind: bool) {
        self.after_sgf_load_impl(fast, rewind);
    }

    fn after_sgf_load_impl(&mut self, fast: bool, rewind: bool) {
        // 1. Decode embedded analysis (KT properties) node by node.
        for node in self.game.tree.nodes_in_tree() {
            self.game.tree.load_sgf_analysis(node);
        }
        self.tree_analysis_rev = self.tree_analysis_rev.wrapping_add(1);
        // 2. Root player names / ranks.
        let root = self.game.tree.root;
        let (pb, pw, br, wr) = {
            let node = self.game.tree.node(root);
            (
                node.get_property("PB").map(str::to_string),
                node.get_property("PW").map(str::to_string),
                node.get_property("BR").map(str::to_string),
                node.get_property("WR").map(str::to_string),
            )
        };
        for (color, name, rank) in [
            (kata_core::Color::Black, pb, br),
            (kata_core::Color::White, pw, wr),
        ] {
            let info = self.game.player_info_mut(color);
            if let Some(name) = name.filter(|n| !n.trim().is_empty()) {
                info.name = name;
            }
            if let Some(rank) = rank.filter(|r| !r.trim().is_empty()) {
                info.sgf_rank = Some(rank);
            }
        }
        // 3. Honor `rewind` (`load_sgf_rewind`, default `false`). Setup-problem
        // SGFs (root `AB`+`AW` without `HA >= 2`) stay at root so the initial
        // puzzle diagram is shown without spoiling the answer; normal/handicap
        // games jump to the end of the main line.
        if rewind || self.game.tree.is_setup_problem() {
            let root = self.game.tree.root;
            let _ = self.game.set_current_node(root);
        } else {
            self.game.redo(usize::MAX);
        }
        self.zoom_to_roi = crate::board_geometry::parse_sgf_view_region(
            self.game.tree.node(self.game.current),
            self.game.tree.board_size,
        )
        .is_some()
            || crate::board_geometry::parse_sgf_view_region(
                self.game.tree.node(self.game.tree.root),
                self.game.tree.board_size,
            )
            .is_some();
        self.after_board_change();
        // 4. Analyze everything the SGF did not carry.
        self.analyze_all_nodes(fast, false);
    }

    /// SGF write options derived from the trainer config (shared by save,
    /// copy-SGF and the contribute spectator saves).
    pub(crate) fn sgf_save_options(&self) -> SgfSaveOptions {
        SgfSaveOptions {
            save_comments_player: [true, true],
            save_comments_class: self.config.trainer.save_feedback.clone(),
            eval_thresholds: self.config.trainer.eval_thresholds.clone(),
            save_analysis: self.config.trainer.save_analysis,
            save_marks: self.config.trainer.save_marks,
        }
    }

    pub fn save_sgf(&mut self, path: &Path) -> Result<(), kata_core::CoreError> {
        let opts = self.sgf_save_options();
        self.game.write_sgf(path, &opts)
    }

    /// Current game serialized as SGF text (for "copy SGF").
    pub fn sgf_string(&self) -> String {
        let opts = self.sgf_save_options();
        kata_core::serialize_sgf(&self.game.tree, &opts)
    }

    /// M1-23/M7-11: attach the tsumego frame as a SETUP CHILD of the current
    /// node in the SAME tree (upstream `GameNode(parent=current_node,
    /// properties={AB, AW})` "this inserts", tsumego_frame.py:19-21 +
    /// `_do_tsumego_frame`, __main__.py:556-578) — the original record stays
    /// navigable below the new branch.
    fn apply_tsumego_frame(&mut self, ko: bool, margin: i32) {
        // Upstream refuses structural tree changes while insert mode is
        // mid-flight (`set_current_node` blocks navigation with "finish
        // inserting before navigating", game.py:470-474) — the frame would be
        // grafted into the half-inserted line.
        if self.game.insert_mode {
            self.set_status_bi(
                "请先完成插入模式再生成死活题框架",
                "Finish insert mode before applying a tsumego frame",
            );
            return;
        }
        let result = match tsumego_frame_nodes(&self.game, ko, margin) {
            Ok(result) => result,
            Err(e) => {
                self.set_status_bi(
                    format!("死活题框架失败: {e}"),
                    format!("Tsumego frame failed: {e}"),
                );
                return;
            }
        };
        let parent = self.game.current;
        let size = self.game.tree.board_size;
        // Build the setup-only child (no move): placements + AB/AW + PL.
        let child_id = kata_core::NodeId(self.game.tree.nodes.len());
        let depth = self.game.tree.node(parent).depth + 1;
        let mut child = kata_core::GameNode::new(child_id, Some(parent), depth);
        child.placements = result.placements.clone();
        for mv in &result.placements {
            let key = if mv.player == kata_core::Color::Black {
                "AB"
            } else {
                "AW"
            };
            // SGF AB/AW are multi-valued: APPEND per stone instead of
            // overwriting, so two placements of the same color both survive
            // serialization (upstream passes a list per property).
            child
                .properties
                .entry(key.to_string())
                .or_default()
                .push(mv.to_sgf(size));
        }
        child.set_property("PL", result.next_player.as_str());
        self.game.tree.nodes.push(child);
        self.game.tree.nodes[parent.0].children.push(child_id);
        // The structural mutation invalidates cached board snapshots; then
        // navigate onto the frame (full board rebuild applies the placements).
        self.game.invalidate_board_cache();
        if let Err(e) = self.game.set_current_node(child_id) {
            self.set_status(format!("死活题框架失败: {e}"));
            return;
        }
        self.game.region_of_interest = result.analysis_region;
        if self.mode != AppMode::Analyze {
            self.mode = AppMode::Analyze;
        }
        self.analyze_current(false);
        self.after_board_change();
        self.set_status_bi(
            "死活题框架已附加（原棋谱保留，ROI 已限定）",
            "Tsumego frame attached (original record kept; ROI set)",
        );
        self.bump_board();
    }

    /// M5-46: settings that only change query parameters are applied live via
    /// `update_settings` — no engine restart (upstream popups.py:885-902:
    /// changes outside `{max_visits, fast_visits, max_time, enable_ownership,
    /// wide_root_noise}` trigger `restart_engine`).
    fn update_engine_config(&mut self, config: kata_core::EngineConfig) {
        let hot_update = engine_config_hot_update(&self.config.engine, &config);
        self.config.engine = config;
        if !hot_update {
            self.eigen_fallback_attempted = false;
        }
        self.persist_config();
        if hot_update {
            if let Some(engine) = &self.engine {
                engine.update_settings(&self.config.engine);
            }
            self.set_status_bi("引擎设置已更新", "Engine settings updated");
            return;
        }
        self.engine_missing_prompt_suppressed = false;
        self.teardown_engine();
        if self.ensure_engine() {
            self.set_status_bi(
                "引擎配置已更新并重启",
                "Engine config updated and restarted",
            );
            self.analyze_current(true);
        }
    }

    /// M8-30: play a PV onto the board move by move (middle-click on an
    /// animated PV; upstream badukpan.py:124-132). `ignore_ko` because a PV
    /// may legitimately borrow a ko; stop at the first illegal move.
    fn play_pv_sequence(&mut self, moves: Vec<Move>) {
        self.clear_pending_ai();
        self.stop_pv_animation();
        self.teaching_loss_grid = None;
        for mv in moves {
            match self.game.play(mv, true) {
                Ok(child) => {
                    self.turn_start = Some(std::time::Instant::now());
                    self.move_start_elapsed = 0.0;
                    self.analyze_node(child, true, PRIORITY_DEFAULT);
                }
                Err(_) => break,
            }
        }
        self.after_board_change();
        self.bump_board();
    }

    /// M9-12: edit the rules of the running game in place (upstream editgame
    /// mode of the new-game popup, popups.py:378-392). Only `RU`/`KM` changes
    /// trigger re-analysis of the entire game; handicap is written as the
    /// `HA` property but stones are NOT re-placed (upstream editgame never
    /// re-places them).
    fn edit_game_rules(
        &mut self,
        komi: f64,
        handicap: u8,
        ruleset: Ruleset,
        black_name: String,
        white_name: String,
        clear_cache: bool,
    ) {
        let root = self.game.tree.root;
        let mut changed = false;
        // KM — the root property AND the tree's effective komi must move
        // together: engine queries and scoring read `tree.komi`.
        let old_komi = self
            .game
            .tree
            .node(root)
            .get_property("KM")
            .and_then(|v| v.trim().parse::<f64>().ok());
        if old_komi != Some(komi) {
            changed = true;
            self.game
                .tree
                .node_mut(root)
                .set_property("KM", komi.to_string());
            self.game.tree.komi = komi;
        }
        // RU
        let new_ru = ruleset.as_canonical_str();
        let old_ru = self
            .game
            .tree
            .node(root)
            .get_property("RU")
            .map(Ruleset::parse)
            .map(|r| r.as_canonical_str());
        if old_ru.as_deref() != Some(new_ru.as_str()) {
            changed = true;
            self.game
                .tree
                .node_mut(root)
                .set_property("RU", new_ru.clone());
            self.game.tree.ruleset = ruleset;
        }
        // HA (property only; upstream editgame does not re-place stones).
        // Resetting to 0 is allowed: it clears the property entirely. A
        // missing HA property counts as handicap 0, so re-editing 0 onto a
        // property-less root is a no-op.
        let old_ha = self
            .game
            .tree
            .node(root)
            .get_property("HA")
            .and_then(|v| v.trim().parse::<u8>().ok())
            .unwrap_or(0);
        if old_ha != handicap {
            changed = true;
            if handicap > 0 {
                self.game
                    .tree
                    .node_mut(root)
                    .set_property("HA", handicap.to_string());
            } else {
                self.game.tree.node_mut(root).properties.remove("HA");
            }
        }
        // Player names: mirror into the root `PB`/`PW` properties — an empty
        // name CLEARS them (upstream `set_property` / `clear_property`,
        // popups.py:293-296). Name-only edits never trigger re-analysis.
        for (color, name, key) in [
            (kata_core::Color::Black, black_name, "PB"),
            (kata_core::Color::White, white_name, "PW"),
        ] {
            let trimmed = name.trim().to_string();
            self.game.player_info_mut(color).name = trimmed.clone();
            let root_node = self.game.tree.node_mut(root);
            if trimmed.is_empty() {
                root_node.properties.remove(key);
            } else {
                root_node.set_property(key, trimmed);
            }
        }
        // The clear-cache preference persists (it drives future engine
        // rebuilds, not just this one).
        if self.config.game.clear_cache != clear_cache {
            self.config.game.clear_cache = clear_cache;
            self.persist_config();
        }
        self.bump_board();
        if !changed && !clear_cache {
            return;
        }
        if clear_cache {
            // Full engine rebuild, same as RestartEngine (clears KataGo's
            // cached trees for the old rules).
            self.teardown_engine();
            if self.ensure_engine() {
                self.set_status_bi(
                    "规则已修改，引擎已重建",
                    "Rules updated; engine rebuilt",
                );
                self.analyze_all_nodes(false, true);
            }
        } else {
            // Rules changed: every stored analysis is stale under the new
            // rules, so re-queue ALL nodes (upstream `engine.on_new_game()`
            // bumps the generation to discard in-flight old-rules results,
            // then `analyze_all_nodes` with even-if-present, popups.py:389-392).
            if let Some(engine) = &self.engine {
                engine.on_new_game();
            }
            self.set_status_bi(
                "规则已修改，重新分析整局",
                "Rules updated; re-analyzing full game",
            );
            self.analyze_all_nodes(false, true);
        }
    }

    /// M2-19/M7-14: start generating a position by AI self-play
    /// (upstream `selfplay-setup` → `Game.selfplay`, game.py:690-780).
    fn start_setup_position(&mut self, until_move: usize, target_b_advantage: f64) {
        if self.is_ogs_analysis_blocked() {
            self.set_status(crate::controller::OGS_LOCK_MESSAGE);
            return;
        }
        // Any pending AI move from the previous interaction is superseded.
        self.clear_pending_ai();
        let node = self.game.current;
        // Upstream reads `cn.score` straight off the node: an absent analysis
        // contributes 0.0 (game.py:732 `cn.score` → None arithmetic aside, the
        // frozen kata-ai helper takes f64).
        let anchor_score = self.game.tree.node(node).analysis.score().unwrap_or(0.0);
        let anchor_depth = self.game.tree.node(node).depth;
        self.setup_position = Some(SetupPositionState {
            anchor: node,
            anchor_depth,
            anchor_score,
            until_move,
            target_b_advantage,
            current: node,
        });
        self.set_status(format!(
            "由AI自我对弈产生对局：{anchor_depth}/{until_move}手完成。"
        ));
        // No engine available: the run cannot start — do not leave a stale
        // setup state driving later analysis events.
        if !self.setup_position_query(node) {
            self.setup_position = None;
        }
    }

    /// One setup-position analysis request (upstream
    /// `request_analysis_for_node`, game.py:703-712): fast analysis with a
    /// visit floor of `max(25, fast_visits)` and `wideRootNoise=0.03`.
    pub(crate) fn setup_position_query(&mut self, node: NodeId) -> bool {
        let mut opts = self.base_options(true);
        opts.visits = Some(std::cmp::max(25, self.config.engine.fast_visits));
        opts.priority = PRIORITY_DEFAULT;
        opts.extra_settings
            .insert("wideRootNoise".to_string(), serde_json::json!(0.03));
        self.request_node_analysis(node, opts)
    }

    /// Tear the analysis engine down completely (shared by RestartEngine,
    /// settings rebuilds, edit-game-rules cache clears and the contribute
    /// takeover): stop pondering, drop the engine object and every pending
    /// AI query, ZERO the in-flight query counter (no `QueriesRemaining`
    /// event will ever arrive from a dead engine — the status bar would show
    /// a stale count), cancel a running setup-position self-play, and mark
    /// the engine stopped.
    pub(crate) fn teardown_engine(&mut self) {
        self.stop_db_l2_backfill();
        if let Some(engine) = &self.engine {
            engine.shutdown();
        }
        self.engine_instance_epoch = self.engine_instance_epoch.wrapping_add(1);
        self.dojo.pending_queries.clear();
        self.dojo.judging = false;
        self.joseki.pending_health_queries.clear();
        self.joseki.health_checking = false;
        self.engine = None;
        self.pondering = false;
        self.selfplaying = false;
        self.coach.waiting_for_review_before_batch = false;
        self.clear_pending_ai();
        self.queries_remaining = 0;
        self.setup_position = None;
        self.force_overwrite_nodes.clear();
        self.animating_pv = None;
        self.pv_index = 0;
        self.pv_locked = false;
        self.teaching_loss_grid = None;
        self.engine_status = EngineStatus::Stopped;
        self.engine_log.push(
            crate::controller::EngineLogCategory::Info,
            "Engine stopped / torn down",
            None,
        );
    }
}

/// M5-46: true when only query-parameter settings differ between `old` and
/// `new` — the engine object can be reconfigured in place (upstream
/// `ignore = {max_visits, fast_visits, max_time, enable_ownership,
/// wide_root_noise}`, popups.py:888-902).
fn engine_config_hot_update(old: &kata_core::EngineConfig, new: &kata_core::EngineConfig) -> bool {
    old.backend == new.backend
        && old.katago == new.katago
        && old.altcommand == new.altcommand
        && old.remote_url == new.remote_url
        && old.model == new.model
        && old.humanlike_model == new.humanlike_model
        && old.config == new.config
        && old.allow_recovery == new.allow_recovery
        && old.extra == new.extra
}

fn blocked_during_guess_mode(action: &UserAction) -> bool {
    matches!(
        action,
        UserAction::PlayIntersection(_)
            | UserAction::Pass
            | UserAction::Resign
            | UserAction::Undo(_)
            | UserAction::Redo(_)
            | UserAction::UndoToBranch
            | UserAction::UndoToMainBranch
            | UserAction::JumpToNode(_)
            | UserAction::SwitchBranch(_)
            | UserAction::ToggleCollapseBranch(_)
            | UserAction::PrevMistake
            | UserAction::NextMistake
            | UserAction::PrevBlunder
            | UserAction::NextBlunder
            | UserAction::MakeMainline(_)
            | UserAction::DeleteBranch(_)
            | UserAction::UndoDeleteBranch
            | UserAction::PruneBranch(_)
            | UserAction::JumpToMoveNumber(_)
            | UserAction::JumpToStoneMove(_)
            | UserAction::JumpNote(_)
            | UserAction::JumpBookmark(_)
            | UserAction::ToggleAutoReplay
            | UserAction::SwitchCollectionGame(_)
            | UserAction::SelectCollectionGame(_)
            | UserAction::RequestAiMove
            | UserAction::SelfplayToEnd
            | UserAction::TogglePonder
            | UserAction::AnalyzeExtra(_)
            | UserAction::ReAnalyzeGame { .. }
            | UserAction::TogglePvLock
            | UserAction::PlayLockedPv
            | UserAction::PlayPvSequence(_)
            | UserAction::RequestCrossCheck(_)
            | UserAction::RequestTerminalScore
            | UserAction::RequestProgressiveHint
            | UserAction::ExplainCurrentMove
            | UserAction::ExplainTopPicks
            | UserAction::ExplainGameSummary
            | UserAction::ExplainDraftComparison
            | UserAction::ExplainContextSmart
            | UserAction::ExplainJosekiContext
            | UserAction::RequestBatchCoach
            | UserAction::ToggleDraftMode
            | UserAction::ToggleInsertMode
            | UserAction::ToggleEditMode
            | UserAction::SetEditMode(true)
            | UserAction::SetDojoBoardMode(true)
    )
}

fn blocked_during_dojo_board(action: &UserAction) -> bool {
    matches!(
        action,
        UserAction::Pass
            | UserAction::Resign
            | UserAction::Undo(_)
            | UserAction::Redo(_)
            | UserAction::SwitchBranch(_)
            | UserAction::ToggleCollapseBranch(_)
            | UserAction::UndoToBranch
            | UserAction::UndoToMainBranch
            | UserAction::JumpToNode(_)
            | UserAction::PrevMistake
            | UserAction::NextMistake
            | UserAction::PrevBlunder
            | UserAction::NextBlunder
            | UserAction::MakeMainline(_)
            | UserAction::DeleteBranch(_)
            | UserAction::UndoDeleteBranch
            | UserAction::PruneBranch(_)
            | UserAction::RequestAiMove
            | UserAction::SelfplayToEnd
            | UserAction::TogglePonder
            | UserAction::ReAnalyzeGame { .. }
            | UserAction::SelectRoi(_)
            | UserAction::ToggleInsertMode
            | UserAction::ToggleEditMode
            | UserAction::SetEditMode(true)
            | UserAction::ToggleMode
            | UserAction::PlayPvSequence(_)
            | UserAction::RequestTerminalScore
            | UserAction::RequestProgressiveHint
            | UserAction::ApplyTsumegoFrame { .. }
            | UserAction::SetupPosition { .. }
            | UserAction::RequestBatchCoach
    ) || matches!(
        action,
        UserAction::AnalyzeExtra(kind) if !matches!(kind, ExtraAnalysisKind::Stop)
    )
}

fn blocked_during_joseki_drill(action: &UserAction) -> bool {
    matches!(
        action,
        UserAction::Pass
            | UserAction::Resign
            | UserAction::Undo(_)
            | UserAction::Redo(_)
            | UserAction::SwitchBranch(_)
            | UserAction::ToggleCollapseBranch(_)
            | UserAction::UndoToBranch
            | UserAction::UndoToMainBranch
            | UserAction::JumpToNode(_)
            | UserAction::PrevMistake
            | UserAction::NextMistake
            | UserAction::PrevBlunder
            | UserAction::NextBlunder
            | UserAction::MakeMainline(_)
            | UserAction::DeleteBranch(_)
            | UserAction::UndoDeleteBranch
            | UserAction::PruneBranch(_)
            | UserAction::RequestAiMove
            | UserAction::SelfplayToEnd
            | UserAction::TogglePonder
            | UserAction::ReAnalyzeGame { .. }
            | UserAction::SelectRoi(_)
            | UserAction::ToggleInsertMode
            | UserAction::ToggleEditMode
            | UserAction::SetEditMode(true)
            | UserAction::ToggleMode
            | UserAction::PlayPvSequence(_)
            | UserAction::RequestTerminalScore
            | UserAction::RequestProgressiveHint
            | UserAction::ApplyTsumegoFrame { .. }
            | UserAction::SetupPosition { .. }
            | UserAction::RequestBatchCoach
    ) || matches!(
        action,
        UserAction::AnalyzeExtra(kind) if !matches!(kind, ExtraAnalysisKind::Stop)
    )
}

fn blocked_during_edit(action: &UserAction) -> bool {
    matches!(
        action,
        UserAction::Pass
            | UserAction::Resign
            | UserAction::RequestAiMove
            | UserAction::SelfplayToEnd
            | UserAction::TogglePonder
            | UserAction::ToggleMode
            | UserAction::ReAnalyzeGame { .. }
            | UserAction::SelectRoi(_)
            | UserAction::ToggleInsertMode
            | UserAction::PlayPvSequence(_)
            | UserAction::RequestTerminalScore
            | UserAction::RequestProgressiveHint
            | UserAction::ApplyTsumegoFrame { .. }
            | UserAction::SetupPosition { .. }
            | UserAction::RequestBatchCoach
    ) || matches!(
        action,
        UserAction::AnalyzeExtra(kind) if !matches!(kind, ExtraAnalysisKind::Stop)
    )
}

/// M5-55: actions allowed while the contribute GUI lock is engaged
/// (upstream message whitelist `katago_contribute / redo / undo /
/// update_state / save_game / find_mistake` plus view-only toggles).
fn allowed_during_contribute(action: &UserAction) -> bool {
    matches!(
        action,
        UserAction::StopContribute
            | UserAction::ToggleContributePause
            | UserAction::SetEditMode(false)
            | UserAction::Undo(_)
            | UserAction::Redo(_)
            | UserAction::JumpToNode(_)
            | UserAction::PrevMistake
            | UserAction::NextMistake
            | UserAction::RotateBoard
            | UserAction::FlipBoard180
            | UserAction::TogglePvLock
            | UserAction::CycleCandidateMaxCount
            | UserAction::CycleCandidateLossFilter
            | UserAction::CycleTopMoveDisplayPreset
            | UserAction::ToggleRoiZoom
            | UserAction::ClearCrossCheck
            | UserAction::ToggleOverlay(_)
            | UserAction::ToggleDarkMode
            | UserAction::ToggleStoneSound
            | UserAction::SetNote(_)
            | UserAction::SaveSgf(_)
    )
}
