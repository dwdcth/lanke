# kata_rs

A native Rust rewrite of [KaTrain](https://github.com/sanderland/katrain) (Go/Baduk training & analysis studio powered by KataGo), built with [CPUI](https://github.com/DEEIX-AI/cpui) (`cpui 0.4.3`) for pure-CPU native desktop rendering with zero WebView/GPU dependencies, plus a native **MCP (`kata-mcp`)** server so external AI agents can play and analyze Go directly.

## Workspace Architecture (5 Layered Crates)

- `crates/kata-core`: Pure domain & codecs (zero UI/process deps) — Go rules engine (captures, color-aware ko, suicide across 7 rulesets, handicap), SGF FF[4] parser/writer + KaTrain `KT` (f16+gzip+base64) analysis codec, arena `GameTree`, `Game` state machine with $O(1)$ board cache, `TsumegoFrame`, `Config` (`migrate()` + forward-compatible `extra`), and bilingual `i18n` (`zh-CN` / `en`).
- `crates/kata-engine`: KataGo Analysis Engine JSON-lines protocol (`AnalysisClient`) decoupled from pluggable `EngineTransport` (`LocalProcessTransport`, `WebSocketTransport` with `rustls` `ring` + auto-reconnect/resend, and deterministic `MockEngine`).
- `crates/kata-ai`: Pluggable `AiStrategy` trait + declarative `ParamSpec` metadata + `AiRegistry` implementing all 17 KaTrain AI strategies (`ai:default`, `ai:handicap`, `ai:antimirror`, `ai:jigo`, `ai:scoreloss`, `ai:simple`, `ai:settle`, `ai:policy`, `ai:p:weighted`, `ai:p:pick`, `ai:p:rank`, `ai:p:influence`, `ai:p:territory`, `ai:p:local`, `ai:p:tenuki`, `ai:human`, `ai:pro`), calibrated Elo/rank tables, and `GameReport` analytics (numerically parity-tested against upstream Python KaTrain).
- `crates/kata-ui`: Native CPUI 0.4.3 desktop application (`kata-rs` binary) cleanly split into a UI-agnostic `AppController` / `BoardGeometry` / `view_model` sublayer (zero `cpui` imports) and a thin CPUI adapter layer with cached wood/3D-stone pure-CPU Goban, dual-curve Winrate/Score graph, scrollable Move Tree, 9 modal dialogs, full KaTrain keyboard shortcuts, and 9 headless `cpui::Offscreen` visual regression tests.
- `crates/kata-mcp`: Standard **Model Context Protocol (JSON-RPC 2.0 over stdio)** server (`kata-mcp` binary, zero GUI dependency) exposing 14 Go-playing & analysis tools + 4 live resources + optional atomic `--sync-sgf` export so external LLMs/agents can play Go against humans or any of the 17 KaTrain bots.

## Building & Running

```bash
# Build both the desktop studio (`kata-rs`) and MCP server (`kata-mcp`)
cargo build --workspace

# Run the desktop Go studio (optionally pass an .sgf file)
cargo run --bin kata-rs -- [optional.sgf]

# Run the full test suite & clippy lint gate
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Using the MCP Server (`kata-mcp`) for External AI Play

`kata-mcp` speaks standard MCP JSON-RPC 2.0 over `stdin`/`stdout` (NDJSON).

### Example MCP Client Configuration (Claude Code / Antigravity / Cursor / Claude Desktop)

With local KataGo:
```json
{
  "mcpServers": {
    "kata-go": {
      "command": "/mnt/s790/project/kata_rs/target/release/kata-mcp",
      "args": [
        "--katago", "/path/to/katago",
        "--model", "/path/to/model.bin.gz",
        "--engine-config", "/path/to/analysis_config.cfg",
        "--sync-sgf", "/tmp/live_mcp_game.sgf"
      ]
    }
  }
}
```

Offline / Mock mode (full Go rules + synthetic board-aware analysis + all 17 AI bots without a GPU):
```json
{
  "mcpServers": {
    "kata-go-mock": {
      "command": "/mnt/s790/project/kata_rs/target/debug/kata-mcp",
      "args": ["--mock"]
    }
  }
}
```

### Exposed MCP Tools (14) & Resources (4)
- **Tools**: `new_game`, `get_board`, `play_move` (with optional `auto_reply_ai`), `ai_move` (any of 17 KaTrain strategies), `analyze_position`, `undo`, `redo`, `resign`, `navigate`, `load_sgf`, `export_sgf`, `game_report`, `list_ai_strategies`, `tsumego_frame`.
- **Resources**: `kata://game/board`, `kata://game/status`, `kata://game/sgf`, `kata://ai/strategies`.
