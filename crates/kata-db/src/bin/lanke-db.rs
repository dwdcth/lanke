//! CLI utility for `kata-db` bulk import, stats, migration, and SGF export.

use std::path::PathBuf;

use kata_db::{GoDatabase, export_game_sgf, import_dojo_pack, import_path, migrate_legacy_records};

fn usage() -> ! {
    eprintln!(
        "Usage:\n\
         \x20 lanke-db import <db_dir> <file_or_dir_or_zip> [--collection <name>]\n\
         \x20 lanke-db import-dojo <db_dir> <dir_or_zip> [--pack <name>]\n\
         \x20 lanke-db migrate-records <db_dir> <records_dir>\n\
         \x20 lanke-db stats <db_dir>\n\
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
