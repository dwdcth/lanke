//! Phase 5 integration tests:
//! 1. Expanded 198-player seed dictionary uniqueness, alias collision hygiene,
//!    and resolution of newly added masters + FineArt instructor aliases.
//! 2. Dojo store `count_dojo_problems`, `list_due_dojo_problems`, and SRS update.
//! 3. Head-to-Head matchups, opening repertoire stats, `GameQuery.opening_code`,
//!    career era trends, and win-method / game-length profile stats.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use kata_core::{DojoProblem, DojoTopic, SrsCard, parse_sgf};
use kata_db::{
    GameQuery, GameSource, GoDatabase, IngestOutcome, MatchContext, PlayerRegistry, PreparedGame,
    StyleQueryConfig, normalize_alias_key, seed_players::seed_players,
};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("lanke_db_p5_{tag}_{}_{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn prep(sgf: &str, label: &str) -> PreparedGame {
    let tree = parse_sgf(sgf).unwrap();
    PreparedGame::from_tree(&tree, sgf.as_bytes(), sgf.to_string(), GameSource::ImportFile, label.into())
}

#[test]
fn expanded_seed_dictionary_ids_unique_and_aliases_resolve() {
    let seeds = seed_players();
    assert!(seeds.len() >= 190, "expected >= 190 seeds, got {}", seeds.len());
    let mut ids = HashSet::new();
    let mut alias_owners: HashMap<String, Vec<u32>> = HashMap::new();
    for spec in &seeds {
        let id = spec.entity.player_id;
        assert!((1..=999_999).contains(&id), "seed id out of range: {id}");
        assert!(ids.insert(id), "duplicate seed player_id {id}");
        for s in [
            &spec.entity.zh_hans,
            &spec.entity.zh_hant,
            &spec.entity.ja,
            &spec.entity.ko,
            &spec.entity.en,
        ]
        .into_iter()
        .flatten()
        {
            alias_owners
                .entry(normalize_alias_key(s))
                .or_default()
                .push(id);
        }
        for a in spec.extra_aliases {
            alias_owners
                .entry(normalize_alias_key(a))
                .or_default()
                .push(id);
        }
    }
    // Check that only the intentional homonym pair (26, 27) shares a normalized key.
    for (k, mut owners) in alias_owners {
        owners.sort();
        owners.dedup();
        if owners.len() > 1 {
            assert_eq!(
                owners,
                vec![26, 27],
                "unexpected alias collision on key `{k}`: {owners:?}"
            );
        }
    }

    let (reg, _) = PlayerRegistry::load_with_seed_diff(Vec::new(), Vec::new());
    let ctx = MatchContext::default();
    assert_eq!(reg.resolve_readonly("Ishida Yoshio", ctx), Some(111));
    assert_eq!(reg.resolve_readonly("O Rissei", ctx), Some(112));
    assert_eq!(reg.resolve_readonly("Hashimoto Utaro", ctx), Some(113));
    assert_eq!(reg.resolve_readonly("王元均", ctx), Some(173));
    assert_eq!(reg.resolve_readonly("绝艺指导B", ctx), Some(106));
    // Ambiguous short aliases were removed (P2-B1).
    assert_eq!(reg.resolve_readonly("pjh", ctx), None);
    assert_eq!(reg.resolve_readonly("natsu88", ctx), None);
    assert_eq!(reg.resolve_readonly("Zen", ctx), None);
    assert_eq!(reg.resolve_readonly("DeepZenGo", ctx), Some(110));
    // Homonym pair (26, 27) disambiguates by played_year, defaulting to min-id.
    assert_eq!(
        reg.resolve_readonly("Lee Jihyun", MatchContext { played_year: Some(2005), ..ctx }),
        Some(26)
    );
    assert_eq!(
        reg.resolve_readonly("Lee Jihyun", MatchContext { played_year: Some(2015), ..ctx }),
        Some(27)
    );
    assert_eq!(reg.resolve_readonly("Lee Jihyun", ctx), Some(26));
}

