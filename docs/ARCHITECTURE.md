# LanKe (烂柯棋道) — Architecture & Layered Design Specification

> Goal: An independent, high-performance pure-Rust Go/Baduk studio and MCP server using [CPUI](https://github.com/DEEIX-AI/cpui) (`cpui 0.4.3`, pure-CPU native desktop rendering, zero WebView/GPU dependencies).
>
> Designed for **clean layering, extensibility, testability, and effortless tracking of three independent upstreams**:
> 1. **Upstream KaTrain** (`sanderland/katrain`) — Go rules, SGF/KT format, teaching mechanics, AI strategies, Elo tables, config schema.
> 2. **Upstream KataGo** (`lightvector/KataGo`) — Analysis Engine JSON-lines protocol, new `rootInfo`/`moveInfos` fields, human-like SL models, new override settings.
> 3. **Upstream CPUI** (`DEEIX-AI/cpui`) — Evolving `0.4.x` → `0.5.x` immediate-mode UI APIs.

---

## 1. Strict Acyclic Layered Workspace (4 Crates)

```
┌──────────────────────────────────────────────────────────────────────┐
│ Layer 4: crates/kata-ui  (Presentation & Application Controller)     │
│  ├─ UI-agnostic sublayer: actions, board_geometry, controller,       │
│  │  view_model  (ZERO cpui imports; 100% unit-testable w/ MockEngine)│
│  └─ Thin CPUI 0.4.3 adapter: cpui_compat, bus (UiBus), theme, app,   │
│     shortcuts, sound, views/{board,graph,movetree,controls,modals}   │
├──────────────────────────────────────────────────────────────────────┤
│ Layer 3: crates/kata-ai  (Pluggable AI Strategy System & Analytics)  │
│  ├─ AiStrategy trait + ParamSpec metadata + AiRegistry               │
│  ├─ Strategy families: engine, ownership, policy, pick, human        │
│  └─ Calibrated Elo/rank tables & GameReport analytics                │
├──────────────────────────────────────────────────────────────────────┤
│ Layer 2: crates/kata-engine  (KataGo Protocol & Transport Ports)     │
│  ├─ AnalysisEngine trait (high-level port for AI & UI)               │
│  ├─ Protocol layer: JSON query builder, ponder diffing, priority,    │
│  │  query generation/cancellation (AnalysisClient)                   │
│  └─ Pluggable EngineTransport: LocalProcess / WebSocket / Mock       │
├──────────────────────────────────────────────────────────────────────┤
│ Layer 1: crates/kata-core  (Pure Domain & Codecs — Zero UI/Process)  │
│  ├─ Go rules (BoardState, captures, ko, suicide, 7 rulesets)         │
│  ├─ Arena GameTree / GameNode (NodeId, Send, zero Rc<RefCell>)       │
│  ├─ SGF FF[4] parser/writer + KaTrain KT (f16+gzip+base64) codec     │
│  ├─ Game state machine, TsumegoFrame, Config (+migrate), i18n        │
└──────────────────────────────────────────────────────────────────────┘
```

### Dependency Rules (Hard Invariant)
- `kata-core` depends on **NO** workspace crate, **NO** `cpui`, **NO** subprocess/network crates.
- `kata-engine` depends ONLY on `kata-core`.
- `kata-ai` depends ONLY on `kata-core` and `kata-engine`.
- `kata-ui` depends on `kata-core`, `kata-engine`, `kata-ai`, `cpui*`.
- Inside `kata-ui`, `actions.rs`, `board_geometry.rs`, `controller.rs`, and `view_model.rs` **MUST NOT** import `cpui`!

---

- **Note**: The workspace has since grown to 5 crates (`kata-core`, `kata-engine`, `kata-ai`, `kata-ui` -> `lanke`, `kata-mcp` -> `lanke-mcp`) with unified JSON locales in `crates/kata-core/assets/locales/*.json`.

## 2. Upstream Tracking & Anti-Corruption Boundaries

| Upstream | Change Surface | Isolation Mechanism in `kata_rs` |
|---|---|---|
| **KataGo** | New JSON fields in `rootInfo`, `moveInfos`, top-level response, or `overrideSettings` | `#[serde(flatten)] pub extra: BTreeMap<String, Value>` on `RootInfo`, `MoveInfo`, `AnalysisResponse`; `QueryOptions.extra_settings` pass-through; `ProtocolCapabilities` flags. Unknown fields never fail parsing and survive round-trip. |
| **KaTrain (Core)** | SGF properties, `KT` format versions, `config.json` keys, scoring rules, tsumego frame | Lossless `GameNode.properties: BTreeMap<String, Vec<String>>` preserves all unknown SGF properties; `KTV` version check in `decode_kt_analysis`; `#[serde(flatten)] extra` + `Config::migrate()` on all config sections. |
| **KaTrain (AI)** | New AI bots, tweaked parameters, updated Elo calibration tables | `AiStrategy` trait + `AiRegistry` + declarative `ParamSpec` metadata. Adding a new bot = adding 1 struct implementing `AiStrategy` and registering it — **UI AI Settings modal renders params dynamically from `ParamSpec` with zero UI code edits**. Elo tables live as pure constants in `kata-ai/src/rank.rs`. |
| **KaTrain (Backends)** | New engine backends (Contribute, HTTP, IPC, etc.) | `EngineTransport` trait cleanly separates wire transport (`LocalProcessTransport`, `WebSocketTransport`, `MockEngine`) from protocol/query/ponder management (`AnalysisClient`). |
| **CPUI (`0.4.x` → `0.5.x`)** | Widget builders, `Theme` fields, `Painter`/`Frame` API shifts | Business logic lives in `kata-ui/src/controller.rs` (zero `cpui` imports). CPUI idioms/helpers are centralized in `kata-ui/src/cpui_compat.rs` and `theme.rs`. |

---

## 3. Upstream 1-to-1 Reference Map (`.ref/katrain/`)

Every module maps cleanly to upstream KaTrain so future upstream commits/diffs can be ported mechanically:

| Upstream KaTrain File | `kata_rs` Target Module(s) |
|---|---|
| `katrain/core/constants.py` | `kata-core/src/types.rs`, `kata-ai/src/rank.rs`, `kata-ai/src/registry.rs` |
| `katrain/core/utils.py` | `kata-core/src/types.rs`, `kata-core/src/analysis.rs`, `kata-ai/src/sampling.rs` |
| `katrain/core/game_node.py` | `kata-core/src/tree.rs`, `kata-core/src/analysis.rs` |
| `pysgf` (`BaseGoNode`, `BaseGoGame`, `Move`) | `kata-core/src/types.rs`, `kata-core/src/sgf.rs`, `kata-core/src/tree.rs` |
| `katrain/core/game.py` | `kata-core/src/board.rs`, `kata-core/src/game.rs` |
| `katrain/core/tsumego_frame.py` | `kata-core/src/tsumego.rs` |
| `katrain/core/base_katrain.py` + `config.json` | `kata-core/src/config.rs` |
| `katrain/core/lang.py` + `i18n/locales/{cn,en}` | `kata-core/src/i18n.rs` |
| `katrain/core/engine.py` | `kata-engine/src/{protocol,client,local,transport}.rs` |
| `katrain/core/remote_engine.py` | `kata-engine/src/remote.rs` |
| `katrain/core/ai.py` | `kata-ai/src/{strategy,registry,rank,report,sampling,strategies/*}.rs` |
| `katrain/__main__.py` | `kata-ui/src/{actions,controller,shortcuts,app,main}.rs` |
| `katrain/gui/badukpan.py` | `kata-ui/src/board_geometry.rs`, `kata-ui/src/views/board.rs` |
| `katrain/gui/widgets/graph.py` | `kata-ui/src/views/graph.rs` |
| `katrain/gui/widgets/movetree.py` | `kata-ui/src/views/movetree.rs` |
| `katrain/gui/controlspanel.py` | `kata-ui/src/views/controls.rs` |
| `katrain/gui/popups.py` | `kata-ui/src/views/modals.rs` |
| `katrain/gui/theme.py` | `kata-ui/src/theme.rs` |
| `katrain/gui/sound.py` | `kata-ui/src/sound.rs` |

---

## 4. Frozen Cross-Crate Contracts (DO NOT BREAK IN WORKTREES)

The initial commit on `main` defines the **frozen public types & traits** across all 4 crates:
- `kata-core`: `Color`, `Coord`, `BoardSize`, `Move`, `Ruleset`, `RegionOfInterest`, `PlayerType`, `GameType`, `AppMode`, `PlayerInfo`, `RootInfo`, `MoveInfo`, `CandidateMove`, `AnalysisData`, `AnalysisResponse`, `NodeId`, `GameNode`, `GameTree`, `BoardState`, `Game`, `SgfMark`, `SgfSaveOptions`, `TsumegoFrameResult`, `Config`, `EngineConfig`, `GeneralConfig`, `TimerConfig`, `GameConfig`, `TrainerConfig`, `AiConfig`, `UiStateConfig`, `EngineBackend`, `TopMoveDisplay`, `Lang`, `CoreError`.
- `kata-engine`: `QueryId`, `AvoidMoves`, `QueryOptions`, `AnalysisQuery`, `EngineStatus`, `ProtocolCapabilities`, `EngineEvent`, `EngineEventSink`, `EngineTransport`, `TransportEvent`, `AnalysisEngine`, `AnalysisClient`, `LocalProcessTransport`, `WebSocketTransport`, `MockEngine`, `create_engine`, `EngineError`.
- `kata-ai`: `StrategyCategory`, `ParamKind`, `ParamSpec`, `StrategyMetadata`, `AiMoveDecision`, `AiMovePlan`, `StrategyContext`, `AiStrategy`, `AiRegistry`, `AI_STRATEGIES_RECOMMENDED_ORDER`, `PlayerReportStats`, `GameReport`, `generate_game_report`, `format_rank_label`, `interp1d`, `interp2d`, `AiError`.
- `kata-ui`: `UserAction`, `ExtraAnalysisKind`, `OverlayKind`, `NewGameParams`, `BoardGeometry`, `BoardRect`, `AppController`, `AppMsg`, `UiBus`, `KataApp`.

### Rules for Adding Helper Methods During Parallel Worktree Development
- Each worktree may **add** new internal modules, private items, and **additive** public methods inside its OWN crate (`crates/kata-<x>/`).
- **NEVER** rename, remove, or change the signature of any frozen public struct field, enum variant, trait method, or free function from commit 1 without coordinating in the main-workspace merge phase!
- **NEVER** edit files outside your assigned crate directory while working in a sub-worktree.

---

## 5. CPUI 0.4.3 Engineering & Visual Design Standards


All `kata-ui` code MUST follow these verified `cpui 0.4.3` rules:
1. **Native OS window chrome & lifecycle**: Use `Options::new(app_window_title(lang)).size(1360, 860)` (Chinese: `"烂柯棋道"` / `"爛柯棋道"`, non-Chinese: `"LanKe"`, keeping default `decorations(true)` — never draw fake Windows `[−][□][×]` buttons on macOS!). In `App::update`, ALWAYS keep `if app.windows().is_empty() { app.quit(); }` so closing the window exits cleanly.
2. **Thread bridging via `UiBus`**: `EngineEventSink` forwards every `EngineEvent` into `UiBus::send(AppMsg::Engine(ev))` which calls `waker.wake()`. `App::update` drains `rx.try_recv()` and updates `AppController`.
3. **High-performance pure-CPU Go board (`custom_area` + `App::paint`)**:
   - Use `ui.custom_area(TAG_BOARD, Sizing::FILL, Sizing::FILL).revision(board_rev).track_pointer().opaque().response()`.
   - Cache procedural wood-grain board background RGBA buffer & anti-aliased 3D-shaded black/white stone RGBA sprites keyed by pixel size so `App::paint` blits cleanly via `frame.pixels_scaled(...)` + vector overlays (`frame.stroke`, `frame.fill_path`, `frame.text`, `frame.rounded`).
   - Increment `board_rev` only when board state, analysis, hover coord, PV animation step, ROI selection, or size changes.
4. **CPUI 0.4.3 API traps to avoid**:
   - `resp.press_started` is `pub(crate)` — detect drag start via `resp.pressed() && drag_start.is_none()`.
   - `ui.row().wrap()` does not exist — use `ui.flow().gap(6)`.
   - Colors with alpha: `Color::hex(0xRRGGBB).alpha(0.20)`.
   - `ui.file_dialog_result("key")` ONLY returns `Some` on the single frame the dialog closes — poll it **unconditionally** at top of `App::ui`, never inside a button `if` block!
   - `ui.dialog("id")` opening: use one-shot `bool` trigger (`if self.open_modal_once { self.open_modal_once = false; ui.open_dialog("id"); }`). Never call `ui.open_dialog` every frame.
   - Escape guard: record `let modal_was_open = ...` before rendering modals so `Esc` closes the modal instead of triggering board actions.
   - Avoid Rust `E0502` / `E0499` borrow conflicts: extract `let t = ui.theme(); let accent = t.accent;` BEFORE calling `ui.text(...)` or `ui.button(...)`.
   - Key every dynamic loop widget with `ui.key(stable_id, |ui| ...)`.
   - Tool-path inputs in Engine Settings: fixed-width left label + status badge (`已识别`/`未找到`) + non-clobbering one-shot autofill guard (`*_autofilled: bool`).
5. **Visual verification**: Implement `#[cfg(test)]` headless `cpui::Offscreen` PNG export tests rendering realistic populated board + graph + move tree + controls in both Light and Dark themes (and key modals) at `1360×860`.
6. **Hygiene**:
   - Zero `todo!()`, `unimplemented!()`, leftover `dbg!`/`println!` diagnostics.
   - All tests use isolated temp directories (`std::env::temp_dir()`) and NEVER touch `~/.lanke` or `~/.katrain` or real user files.
   - Keep individual source files modular and clean (prefer < 600–800 lines per file; split large views/strategies into focused submodules).

---

## 6. Incremental Enhancements (2026-12-27, merge phase)

Additions absorbed during the `feat/katrain-rewrite` integration, on top of
the four-worktree parallel build. None break the frozen contracts — every
change is an additive field, method or module.

### 6.1 kata-core

- **O(1) board snapshots** — `Game::board_cache: HashMap<NodeId, BoardState>`.
  `play` and `set_current_node` populate the cache; repeated wheel-scrolls,
  graph clicks and variation hovering replay nothing. Structural tree
  mutations (branch deletes, insert-mode tail copies) call
  `Game::invalidate_board_cache()` wholesale — paths of still-reachable
  nodes never change, so wholesale invalidation is the conservative choice.
- **`AnalysisResponse::ownership_stdev: Option<Vec<f32>>`** (`#[serde(default)]`) —
  forward-compatible capture of newer KataGo `ownershipStdev` payloads.

### 6.2 kata-engine

- **GPU tuning detection** — the local transport's stderr reader recognizes
  KataGo's first-startup OpenCL/TensorRT `Tuning` messages (case-insensitive,
  reported once) and surfaces them as
  `TransportEvent::StatusChanged { Starting, "GPU tuning in progress…" }`
  so the UI status badge can explain the startup delay.

