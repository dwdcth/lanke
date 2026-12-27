# kata_rs

A native Rust rewrite of [KaTrain](https://github.com/sanderland/katrain) (Go/Baduk training & analysis studio powered by KataGo), built with [CPUI](https://github.com/DEEIX-AI/cpui) for pure-CPU native desktop rendering with zero WebView/GPU dependencies.

## Workspace Architecture

- `crates/kata-core`: Go rules engine (capture, ko, suicide, rulesets, handicap), SGF FF[4] parser & writer (including KaTrain `KT` f16+gzip+base64 analysis chunks), arena `GameTree`, `Game` state machine, `TsumegoFrame`, `Config`, and `i18n`.
- `crates/kata-engine`: KataGo Analysis Engine JSON-lines protocol client (local subprocess & custom command), WebSocket `RemoteKataGoEngine`, priority queue & continuous pondering, and deterministic `MockEngine`.
- `crates/kata-ai`: All 16 KaTrain AI strategies (`Default`, `Handicap`, `Antimirror`, `Jigo`, `ScoreLoss`, `SimpleOwnership`, `SettleStones`, `Policy`, `Weighted`, `Pick`, `Rank`, `Influence`, `Territory`, `Local`, `Tenuki`, `Human`, `Pro`), calibrated Elo/rank estimation, and `GameReport` analytics.
- `crates/kata-ui`: Native CPUI 0.4.3 desktop application (`kata-rs` binary) with pure-CPU Go board, winrate/score graph, interactive move tree, analysis overlays, modals, shortcuts, audio feedback, and headless `cpui::Offscreen` visual regression tests.
