//! `lanke-mcp` CLI binary — stdio MCP server for playing and analyzing Go via LanKe (烂柯棋道).

use std::io::{self, BufReader};
use std::path::PathBuf;
use std::time::Duration;

use kata_core::Config;
use kata_mcp::{EngineMode, McpConfig, McpGameSession, McpServer};

fn print_help() {
    eprintln!(
        "lanke-mcp {} — LanKe (烂柯棋道) Model Context Protocol (stdio JSON-RPC 2.0) server\n\n\
USAGE:\n  \
  lanke-mcp [OPTIONS]\n\n\
OPTIONS:\n  \
  --config <FILE>          Load LanKe JSON config file (default: ~/.lanke/config.json if present)\n  \
  --katago <PATH>          Path to local KataGo binary\n  \
  --model <PATH>           Path to KataGo neural net model (.bin.gz)\n  \
  --human-model <PATH>     Path to KataGo human-like SL model\n  \
  --engine-config <PATH>   Path to KataGo analysis_config.cfg\n  \
  --remote-url <URL>       Connect to remote KataGo WebSocket (ws:// or wss://)\n  \
  --mock                   Use built-in board-aware offline mock engine (no GPU needed)\n  \
  --no-engine              Run pure Go rules/SGF server without starting KataGo\n  \
  --sync-sgf <PATH>        Atomically sync active game SGF to PATH after every move\n  \
  --records <DIR>          Root directory of the local record library (default: config records dir, then ~/.lanke/records)\n  \
  --dojo-root <DIR>        Root directory of the local Dojo problem library (default: ~/.lanke/dojo)\n  \
  --profile <FILE>         Optional player rating profile JSON file (for player_skill_radar)\n  \
  --timeout-secs <N>       Analysis timeout in seconds (default: 45)\n  \
  -h, --help               Show this help\n  \
  -V, --version            Show version",
        env!("CARGO_PKG_VERSION")
    );
}

fn parse_args() -> Result<Option<McpConfig>, String> {
    let mut args = std::env::args().skip(1);
    let mut config_path: Option<PathBuf> = None;
    let mut katago: Option<String> = None;
    let mut model: Option<String> = None;
    let mut human_model: Option<String> = None;
    let mut engine_cfg: Option<String> = None;
    let mut remote_url: Option<String> = None;
    let mut use_mock = false;
    let mut no_engine = false;
    let mut sync_sgf_path: Option<PathBuf> = None;
    let mut records_root: Option<PathBuf> = None;
    let mut dojo_root: Option<PathBuf> = None;
    let mut profile_path: Option<PathBuf> = None;
    let mut timeout_secs: u64 = 45;

    while let Some(arg) = args.next() {
        let mut take_val = |flag: &str| -> Result<String, String> {
            args.next()
                .ok_or_else(|| format!("missing value for {flag}"))
        };
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("lanke-mcp {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "--config" => config_path = Some(PathBuf::from(take_val("--config")?)),
            "--katago" => katago = Some(take_val("--katago")?),
            "--model" => model = Some(take_val("--model")?),
            "--human-model" => human_model = Some(take_val("--human-model")?),
            "--engine-config" => engine_cfg = Some(take_val("--engine-config")?),
            "--remote-url" => remote_url = Some(take_val("--remote-url")?),
            "--mock" => use_mock = true,
            "--no-engine" => no_engine = true,
            "--sync-sgf" => sync_sgf_path = Some(PathBuf::from(take_val("--sync-sgf")?)),
            "--records" => records_root = Some(PathBuf::from(take_val("--records")?)),
            "--dojo-root" => dojo_root = Some(PathBuf::from(take_val("--dojo-root")?)),
            "--profile" => profile_path = Some(PathBuf::from(take_val("--profile")?)),
            "--timeout-secs" => {
                timeout_secs = take_val("--timeout-secs")?
                    .parse::<u64>()
                    .map_err(|_| "invalid --timeout-secs integer".to_string())?;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }

    let mut config = if let Some(p) = &config_path {
        Config::load_from(p).map_err(|e| format!("failed to load config {}: {e}", p.display()))?
    } else {
        let _ = kata_core::migrate_legacy_data_dir(
            &Config::default_data_dir(),
            &Config::legacy_data_dir(),
        );
        let default_p = Config::default_config_path();
        let legacy_p = Config::legacy_config_path();
        if default_p.is_file() {
            Config::load_from(&default_p)
                .or_else(|_| {
                    if legacy_p.is_file() {
                        Config::load_from(&legacy_p)
                    } else {
                        Ok(Config::default())
                    }
                })
                .unwrap_or_default()
        } else if legacy_p.is_file() {
            Config::load_from(&legacy_p).unwrap_or_default()
        } else {
            Config::default()
        }
    };
    config.migrate();

    if let Some(k) = katago {
        config.engine.katago = k;
        config.engine.backend = "local".to_string();
    }
    if let Some(m) = model {
        config.engine.model = m;
    }
    if let Some(hm) = human_model {
        config.engine.humanlike_model = hm;
    }
    if let Some(c) = engine_cfg {
        config.engine.config = c;
    }
    if let Some(url) = remote_url {
        config.engine.remote_url = url;
        config.engine.backend = "remote".to_string();
    }

    let has_explicit_engine = !config.engine.katago.trim().is_empty()
        || !config.engine.remote_url.trim().is_empty()
        || !config.engine.altcommand.trim().is_empty()
        || !config.engine.model.trim().is_empty();

    let has_bundled_engine = kata_engine::local::find_bundled_model().is_some()
        && kata_engine::local::find_katago("").is_ok();

    let engine_mode = if use_mock {
        EngineMode::Mock
    } else if no_engine || (!has_explicit_engine && !has_bundled_engine) {
        EngineMode::None
    } else {
        EngineMode::Configured(Box::new(config.engine.clone()))
    };

    Ok(Some(McpConfig {
        config,
        engine_mode,
        analysis_timeout: Duration::from_secs(timeout_secs.max(1)),
        sync_sgf_path,
        rng_seed: None,
        records_root,
        dojo_root,
        profile_path,
    }))
}

fn main() {
    let cfg = match parse_args() {
        Ok(Some(c)) => c,
        Ok(None) => return,
        Err(e) => {
            eprintln!("lanke-mcp error: {e}");
            std::process::exit(2);
        }
    };
    let session = match McpGameSession::new(cfg) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("lanke-mcp failed to initialize session: {e}");
            std::process::exit(1);
        }
    };
    let mut server = McpServer::new(session);
    let stdin = io::stdin();
    let stdout = io::stdout();
    if let Err(e) = server.run_stdio(BufReader::new(stdin.lock()), stdout.lock()) {
        eprintln!("lanke-mcp io error: {e}");
        std::process::exit(1);
    }
}
