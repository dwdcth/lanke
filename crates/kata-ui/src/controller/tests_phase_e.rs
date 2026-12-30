//! Phase E unit tests (temp-dir isolated, zero `~/.katrain` touches, zero real network):
//! 1. Edit mode placements, marks (`TR/CR/SQ/MA/LB` + auto-increment), right-click eraser, PL, SGF roundtrip
//! 2. Edit mode freezes play clocks, respects OGS lock, and enforces mutual exclusion with Draft/Dojo
//! 3. `UpdateGameMetadata` updates all 10 fields and clears analysis ONLY when komi changes
//! 4. `EngineProfile` CRUD, switch, delete, and config persistence roundtrip
//! 5. `EngineLog` secret redaction, 300-entry ring buffer cap, and raw-mode gating
//! 6. Winrate perspective toggle + `BookPrint` flat stone sprite generation
//! 7. FoxWQ state machine: epoch guards, `fox_is_downloaded`, and OGS lock blocking `open_after`

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use kata_core::{
    AnalysisResponse, AppMode, Color, Config, Coord, EngineProfile, GameMetadataUpdate, Move,
    MoveInfo, PlayerType, RootInfo, SgfSaveOptions,
};
use kata_engine::{FoxGameEntry, FoxUser};

use crate::actions::{EditTool, UserAction};
use crate::controller::{AppController, ENGINE_LOG_CAPACITY, EngineLogCategory};
use crate::theme::BoardTheme;
use crate::view_model::InfoViewModel;

fn isolated_controller() -> AppController {
    let mut cfg = Config::default();
    cfg.engine.katago = "/nonexistent/katago".into();
    cfg.engine.model = "/nonexistent/model.bin.gz".into();
    AppController::new(cfg)
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "kata_rs_phase_e_{tag}_{}_{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn sample_fox_entry(chessid: &str) -> FoxGameEntry {
    FoxGameEntry {
        chessid: chessid.to_string(),
        black_uid: "408617".to_string(),
        white_uid: "100".to_string(),
        black_name: "潜伏".to_string(),
        white_name: "对手".to_string(),
        black_rank: "10D".to_string(),
        white_rank: "9D".to_string(),
        winner: 1,
        result_text: "B+R".to_string(),
        move_count: 192,
        end_time: "2026-03-01 20:00:00".to_string(),
        title: "潜伏 vs 对手".to_string(),
    }
}

#[test]
fn edit_mode_placements_marks_pl_and_sgf_roundtrip() {
    let mut ctrl = isolated_controller();
    ctrl.dispatch(UserAction::SetEditMode(true));
    assert!(ctrl.edit.active);

    // Place Black & White setup stones.
    ctrl.dispatch(UserAction::SetEditTool(EditTool::BlackStone));
    ctrl.dispatch(UserAction::EditApplyAt {
        coord: Coord::new(3, 3),
        right_click: false,
    });
    ctrl.dispatch(UserAction::SetEditTool(EditTool::WhiteStone));
    ctrl.dispatch(UserAction::EditApplyAt {
        coord: Coord::new(15, 15),
        right_click: false,
    });
    assert_eq!(ctrl.game.board.at(Coord::new(3, 3)), Some(Color::Black));
    assert_eq!(ctrl.game.board.at(Coord::new(15, 15)), Some(Color::White));

    // All 5 marks + Label auto-increment A -> B + toggle off.
    ctrl.dispatch(UserAction::SetEditTool(EditTool::Triangle));
    ctrl.dispatch(UserAction::EditApplyAt {
        coord: Coord::new(4, 4),
        right_click: false,
    });
    ctrl.dispatch(UserAction::SetEditTool(EditTool::Circle));
    ctrl.dispatch(UserAction::EditApplyAt {
        coord: Coord::new(5, 4),
        right_click: false,
    });
    ctrl.dispatch(UserAction::SetEditTool(EditTool::Square));
    ctrl.dispatch(UserAction::EditApplyAt {
        coord: Coord::new(6, 4),
        right_click: false,
    });
    ctrl.dispatch(UserAction::SetEditTool(EditTool::Cross));
    ctrl.dispatch(UserAction::EditApplyAt {
        coord: Coord::new(7, 4),
        right_click: false,
    });
    ctrl.dispatch(UserAction::SetEditTool(EditTool::Label));
    ctrl.dispatch(UserAction::EditApplyAt {
        coord: Coord::new(8, 4),
        right_click: false,
    });
    assert_eq!(ctrl.edit.next_label, "B");
    ctrl.dispatch(UserAction::EditApplyAt {
        coord: Coord::new(9, 4),
        right_click: false,
    });
    assert_eq!(ctrl.edit.next_label, "C");
    // Toggle off label at (8,4) does NOT advance next_label.
    ctrl.dispatch(UserAction::EditApplyAt {
        coord: Coord::new(8, 4),
        right_click: false,
    });
    assert_eq!(ctrl.edit.next_label, "C");

    // Right-click erases stone at (3,3).
    ctrl.dispatch(UserAction::EditApplyAt {
        coord: Coord::new(3, 3),
        right_click: true,
    });
    assert_eq!(ctrl.game.board.at(Coord::new(3, 3)), None);

    // Override next player.
    ctrl.dispatch(UserAction::EditSetNextPlayer(Color::White));
    assert_eq!(ctrl.game.next_player(), Color::White);

    let sgf = kata_core::serialize_sgf(&ctrl.game.tree, &SgfSaveOptions::default());
    assert!(sgf.contains("AW["));
    assert!(sgf.contains("TR["));
    assert!(sgf.contains("CR["));
    assert!(sgf.contains("SQ["));
    assert!(sgf.contains("MA["));
    assert!(sgf.contains(":B]"));
    assert!(sgf.contains("PL[W]"));
}