#[test]
fn dojo_count_and_due_listing_with_srs_update() {
    let dir = temp_dir("dojo_p5");
    let db = GoDatabase::open(&dir).unwrap();
    let p1 = db.create_or_get_dojo_pack("PackA", false).unwrap();
    let p2 = db.create_or_get_dojo_pack("PackB", true).unwrap();

    let mk = |id: &str, topic: DojoTopic, sgf: &str, x: u8, y: u8| DojoProblem {
        id: id.into(),
        title: id.into(),
        topic,
        rank_label: "5k".into(),
        board_size: kata_core::BoardSize::square(9),
        first_player: kata_core::Color::Black,
        komi: 0.0,
        roi: None,
        setup_stones: vec![
            kata_core::Move::play(kata_core::Color::Black, x, y),
            kata_core::Move::play(kata_core::Color::White, x + 1, y),
        ],
        solution_tree_sgf: sgf.into(),
        source_note: String::new(),
        source_game_gen: None,
        lesson_brief: None,
        srs: SrsCard::default(),
    };
    let d1 = db
        .ingest_dojo_problem(
            p1,
            mk("ld1", DojoTopic::LifeDeath, "(;GM[1]SZ[9]AB[cc][dc]AW[cd])", 1, 1),
            false,
        )
        .unwrap()
        .unwrap();
    db.ingest_dojo_problem(
        p1,
        mk("ts1", DojoTopic::Tesuji, "(;GM[1]SZ[9]AB[dd][ed]AW[de])", 2, 3),
        false,
    )
    .unwrap()
    .unwrap();
    db.ingest_dojo_problem(
        p2,
        mk("ld2", DojoTopic::LifeDeath, "(;GM[1]SZ[9]AB[ff][gf]AW[fe])", 4, 4),
        true,
    )
    .unwrap()
    .unwrap();

    assert_eq!(db.count_dojo_problems(None, None).unwrap(), 3);
    assert_eq!(db.count_dojo_problems(Some(DojoTopic::LifeDeath), None).unwrap(), 2);
    assert_eq!(db.count_dojo_problems(Some(DojoTopic::LifeDeath), Some(p1)).unwrap(), 1);
    assert_eq!(db.count_dojo_problems(None, Some(p2)).unwrap(), 1);

    let now_ms = 1_000_000_000_000u64;
    let due_before = db.list_due_dojo_problems(now_ms, Some(DojoTopic::LifeDeath), None, 10).unwrap();
    assert_eq!(due_before.len(), 2);

    // Push d1's due date into the future -> drops out of due listing.
    let card = SrsCard {
        reps: 2,
        next_due_ms: now_ms + 86_400_000,
        ..SrsCard::default()
    };
    db.update_dojo_srs(d1, card.clone()).unwrap();
    let due_after = db.list_due_dojo_problems(now_ms, Some(DojoTopic::LifeDeath), None, 10).unwrap();
    assert_eq!(due_after.len(), 1);
    assert!(due_after[0].ai_judge_only);

    // Updating a missing dojo_id returns NotFound.
    assert!(db.update_dojo_srs(999_999, card).is_err());

    // Push 150 future-scheduled problems and 1 due problem at the tail:
    // due secondary index finds it immediately regardless of ordering.
    let mut batch = Vec::new();
    for i in 0..150u8 {
        let mut prob = mk(&format!("f{i}"), DojoTopic::LifeDeath, "(;GM[1]SZ[19])", 0, 0);
        prob.board_size = kata_core::BoardSize::square(19);
        // Asymmetric anchor stones break all 8 D4 symmetries so all 150 positions are unique.
        prob.setup_stones = vec![
            kata_core::Move::play(kata_core::Color::Black, 1, 0),
            kata_core::Move::play(kata_core::Color::White, 0, 2),
            kata_core::Move::play(kata_core::Color::Black, 2 + (i % 15), 2 + (i / 15)),
        ];
        prob.srs.next_due_ms = now_ms + 86_400_000 * 10;
        batch.push((prob, false));
    }
    let mut tail_due = mk("tail-due", DojoTopic::LifeDeath, "(;GM[1]SZ[19])", 0, 0);
    tail_due.board_size = kata_core::BoardSize::square(19);
    tail_due.setup_stones = vec![
        kata_core::Move::play(kata_core::Color::Black, 0, 0),
        kata_core::Move::play(kata_core::Color::White, 18, 18),
    ];
    tail_due.srs.next_due_ms = now_ms - 5;
    batch.push((tail_due, false));
    let ids = db.ingest_dojo_batch(p1, batch).unwrap();
    let tail_id = ids.last().unwrap().unwrap();
    assert_eq!(db.count_dojo_problems(None, None).unwrap(), 154);
    assert_eq!(db.count_dojo_problems(None, Some(p1)).unwrap(), 153);
    assert_eq!(db.count_dojo_problems(None, Some(999)).unwrap(), 0);
    let due_now = db.list_due_dojo_problems(now_ms, Some(DojoTopic::LifeDeath), Some(p1), 10).unwrap();
    assert_eq!(due_now.len(), 1);
    assert_eq!(due_now[0].dojo_id, tail_id);
}

