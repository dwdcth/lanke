//! Phase C unit tests (temp-dir isolated, zero `~/.katrain` touches):
//! Glicko-2 profile & campaigns, self-play presets, pure-CPU Battle Card PNG
//! export, and kernel OGS anti-cheat hard lock with `MockEngine`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use kata_core::{AppMode, Color, Config, Coord, Move, PlayerProfile};
use kata_engine::{AnalysisEngine, MockEngine};

use crate::actions::{ExtraAnalysisKind, UserAction};
use crate::controller::{AppController, OGS_LOCK_MESSAGE};
use crate::views::modals::battle_card::export_battle_card_png;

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
        "kata_rs_phase_c_{tag}_{}_{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn glicko2_campaign_start_progression_and_persistence() {
    let dir = temp_dir("rating");
    let profile_path = dir.join("profile.json");
    let mut ctrl = isolated_controller();
    ctrl.rating.profile_path_override = Some(profile_path.clone());

    ctrl.dispatch(UserAction::StartCampaignStage {
        campaign_id: "handicap_ladder".into(),
    });
    assert_eq!(ctrl.game.tree.node(ctrl.game.tree.root).get_property("HA"), Some("4"));
    // Strategy key must exist in AiRegistry.
    let w_strat = ctrl.game.player_info(Color::White).subtype.clone();
    assert_eq!(w_strat, "ai:p:rank");
    assert!(ctrl.ai_registry.get(&w_strat).is_some());

    // Record 2 wins to clear stage 1.
    for _ in 0..2 {
        ctrl.dispatch(UserAction::RecordRatedGame {
            player_color: Color::Black,
            score: 1.0,
            opponent_name: "青竹弈者".into(),
            opponent_rating: 1000.0,
        });
    }
    let reloaded = PlayerProfile::load_from(&profile_path).unwrap();
    assert_eq!(reloaded.games_played, 2);
    assert_eq!(reloaded.wins, 2);
    assert_eq!(reloaded.campaigns["handicap_ladder"].stage_index, 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn selfplay_preset_configures_both_ai_players() {
    let mut ctrl = isolated_controller();
    ctrl.dispatch(UserAction::StartSelfplayPreset("classical_vs_modern".into()));
    assert!(ctrl.game.player_info(Color::Black).is_ai());
    assert!(ctrl.game.player_info(Color::White).is_ai());
    assert_eq!(ctrl.game.player_info(Color::Black).subtype, "ai:p:influence");
    assert_eq!(ctrl.game.player_info(Color::White).subtype, "ai:default");
}

#[test]
fn battle_card_png_export_writes_valid_non_blank_png() {
    let dir = temp_dir("battle_card");
    let out = dir.join("card.png");
    let mut ctrl = isolated_controller();
    let _ = ctrl.game.play(Move::play(Color::Black, 3, 3), true);
    let _ = ctrl.game.play(Move::play(Color::White, 15, 15), true);
    let snap = ctrl.build_battle_card_snapshot();

    export_battle_card_png(&snap, &out, kata_core::Lang::ZhCn, true)
        .expect("export battle card png");
    let bytes = std::fs::read(&out).expect("read png");
    assert!(bytes.len() > 10_000, "expected >10KB PNG, got {} bytes", bytes.len());
    assert_eq!(&bytes[0..8], b"\x89PNG\r\n\x1a\n");

    let decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
    let mut reader = decoder.read_info().expect("decode png info");
    let mut buf = vec![0u8; reader.output_buffer_size()];
    reader.next_frame(&mut buf).expect("decode png frame");
    let first = &buf[0..4];
    assert!(buf.as_chunks::<4>().0.iter().any(|px| px != first), "PNG must not be uniform blank");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ogs_active_game_hard_blocks_all_engine_ai_hint_and_coach_entries() {
    let mut ctrl = isolated_controller();
    let mock = Arc::new(MockEngine::new(Arc::new(|_| {})));
    ctrl.install_engine(mock.clone());
    assert!(ctrl.engine.is_some());

    ctrl.dispatch(UserAction::EnterOgsActiveGame {
        game_id: 777,
        player_color: Color::Black,
        opponent_name: "HumanOpp".into(),
    });
    assert!(ctrl.is_ogs_analysis_blocked());
    assert!(ctrl.engine.is_none(), "entering active OGS game must tear down engine");
    assert_eq!(ctrl.mode, AppMode::Play);

    // Every blocked entry point must leave engine=None, coach pending=None, hint tier=0.
    ctrl.dispatch(UserAction::RequestAiMove);
    ctrl.dispatch(UserAction::ToggleMode);
    assert_eq!(ctrl.mode, AppMode::Play);
    ctrl.dispatch(UserAction::TogglePonder);
    assert!(!ctrl.pondering);
    ctrl.dispatch(UserAction::AnalyzeExtra(ExtraAnalysisKind::Extra));
    ctrl.dispatch(UserAction::ReAnalyzeGame {
        visits: 100,
        mistakes_only: false,
        move_range: None,
    });
    ctrl.dispatch(UserAction::SetupPosition {
        until_move: 50,
        target_b_advantage: 0.0,
    });
    ctrl.dispatch(UserAction::SelfplayToEnd);
    assert!(!ctrl.selfplaying);
    ctrl.dispatch(UserAction::ExplainCurrentMove);
    ctrl.dispatch(UserAction::ExplainTopPicks);
    assert!(ctrl.coach.pending_job.is_none());
    ctrl.dispatch(UserAction::RequestProgressiveHint);
    assert_eq!(ctrl.hint.tier, 0);
    ctrl.dispatch(UserAction::RequestTerminalScore);
    ctrl.dispatch(UserAction::RefreshEngine);
    ctrl.dispatch(UserAction::RestartEngine);
    ctrl.dispatch(UserAction::StartCampaignStage {
        campaign_id: "handicap_ladder".into(),
    });
    ctrl.dispatch(UserAction::StartSelfplayPreset("pro_modern".into()));
    ctrl.dispatch(UserAction::FetchOgsSpectatorGame(888));
    assert!(ctrl.ogs.pending_fetch_game_id.is_none());
    assert!(ctrl.engine.is_none());
    assert_eq!(ctrl.status_message, OGS_LOCK_MESSAGE);
    assert_eq!(mock.queries_remaining(), 0);
    assert_eq!(ctrl.queries_remaining, 0);
    // Ensure a direct play on board stays strictly human/local.
    ctrl.dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
    assert_eq!(ctrl.game.board.at(Coord::new(3, 3)), Some(Color::Black));

    // P0-1 regression: late in-flight AnalysisResult after teardown_engine() must be dropped.
    let late_resp = kata_core::AnalysisResponse {
        id: "late".into(),
        root_info: Some(kata_core::RootInfo {
            current_player: "B".into(),
            score_lead: 12.3,
            winrate: 0.85,
            visits: 500,
            ..kata_core::RootInfo::default()
        }),
        ..kata_core::AnalysisResponse::default()
    };
    ctrl.handle_engine_event(kata_engine::EngineEvent::AnalysisResult {
        query_id: kata_engine::QueryId("late-1".into()),
        node_id: ctrl.game.current,
        generation: 0,
        response: Box::new(late_resp),
        partial: false,
        refine_move: None,
        find_alternatives: false,
        region_of_interest: None,
        ai_request_id: None,
    });
    assert!(
        !ctrl.game.tree.node(ctrl.game.current).analysis.exists(),
        "late engine event must NEVER populate locked OGS tree"
    );

    // P1-1 regression: StartContribute must be blocked while OGS is active.
    ctrl.config.contribute.username = "u".into();
    ctrl.config.contribute.password = "p".into();
    ctrl.dispatch(UserAction::StartContribute);
    assert!(ctrl.contribute.engine.is_none());
    assert_eq!(ctrl.mode, AppMode::Play);

    // Leaving active game releases the lock.
    ctrl.dispatch(UserAction::LeaveOgsActiveGame);
    assert!(!ctrl.is_ogs_analysis_blocked());
    ctrl.install_engine(mock);
    assert!(ctrl.ensure_engine());
}

#[test]
fn campaign_does_not_mutate_global_config_and_corrupt_profile_is_never_overwritten() {
    let dir = temp_dir("safety");
    let profile_path = dir.join("profile.json");
    let mut ctrl = isolated_controller();
    ctrl.rating.profile_path_override = Some(profile_path.clone());
    let orig_rank_cfg = ctrl.config.ai.settings_for("ai:p:rank");

    ctrl.dispatch(UserAction::StartCampaignStage {
        campaign_id: "handicap_ladder".into(),
    });
    assert_eq!(
        ctrl.config.ai.settings_for("ai:p:rank"),
        orig_rank_cfg,
        "campaign stage must NOT mutate global config.ai"
    );
    assert_eq!(ctrl.rating.campaign_ai_kyu_override, Some(10.0));

    // P1-5 regression: corrupt profile JSON is backed up and refuses silent overwrite.
    let corrupt_json = "{not valid json!!!";
    std::fs::write(&profile_path, corrupt_json).unwrap();
    ctrl.dispatch(UserAction::RefreshRatingProfile);
    assert!(ctrl.rating.profile_corrupt);
    assert!(profile_path.with_extension("json.corrupt.bak").is_file());

    ctrl.dispatch(UserAction::RecordRatedGame {
        player_color: Color::Black,
        score: 1.0,
        opponent_name: "AI".into(),
        opponent_rating: 1500.0,
    });
    assert_eq!(
        std::fs::read_to_string(&profile_path).unwrap(),
        corrupt_json,
        "corrupt profile must NOT be silently overwritten"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
