//! Phase A unit tests (all temp-dir isolated, zero `~/.katrain` touches,
//! explicit nonexistent engine path so no local binary is ever probed).

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use kata_core::{
    AnalysisResponse, BoardSize, CoachBackend, Color, Config, Coord, Move, MoveInfo, NodeId,
    PlayerType, RootInfo, Ruleset,
};

use crate::actions::{NewGameParams, UserAction};
use crate::controller::AppController;

fn isolated_controller() -> AppController {
    let mut cfg = Config::default();
    cfg.engine.katago = "/nonexistent/katago".into();
    cfg.engine.model = "/nonexistent/model.bin.gz".into();
    cfg.coach.backend = CoachBackend::Disabled;
    AppController::new(cfg)
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("kata_rs_phase_a_{tag}_{}_{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn fake_response(query_id: &str, visits: u64, score_lead: f64, winrate: f64) -> AnalysisResponse {
    AnalysisResponse {
        id: query_id.to_string(),
        root_info: Some(RootInfo {
            current_player: "B".into(),
            score_lead,
            winrate,
            visits,
            ..RootInfo::default()
        }),
        move_infos: vec![MoveInfo {
            move_gtp: "Q16".into(),
            order: 0,
            prior: 0.25,
            visits,
            winrate,
            score_lead,
            pv: vec!["Q16".into()],
            ..MoveInfo::default()
        }],
        ..AnalysisResponse::default()
    }
}

#[test]
fn draft_mode_isolates_moves_and_bumps_game_gen() {
    let mut ctrl = isolated_controller();
    let base_gen = ctrl.game.game_gen;
    let first = ctrl
        .game
        .play(Move::play(Color::Black, 3, 3), true)
        .expect("play D4");
    ctrl.dispatch(UserAction::ToggleDraftMode);
    assert!(ctrl.game.is_in_draft());
    let draft_gen = ctrl.game.game_gen;
    assert_eq!(draft_gen, base_gen, "enter_draft preserves game_gen until exit_draft");

    let _draft_move = ctrl
        .game
        .play(Move::play(Color::White, 15, 15), true)
        .expect("play Q16 in draft");
    assert_ne!(ctrl.game.current, first);

    ctrl.dispatch(UserAction::ToggleDraftMode);
    assert!(!ctrl.game.is_in_draft());
    assert!(ctrl.game.game_gen > draft_gen);
    assert_eq!(ctrl.game.current, first);
    assert!(
        ctrl.game.tree.ordered_children(first).is_empty(),
        "draft moves must not pollute the real game tree"
    );
}

#[test]
fn ancient_area_places_seat_stones_white_first_zero_komi() {
    let mut ctrl = isolated_controller();
    ctrl.dispatch(UserAction::NewGame(NewGameParams {
        board_size: BoardSize::square(19),
        komi: 7.5, // overridden to 0.0 for AncientArea
        handicap: 4, // overridden to 0 for AncientArea
        ruleset: Ruleset::AncientArea,
        black_type: PlayerType::Human,
        black_subtype: "game:normal".into(),
        white_type: PlayerType::Human,
        white_subtype: "game:normal".into(),
        black_name: None,
        white_name: None,
    }));
    assert_eq!(ctrl.game.tree.ruleset, Ruleset::AncientArea);
    assert_eq!(ctrl.game.tree.komi, 0.0);
    assert_eq!(ctrl.game.next_player(), Color::White);
    let root = ctrl.game.tree.root;
    assert_eq!(ctrl.game.tree.node(root).get_property("PL"), Some("W"));
    assert_eq!(ctrl.game.board.at(Coord::new(3, 3)), Some(Color::Black));
    assert_eq!(ctrl.game.board.at(Coord::new(15, 15)), Some(Color::Black));
    assert_eq!(ctrl.game.board.at(Coord::new(3, 15)), Some(Color::White));
    assert_eq!(ctrl.game.board.at(Coord::new(15, 3)), Some(Color::White));
}

#[test]
fn eval_settled_blocks_stale_low_visit_overwrite() {
    let mut ctrl = isolated_controller();
    ctrl.config.engine.max_visits = 100;
    ctrl.config.engine.settled_visit_ratio = 0.9;
    assert!(!ctrl.is_eval_settled(50));
    assert!(ctrl.is_eval_settled(90));

    let root = ctrl.game.tree.root;
    let high = fake_response("q-high", 120, 1.5, 0.56);
    ctrl.game
        .tree
        .set_analysis(root, &high, None, false, None, false);
    assert_eq!(ctrl.game.tree.node(root).analysis.root_visits(), 120);

    // Low-visit non-partial analysis arriving while existing analysis is settled
    // must be ignored by controller/analysis.rs logic.
    let low = fake_response("q-low", 20, 9.0, 0.90);
    ctrl.handle_engine_event(kata_engine::EngineEvent::AnalysisResult {
        query_id: kata_engine::QueryId("q-low".into()),
        node_id: root,
        generation: 0,
        response: Box::new(low),
        partial: false,
        refine_move: None,
        find_alternatives: false,
        region_of_interest: None,
        ai_request_id: None,
    });
    assert_eq!(ctrl.game.tree.node(root).analysis.root_visits(), 120);
    assert!((ctrl.game.tree.node(root).analysis.score().unwrap() - 1.5).abs() < 1e-9);
}

#[test]
fn undo_delete_branch_restores_and_rejects_cross_game() {
    let mut ctrl = isolated_controller();
    let m1 = ctrl
        .game
        .play(Move::play(Color::Black, 3, 3), true)
        .expect("m1");
    let m2 = ctrl
        .game
        .play(Move::play(Color::White, 15, 3), true)
        .expect("m2");
    let root = ctrl.game.tree.root;
    assert!(ctrl.game.set_current_node(root).is_ok());

    ctrl.dispatch(UserAction::DeleteBranch(m1));
    assert!(ctrl.last_deleted_branch.is_some());
    assert!(ctrl.game.tree.ordered_children(root).is_empty());

    ctrl.dispatch(UserAction::UndoDeleteBranch);
    assert!(ctrl.last_deleted_branch.is_none());
    assert_eq!(ctrl.game.tree.ordered_children(root), vec![m1]);
    assert_eq!(ctrl.game.tree.ordered_children(m1), vec![m2]);

    // Cross-game mismatch must reject restoration safely.
    ctrl.dispatch(UserAction::DeleteBranch(m1));
    assert!(ctrl.last_deleted_branch.is_some());
    ctrl.dispatch(UserAction::NewGame(NewGameParams {
        board_size: BoardSize::square(9),
        komi: 7.5,
        handicap: 0,
        ruleset: Ruleset::Chinese,
        black_type: PlayerType::Human,
        black_subtype: "game:normal".into(),
        white_type: PlayerType::Human,
        white_subtype: "game:normal".into(),
        black_name: None,
        white_name: None,
    }));
    ctrl.dispatch(UserAction::UndoDeleteBranch);
    assert!(ctrl.last_deleted_branch.is_none());
    assert!(
        ctrl.game
            .tree
            .ordered_children(ctrl.game.tree.root)
            .is_empty()
    );
}

#[test]
fn prev_and_next_blunder_jump_turning_points() {
    let mut ctrl = isolated_controller();
    let root = ctrl.game.tree.root;
    ctrl.game.tree.set_analysis(
        root,
        &fake_response("r", 100, 0.0, 0.50),
        None,
        false,
        None,
        false,
    );
    let n1 = ctrl
        .game
        .play(Move::play(Color::Black, 3, 3), true)
        .expect("n1");
    ctrl.game.tree.set_analysis(
        n1,
        &fake_response("1", 100, -12.0, 0.25), // Black blunder
        None,
        false,
        None,
        false,
    );
    let n2 = ctrl
        .game
        .play(Move::play(Color::White, 15, 15), true)
        .expect("n2");
    ctrl.game.tree.set_analysis(
        n2,
        &fake_response("2", 100, -12.0, 0.25), // clean
        None,
        false,
        None,
        false,
    );
    let n3 = ctrl
        .game
        .play(Move::play(Color::Black, 10, 10), true)
        .expect("n3");
    ctrl.game.tree.set_analysis(
        n3,
        &fake_response("3", 100, -25.0, 0.08), // second Black blunder
        None,
        false,
        None,
        false,
    );
    ctrl.game.set_current_node(root).expect("rewind");
    ctrl.dispatch(UserAction::NextBlunder);
    assert_eq!(ctrl.game.current, n1);
    ctrl.dispatch(UserAction::NextBlunder);
    assert_eq!(ctrl.game.current, n3);
    ctrl.dispatch(UserAction::PrevBlunder);
    assert_eq!(ctrl.game.current, n1);
}

#[test]
fn records_crud_clearable_note_traversal_reject_and_inplace_patch() {
    let dir = temp_dir("records");
    let mut ctrl = isolated_controller();
    ctrl.records.dir_override = Some(dir.clone());
    let _ = ctrl.game.play(Move::play(Color::Black, 3, 3), true);

    ctrl.dispatch(UserAction::SaveCurrentToRecords(Some("sample".into())));
    assert_eq!(ctrl.records.entries.len(), 1);
    assert_eq!(ctrl.records.entries[0].name, "sample.sgf");

    // Set note then clear it back to empty string.
    ctrl.dispatch(UserAction::SetRecordNote {
        name: "sample.sgf".into(),
        note: "复盘笔记".into(),
    });
    assert_eq!(ctrl.records.entries[0].note, "复盘笔记");
    ctrl.dispatch(UserAction::SetRecordNote {
        name: "sample.sgf".into(),
        note: String::new(),
    });
    assert_eq!(ctrl.records.entries[0].note, "");

    // In-place C[] comment patch.
    ctrl.dispatch(UserAction::SaveCommentAtCurrent("此手抢占星位".into()));
    let raw = std::fs::read_to_string(dir.join("sample.sgf")).expect("read patched sgf");
    assert!(raw.contains("此手抢占星位"));

    // Rename & path traversal rejection.
    ctrl.dispatch(UserAction::RenameRecord {
        old_name: "sample.sgf".into(),
        new_name: "renamed.sgf".into(),
    });
    assert_eq!(ctrl.records.entries[0].name, "renamed.sgf");
    ctrl.dispatch(UserAction::OpenRecord("../escape.sgf".into()));
    assert!(ctrl.records.last_error.is_some());

    // Delete moves into trash (removed from listing).
    ctrl.dispatch(UserAction::DeleteRecord("renamed.sgf".into()));
    assert!(ctrl.records.entries.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn offline_coach_facts_report_empty_corner_and_adjacency() {
    let mut ctrl = isolated_controller();
    let _m1 = ctrl
        .game
        .play(Move::play(Color::Black, 3, 3), true)
        .expect("D4 empty corner");
    ctrl.dispatch(UserAction::ExplainCurrentMove);
    let facts1 = ctrl.coach.facts.as_ref().expect("facts for move 1");
    assert!(facts1.is_empty_corner, "D4 on empty board is an empty corner");
    assert!(
        facts1.touch_facts.describe_zh().contains("未碰未挨"),
        "empty corner must say 未碰未挨: {}",
        facts1.touch_facts.describe_zh()
    );

    let _m2 = ctrl
        .game
        .play(Move::play(Color::White, 4, 3), true)
        .expect("E4 adjacent to D4");
    ctrl.dispatch(UserAction::ExplainCurrentMove);
    let facts2 = ctrl.coach.facts.as_ref().expect("facts for move 2");
    assert!(!facts2.is_empty_corner);
    assert_eq!(facts2.touch_facts.enemy_adjacent, 1);
    assert!(!facts2.touch_facts.describe_zh().contains("未碰未挨"));
    assert_ne!(NodeId(0), ctrl.game.current);
}

#[test]
fn exit_draft_discards_late_out_of_bounds_analysis_without_panic() {
    let mut ctrl = isolated_controller();
    let _m1 = ctrl
        .game
        .play(Move::play(Color::Black, 3, 3), true)
        .expect("m1");
    ctrl.dispatch(UserAction::ToggleDraftMode);
    let draft_node = ctrl
        .game
        .play(Move::play(Color::White, 15, 15), true)
        .expect("draft move");
    assert!(draft_node.0 >= 2);
    ctrl.dispatch(UserAction::ToggleDraftMode);
    assert!(draft_node.0 >= ctrl.game.tree.nodes.len());

    // Late analysis arriving for the vanished draft node must be ignored safely.
    ctrl.handle_engine_event(kata_engine::EngineEvent::AnalysisResult {
        query_id: kata_engine::QueryId("late-draft".into()),
        node_id: draft_node,
        generation: 0,
        response: Box::new(fake_response("late-draft", 500, 3.0, 0.70)),
        partial: false,
        refine_move: None,
        find_alternatives: false,
        region_of_interest: None,
        ai_request_id: None,
    });
    assert_eq!(ctrl.game.tree.nodes.len(), 2);
}

#[test]
fn records_open_supports_zgf_and_ngf_formats() {
    let dir = temp_dir("formats");
    let mut ctrl = isolated_controller();
    ctrl.records.dir_override = Some(dir.clone());
    std::fs::write(
        dir.join("ancient.zgf"),
        "(;GM[1]FF[4]SZ[19]RU[ancient-area]KM[0];B[pd];W[dp])",
    )
    .expect("write zgf");
    ctrl.dispatch(UserAction::OpenRecord("ancient.zgf".into()));
    assert!(
        ctrl.records.last_error.is_none(),
        "zgf should open cleanly: {:?}",
        ctrl.records.last_error
    );
    assert_eq!(ctrl.records.active_name.as_deref(), Some("ancient.zgf"));

    // Comment edit on non-SGF stays in memory and must not overwrite file with SGF bytes.
    let before = std::fs::read_to_string(dir.join("ancient.zgf")).unwrap();
    ctrl.dispatch(UserAction::SaveCommentAtCurrent("仅内存注释".into()));
    assert_eq!(std::fs::read_to_string(dir.join("ancient.zgf")).unwrap(), before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn save_comment_at_current_falls_back_cleanly_after_tree_mutation() {
    let dir = temp_dir("comment_fallback");
    let mut ctrl = isolated_controller();
    ctrl.records.dir_override = Some(dir.clone());
    let m1 = ctrl
        .game
        .play(Move::play(Color::Black, 3, 3), true)
        .expect("m1");
    let m2 = ctrl
        .game
        .play(Move::play(Color::White, 15, 3), true)
        .expect("m2");
    ctrl.dispatch(UserAction::SaveCurrentToRecords(Some("tree.sgf".into())));

    // Mutate tree structure by adding a variation off m1.
    ctrl.game.set_current_node(m1).unwrap();
    let branch = ctrl
        .game
        .play(Move::play(Color::White, 3, 15), true)
        .expect("branch");
    assert_ne!(branch, m2);
    ctrl.dispatch(UserAction::SaveCommentAtCurrent("变化图注释".into()));

    let saved = std::fs::read_to_string(dir.join("tree.sgf")).expect("read saved sgf");
    assert!(saved.contains("变化图注释"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn eval_guard_blocks_unsettled_downgrade_but_allows_forced_reanalyze() {
    let mut ctrl = isolated_controller();
    ctrl.config.engine.max_visits = 500;
    ctrl.config.engine.settled_visit_ratio = 0.9;
    let root = ctrl.game.tree.root;
    // 300 < 450 (unsettled) must still NOT be downgraded by a 25v final result.
    ctrl.game.tree.set_analysis(
        root,
        &fake_response("hi", 300, 2.0, 0.58),
        None,
        false,
        None,
        false,
    );
    ctrl.handle_engine_event(kata_engine::EngineEvent::AnalysisResult {
        query_id: kata_engine::QueryId("lo".into()),
        node_id: root,
        generation: 0,
        response: Box::new(fake_response("lo", 25, 9.0, 0.90)),
        partial: false,
        refine_move: None,
        find_alternatives: false,
        region_of_interest: None,
        ai_request_id: None,
    });
    assert_eq!(ctrl.game.tree.node(root).analysis.root_visits(), 300);

    // Explicit forced reanalyze (simulated via force_overwrite_nodes) overwrites once.
    ctrl.force_overwrite_nodes.insert(root);
    ctrl.handle_engine_event(kata_engine::EngineEvent::AnalysisResult {
        query_id: kata_engine::QueryId("forced".into()),
        node_id: root,
        generation: 0,
        response: Box::new(fake_response("forced", 100, -1.0, 0.45)),
        partial: false,
        refine_move: None,
        find_alternatives: false,
        region_of_interest: None,
        ai_request_id: None,
    });
    assert_eq!(ctrl.game.tree.node(root).analysis.root_visits(), 100);
    assert!((ctrl.game.tree.node(root).analysis.score().unwrap() + 1.0).abs() < 1e-9);
}

#[test]
fn coach_chunk_drops_stale_job_epoch_on_same_node() {
    let mut ctrl = isolated_controller();
    let m1 = ctrl
        .game
        .play(Move::play(Color::Black, 3, 3), true)
        .expect("m1");
    ctrl.coach.running = true;
    ctrl.coach.active_game_gen = ctrl.game.game_gen;
    ctrl.coach.active_node = Some(m1);
    ctrl.coach.active_job_epoch = 2;

    ctrl.on_coach_chunk(crate::controller::CoachChunkUpdate {
        game_gen: ctrl.game.game_gen,
        job_epoch: 1, // stale epoch on SAME node
        node_id: m1,
        delta: "旧流垃圾".into(),
        done: false,
        error: None,
        expected_coord: None,
        prefill: None,
    });
    assert!(ctrl.coach.raw_stream.is_empty());

    ctrl.on_coach_chunk(crate::controller::CoachChunkUpdate {
        game_gen: ctrl.game.game_gen,
        job_epoch: 2,
        node_id: m1,
        delta: "新流正文".into(),
        done: false,
        error: None,
        expected_coord: None,
        prefill: None,
    });
    assert_eq!(ctrl.coach.raw_stream, "新流正文");
}

#[test]
fn coach_general_llm_auto_profile_grounds_data_and_flags_hallucination() {
    use kata_core::{AnalysisData, CoachApiMode, CoachBackend, CoachPromptProfile, MoveInfo, RootInfo};

    let mut ctrl = isolated_controller();
    ctrl.config.coach.backend = CoachBackend::OpenAiCompat;
    ctrl.config.coach.api_endpoint_mode = CoachApiMode::ChatCompletions;
    ctrl.config.coach.api_model = "deepseek-chat".into();
    ctrl.config.coach.prompt_profile = CoachPromptProfile::Auto;

    let root = ctrl.game.current;
    let m1 = ctrl
        .game
        .play(Move::play(Color::Black, 15, 15), true) // Q16
        .expect("m1");
    let m2 = ctrl
        .game
        .play(Move::play(Color::White, 3, 3), true) // D4
        .expect("m2");
    // Attach KataGo analysis to m1 (before D4) and m2 (after D4)
    ctrl.game.tree.node_mut(m1).analysis = AnalysisData {
        root: Some(RootInfo {
            visits: 400,
            winrate: 0.48,
            score_lead: -0.5,
            ..RootInfo::default()
        }),
        moves: [(
            "D16".to_string(),
            MoveInfo {
                move_gtp: "D16".into(),
                visits: 250,
                winrate: 0.48,
                score_lead: -0.5,
                order: 0,
                pv: vec!["D16".into(), "Q4".into(), "D4".into()],
                ..MoveInfo::default()
            },
        )]
        .into_iter()
        .collect(),
        ..AnalysisData::default()
    };
    ctrl.game.tree.node_mut(m2).analysis = AnalysisData {
        root: Some(RootInfo {
            visits: 200,
            winrate: 0.523,
            score_lead: 1.2,
            ..RootInfo::default()
        }),
        ..AnalysisData::default()
    };
    assert_ne!(root, m2);

    ctrl.explain_current_move();
    let job = ctrl.coach.pending_job.clone().expect("pending job");
    assert_eq!(ctrl.coach.active_profile, CoachPromptProfile::GeneralLlm);
    assert!(job.request.prefill.is_empty());
    assert!(job.prefill.is_none());
    assert!(job.request.user_prompt.contains("黑方视角 48.0%"));
    assert!(job.request.user_prompt.contains("黑方视角 52.3%"));
    assert!(job.request.user_prompt.contains("白D16 → 黑Q4 → 白D4"));
    assert!(job.request.user_prompt.contains("第1手 黑棋Q16"));

    // Streaming completion keeps genuine KataGo % and warns on ungrounded coord K12
    ctrl.on_coach_chunk(crate::controller::CoachChunkUpdate {
        game_gen: job.game_gen,
        job_epoch: job.job_epoch,
        node_id: job.node_id,
        delta: "白棋落子 D4 后黑方胜率 52.3%，后续不要考虑 K12。".into(),
        done: true,
        error: None,
        expected_coord: job.expected_coord.clone(),
        prefill: job.prefill.clone(),
    });
    assert!(ctrl.coach.display_text.contains("52.3%"));
    assert!(
        ctrl.coach
            .last_error
            .as_deref()
            .is_some_and(|e| e.contains("K12")),
        "expected ungrounded coord warning, got {:?}",
        ctrl.coach.last_error
    );
}

#[test]
fn coach_local_llama_auto_profile_stays_logos_compact_with_prefill() {
    use kata_core::{CoachBackend, CoachPromptProfile};

    let mut ctrl = isolated_controller();
    ctrl.config.coach.backend = CoachBackend::LocalLlama;
    ctrl.config.coach.prompt_profile = CoachPromptProfile::Auto;
    let _m1 = ctrl
        .game
        .play(Move::play(Color::Black, 3, 3), true)
        .expect("m1");
    ctrl.explain_current_move();
    let job = ctrl.coach.pending_job.clone().expect("pending job");
    assert_eq!(ctrl.coach.active_profile, CoachPromptProfile::LogosCompact);
    assert!(!job.request.prefill.is_empty());
    assert!(job.prefill.is_some());
    // LogosCompact sanitizer strips percentages
    ctrl.on_coach_chunk(crate::controller::CoachChunkUpdate {
        game_gen: job.game_gen,
        job_epoch: job.job_epoch,
        node_id: job.node_id,
        delta: "黑棋 D4 占角，胜率55.0%。".into(),
        done: true,
        error: None,
        expected_coord: job.expected_coord.clone(),
        prefill: job.prefill.clone(),
    });
    assert!(!ctrl.coach.display_text.contains('%'));
}
