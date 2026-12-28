//! The right resizable studio panel: side-by-side player cards, the
//! horizontal move tree strip, the dual-curve graph, the stats strip and the
//! Info | Candidates | Notes tab card. Compact enough that everything shows
//! at 1360x860 without scrolling away.

use cpui::{Color, Style, Ui};
use kata_core::Lang;

use crate::actions::UserAction;
use crate::app::AppUiState;
use crate::controller::AppController;
use crate::cpui_compat::{badge_pill, format_clock, panel_card_style, stat_card};
use crate::i18n::tr;
use crate::view_model::InfoViewModel;

/// The right studio panel (resizable 340..480px from the app shell).
pub fn studio_panel(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    ui.container(panel_card_style(&t).w_fill().h_fill().p(8).gap(6)).children(|ui| {
        ui.scroll().w_fill().h_fill().gap(6).children(|ui| {
            // 1. Side-by-side player cards.
            ui.row().w_fill().gap(6).children(|ui| {
                player_card(ui, ctrl, kata_core::Color::Black);
                player_card(ui, ctrl, kata_core::Color::White);
            });
            // 2. Horizontal interactive move tree.
            let tree_vm = crate::view_model::MoveTreeViewModel::build(ctrl);
            crate::views::movetree::declare(ui, ctrl, tree_vm, &mut state.tree);
            // 3. Dual-curve graph.
            let graph_vm = crate::view_model::GraphViewModel::build(ctrl);
            crate::views::graph::declare(ui, ctrl, graph_vm, &mut state.graph);
            // 4. Stats strip.
            stats_strip(ui, ctrl);
            // 5. Info / Candidates / Notes tabs.
            tabbed_card(ui, ctrl, state);
        });
    });
}

fn player_card(ui: &mut Ui<'_>, ctrl: &mut AppController, color: kata_core::Color) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    let active = ctrl.game.next_player() == color;
    let card = Style::column()
        .w_fill()
        .p(6)
        .gap(4)
        .bg(if active {
            t.accent.alpha(0.10)
        } else {
            t.muted
        })
        .border(1, if active { t.accent } else { t.border })
        .rounded(t.radius);
    ui.container(card).children(|ui| {
        ui.row().gap(4).children(|ui| {
            let stone = match color {
                kata_core::Color::Black => Color::hex(0x1A1A1E),
                kata_core::Color::White => Color::hex(0xF4F2EC),
            };
            let ring = if active { t.accent } else { t.border_strong };
            ui.canvas(16, 16).pointer_events_none().paint(move |p| {
                p.circle((8.0, 8.0), 6.5, 1.8, ring);
                p.circle((8.0, 8.0), 5.0, 1.0, stone);
            });
            ui.text(if color == kata_core::Color::Black {
                tr(lang, "黑方", "Black")
            } else {
                tr(lang, "白方", "White")
            })
            .text_sm()
            .font_semibold();
            let info = ctrl.game.player_info(color).clone();
            let kind_label = if info.is_being_taught() {
                tr(lang, "教学", "Teaching")
            } else if info.is_ai() {
                tr(lang, "AI", "AI")
            } else {
                tr(lang, "人类", "Human")
            };
            badge_pill(ui, &kind_label, t.muted_foreground, t.foreground);
        });
        ui.row().gap(4).children(|ui| {
            ui.text(ctrl.player_rank_label(color)).text_sm().muted();
            ui.spacer();
            ui.text(format!(
                "{} {}",
                tr(lang, "提子", "Captures"),
                prisoners_of(ctrl, color)
            ))
            .text_sm()
            .muted();
        });
        // Type switch (dispatches player updates).
        let current_info = ctrl.game.player_info(color).clone();
        let mut kind = kind_of(ctrl, color);
        let changed = ui.segmented(&mut kind).small().w_fill().children(|group| {
            group.item(0, tr(lang, "人类", "Human"));
            group.item(1, tr(lang, "教学", "Teach"));
            group.item(2, "AI");
        });
        if changed && kind != kind_of(ctrl, color) {
            let (player_type, subtype) = match kind {
                1 => (kata_core::PlayerType::Human, "game:teach".to_string()),
                2 => {
                    let strat = if current_info.subtype.starts_with("ai:") {
                        current_info.subtype.clone()
                    } else {
                        ctrl.config.ui_state.ai_strategy.clone()
                    };
                    (kata_core::PlayerType::Ai, strat)
                }
                _ => (kata_core::PlayerType::Human, "game:normal".to_string()),
            };
            ctrl.dispatch(UserAction::UpdatePlayer {
                color,
                player_type,
                subtype,
            });
        }
        // Per-player localized AI strategy dropdown when set to AI.
        if current_info.is_ai() {
            let metadata = ctrl.ai_registry.list_metadata();
            if !metadata.is_empty() {
                let options: Vec<(String, String)> = metadata
                    .iter()
                    .map(|m| (m.key.to_string(), kata_core::tr(lang, m.key)))
                    .collect();
                let current_key = if metadata.iter().any(|m| m.key == current_info.subtype) {
                    current_info.subtype.clone()
                } else {
                    "ai:default".to_string()
                };
                let mut selected = current_key.clone();
                ui.key(format!("player-ai-{}", color.as_str()), |ui| {
                    ui.select(&mut selected, &options).w_fill();
                });
                if selected != current_key {
                    ctrl.config.ui_state.ai_strategy = selected.clone();
                    ctrl.persist_config();
                    ctrl.dispatch(UserAction::UpdatePlayer {
                        color,
                        player_type: kata_core::PlayerType::Ai,
                        subtype: selected,
                    });
                }
            }
        }
        let clock = &ctrl.clocks[color.index()];
        let clock_text = if ctrl.mode != kata_core::AppMode::Play {
            // No clock readout while analyzing.
            "-".to_string()
        } else if clock.main_left > 0.0 {
            format_clock(clock.main_left)
        } else if clock.byo_periods_left > 0 {
            format!(
                "{} {} · {}",
                tr(lang, "读秒", "byo"),
                clock.byo_periods_left,
                format_clock(clock.byo_left)
            )
        } else {
            "--:--".to_string()
        };
        ui.text(clock_text)
            .text_sm()
            .font_medium()
            .tabular_nums(true);
    });
}