### 6.3 kata-ui

- **`UiBus` wake coalescing** — `send` only calls `waker.wake()` on the
  false→true edge of an `Arc<AtomicBool>` (`wake_pending`); `App::update`
  clears the flag *before* draining the channel, so high-frequency streaming
  analysis can no longer cause frame storms and no event can sleep through
  a wakeup.
- **Idle-friendly repaint scheduling** — `ui.request_repaint_after` is called
  only while a countdown clock is running or a PV animation is playing.
- **Central intent dispatch** — during a frame's layout, `dispatch` queues
  into `AppController::deferred_actions` (`begin_deferred_frame` /
  `end_deferred_frame`); `KataApp::ui` flushes the queue once the frame is
  complete, so CPUI's within-frame re-layouts can never re-trigger game
  logic side effects.
- **Draggable split** — the goban and the studio panel are separated by
  `ui.resizable(&mut sidebar_w).size_second().min(300).max(520).min_rest(480)`
  (default sidebar width 360 px).
- **Dual-dimension mistake dots** — `StoneView::eval_dot_scale` ∈ [0.25, 1.0]
  is derived from `parent_realized_points_lost` relative to the largest
  eval threshold; the dot colour keeps the 6-tier loss palette, the radius
  now encodes the realized penalty ratio.
- **Candidate table + status bar** — the studio panel gains a
  `ui.table`-based candidate list (选点 / 胜率 / 目差 / 计算量 / PV, top 12)
  and a bottom status bar showing engine status (incl. GPU-tuning notices),
  queue depth, current total visits, a rolling smoothed `v/s` rate
  (`AppController::update_visit_rate`) and rules + komi.