#[test]
fn edit_mode_freezes_clocks_and_respects_ogs_lock_and_mutual_exclusion() {
    let mut ctrl = isolated_controller();
    ctrl.mode = AppMode::Play;
    ctrl.config.timer.main_time = 10;
    ctrl.game.player_info_mut(Color::Black).player_type = PlayerType::Human;
    assert!(ctrl.is_play_clock_running());

    // Enter Draft, then entering Edit exits Draft cleanly.
    ctrl.dispatch(UserAction::ToggleDraftMode);
    assert!(ctrl.game.is_in_draft());
    ctrl.dispatch(UserAction::SetEditMode(true));
    assert!(ctrl.edit.active);
    assert!(!ctrl.game.is_in_draft());
    assert!(!ctrl.is_play_clock_running());

    // Entering Dojo exits Edit mode cleanly.
    let dir = temp_dir("dojo_mutex");
    ctrl.dojo.dir_override = Some(dir.clone());
    ctrl.dispatch(UserAction::SetDojoBoardMode(true));
    assert!(!ctrl.edit.active);
    ctrl.dispatch(UserAction::SetDojoBoardMode(false));

    // OGS active lock rejects entering Edit mode.
    ctrl.dispatch(UserAction::EnterOgsActiveGame {
        game_id: 99,
        player_color: Color::Black,
        opponent_name: "Opp".into(),
    });
    ctrl.dispatch(UserAction::SetEditMode(true));
    assert!(!ctrl.edit.active);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn update_game_metadata_clears_analysis_only_when_komi_changes() {
    let mut ctrl = isolated_controller();
    let n1 = ctrl.game.play(Move::play(Color::Black, 3, 3), false).unwrap();
    let resp = AnalysisResponse {
        id: "q1".into(),
        move_infos: vec![MoveInfo {
            move_gtp: "Q16".into(),
            winrate: 0.62,
            score_lead: 1.5,
            visits: 100,
            order: 0,
            ..Default::default()
        }],
        root_info: Some(RootInfo {
            winrate: 0.62,
            score_lead: 1.5,
            visits: 100,
            ..Default::default()
        }),
        ..Default::default()
    };
    ctrl.game.tree.set_analysis(n1, &resp, None, false, None, false);

    let same_komi = GameMetadataUpdate {
        black_name: "PlayerB".into(),
        black_rank: "5D".into(),
        white_name: "PlayerW".into(),
        white_rank: "6D".into(),
        game_name: "Demo".into(),
        event: "Friendly".into(),
        date: "2026-12-29".into(),
        place: "Online".into(),
        result: "W+R".into(),
        komi: ctrl.game.tree.komi,
    };
    ctrl.dispatch(UserAction::UpdateGameMetadata(same_komi.clone()));
    assert!(ctrl.game.tree.node(n1).analysis.exists());
    assert_eq!(ctrl.game.tree.node(ctrl.game.tree.root).get_property("GN"), Some("Demo"));

    let new_komi = GameMetadataUpdate {
        komi: 6.5,
        ..same_komi
    };
    ctrl.dispatch(UserAction::UpdateGameMetadata(new_komi));
    assert!(!ctrl.game.tree.node(n1).analysis.exists());
    assert_eq!(ctrl.game.tree.komi, 6.5);
}

#[test]
fn engine_profiles_save_switch_delete_and_persist() {
    let dir = temp_dir("profiles");
    let cfg_path = dir.join("config.json");
    let mut ctrl = isolated_controller();
    ctrl.set_config_path(cfg_path.clone());

    let p1 = EngineProfile {
        id: String::new(),
        name: "Fast".into(),
        backend: "local".into(),
        katago: "/fake/katago".into(),
        model: "/fake/10b.bin.gz".into(),
        humanlike_model: String::new(),
        config: "/fake/cfg.cfg".into(),
        remote_url: String::new(),
        altcommand: String::new(),
        max_visits: 200,
        fast_visits: 20,
        max_time: 4.0,
    };
    ctrl.dispatch(UserAction::SaveEngineProfile {
        name: "Fast".into(),
        profile: Some(p1),
    });
    assert_eq!(ctrl.config.engine.profiles.len(), 1);
    let p1_id = ctrl.config.engine.profiles[0].id.clone();

    let p2 = EngineProfile {
        id: String::new(),
        name: "Strong".into(),
        backend: "remote".into(),
        katago: String::new(),
        model: String::new(),
        humanlike_model: String::new(),
        config: String::new(),
        remote_url: "wss://example.com/katago".into(),
        altcommand: String::new(),
        max_visits: 2000,
        fast_visits: 100,
        max_time: 15.0,
    };
    ctrl.dispatch(UserAction::SaveEngineProfile {
        name: "Strong".into(),
        profile: Some(p2),
    });
    assert_eq!(ctrl.config.engine.profiles.len(), 2);

    ctrl.dispatch(UserAction::SwitchEngineProfile(p1_id.clone()));
    assert_eq!(ctrl.config.engine.active_profile_id, p1_id);
    assert_eq!(ctrl.config.engine.max_visits, 200);
    assert_eq!(ctrl.config.engine.model, "/fake/10b.bin.gz");

    let reloaded = Config::load_from(&cfg_path).expect("reload config");
    assert_eq!(reloaded.engine.profiles.len(), 2);
    assert_eq!(reloaded.engine.active_profile_id, p1_id);

    ctrl.dispatch(UserAction::DeleteEngineProfile(p1_id));
    assert_eq!(ctrl.config.engine.profiles.len(), 1);
    assert!(ctrl.config.engine.active_profile_id.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn engine_log_redacts_secrets_caps_300_and_gates_raw() {
    let mut ctrl = isolated_controller();
    // Raw ignored when show_raw == false.
    ctrl.engine_log
        .push(EngineLogCategory::Raw, "hidden raw", Some("payload".into()));
    assert!(ctrl.engine_log.entries.is_empty());

    // Secrets redacted in both summary & detail.
    ctrl.engine_log.show_raw = true;
    ctrl.engine_log.push(
        EngineLogCategory::Error,
        "auth failed Bearer super-secret-tok-123456",
        Some("key=sk-abcdef0123456789xyz".into()),
    );
    let last = ctrl.engine_log.entries.back().unwrap();
    assert!(!last.summary.contains("super-secret-tok-123456"));
    assert!(
        !last
            .detail
            .as_deref()
            .unwrap()
            .contains("sk-abcdef0123456789xyz")
    );

    // Ring buffer caps cleanly at 300 entries.
    for i in 0..350 {
        ctrl.engine_log
            .push(EngineLogCategory::Info, format!("msg {i}"), None);
    }
    assert_eq!(ctrl.engine_log.entries.len(), ENGINE_LOG_CAPACITY);
    assert!(
        ctrl.engine_log
            .entries
            .back()
            .unwrap()
            .summary
            .contains("349")
    );
}

#[test]
fn winrate_perspective_toggle_and_book_print_theme() {
    let mut ctrl = isolated_controller();
    // After Black plays, it is White's turn.
    let n1 = ctrl.game.play(Move::play(Color::Black, 3, 3), false).unwrap();
    let resp = AnalysisResponse {
        id: "q1".into(),
        move_infos: vec![MoveInfo {
            move_gtp: "Q16".into(),
            winrate: 0.70, // Black perspective
            score_lead: 3.0,
            visits: 100,
            order: 0,
            ..Default::default()
        }],
        root_info: Some(RootInfo {
            winrate: 0.70,
            score_lead: 3.0,
            visits: 100,
            ..Default::default()
        }),
        ..Default::default()
    };
    ctrl.game.tree.set_analysis(n1, &resp, None, false, None, false);

    // Default = Black perspective.
    let vm_b = InfoViewModel::build(&ctrl);
    assert!(!vm_b.winrate_perspective_current);
    assert_eq!(vm_b.candidates[0].winrate, "70.0%");

    // Toggle = Current player (White) perspective.
    ctrl.dispatch(UserAction::ToggleWinratePerspective);
    let vm_w = InfoViewModel::build(&ctrl);
    assert!(vm_w.winrate_perspective_current);
    assert_eq!(vm_w.candidates[0].winrate, "30.0%");

    // BookPrint theme + flat stone sprites.
    assert_eq!(BoardTheme::from_config("theme:book"), BoardTheme::BookPrint);
    assert!(BoardTheme::BookPrint.is_flat_print());
    let tex = crate::views::board::sprites::wood_texture(BoardTheme::BookPrint, 8, 8);
    assert!(tex.rgba.iter().all(|&b| b == 255));
    let ws = crate::views::board::sprites::flat_stone_sprite(Color::White, 32);
    // Center pixel is pure white opaque.
    let ci = ((16 * 32 + 16) * 4) as usize;
    assert_eq!(&ws.rgba[ci..ci + 4], &[255, 255, 255, 255]);
    // Outer ring near radius=15 includes crisp dark ink.
    let has_dark_edge = ws.rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 200 && p[0] < 60);
    assert!(has_dark_edge);
}

#[test]
fn fox_state_machine_epoch_guard_auto_skip_and_ogs_lock() {
    let dir = temp_dir("fox");
    let mut ctrl = isolated_controller();
    ctrl.records.dir_override = Some(dir.clone());
    let db = ctrl.records_db().unwrap();
    db.ingest_fox_game(
        "998877",
        "(;GM[1]FF[4]SZ[19];B[pd])",
        "野狐下载",
        "fox_20260301_998877.sgf".into(),
        kata_core::Ruleset::Chinese,
    )
    .unwrap();
    ctrl.refresh_db();
    assert!(ctrl.fox_is_downloaded("998877"));
    assert!(!ctrl.fox_is_downloaded("111222"));

    ctrl.dispatch(UserAction::FoxStartSearch {
        query: "潜伏".into(),
        opponent: "".into(),
        full_history: false,
    });
    let active_epoch = ctrl.fox.search_epoch;
    let user = FoxUser {
        uid: "408617".into(),
        username: "潜伏".into(),
        english_name: "Qianfu".into(),
        dan: 27,
        total_win: 10,
        total_loss: 5,
    };
    // Stale epoch is ignored.
    ctrl.fox_on_search_batch(
        active_epoch.wrapping_sub(1),
        Some(user.clone()),
        vec![sample_fox_entry("stale")],
        true,
        false,
        None,
    );
    assert!(ctrl.fox.results.is_empty());
    assert!(ctrl.fox.searching);

    // Matching epoch populates results.
    ctrl.fox_on_search_batch(
        active_epoch,
        Some(user),
        vec![sample_fox_entry("998877")],
        true,
        false,
        None,
    );
    assert_eq!(ctrl.fox.results.len(), 1);
    assert!(!ctrl.fox.searching);

    // OGS lock blocks open_after from switching game.
    ctrl.dispatch(UserAction::EnterOgsActiveGame {
        game_id: 77,
        player_color: Color::White,
        opponent_name: "Opp".into(),
    });
    ctrl.fox.download_epoch = 1;
    let before_name = ctrl.records.active_name.clone();
    ctrl.fox_on_download_progress(
        1,
        1,
        1,
        0,
        0,
        Some((1, 0)),
        vec!["998877".into()],
        true,
        true,
        None,
    );
    assert_eq!(ctrl.records.active_name, before_name);
    assert!(ctrl.fox.last_error.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn p0_1_edit_rejects_self_conflicting_move_node_edits() {
    let mut ctrl = isolated_controller();
    let c = Coord::new(3, 3);
    let n1 = ctrl.game.play(Move::play(Color::Black, c.x, c.y), false).unwrap();
    ctrl.dispatch(UserAction::SetEditMode(true));

    for tool in [EditTool::BlackStone, EditTool::WhiteStone, EditTool::Eraser] {
        ctrl.dispatch(UserAction::SetEditTool(tool));
        ctrl.dispatch(UserAction::EditApplyAt {
            coord: c,
            right_click: false,
        });
        assert_eq!(ctrl.game.current, n1);
        assert_eq!(ctrl.game.board.at(c), Some(Color::Black));
        assert!(!ctrl.status_message.is_empty());
    }
}

#[test]
fn p1_1_and_p1_2_edit_mode_action_gates_and_ogs_exit() {
    let mut ctrl = isolated_controller();
    ctrl.mode = AppMode::Analyze;
    ctrl.dispatch(UserAction::SetEditMode(true));
    assert!(ctrl.edit.active);

    let root = ctrl.game.current;
    ctrl.dispatch(UserAction::Pass);
    assert_eq!(ctrl.game.current, root);
    ctrl.dispatch(UserAction::ToggleMode);
    assert_eq!(ctrl.mode, AppMode::Analyze);
    ctrl.dispatch(UserAction::TogglePonder);
    assert!(!ctrl.pondering);
    ctrl.dispatch(UserAction::RequestAiMove);
    assert!(ctrl.pending_ai_query.is_none());
    ctrl.dispatch(UserAction::SelfplayToEnd);
    assert_eq!(ctrl.game.current, root);

    // Entering OGS active game exits Edit mode.
    ctrl.dispatch(UserAction::EnterOgsActiveGame {
        game_id: 123,
        player_color: Color::Black,
        opponent_name: "Opp".into(),
    });
    assert!(!ctrl.edit.active);
}

#[test]
fn increment_edit_label_wrap_around() {
    use crate::controller::edit::increment_edit_label;
    assert_eq!(increment_edit_label("A"), "B");
    assert_eq!(increment_edit_label("Z"), "A");
    assert_eq!(increment_edit_label("a"), "b");
    assert_eq!(increment_edit_label("z"), "a");
    assert_eq!(increment_edit_label("1"), "2");
    assert_eq!(increment_edit_label("999"), "1");
    assert_eq!(increment_edit_label("foo"), "foo");
}

#[test]
fn fox_open_after_lands_at_final_move_preserves_status_and_cancel_bumps_epoch() {
    let dir = temp_dir("fox_review");
    let mut ctrl = isolated_controller();
    ctrl.records.dir_override = Some(dir.clone());
    // Default rewind=true would hide all moves on Move 0; Fox review must pass rewind=false.
    ctrl.config.general.load_sgf_rewind = true;
    let db = ctrl.records_db().unwrap();
    let (gid, ed, _) = db
        .ingest_fox_game(
            "776655",
            "(;GM[1]FF[4]SZ[19]PB[A]PW[B];B[pd];W[dp];B[pp])",
            "野狐下载",
            "fox_20260301_776655.sgf".into(),
            kata_core::Ruleset::Chinese,
        )
        .unwrap();
    ctrl.fox.download_epoch = 5;
    ctrl.fox.downloading = true;
    ctrl.fox_on_download_progress(
        5,
        1,
        1,
        0,
        0,
        Some((gid, ed)),
        vec!["776655".into()],
        true,
        true,
        None,
    );
    assert_ne!(ctrl.game.current, ctrl.game.tree.root);
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 3);
    assert_eq!(ctrl.records.active_db_game, Some((gid, ed)));
    assert!(ctrl.fox_is_downloaded("776655"));
    assert!(!ctrl.fox.downloading);
    assert!(
        ctrl.status_message.contains("3") || ctrl.status_message.contains(&format!("#{gid}")),
        "expected open-review status preserved, got: {}",
        ctrl.status_message
    );

    // Cancel bumps download_epoch so late finished=true cannot overwrite cancel status.
    ctrl.fox.download_epoch = 10;
    ctrl.fox.downloading = true;
    ctrl.fox_cancel_download();
    assert_eq!(ctrl.fox.download_epoch, 11);
    let cancel_msg = ctrl.fox.download_status.clone();
    ctrl.fox_on_download_progress(
        10,
        1,
        1,
        0,
        0,
        None,
        Vec::new(),
        false,
        true,
        Some("late error".into()),
    );
    assert_eq!(ctrl.fox.download_status, cancel_msg);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn open_record_defaults_to_final_move_and_respects_setup_puzzle() {
    let dir = temp_dir("open_record_defaults");
    let mut ctrl = isolated_controller();
    ctrl.records.dir_override = Some(dir.clone());
    std::fs::write(
        dir.join("game.sgf"),
        "(;GM[1]FF[4]SZ[19]PB[A]PW[B];B[pd];W[dp];B[pp])",
    )
    .unwrap();
    std::fs::write(
        dir.join("puzzle.sgf"),
        "(;GM[1]FF[4]SZ[9]AB[dd][ed]AW[cc][dc];B[ee];W[ff])",
    )
    .unwrap();
    ctrl.dispatch(UserAction::RefreshRecords);

    ctrl.dispatch(UserAction::OpenRecord("game.sgf".into()));
    assert_eq!(ctrl.game.tree.node(ctrl.game.current).depth, 3);
    assert!(
        ctrl.status_message.contains("3/3"),
        "expected 3/3 in status, got: {}",
        ctrl.status_message
    );

    ctrl.dispatch(UserAction::OpenRecord("puzzle.sgf".into()));
    assert_eq!(ctrl.game.current, ctrl.game.tree.root);
    assert!(
        ctrl.status_message.contains("0/2"),
        "expected 0/2 in status, got: {}",
        ctrl.status_message
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn new_game_with_engine_profile_and_ai_strength_settings() {
    let dir = temp_dir("ng_profile_strength");
    let cfg_path = dir.join("config.json");
    let mut ctrl = isolated_controller();
    ctrl.set_config_path(cfg_path.clone());

    // Seed an unrelated sibling key on `ai:p:rank` to prove merge preserves it.
    ctrl.config.ai.strategies.insert(
        "ai:p:rank".into(),
        serde_json::json!({"kyu_rank": 10, "extra_keep": 42}),
    );

    let prof = EngineProfile {
        id: String::new(),
        name: "Blitz10b".into(),
        backend: "local".into(),
        katago: "/fake/katago".into(),
        model: "/fake/10b.bin.gz".into(),
        humanlike_model: String::new(),
        config: String::new(),
        remote_url: String::new(),
        altcommand: String::new(),
        max_visits: 150,
        fast_visits: 15,
        max_time: 3.0,
    };
    ctrl.dispatch(UserAction::SaveEngineProfile {
        name: "Blitz10b".into(),
        profile: Some(prof),
    });
    let pid = ctrl.config.engine.profiles[0].id.clone();

    // Save a second profile so `active_profile_id` starts on a different profile
    // and New Game genuinely switches to `Blitz10b`.
    let other_prof = EngineProfile {
        id: String::new(),
        name: "Other500".into(),
        backend: "local".into(),
        katago: "/fake/katago".into(),
        model: "/fake/40b.bin.gz".into(),
        humanlike_model: String::new(),
        config: String::new(),
        remote_url: String::new(),
        altcommand: String::new(),
        max_visits: 500,
        fast_visits: 25,
        max_time: 8.0,
    };
    ctrl.dispatch(UserAction::SaveEngineProfile {
        name: "Other500".into(),
        profile: Some(other_prof),
    });
    assert_ne!(ctrl.config.engine.active_profile_id, pid);

    let params = crate::actions::NewGameParams {
        board_size: kata_core::BoardSize::square(19),
        komi: 7.5,
        handicap: 0,
        ruleset: kata_core::Ruleset::Chinese,
        black_type: PlayerType::Human,
        black_subtype: "game:normal".into(),
        white_type: PlayerType::Ai,
        white_subtype: "ai:p:rank".into(),
        black_name: None,
        white_name: None,
    };
    crate::views::modals::dispatch_new_game_with_setup(
        &mut ctrl,
        params.clone(),
        Some(pid.clone()),
        Some(("ai:p:rank".into(), serde_json::json!({"kyu_rank": 5}))),
    );
    assert_eq!(ctrl.config.engine.active_profile_id, pid);
    assert_eq!(ctrl.config.engine.max_visits, 150);
    assert_eq!(ctrl.config.ui_state.ai_strategy, "ai:p:rank");
    assert_eq!(ctrl.config.ai.settings_for("ai:p:rank")["kyu_rank"], 5);
    assert_eq!(ctrl.config.ai.settings_for("ai:p:rank")["extra_keep"], 42);
    let rank_lbl = ctrl.player_rank_label(Color::White);
    assert!(
        rank_lbl.contains("5"),
        "expected 5k/5级 rank label for White AI, got: {rank_lbl}"
    );
    let reloaded = Config::load_from(&cfg_path).expect("reload config");
    assert_eq!(reloaded.ai.settings_for("ai:p:rank")["kyu_rank"], 5);
    assert_eq!(reloaded.ai.settings_for("ai:p:rank")["extra_keep"], 42);

    // OGS active lock rejects UpdateAiStrategySettings without mutating config.
    ctrl.dispatch(UserAction::EnterOgsActiveGame {
        game_id: 42,
        player_color: Color::Black,
        opponent_name: "Opp".into(),
    });
    ctrl.dispatch(UserAction::UpdateAiStrategySettings {
        strategy: "ai:p:rank".into(),
        settings: serde_json::json!({"kyu_rank": 12}),
    });
    assert_eq!(ctrl.config.ai.settings_for("ai:p:rank")["kyu_rank"], 5);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn manual_setup_drag_paint_color_toggle_and_clear_board() {
    let mut ctrl = isolated_controller();
    // Default tool is manual BlackStone.
    assert_eq!(ctrl.edit.tool, EditTool::BlackStone);
    assert_eq!(ctrl.edit.manual_color, Color::Black);

    ctrl.dispatch(UserAction::SetEditMode(true));
    assert!(ctrl.edit.active);

    // Space toggles B -> W -> B.
    ctrl.dispatch(UserAction::EditToggleManualStoneColor);
    assert_eq!(ctrl.edit.tool, EditTool::WhiteStone);
    assert_eq!(ctrl.edit.manual_color, Color::White);
    ctrl.dispatch(UserAction::EditToggleManualStoneColor);
    assert_eq!(ctrl.edit.tool, EditTool::BlackStone);
    assert_eq!(ctrl.edit.manual_color, Color::Black);

    // Switching to Eraser and pressing Space returns to remembered manual_color (Black).
    ctrl.dispatch(UserAction::SetEditTool(EditTool::WhiteStone));
    assert_eq!(ctrl.edit.manual_color, Color::White);
    ctrl.dispatch(UserAction::SetEditTool(EditTool::Eraser));
    ctrl.dispatch(UserAction::EditToggleManualStoneColor);
    assert_eq!(ctrl.edit.tool, EditTool::WhiteStone);

    // Idempotent drag painting with Black.
    let c1 = Coord::new(3, 3);
    let c2 = Coord::new(4, 3);
    ctrl.dispatch(UserAction::EditPaintStone {
        coord: c1,
        color: Some(Color::Black),
    });
    let gen_after_first = ctrl.game.tree_gen;
    assert_eq!(ctrl.game.board.at(c1), Some(Color::Black));
    ctrl.dispatch(UserAction::EditPaintStone {
        coord: c1,
        color: Some(Color::Black),
    });
    assert_eq!(ctrl.game.board.at(c1), Some(Color::Black));
    assert_eq!(ctrl.game.tree_gen, gen_after_first);

    // Paint another stone, replace c1 with White, erase c2 with None (idempotent).
    ctrl.dispatch(UserAction::EditPaintStone {
        coord: c2,
        color: Some(Color::Black),
    });
    ctrl.dispatch(UserAction::EditPaintStone {
        coord: c1,
        color: Some(Color::White),
    });
    assert_eq!(ctrl.game.board.at(c1), Some(Color::White));
    ctrl.dispatch(UserAction::EditPaintStone {
        coord: c2,
        color: None,
    });
    let gen_after_erase = ctrl.game.tree_gen;
    assert_eq!(ctrl.game.board.at(c2), None);
    ctrl.dispatch(UserAction::EditPaintStone {
        coord: c2,
        color: None,
    });
    assert_eq!(ctrl.game.tree_gen, gen_after_erase);

    // P0-1 rejection: cannot paint over current node's played move.
    let played = Coord::new(15, 15);
    ctrl.dispatch(UserAction::SetEditTool(EditTool::AutoMove));
    ctrl.dispatch(UserAction::EditApplyAt {
        coord: played,
        right_click: false,
    });
    assert_eq!(ctrl.game.tree.nodes.len(), 2);
    let moved_color = ctrl.game.board.at(played).expect("played stone");
    ctrl.dispatch(UserAction::EditPaintStone {
        coord: played,
        color: Some(moved_color.opponent()),
    });
    assert_eq!(ctrl.game.board.at(played), Some(moved_color));
    assert!(
        ctrl.status_message.contains("当前手") || ctrl.status_message.contains("current move"),
        "expected P0-1 rejection status, got: {}",
        ctrl.status_message
    );

    // Clear Board keeps edit active, resets to BlackStone, clears stones/tree & active_name.
    ctrl.records.active_name = Some("demo.sgf".into());
    ctrl.records.loaded_sig = Some(("sig".into(), 2));
    ctrl.dispatch(UserAction::EditClearBoard);
    assert!(ctrl.edit.active);
    assert_eq!(ctrl.edit.tool, EditTool::BlackStone);
    assert_eq!(ctrl.edit.manual_color, Color::Black);
    assert_eq!(ctrl.game.tree.nodes.len(), 1);
    assert!(ctrl.game.board.stones().is_empty());
    assert!(ctrl.records.active_name.is_none());
    assert!(ctrl.records.loaded_sig.is_none());
}

#[test]
fn edit_pro_features_notes_annotations_mn_undo_transform_truncate_png_and_dojo() {
    use kata_core::{BoardTransform, DojoLibrary, DojoTopic, RegionOfInterest, SgfAnnotation};
    use crate::actions::MoveNumberMode;
    use crate::theme::BoardTheme;
    use crate::view_model::{BoardViewModel, MoveTreeViewModel};
    use crate::views::board::export::{build_diagram_view_model, render_board_diagram_png};

    let dir = temp_dir("edit_pro");
    let mut ctrl = isolated_controller();
    ctrl.config.dojo.dir = dir.to_string_lossy().into_owned();
    ctrl.dispatch(UserAction::SetEditMode(true));

    // Build a 3-move mainline with a variation at move 2.
    ctrl.dispatch(UserAction::SetEditTool(EditTool::AutoMove));
    ctrl.dispatch(UserAction::EditApplyAt {
        coord: Coord::new(3, 3),
        right_click: false,
    });
    let n1 = ctrl.game.current;
    ctrl.dispatch(UserAction::EditSetNodeName("开局星位".into()));
    ctrl.dispatch(UserAction::SetNote("定式起点".into()));
    ctrl.dispatch(UserAction::EditToggleAnnotation(SgfAnnotation::Good));
    ctrl.dispatch(UserAction::EditToggleAnnotation(SgfAnnotation::GoodForBlack));

    ctrl.dispatch(UserAction::EditApplyAt {
        coord: Coord::new(15, 15),
        right_click: false,
    });
    let n2 = ctrl.game.current;
    ctrl.dispatch(UserAction::EditToggleAnnotation(SgfAnnotation::Blunder));
    ctrl.dispatch(UserAction::SetNote("【失败】 过分".into()));
    ctrl.dispatch(UserAction::EditToggleMoveNumberReset);

    ctrl.dispatch(UserAction::EditApplyAt {
        coord: Coord::new(3, 15),
        right_click: false,
    });
    let n3 = ctrl.game.current;

    // Move numbers with MN[1] on n2 + Last(10).
    let bvm_all = BoardViewModel::build(&ctrl);
    assert_eq!(
        bvm_all.stones.iter().find(|s| s.coord == Coord::new(15, 15)).and_then(|s| s.number),
        Some(1)
    );
    assert_eq!(
        bvm_all.stones.iter().find(|s| s.coord == Coord::new(3, 15)).and_then(|s| s.number),
        Some(2)
    );
    assert_eq!(
        bvm_all.stones.iter().find(|s| s.coord == Coord::new(3, 3)).and_then(|s| s.number),
        None
    );

    ctrl.dispatch(UserAction::SetMoveNumberMode {
        show: true,
        mode: MoveNumberMode::Last(1),
    });
    let bvm_last1 = BoardViewModel::build(&ctrl);
    assert_eq!(
        bvm_last1.stones.iter().find(|s| s.coord == Coord::new(15, 15)).and_then(|s| s.number),
        None
    );
    assert_eq!(
        bvm_last1.stones.iter().find(|s| s.coord == Coord::new(3, 15)).and_then(|s| s.number),
        Some(2)
    );
    ctrl.dispatch(UserAction::SetMoveNumberMode {
        show: true,
        mode: MoveNumberMode::All,
    });

    // MoveTreeViewModel surfaces has_note + manual SGF annotation.
    let tvm = MoveTreeViewModel::build(&ctrl);
    let tv_n1 = tvm.nodes.iter().find(|n| n.node == n1).unwrap();
    let tv_n2 = tvm.nodes.iter().find(|n| n.node == n2).unwrap();
    assert!(tv_n1.has_note);
    assert_eq!(tv_n1.annotation, Some(kata_ai::MoveAnnotation::Good));
    assert!(tv_n2.has_note);
    assert_eq!(tv_n2.annotation, Some(kata_ai::MoveAnnotation::Blunder));

    // JumpNote prev / next wrap around.
    assert_eq!(ctrl.game.current, n3);
    ctrl.dispatch(UserAction::JumpNote(-1));
    assert_eq!(ctrl.game.current, n2);
    ctrl.dispatch(UserAction::JumpNote(-1));
    assert_eq!(ctrl.game.current, n1);
    ctrl.dispatch(UserAction::JumpNote(-1));
    assert_eq!(ctrl.game.current, n2);
    ctrl.dispatch(UserAction::JumpNote(1));
    assert_eq!(ctrl.game.current, n1);

    // Stroke Undo/Redo coalescing: 1 EditBeginStroke + 3 paints == 1 Undo step!
    ctrl.dispatch(UserAction::EditBeginStroke);
    for x in [6u8, 7, 8] {
        ctrl.dispatch(UserAction::EditPaintStone {
            coord: Coord::new(x, 10),
            color: Some(Color::Black),
        });
    }
    for x in [6u8, 7, 8] {
        assert_eq!(ctrl.game.board.at(Coord::new(x, 10)), Some(Color::Black));
    }
    ctrl.dispatch(UserAction::EditUndo);
    for x in [6u8, 7, 8] {
        assert_eq!(ctrl.game.board.at(Coord::new(x, 10)), None);
    }
    ctrl.dispatch(UserAction::EditRedo);
    for x in [6u8, 7, 8] {
        assert_eq!(ctrl.game.board.at(Coord::new(x, 10)), Some(Color::Black));
    }
    ctrl.dispatch(UserAction::EditUndo);

    // Transforms: 4x RotateCw90 == identity; 2x SwapColors == identity.
    let before_stones = ctrl.game.board.stones();
    for _ in 0..4 {
        ctrl.dispatch(UserAction::EditTransformBoard(BoardTransform::RotateCw90));
    }
    assert_eq!(ctrl.game.board.stones(), before_stones);
    ctrl.dispatch(UserAction::EditTransformBoard(BoardTransform::SwapColors));
    ctrl.dispatch(UserAction::EditTransformBoard(BoardTransform::SwapColors));
    assert_eq!(ctrl.game.board.stones(), before_stones);

    // PNG diagram export: full board vs ROI crop.
    let (vm_full, roi_none) = build_diagram_view_model(&ctrl);
    assert!(roi_none.is_none());
    let (png_full, fw, fh) = render_board_diagram_png(&vm_full, BoardTheme::BookPrint, None)
        .expect("render full png");
    assert!(png_full.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(fw > 500 && fh > 500);

    ctrl.game.region_of_interest = RegionOfInterest::normalized(0, 6, 0, 6, ctrl.game.tree.board_size);
    let (vm_crop, roi_some) = build_diagram_view_model(&ctrl);
    assert!(roi_some.is_some());
    let (png_crop, cw, ch) = render_board_diagram_png(&vm_crop, BoardTheme::BookPrint, roi_some)
        .expect("render crop png");
    assert!(png_crop.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(cw < fw && ch < fh, "expected cropped ({cw}x{ch}) < full ({fw}x{fh})");

    // Truncate to setup + Undo restores pre-truncation tree.
    ctrl.dispatch(UserAction::JumpToNode(n2));
    assert_ne!(ctrl.game.current, ctrl.game.tree.root);
    ctrl.dispatch(UserAction::EditTruncateToSetup);
    assert_eq!(ctrl.game.current, ctrl.game.tree.root);
    assert_eq!(ctrl.game.tree.nodes.len(), 2); // new root + n3 child
    assert_eq!(ctrl.game.board.at(Coord::new(3, 3)), Some(Color::Black));
    assert_eq!(ctrl.game.board.at(Coord::new(15, 15)), Some(Color::White));
    ctrl.dispatch(UserAction::EditUndo);
    assert_eq!(ctrl.game.tree.nodes.len(), 4);

    // Save edited problem to Dojo (with TE/BM variation branches preserved).
    ctrl.dispatch(UserAction::JumpToNode(n1));
    ctrl.dispatch(UserAction::SaveEditedToDojo {
        title: "自建测试题".into(),
        topic: DojoTopic::LifeDeath,
        rank_label: "5K".into(),
        open_after: false,
    });
    let lib = DojoLibrary::new(dir.clone());
    let problems = lib.list().expect("load dojo problems");
    let custom = problems.iter().find(|p| p.title == "自建测试题").expect("saved problem");
    assert!(custom.solution_tree_sgf.contains("BM[2]"));
    assert!(custom.solution_tree_sgf.contains("【失败】"));

    // Move-number cycle button: Off -> Last(1) -> Last(5) -> Last(10) -> FromBranch -> All -> Off + persistence.
    let cfg_path = dir.join("config.json");
    ctrl.set_config_path(cfg_path.clone());
    ctrl.show_move_numbers = false;
    ctrl.dispatch(UserAction::CycleMoveNumbers);
    assert!(ctrl.show_move_numbers);
    assert_eq!(ctrl.move_number_mode, MoveNumberMode::Last(1));
    assert_eq!(ctrl.config.ui_state.move_number_mode, "last1");
    ctrl.dispatch(UserAction::CycleMoveNumbers);
    assert_eq!(ctrl.move_number_mode, MoveNumberMode::Last(5));
    assert_eq!(ctrl.config.ui_state.move_number_mode, "last5");
    ctrl.dispatch(UserAction::CycleMoveNumbers);
    assert_eq!(ctrl.move_number_mode, MoveNumberMode::Last(10));
    assert_eq!(ctrl.config.ui_state.move_number_mode, "last10");
    ctrl.dispatch(UserAction::CycleMoveNumbers);
    assert_eq!(ctrl.move_number_mode, MoveNumberMode::FromBranch);
    assert_eq!(ctrl.config.ui_state.move_number_mode, "branch");
    ctrl.dispatch(UserAction::CycleMoveNumbers);
    assert!(ctrl.show_move_numbers);
    assert_eq!(ctrl.move_number_mode, MoveNumberMode::All);
    assert_eq!(ctrl.config.ui_state.move_number_mode, "all");
    ctrl.dispatch(UserAction::CycleMoveNumbers);
    assert!(!ctrl.show_move_numbers);
    let reloaded = Config::load_from(&cfg_path).expect("reload config");
    assert!(!reloaded.trainer.show_move_numbers);

    // DiagramExportOptions behave independently of live display toggles.
    {
        use crate::views::board::export::{
            DiagramExportOptions, build_diagram_view_model_with_options,
        };
        ctrl.dispatch(UserAction::JumpToNode(n2));
        ctrl.dispatch(UserAction::SetEditTool(EditTool::Triangle));
        ctrl.dispatch(UserAction::EditApplyAt {
            coord: Coord::new(6, 6),
            right_click: false,
        });
        ctrl.game.region_of_interest =
            RegionOfInterest::normalized(0, 6, 0, 6, ctrl.game.tree.board_size);
        assert!(!ctrl.show_move_numbers);
        let (vm_exp, roi_exp) = build_diagram_view_model_with_options(
            &ctrl,
            DiagramExportOptions {
                show_move_numbers: true,
                show_coords: false,
                show_marks: false,
                crop_roi: false,
            },
        );
        assert!(vm_exp.show_move_numbers);
        assert!(!vm_exp.show_coords);
        assert!(vm_exp.marks.is_empty());
        assert!(roi_exp.is_none());
        assert!(vm_exp.stones.iter().any(|s| s.number.is_some()));
    }

    // SGF `IT` ("Interesting") surfaces on MoveTreeViewModel.
    ctrl.dispatch(UserAction::JumpToNode(n1));
    ctrl.dispatch(UserAction::EditToggleAnnotation(SgfAnnotation::Interesting));
    let tvm_it = MoveTreeViewModel::build(&ctrl);
    let tv_it = tvm_it.nodes.iter().find(|n| n.node == n1).unwrap();
    assert!(tv_it.manual_interesting);
    assert!(tv_it.annotation.is_none());

    // P1-1: EditUndo restores players (PB/PW) after SwapColors and ROI after RotateCw90.
    ctrl.game.players[0].name = "黑甲".into();
    ctrl.game.players[1].name = "白乙".into();
    ctrl.dispatch(UserAction::EditTransformBoard(BoardTransform::SwapColors));
    assert_eq!(ctrl.game.players[0].name, "白乙");
    assert_eq!(ctrl.game.players[1].name, "黑甲");
    ctrl.dispatch(UserAction::EditUndo);
    assert_eq!(ctrl.game.players[0].name, "黑甲");
    assert_eq!(ctrl.game.players[1].name, "白乙");
    let saved_sgf_path = dir.join("undo_players.sgf");
    ctrl.game
        .write_sgf(&saved_sgf_path, &ctrl.sgf_save_options())
        .expect("write_sgf after undo");
    let sgf_after_undo = std::fs::read_to_string(&saved_sgf_path).expect("read saved sgf");
    assert!(sgf_after_undo.contains("PB[黑甲]") && sgf_after_undo.contains("PW[白乙]"));

    let roi_before = RegionOfInterest::normalized(0, 5, 1, 7, ctrl.game.tree.board_size);
    ctrl.game.region_of_interest = roi_before;
    ctrl.dispatch(UserAction::EditTransformBoard(BoardTransform::RotateCw90));
    assert_ne!(ctrl.game.region_of_interest, roi_before);
    ctrl.dispatch(UserAction::EditUndo);
    assert_eq!(ctrl.game.region_of_interest, roi_before);

    // P2-1 & P2-2: ToggleOverlay(MoveNumbers) cycles identically to CycleMoveNumbers;
    // EditToggleMoveNumberReset persists show_move_numbers & move_number_mode.
    ctrl.show_move_numbers = false;
    ctrl.dispatch(UserAction::ToggleOverlay(crate::actions::OverlayKind::MoveNumbers));
    assert!(ctrl.show_move_numbers && ctrl.move_number_mode == MoveNumberMode::Last(1));
    ctrl.dispatch(UserAction::ToggleOverlay(crate::actions::OverlayKind::MoveNumbers));
    assert!(ctrl.show_move_numbers && ctrl.move_number_mode == MoveNumberMode::Last(5));
    ctrl.dispatch(UserAction::ToggleOverlay(crate::actions::OverlayKind::MoveNumbers));
    assert!(ctrl.show_move_numbers && ctrl.move_number_mode == MoveNumberMode::Last(10));
    ctrl.dispatch(UserAction::ToggleOverlay(crate::actions::OverlayKind::MoveNumbers));
    assert!(ctrl.show_move_numbers && ctrl.move_number_mode == MoveNumberMode::FromBranch);
    ctrl.dispatch(UserAction::ToggleOverlay(crate::actions::OverlayKind::MoveNumbers));
    assert!(ctrl.show_move_numbers && ctrl.move_number_mode == MoveNumberMode::All);
    ctrl.dispatch(UserAction::ToggleOverlay(crate::actions::OverlayKind::MoveNumbers));
    assert!(!ctrl.show_move_numbers);
    ctrl.dispatch(UserAction::EditToggleMoveNumberReset);
    let reloaded_mn = Config::load_from(&cfg_path).expect("reload config after MN");
    assert!(reloaded_mn.trainer.show_move_numbers);
    assert_eq!(reloaded_mn.ui_state.move_number_mode, "all");

    let _ = std::fs::remove_dir_all(&dir);
}