fn prisoners_of(ctrl: &AppController, color: kata_core::Color) -> u32 {
    if color == kata_core::Color::Black {
        ctrl.game.board.prisoners_black
    } else {
        ctrl.game.board.prisoners_white
    }
}

fn kind_of(ctrl: &AppController, color: kata_core::Color) -> usize {
    let info = ctrl.game.player_info(color);
    if info.is_being_taught() {
        1
    } else if info.is_ai() {
        2
    } else {
        0
    }
}

/// Stats strip: 胜率 / 目差 / 损目得目.
fn stats_strip(ui: &mut Ui<'_>, ctrl: &AppController) {
    let t = ui.theme();
    let info = InfoViewModel::build(ctrl);
    let lang = ctrl.config.general.parsed_lang();
    ui.container(panel_card_style(&t).p(8).gap(4)).children(|ui| {
        ui.row().w_fill().gap(6).children(|ui| {
            stat_card(
                ui,
                &tr(lang, "胜率", "Win rate"),
                &info
                    .winrate
                    .map(|w| {
                        let side = if w >= 0.5 {
                            tr(lang, "黑", "B")
                        } else {
                            tr(lang, "白", "W")
                        };
                        format!(
                            "{side} {:.1}%",
                            (if w >= 0.5 { w } else { 1.0 - w }) * 100.0
                        )
                    })
                    .unwrap_or_else(|| "-".into()),
            );
            stat_card(
                ui,
                &tr(lang, "目差", "Score"),
                &info
                    .score_lead
                    .map(|s| {
                        if s >= 0.0 {
                            format!("{}+{s:.1}", tr(lang, "黑", "B"))
                        } else {
                            format!("{}+{:.1}", tr(lang, "白", "W"), -s)
                        }
                    })
                    .unwrap_or_else(|| "-".into()),
            );
        });
        ui.row().w_fill().gap(6).children(|ui| {
            stat_card(
                ui,
                &tr(lang, "计算量", "Visits"),
                &kata_core::format_visits(info.visits),
            );
            stat_card(
                ui,
                &tr(lang, "队列", "Queue"),
                &if info.queries_remaining > 0 {
                    info.queries_remaining.to_string()
                } else {
                    "0".into()
                },
            );
        });
    });
}

/// Info | Candidates | Notes tab card.
fn tabbed_card(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let t = ui.theme();
    let lang = ctrl.config.general.parsed_lang();
    ui.container(panel_card_style(&t).p(8).gap(6)).children(|ui| {
        let mut tab = state.info_tab_index();
        let changed = ui.segmented(&mut tab).small().w_fill().children(|group| {
            group.item(0, tr(lang, "信息", "Info"));
            group.item(1, tr(lang, "候选", "Candidates"));
            group.item(2, tr(lang, "批注", "Notes"));
        });
        if changed {
            state.set_info_tab_index(tab);
        }
        match tab {
            1 => candidates_tab(ui, ctrl, state),
            2 => note_tab(ui, ctrl, state),
            _ => info_tab(ui, ctrl, lang),
        }
    });
}