- Keyboard handling uses `Key::Left/Right/Up/Down` (no `ArrowLeft` exists
  in cpui 0.4.3).

### 6.4 Upstream tracking aids

- Core modules carry provenance headers:
  `//! Upstream-Source: katrain/core/…` +
  `//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372`.
- `crates/kata-ai/tests/parity_upstream_ai.rs` freezes numeric vectors
  computed by running the upstream Python formulas directly: interp1d /
  interp2d probes over all six calibrated tables, `elo_to_rank`,
  `rank_n_moves` values and the `100 * 0.75 ** wt_loss` accuracy formula.

### 6.5 Merge-phase verification notes

- `cargo check --workspace --all-targets` — 0 errors, 0 warnings.
- `cargo clippy --workspace --all-targets -- -D warnings` — 0 findings.
- `cargo test --workspace` — 267 tests green (5 consecutive full runs).
- Upstream-truth decisions taken during debugging are commented at the
  code sites (ko/snapback, pysgf handicap order vs
  `tests/data/panda1.sgf`, tsumego ko colour distribution, 13x13/9x9
  9-star hoshi per upstream `badukpan.py`, single-step `undo`,
  `format_winrate` 0.5-tie, `(order, pointsLost)` candidate sort).

---

## 7. MCP Server Extension (`crates/kata-mcp`)

Built directly on Layers 1–3 (`kata-core`, `kata-engine`, `kata-ai`) with **zero `cpui` / GUI dependencies**:
- **Transport**: Synchronous stdio NDJSON JSON-RPC 2.0 (`McpServer::run_stdio`), emitting strictly JSON-RPC frames on `stdout` and diagnostics on `stderr`.
- **Engine Modes**: Real KataGo (`--katago`/`--model`/`--remote-url`/`--config`), offline board-aware `HeuristicMockEngine` (`--mock`), or pure rules/SGF (`--no-engine`).
- **Live GUI Sync**: Optional `--sync-sgf <path>` atomically writes SGF (`tmp` + `rename`) after every board mutation.
- **Tools (14)**: `new_game`, `get_board`, `play_move` (with optional `auto_reply_ai`), `ai_move`, `analyze_position`, `undo`, `redo`, `resign`, `navigate`, `load_sgf`, `export_sgf`, `game_report`, `list_ai_strategies`, `tsumego_frame`.
- **Resources (4)**: `kata://game/board`, `kata://game/status`, `kata://game/sgf`, `kata://ai/strategies`.
