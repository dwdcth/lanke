//! CLI utility for `kata-db` bulk import, stats, migration, and SGF export.

use std::path::PathBuf;

use kata_db::{
    GoDatabase, StyleQueryConfig, export_game_sgf, import_dojo_pack, import_path,
    migrate_legacy_records,
};

fn usage() -> ! {
    eprintln!(
        "Usage:\n\
         \x20 lanke-db import <db_dir> <file_or_dir_or_zip> [--collection <name>]\n\
         \x20 lanke-db import-dojo <db_dir> <dir_or_zip> [--pack <name>]\n\
         \x20 lanke-db migrate-records <db_dir> <records_dir>\n\
         \x20 lanke-db migrate-players <db_dir>\n\
         \x20 lanke-db stats <db_dir>\n\
         \x20 lanke-db compact <db_dir>\n\
         \x20 lanke-db players <db_dir> [query]\n\
         \x20 lanke-db profile <db_dir> <player_id>\n\
         \x20 lanke-db calibrate <db_dir>\n\
         \x20 lanke-db h2h <db_dir> <player_a> <player_b>\n\
         \x20 lanke-db openings <db_dir> <player_id>\n\
         \x20 lanke-db trend <db_dir> <player_id>\n\
         \x20 lanke-db l2stats <db_dir> <player_id>\n\
         \x20 lanke-db export <db_dir> <game_id> <out.sgf> [--edition <id>]"
    );
    std::process::exit(2);
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        usage();
    }
    let cmd = args[0].as_str();
    let db_dir = PathBuf::from(&args[1]);
    let db = match GoDatabase::open(&db_dir) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("error opening db {}: {e}", db_dir.display());
            std::process::exit(1);
        }
    };

    match cmd {
        "import" => {
            if args.len() < 3 {
                usage();
            }
            let src = PathBuf::from(&args[2]);
            let coll = flag_value(&args[3..], "--collection");
            match import_path(&db, &src, coll.as_deref()) {
                Ok(r) => {
                    println!(
                        "import done: scanned={} inserted={} dedup_raw={} merged={} new_editions={} upgraded={} skipped_junk={} skipped_broken={}",
                        r.scanned, r.inserted, r.dedup_raw, r.dedup_meta_merged,
                        r.new_editions, r.upgraded_partial, r.skipped_junk, r.skipped_broken
                    );
                    for e in &r.errors {
                        eprintln!("  warn: {e}");
                    }
                }
                Err(e) => {
                    eprintln!("import failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        "import-dojo" => {
            if args.len() < 3 {
                usage();
            }
            let src = PathBuf::from(&args[2]);
            let pack = flag_value(&args[3..], "--pack").unwrap_or_else(|| {
                src.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("dojo")
                    .to_string()
            });
            match import_dojo_pack(&db, &src, &pack) {
                Ok(r) => println!(
                    "import-dojo done: scanned={} inserted={} dedup={} skipped_junk={} skipped_broken={}",
                    r.scanned, r.inserted, r.dedup_raw, r.skipped_junk, r.skipped_broken
                ),
                Err(e) => {
                    eprintln!("import-dojo failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        "migrate-records" => {
            if args.len() < 3 {
                usage();
            }
            let src = PathBuf::from(&args[2]);
            match migrate_legacy_records(&db, &src) {
                Ok(r) => println!(
                    "migrate-records done: scanned={} inserted={} dedup_raw={} merged={} new_editions={} broken={}",
                    r.scanned, r.inserted, r.dedup_raw, r.dedup_meta_merged,
                    r.new_editions, r.skipped_broken
                ),
                Err(e) => {
                    eprintln!("migrate-records failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        "migrate-players" => match db.backfill_players_and_styles() {
            Ok(n) => println!("migrate-players done: updated={n}"),
            Err(e) => {
                eprintln!("migrate-players failed: {e}");
                std::process::exit(1);
            }
        },
        "stats" => match db.stats() {
            Ok(s) => {
                println!(
                    "games={} trashed={} editions={} collections={} players={} dojo={} disk_mb={:.2} mem_idx={}",
                    s.total_games,
                    s.trashed_games,
                    s.total_editions,
                    s.total_collections,
                    s.total_players,
                    s.total_dojo_problems,
                    s.disk_bytes as f64 / (1024.0 * 1024.0),
                    s.in_memory_index_active
                );
            }
            Err(e) => {
                eprintln!("stats failed: {e}");
                std::process::exit(1);
            }
        },
        "compact" => {
            if let Ok(before) = db.stats() {
                println!(
                    "compact start: games={} dojo={} disk_mb={:.2}",
                    before.total_games,
                    before.total_dojo_problems,
                    before.disk_bytes as f64 / (1024.0 * 1024.0)
                );
            }
            if let Err(e) = db.compact() {
                eprintln!("compact failed: {e}");
                std::process::exit(1);
            }
            match db.stats() {
                Ok(after) => println!(
                    "compact done: games={} dojo={} disk_mb={:.2}",
                    after.total_games,
                    after.total_dojo_problems,
                    after.disk_bytes as f64 / (1024.0 * 1024.0)
                ),
                Err(e) => {
                    eprintln!("compact stats failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        "players" => {
            let query = args.get(2).map(String::as_str).unwrap_or("");
            for p in db.list_players(query, 50) {
                println!(
                    "#{}\t{}\t{}\tgames={}",
                    p.entity.player_id,
                    p.entity.canonical_name,
                    if p.entity.country.is_empty() { "-" } else { &p.entity.country },
                    p.game_count
                );
            }
        }
        "profile" => {
            if args.len() < 3 {
                usage();
            }
            let pid: u32 = args[2].parse().unwrap_or_else(|_| usage());
            match db.player_style_profile(pid, &StyleQueryConfig::default()) {
                Ok(prof) => {
                    let name = db
                        .get_player(pid)
                        .map(|e| e.canonical_name)
                        .unwrap_or_else(|| format!("#{pid}"));
                    println!(
                        "player #{pid} ({name}): scanned={} valid={} ai={} W/L/D={}/{}/{}\n\
                         \x20 territory={:.1} aggression={:.1} flexibility={:.1} modern={:.1} ko={:.1} sharpness={:?}\n\
                         \x20 tags={:?}",
                        prof.games_scanned,
                        prof.valid_games,
                        prof.ai_games,
                        prof.wins,
                        prof.losses,
                        prof.draws,
                        prof.territory,
                        prof.aggression,
                        prof.flexibility,
                        prof.modern_opening,
                        prof.ko_tenacity,
                        prof.sharpness,
                        prof.tags
                    );
                }
                Err(e) => {
                    eprintln!("profile failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        "calibrate" => match db.calibrate_style_baseline() {
            Ok(b) => println!(
                "calibrated baseline: low_line={:.3}±{:.3} contact={:.3}±{:.3} tenuki={:.3}±{:.3} star={:.3}±{:.3} ko={:.3}±{:.3}",
                b.opening_low_line.mean,
                b.opening_low_line.std_dev,
                b.contact_rate.mean,
                b.contact_rate.std_dev,
                b.tenuki_rate.mean,
                b.tenuki_rate.std_dev,
                b.star_rate.mean,
                b.star_rate.std_dev,
                b.ko_move_rate.mean,
                b.ko_move_rate.std_dev
            ),
            Err(e) => {
                eprintln!("calibrate failed: {e}");
                std::process::exit(1);
            }
        },
        "h2h" => {
            if args.len() != 4 {
                usage();
            }
            let a: u32 = args[2].parse().unwrap_or_else(|_| usage());
            let b: u32 = args[3].parse().unwrap_or_else(|_| usage());
            let fmt_date = |d: u32| -> String {
                if d == 0 {
                    "-".into()
                } else {
                    format!("{:04}-{:02}-{:02}", d / 10_000, (d / 100) % 100, d % 100)
                }
            };
            match db.head_to_head(a, b, &StyleQueryConfig::default()) {
                Ok(r) => println!(
                    "h2h #{a} vs #{b}: total={} {}-{} (draws={}) B:{}-{} W:{}-{} avg_moves={:.1} dates={}..{} top_openings={:?}",
                    r.total_games,
                    r.a_wins,
                    r.b_wins,
                    r.draws,
                    r.a_as_black_wins,
                    r.a_as_black_losses,
                    r.a_as_white_wins,
                    r.a_as_white_losses,
                    r.avg_moves,
                    fmt_date(r.first_date),
                    fmt_date(r.last_date),
                    r.top_openings
                ),
                Err(e) => {
                    eprintln!("h2h failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        "openings" => {
            if args.len() != 3 {
                usage();
            }
            let pid: u32 = args[2].parse().unwrap_or_else(|_| usage());
            if db.get_player(pid).is_none() {
                eprintln!("player #{pid} not found in registry");
            }
            match db.player_opening_report(pid, &StyleQueryConfig::default()) {
                Ok(list) => {
                    for o in list {
                        println!(
                            "op={}\tgames={}\tW={}\tL={}\tD={}\tB={}/{}\tW={}/{}",
                            o.opening_code, o.games, o.wins, o.losses, o.draws,
                            o.black_wins, o.as_black, o.white_wins, o.as_white
                        );
                    }
                }
                Err(e) => {
                    eprintln!("openings failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        "l2stats" => {
            if args.len() != 3 {
                usage();
            }
            let pid: u32 = args[2].parse().unwrap_or_else(|_| usage());
            if db.get_player(pid).is_none() {
                eprintln!("player #{pid} not found in registry");
            }
            match db.player_l2_deep_stats(pid, &StyleQueryConfig::default()) {
                Ok(s) => println!(
                    "l2stats #{pid}: ai_games={} comeback={}/{} blown={}/{} top1={:?} acpl={:?} rank={:?} blunders100={:?} solidity={:?}",
                    s.ai_games,
                    s.comeback_wins,
                    s.deep_deficit_games,
                    s.blown_leads,
                    s.big_lead_games,
                    s.top1_match_rate,
                    s.overall_acpl,
                    s.estimated_rank_band,
                    s.blunders_per_100,
                    s.territory_solidity
                ),
                Err(e) => {
                    eprintln!("l2stats failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        "trend" => {
            if args.len() != 3 {
                usage();
            }
            let pid: u32 = args[2].parse().unwrap_or_else(|_| usage());
            if db.get_player(pid).is_none() {
                eprintln!("player #{pid} not found in registry");
            }
            match db.player_career_trend(pid, None, &StyleQueryConfig::default()) {
                Ok(list) => {
                    for b in list {
                        println!(
                            "{}-{}:\tgames={}\tWR={:.1}%\tterr={:.1}\taggr={:.1}\tmod={:.1}\tflex={:.1}\tavg_mv={:.1}",
                            b.start_year, b.end_year, b.games, b.winrate_pct,
                            b.territory, b.aggression, b.modern_opening, b.flexibility, b.avg_moves
                        );
                    }
                }
                Err(e) => {
                    eprintln!("trend failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        "export" => {
            if args.len() < 4 {
                usage();
            }
            let game_id: u64 = args[2].parse().unwrap_or_else(|_| usage());
            let out = PathBuf::from(&args[3]);
            let ed_id: u16 = flag_value(&args[4..], "--edition")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            if let Err(e) = export_game_sgf(&db, game_id, ed_id, &out) {
                eprintln!("export failed: {e}");
                std::process::exit(1);
            }
            println!("exported game {game_id} (edition {ed_id}) -> {}", out.display());
        }
        _ => usage(),
    }
}