fn info_tab(ui: &mut Ui<'_>, ctrl: &mut AppController, lang: Lang) {
    let info = InfoViewModel::build(ctrl);
    ui.column().gap(4).children(|ui| {
        ui.row().w_fill().justify_between().children(|ui| {
            ui.text(format!(
                "{} {} · {} {}",
                tr(lang, "第", "Move"),
                info.move_number,
                if info.next_player == kata_core::Color::Black {
                    tr(lang, "黑方行棋", "Black to play")
                } else {
                    tr(lang, "白方行棋", "White to play")
                },
                ""
            ))
            .text_sm()
            .font_semibold();
            if info.engine_busy || info.queries_remaining > 0 {
                let t = ui.theme();
                badge_pill(ui, &tr(lang, "分析中…", "analyzing…"), t.warning, t.foreground);
            }
        });
        if !info.detail_comment.is_empty() {
            ui.text(info.detail_comment.clone())
                .text_sm()
                .muted();
        } else {
            stat_card(
                ui,
                &tr(lang, "目数领先", "Score lead"),
                &info
                    .score_lead
                    .map(|s| format!("{s:+.1}"))
                    .unwrap_or_else(|| "-".into()),
            );
            stat_card(
                ui,
                &tr(lang, "黑方胜率", "Black win rate"),
                &info
                    .winrate
                    .map(|w| format!("{:.1}%", w * 100.0))
                    .unwrap_or_else(|| "-".into()),
            );
        }
        // `format_comment_lang` already embeds `ai_thoughts` when
        // `detail_comment` is populated; only render it separately as fallback.
        if info.detail_comment.is_empty() && !info.ai_thoughts.is_empty() {
            crate::cpui_compat::section_title(ui, &tr(lang, "AI 思路", "AI thoughts"));
            ui.text(info.ai_thoughts.clone()).text_sm().muted();
        }
        // PV animation step controls.
        if ctrl.animating_pv.is_some() {
            ui.row().gap(6).children(|ui| {
                if ui.button("‹").small().ghost().tooltip("PV -1").clicked() {
                    ctrl.pv_step(false);
                }
                ui.text(format!(
                    "PV {}/{}",
                    ctrl.pv_index + 1,
                    ctrl.animating_pv.as_ref().map(|p| p.len()).unwrap_or(0)
                ))
                .text_sm();
                if ui.button("›").small().ghost().tooltip("PV +1").clicked() {
                    ctrl.pv_step(true);
                }
            });
        }
    });
}

fn candidates_tab(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    let info = InfoViewModel::build(ctrl);
    if info.candidates.is_empty() {
        ui.text(tr(lang, "（暂无候选分析）", "(no analysis yet)"))
            .text_sm()
            .muted();
        return;
    }
    let is_zh = matches!(lang, kata_core::Lang::ZhCn);
    let columns = [
        cpui::TableColumn::new(if is_zh { "选点" } else { "Move" }).w(46.0),
        cpui::TableColumn::new(if is_zh { "胜率" } else { "Win %" }).w(52.0),
        cpui::TableColumn::new(if is_zh { "目数" } else { "Score" }).w(50.0),
        cpui::TableColumn::new(if is_zh { "计算量" } else { "Visits" }).w(50.0),
        cpui::TableColumn::new(if is_zh { "变化" } else { "PV" }),
    ];
    let rows = info.candidates.len();
    // Clicking a candidate plays it on the board (clickable move list).
    let mut selected = state.candidate_selected.take();
    let resp = ui
        .table(&columns, rows)
        .row_height(20)
        .selected(&mut selected)
        .show(|row, i| {
            let cand = &info.candidates[i];
            let label = if cand.label == "pass" {
                tr(lang, "虚着", "pass")
            } else {
                cand.label.clone()
            };
            row.text(label);
            row.text(cand.winrate.clone());
            row.text(cand.score.clone());
            row.text(cand.visits.clone()).muted();
            row.text(cand.pv.clone()).muted();
        });
    let clicked = resp.activated().or(selected.filter(|_| resp.changed()));
    if let Some(index) = clicked
        && let Some(coord) = info.candidates.get(index).and_then(|c| c.coord)
    {
        ctrl.dispatch(UserAction::PlayIntersection(coord));
    } else {
        state.candidate_selected = selected;
    }
}

fn note_tab(ui: &mut Ui<'_>, ctrl: &mut AppController, state: &mut AppUiState) {
    let lang = ctrl.config.general.parsed_lang();
    // Sync the draft when the current node changes.
    if state.note_node != Some(ctrl.game.current) {
        state.note_node = Some(ctrl.game.current);
        state.note_draft = ctrl.current_note();
    }
    ui.column().gap(4).children(|ui| {
        ui.textarea(&mut state.note_draft)
            .h(96.0)
            .placeholder(tr(
                lang,
                "给这一手写点批注…（自动保存）",
                "Your SGF notes for this position here…",
            ));
    });
    // Auto-save on change (P1-10 ⑤).
    if state.note_draft != ctrl.current_note() && !state.note_draft.is_empty() {
        ctrl.dispatch(UserAction::SetNote(state.note_draft.clone()));
    }
}