fn make_long_game(pb: &str, pw: &str, date: &str, re: &str, extra_moves: usize, double_star: bool) -> String {
    let prefix = if double_star {
        ";B[pd];W[dp];B[pp];W[dd]"
    } else {
        ";B[pd];W[dp];B[qp];W[dd]"
    };
    let mut s = format!("(;GM[1]FF[4]SZ[19]PB[{pb}]PW[{pw}]DT[{date}]RE[{re}]{prefix}");
    let cols = b"abcdefghjklmnopqrst";
    for (idx, ply) in (4..extra_moves).enumerate() {
        let color = if ply % 2 == 0 { "B" } else { "W" };
        let c = cols[idx % 17] as char;
        let r = (b'a' + ((idx / 17) * 2 + 1).min(18) as u8) as char;
        let coord = format!("{c}{r}");
        if ["pd", "dp", "pp", "qp", "dd"].contains(&coord.as_str()) {
            continue;
        }
        s.push_str(&format!(";{color}[{coord}]"));
    }
    s.push(')');
    s
}

#[test]
fn analytics_h2h_openings_career_trend_and_game_profile() {
    let dir = temp_dir("analytics");
    let db = GoDatabase::open(&dir).unwrap();
    let cfg = StyleQueryConfig::default();

    let games = [
        make_long_game("Shin Jinseo", "Ke Jie", "2018-05-01", "B+R", 40, true),
        make_long_game("Ke Jie", "Shin Jinseo", "2019-06-01", "W+1.5", 42, true),
        make_long_game("Shin Jinseo", "Ke Jie", "2023-07-01", "B+12.5", 44, false),
        make_long_game("Ke Jie", "Shin Jinseo", "2024-08-01", "B+R", 46, false),
    ];
    for (i, g) in games.iter().enumerate() {
        let outcome = db.ingest_game(prep(g, &format!("h{i}")), None).unwrap();
        assert!(matches!(outcome, IngestOutcome::Inserted(_)));
    }

    let h2h = db.head_to_head(1, 28, &cfg).unwrap();
    assert_eq!(h2h.total_games, 4);
    assert_eq!(h2h.a_wins, 3);
    assert_eq!(h2h.b_wins, 1);
    assert_eq!(h2h.a_as_black_wins, 2);
    assert_eq!(h2h.a_as_white_wins, 1);
    assert_eq!(h2h.a_as_white_losses, 1);
    assert_eq!(h2h.first_date, 20180501);
    assert_eq!(h2h.last_date, 20240801);
    assert_eq!(h2h.recent_results.len(), 4);

    let openings = db.player_opening_report(1, &cfg).unwrap();
    assert!(!openings.is_empty());
    let first_op = openings[0].opening_code;
    let filtered = db
        .list_games(&GameQuery {
            player_id: Some(1),
            opening_code: Some(first_op),
            limit: 20,
            ..GameQuery::default()
        })
        .unwrap();
    assert!(!filtered.is_empty());
    assert!(filtered.iter().all(|item| item.meta.opening_code == first_op));

    let trend = db.player_career_trend(1, Some(2), &cfg).unwrap();
    assert!(trend.len() >= 2, "expected multiple career buckets, got {}", trend.len());
    assert_eq!(trend.iter().map(|b| b.games).sum::<u32>(), 4);

    let prof = db.player_game_profile_stats(1, &cfg).unwrap();
    assert_eq!(prof.games, 4);
    assert_eq!(prof.resign_wins, 1);
    assert_eq!(prof.resign_losses, 1);
    assert_eq!(prof.counted_wins, 2);
    assert_eq!(prof.close_wins, 1); // W+1.5
    assert_eq!(prof.short_games, 4);

    // Symmetry check: head_to_head(28, 1) mirrors (1, 28).
    let rev = db.head_to_head(28, 1, &cfg).unwrap();
    assert_eq!(rev.a_wins, h2h.b_wins);
    assert_eq!(rev.b_wins, h2h.a_wins);
    assert_eq!(rev.a_as_black_wins, 1);
    assert_eq!(rev.a_as_white_losses, 2);
    // recent_results are descending by date: 2024 (L=-1), 2023 (W=1), 2019 (W=1), 2018 (W=1).
    let outcomes: Vec<i8> = h2h.recent_results.iter().map(|r| r.2).collect();
    assert_eq!(outcomes, vec![-1, 1, 1, 1]);

    // Single-pass bundle matches standalone queries.
    let bundle = db.player_analytics_bundle(1, Some(28), &cfg).unwrap();
    let bh = bundle.h2h.unwrap();
    assert_eq!(bh.total_games, h2h.total_games);
    assert_eq!(bh.a_wins, h2h.a_wins);
    assert_eq!(bh.recent_results, h2h.recent_results);
    assert_eq!(bundle.openings.len(), openings.len());
    assert_eq!(bundle.game_stats.games, prof.games);
    assert_eq!(bundle.game_stats.close_wins, prof.close_wins);

    // filter_white & date_range filters.
    let white_cfg = StyleQueryConfig {
        filter_white: Some(true),
        ..cfg.clone()
    };
    let h2h_w = db.head_to_head(1, 28, &white_cfg).unwrap();
    assert_eq!(h2h_w.total_games, 2);
    assert_eq!(h2h_w.a_wins, 1);
    assert_eq!(h2h_w.b_wins, 1);

    // Jigo (0) vs Unknown (2) + counted/close losses boundary (W+2.5 == 25).
    let extra = [
        make_long_game("Shin Jinseo", "Ke Jie", "2025-01-01", "Jigo", 38, true),
        make_long_game("Shin Jinseo", "Ke Jie", "2025-01-02", "", 36, false),
        make_long_game("Shin Jinseo", "Ke Jie", "2025-01-03", "W+2.5", 34, true),
    ];
    for (i, g) in extra.iter().enumerate() {
        db.ingest_game(prep(g, &format!("ex{i}")), None).unwrap();
    }
    let h2h2 = db.head_to_head(1, 28, &cfg).unwrap();
    assert_eq!(h2h2.draws, 1);
    assert_eq!(h2h2.recent_results[0].2, -1); // W+2.5 -> A lost
    assert_eq!(h2h2.recent_results[1].2, 2);  // empty RE -> unknown/void (2)
    assert_eq!(h2h2.recent_results[2].2, 0);  // Jigo -> draw (0)
    let prof2 = db.player_game_profile_stats(1, &cfg).unwrap();
    assert_eq!(prof2.counted_losses, 1);
    assert_eq!(prof2.close_losses, 1);
}
