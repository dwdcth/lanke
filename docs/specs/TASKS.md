# kata_rs — Multi-Worktree Task Division & Execution Plan

> Workflow mandated by Technical Manager:
> - **4 parallel git worktrees** branched from `main` (1 crate per worktree, zero overlapping file ownership).
> - **Sub-workspace rule**: Inside each sub-worktree, **ONLY verify syntax correctness** (e.g., `rustfmt --check` / static syntax verification — **DO NOT** run heavy full-workspace `cargo build` / `cargo test` in the 4 worktrees concurrently, and do not duplicate multi-GB `target/` directories across worktrees!).
> - **Main-workspace merge & compile**: After all 4 worktrees complete and commit their branch, merge all 4 branches into the main workspace (`/mnt/s790/project/kata_rs`), remove temporary worktrees, then run full `cargo check --workspace --all-targets`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `cpui::Offscreen` PNG visual tests in the main workspace!

---

## Worktree Layout & Exclusive File Ownership

Create 4 git worktrees under `.worktrees/` (already gitignored):

| Worktree | Path | Branch | Exclusive Ownership | Reference Sources (`.ref/katrain/`) |
|---|---|---|---|---|
| **WT-1 (Core)** | `.worktrees/wt-core` | `feat/kata-core` | `crates/kata-core/**` | `core/{constants,utils,game_node,game,tsumego_frame,base_katrain,lang}.py`, `config.json`, `i18n/locales/{cn,en}` |
| **WT-2 (Engine)** | `.worktrees/wt-engine` | `feat/kata-engine` | `crates/kata-engine/**` | `core/{engine,remote_engine}.py`, `KataGo/analysis_config.cfg` |
| **WT-3 (AI)** | `.worktrees/wt-ai` | `feat/kata-ai` | `crates/kata-ai/**` | `core/ai.py`, `core/constants.py` (Elo grids & option values) |
| **WT-4 (UI)** | `.worktrees/wt-ui` | `feat/kata-ui` | `crates/kata-ui/**` | `__main__.py`, `gui/{badukpan,controlspanel,popups,theme,sound}.py`, `gui/widgets/{graph,movetree}.py` |

> **STRICT BOUNDARY**: A worker in `wt-<x>` MUST ONLY modify files inside `crates/kata-<x>/`. Never edit root `Cargo.toml` or another crate's files inside a sub-worktree. If a worker notices an upstream helper it would like, record it in its final summary for the main-workspace merge step.

---

## Detailed Task Breakdown per Worktree

### Worktree 1: `feat/kata-core` (`crates/kata-core/**`)
1. **`board.rs` (Go Rules Engine)**:
   - Implement union-find / chain-based group tracking matching `BaseGame._validate_move_and_update_chains`:
     - Occupied intersection check, chain merge, opponent group liberty check & capture, prisoner counts, simple Ko & snapback distinction (`ko_or_snapback && captures == 1 && !ignore_ko`).
     - Suicide rules: single-stone suicide always illegal; multi-stone suicide allowed only when `ruleset.allows_suicide()` (`TrompTaylor`, `NewZealand`, or custom JSON `{"suicide": true}`).
     - `clear_coords` (`AE` SGF property support: replay remaining stones cleanly).
     - `rebuild_from_path(tree, node_id)` helper for deterministic undo/redo/jump.
   - Unit tests: captures, corner/edge captures, snapback vs ko, multi-stone suicide under Japanese vs NZ/Tromp-Taylor, `AE` clear placement, rectangular boards (e.g. 9x13).
2. **`analysis.rs` (KataGo Analysis & KaTrain `KT` Codec)**:
   - Implement `encode_kt_analysis` and `decode_kt_analysis` (100% wire-compatible with KaTrain v1.0: 3 base64-encoded gzipped payloads `[ownership_f16, policy_f16, main_json]`; strip per-move `ownership` on save; verify `KTV` version; handle `None` ownership/policy safely).
   - Helper `format_score` & `format_winrate` localized via `Lang`.
   - Unit tests: f16 pack/unpack round-trip, `KT` encode/decode round-trip (including missing policy/ownership), `var_to_grid` orientation (`y=0` bottom row A1), `candidate_moves` sorting & `points_lost`/`winrate_lost` calculation, unknown KataGo JSON fields preserved in `extra`.
3. **`sgf.rs` (Full FF[4] SGF Parser & Serializer)**:
   - Complete recursive/iterative SGF FF[4] parser supporting:
     - Escaped characters (`\]`, `\\`), multi-value properties (`AB[dd][pd]`), point ranges (`AB[aa:cc]` compressed point lists!), nested variations `(...)`, multiple roots (take first cleanly), `B`/`W`/`AB`/`AW`/`AE`/`PL`/`SZ`/`KM`/`RU`/`HA`/`C`/`KT`/`KTV`/`KTSF`/`KTSID`/`MA`/`SQ`/`TR`/`CR`/`LB`/`RE`/`PB`/`PW`/`BR`/`WR`/`DT`/`AP`/`CA`.
     - Strip internal KaTrain comment markers (`SGF_INTERNAL_COMMENTS_MARKER`, `SGF_SEPARATOR_MARKER`) into editable `node.note` cleanly, while preserving all unknown SGF properties losslessly in `node.properties`.
     - Parse SGF marks (`SgfMark`: `MA`, `SQ`, `TR`, `CR`, `LB[coord:text]`) helper `node_marks(tree, node_id) -> Vec<SgfMark>`.
   - Complete SGF serializer (`serialize_sgf`) with proper escaping (`]` and `\`), `KT` embedded analysis when `save_analysis == true`, `MA`/`SQ` top-move marks when `save_marks == true`, KaTrain `C` comments respecting `save_comments_player` & `save_comments_class`, `KTSID`/`KTSF` shortcut restoration, `CA[UTF-8]`, `AP[KaTrainRS:0.1.0]`, `KTV[1.0]`.
   - Unit tests: complex variations, compressed point ranges `aa:cc`, escaped comments, round-trip preservation of unknown properties & `KT` analysis, Fox/OGS handicap SGFs.
4. **`tree.rs` & `game.rs` (Arena Tree & Game State Machine)**:
   - Complete `GameTree::set_analysis` (normal update, `refine_move`, `additional_moves`, `region_of_interest`, `partial`, parent consistency sync with PV prefix).
   - Complete `GameTree::policy_ranking`, `place_handicap_stones` (standard 9x9, 13x13, 19x19 & arbitrary board sizes matching `pysgf`), `add_shortcut`, `remove_shortcut`, `make_mainline`, `delete_branch`, `load_sgf_analysis(node_id)`.
   - Complete `Game`: `from_tree` (including shortcut restoration from `KTSID`/`KTSF` and handicap fallback), `set_current_node` (rebuilds board, blocks during `insert_mode`), `undo`, `redo`, `undo_to_branch`, `undo_to_main_branch`, `find_mistake` (skipping AI moves when configured), `toggle_insert_mode` (complete copy-tail logic from `game.py:514-564`), `manual_score` (exact Japanese ownership scoring algorithm from `game.py:345-397`), `end_result` (double-pass or explicit resign), `analyze_undo` (fractional & integer teaching auto-undo), `format_comment` (move header, score, winrate, point loss, top move, PV, policy rank/best, AI thoughts, SGF note).
   - Unit tests: full play/undo/redo/branch/insert-mode/shortcut/manual-score/teaching-undo lifecycle.
5. **`tsumego.rs`**:
   - Faithfully port `.ref/katrain/katrain/core/tsumego_frame.py` (bounding box detection, margin, ko threat placement, alternating frame fill, komi adjustment, returns `TsumegoFrameResult`).
   - Unit tests on corner life-and-death positions with `ko = false` and `ko = true`.
6. **`config.rs` & `i18n.rs`**:
   - `Config::migrate()` supporting upstream KaTrain `config.json` import (including reading `ui_state.play.analysis_controls` / `ui_state.analyze.analysis_controls` from `extra` if present, and populating default AI strategy settings for all 16 strategies!).
   - Rich bilingual `i18n` table (`Lang::ZhCn` and `Lang::En`) covering all UI labels, menus, analysis tooltips, AI strategy names/descriptions, evaluation messages, and SGF comments.

---

### Worktree 2: `feat/kata-engine` (`crates/kata-engine/**`)
1. **`protocol.rs` (KataGo Analysis JSON Protocol)**:
   - Implement `build_analysis_query` matching `.ref/katrain/katrain/core/engine.py:446-536`:
     - Collect `moves` and `initialStones` along `tree.nodes_from_root(node_id)`; reject cleanly if `clear_placements` (`AE`) are present in path (returning `EngineError::Protocol` with clear message, or optionally flattening board state cleanly — document clearly!).
     - Append `opts.next_move` if present; handle `ownership` (`enable_ownership && next_move.is_none()`).
     - `visits` selection (`opts.visits`, else `fast_visits` if `analyze_fast`, else `max_visits`).
     - `avoidMoves`: for `find_alternatives` (avoid existing analyzed candidate moves for `next_player`, `untilDepth: 1`) AND for `region_of_interest` (avoid all intersections outside ROI for both `B` and `W`, `untilDepth: 1`).
     - `overrideSettings`: always force `"reportAnalysisWinratesAs": "BLACK"`, set `wideRootNoise`, set `maxTime` if `opts.time_limit`, merge `opts.extra_settings`.
     - `ponder_signature` helper (compares two queries ignoring `id`, `maxVisits`, `reportDuringSearchEvery` to prevent redundant ponder restarts!).
     - `terminate_query_json(id)` and `terminate_all_json()` builders.
   - Unit tests: full JSON serialization check against KataGo analysis spec, `avoidMoves` for alternatives & ROI, ponder diff check, `extra_settings` override precedence.
2. **`client.rs` (Unified `AnalysisClient`)**:
   - Clean, lock-hierarchy-safe implementation of `AnalysisEngine` over `Box<dyn EngineTransport>`:
     - Atomic/locked `query_counter`, `base_priority`, `query_generation`.
     - Dedicated writer queue thread (never hold state mutex across blocking `transport.send_line`!).
     - Dedicated event reader loop receiving `TransportEvent` from the transport:
       - Parse `AnalysisResponse` JSON lines; handle `error`, `warning`, `terminateId`, `isDuringSearch` (partial vs final), `noResults`.
       - Discard stale results from previous `generation` or terminated queries.
       - Emit `EngineEvent::AnalysisResult`, `QueryError`, `StatusChanged`, `EngineError`, `StderrLine`, `QueriesRemaining`.
     - `on_new_game()`: bump `base_priority` & `query_generation`, drain pending queue, terminate active queries, clear ponder state.
     - `stop_pondering()`, `terminate_query()`, `terminate_node_queries()`, `restart()`, `shutdown()` (graceful thread join without deadlocks!).
     - On `TransportEvent::Reconnected`: automatically resend all outstanding in-flight queries (just like `RemoteKataGoEngine._resend_outstanding`!).
3. **`local.rs` (`LocalProcessTransport`)**:
   - Executable path discovery: explicit `config.katago`, bundled relative `katago` paths, `PATH` search (+ `/opt/homebrew/bin` on macOS).
   - Direct `argv` spawning for `EngineBackend::Local`: `[exe, "analysis", "-model", model, ("-human-model", human_model if exists), "-config", cfg, "-override-config", "homeDataDir=..."]` (no shell quoting bugs!).
   - Shell spawning (`sh -c` on Unix / `cmd /C` on Windows) for `EngineBackend::Custom` (`altcommand`).
   - Windows `CREATE_NO_WINDOW` flag (`#[cfg(windows)]`).
   - Dedicated stdout & stderr reader threads detecting KataGo `Uncaught exception` / `what()` and clean vs unexpected exit codes (emitting `TransportEvent::Disconnected`).
   - Clean `Drop` / `stop()` killing child process so no zombie `katago` survives.
4. **`remote.rs` (`WebSocketTransport`)**:
   - `tungstenite` WebSocket client supporting `ws://` and `wss://` (`rustls-tls-webpki-roots`).
   - Clean non-blocking / timeout read loop, ping/pong keepalive handling, graceful close.
   - Automatic reconnect loop with exponential backoff (1s → 2s → 4s → ... capped at 30s) emitting `StatusChanged(Reconnecting { attempt })` and `TransportEvent::Reconnected` on recovery so `AnalysisClient` resends in-flight queries!
5. **`mock.rs` (`MockEngine`)**:
   - Programmable `MockEngine` supporting canned responses, custom handler closures, recorded queries inspection, simulated partial + final results, and simulated errors — enabling comprehensive deterministic tests in `kata-ai` and `kata-ui`!
   - Integration tests in `kata-engine` testing `AnalysisClient` with a scripted in-memory `FakeTransport` (ponder diffing, generation discard, terminate, reconnect resend, error handling, malformed JSON resilience).

---

### Worktree 3: `feat/kata-ai` (`crates/kata-ai/**`)
Faithfully port **all 16+ KaTrain AI strategies**, calibrated Elo/rank estimation, and game report analytics from `.ref/katrain/katrain/core/ai.py` and `constants.py`!
1. **`sampling.rs`**:
   - `weighted_selection_without_replacement(items, k, rng)` (A-Res / exponential key algorithm matching `utils.py`).
   - `policy_weighted_move(policy_moves, lower_bound, weaken_fac, rng)`.
   - `generate_influence_territory_weights` & `generate_local_tenuki_weights`.
   - `fmt_moves` helper for clear `ai_thoughts` explanations.
2. **`rank.rs`**:
   - Exact calibrated Elo tables from `.ref/katrain/katrain/core/constants.py`:
     - `CALIBRATED_RANK_ELO`, `AI_WEIGHTED_ELO`, `AI_SCORELOSS_ELO`, `AI_LOCAL_ELO_GRID`, `AI_TENUKI_ELO_GRID`, `AI_TERRITORY_ELO_GRID`, `AI_INFLUENCE_ELO_GRID`, `AI_PICK_ELO_GRID`.
   - Exact `interp_ix`, `interp1d`, `interp2d`, `elo_to_rank`, and `format_rank_label`.
   - Unit tests verifying boundary clamping, interior interpolation, and rank labels across kyu/dan.
3. **`strategies/` submodules (all implementing `AiStrategy` with full `ParamSpec` metadata!)**:
   - `strategies/engine.rs`:
     - `DefaultStrategy` (`ai:default`)
     - `HandicapStrategy` (`ai:handicap`: automatic PDA calculation or fixed `pda`, `playoutDoublingAdvantage`, `playoutDoublingAdvantagePla`)
     - `AntimirrorStrategy` (`ai:antimirror`: `antiMirror: true`)
     - `JigoStrategy` (`ai:jigo`: `target_score`, picks move minimizing `|scoreLead - target|`)
     - `ScoreLossStrategy` (`ai:scoreloss`: `strength`, exponential weight by `points_lost`)
   - `strategies/ownership.rs`:
     - Shared settledness scoring (`OwnershipBaseStrategy` math from `ai.py:613-795`: group/chain settledness, attachment penalty, tenuki penalty, `max_points_lost`, `min_visits`, `settled_weight`, `opponent_fac`).
     - `SimpleOwnershipStrategy` (`ai:simple`)
     - `SettleStonesStrategy` (`ai:settle`)
   - `strategies/policy.rs`:
     - `PolicyStrategy` (`ai:policy`: top policy move after `opening_moves` weighted opening)
     - `WeightedStrategy` (`ai:p:weighted`: `weaken_fac`, `pick_override`, `lower_bound`)
   - `strategies/pick.rs`:
     - Shared `PickBasedStrategy` machinery (override threshold, endgame fraction, `pick_n` + `pick_frac` subset sampling, highest policy pick from subset).
     - `PickStrategy` (`ai:p:pick`)
     - `RankStrategy` (`ai:p:rank`: exact calibrated rank curve for `kyu_rank` from `ai.py:1343-1423`!)
     - `InfluenceStrategy` (`ai:p:influence`)
     - `TerritoryStrategy` (`ai:p:territory`)
     - `LocalStrategy` (`ai:p:local`)
     - `TenukiStrategy` (`ai:p:tenuki`)
   - `strategies/human.rs`:
     - `HumanStyleStrategy` registered for both `"ai:human"` (`human_kyu_rank`, `modern_style` → `humanSLProfile` `rank_<k>k`/`rank_<d>d` / `preaz_<rank>`) and `"ai:pro"` (`pro_year` → `humanSLProfile` `proyear_<year>`), requesting `maxVisits: 1` with `humanSLProfile` and sampling from `human_policy` (with clean `AiError::HumanPolicyUnavailable` when model missing).
4. **`registry.rs`**:
   - Register all 17 strategies in `AI_STRATEGIES_RECOMMENDED_ORDER` inside `AiRegistry::with_builtin_strategies()`.
   - Every strategy exposes accurate `ParamSpec` metadata matching `AI_OPTION_VALUES` and `AI_KEY_PROPERTIES` so `kata-ui` renders AI settings dynamically!
5. **`report.rs`**:
   - Faithfully port `game_report(game, thresholds, depth_filter)` from `ai.py:111-175`:
     - Black & White move counts, mean point loss, aim-weighted loss, max point loss, KaTrain accuracy formula (`100 * 0.75^weighted_loss` or exact `ai.py` formula — verify from `.ref/katrain/katrain/core/ai.py`!), mistake histogram buckets by `thresholds`, top-move match count, estimated rank.
   - Comprehensive deterministic unit tests with `StdRng::seed_from_u64` covering every single strategy, rank estimation, and `game_report`.

---

### Worktree 4: `feat/kata-ui` (`crates/kata-ui/**`)
Build a **gorgeous, modern, responsive native CPUI 0.4.3 desktop Go studio** following `cpui-ui-design` & `cpui-desktop-dev` best practices!

1. **UI-Agnostic Sublayer (ZERO `cpui` imports!)**:
   - `board_geometry.rs`: Complete `BoardGeometry` supporting 0/90/180/270° rotation, rectangular boards (`size.x != size.y`), star points (hoshi) for 9x9 / 13x13 / 19x19 / arbitrary sizes, GTP coordinate labels (`A-T` skipping `I`, `1-19`), `coord_to_pixel`, `pixel_to_coord` (with tolerance radius), `roi_to_pixel_rect`. Unit-tested across all 4 rotations!
   - `controller.rs`: Complete `AppController`:
     - Handles all `UserAction` variants (play, pass, resign, undo/redo/branch/mistake nav, jump to node, make mainline, delete branch, AI move orchestration via `AiRegistry::plan_move` + `select_from_analysis` + auto-triggering AI turn in Play mode, continuous pondering, Extra/Equalize/Sweep/Alternative/Stop/Reset analysis, Re-Analyze game/range, ROI selection, insert mode, board rotation, overlay toggles per Play/Analyze mode, note editing, New Game, Load/Save SGF, clipboard SGF, Tsumego Frame, Engine config hot-reload & restart, Teaching auto-undo check on completed analysis).
     - Handles all `EngineEvent` variants (applies `AnalysisResponse` to `game.tree`, triggers teaching `analyze_undo` if applicable, completes pending AI query and plays AI move, updates status/engine recovery dialog trigger on `EngineError`, maintains `queries_remaining`).
     - Byo-yomi / main-time countdown tick helper + PV animation state (`hover_coord`, `animating_pv`, `pv_index`, step forward/back).
     - Dirty revision counter (`board_rev: u64`) bumped on any visual board state change.
     - Unit tests driving `AppController` with `MockEngine` (play move → receive analysis → AI auto-move → undo/redo → teaching auto-undo → SGF round-trip!).
   - `view_model.rs`: Derives pure `BoardViewModel`, `GraphViewModel`, `MoveTreeViewModel` structs from `AppController`.
2. **Thin CPUI 0.4.3 Adapter Sublayer**:
   - `cpui_compat.rs` & `theme.rs`:
     - Three-tier Light/Dark Design System (`build_theme`) + 3 Go board visual themes (`ClassicWood`, `DarkWalnut`, `MinimalSlate`) + KaTrain 6-tier evaluation dot color palette (`EVAL_COLORS`: purple/red/orange/yellow/lime/green).
     - Reusable `cpui_compat` components (`card_style`, `divider_h`, `stat_card`, `badge_pill`, `draw_rect_border`, `parse_shortcut`).
   - `views/board.rs` (Pure-CPU High-Craft Goban):
     - `ui.custom_area(TAG_BOARD, Sizing::FILL, Sizing::FILL).revision(board_rev).track_pointer().opaque().response()`.
     - **Cached procedural wood-grain RGBA texture** (warm kaya wood tones with subtle horizontal grain lines, regenerated only when board pixel rect changes!) + **cached anti-aliased 3D-shaded Black & White stone RGBA sprites** (subtle drop shadow + radial specular highlight, regenerated only when `cell_size` changes!).
     - Crisp grid lines, hoshi star points, board coordinates (`A-T`, `1-19`), placed stones, last-move ring marker, optional move numbers, SGF marks (`MA`/`SQ`/`TR`/`CR`/`LB`), ROI dashed/colored box & live drag-box preview, insert-mode border cue.
     - Analysis overlays:
       - Ownership territory heatmap (translucent B/W squares scaled by `|ownership|`, matching KaTrain).
       - Policy heatmap (translucent cyan/purple circles scaled by policy probability).
       - Candidate move bubbles (top moves colored by evaluation tier, green highlight ring for `order == 0`, primary & secondary text e.g. `-0.4` / `1.2k`).
       - Mistake evaluation dots on played stones (last N moves or all moves according to `eval_on_show_last` & `show_dots`).
       - Child/variation next-move ghost markers.
       - Hover PV sequence stones with numbers (1, 2, 3...) when hovering over a candidate move!
     - Pointer interactions: left-click to play or click child ghost; drag when ROI selection active; hover over candidate move to preview PV; right-click to clear hover/ROI.
   - `views/graph.rs`: Interactive `ui.canvas` winrate (0–100%) and score-lead curve with horizontal midpoint line, vertical cursor on current move, toggleable Score / Winrate pills, and click-to-jump-to-move!
   - `views/movetree.rs`: Interactive `ui.canvas` visual move tree showing mainline, variations, current node highlight, undone-branch dim marker, collapsed shortcut indicator, click-to-jump + quick branch actions (`设为主分支` / `剪枝` / `折叠`).
   - `views/controls.rs`:
     - Clean top bar (File menu actions: New / Open / Save / Save As / Paste SGF / Copy SGF; Play / Analyze segmented switch; Settings / AI / Teacher / Timer / Report / Tsumego / Theme / Lang buttons; Engine status badge + queue counter).
     - Right side studio panel (structured, balanced width ~360px):
       - B & W Player Cards (stone icon, Human/Teaching/AI selector badge, calculated rank, prisoner count, byo-yomi timer display, active turn indicator).
       - Navigation toolbar (`|<`, `<<`, `<`, `>`, `>>`, `>|`, Prev/Next Mistake, Pass, AI Move, Resign).
       - Analysis Overlay pill strip (`ui.flow().gap(6)`): Children, Eval, Hints, Policy, Ownership, Coords, Move#, Rotate + Extra Actions (`Ponder`, `Extra`, `Equalize`, `Sweep`, `Alt`, `ROI`, `Insert`, `Reset`).
       - Winrate & Score Graph card.
       - Move Tree card.
       - Move Info / Analysis Details / Editable SGF Note card (segmented tabs: `分析信息` / `棋谱批注`).
   - `views/modals.rs`: All KaTrain dialogs cleanly implemented with one-shot open triggers and Escape guard:
     - New Game dialog (9/13/19/custom, komi, handicap, ruleset, B/W player type & AI strategy).
     - Engine Settings dialog (Local / Remote WS / Custom segmented backend; katago/model/human-model/config paths with **status badges**, **Browse `FileDialog`**, and **non-clobbering autofill guards**; visits/fast_visits/max_time/wide_root_noise; Save & Restart button).
     - AI Settings dialog (**dynamically rendered from `AiRegistry::list_metadata()` `ParamSpec`**, live estimated rank readout!).
     - Teacher Settings dialog (evaluation thresholds, undo prompts, save feedback/analysis/marks, top-move primary/secondary display).
     - Timer Settings dialog (main time, byo-yomi length & periods, sound toggle).
     - Re-Analyze Game / Move Range dialog.
     - Tsumego Frame dialog (`ko` checkbox, `margin` slider/number).
     - Game Report dialog (B/W accuracy, estimated rank, mean/max loss, mistake bucket table).
     - Engine Recovery dialog (clear error message + Open Engine Settings / Restart Engine actions).
   - `shortcuts.rs` & `sound.rs`:
     - Full keyboard shortcuts (Left/Right/Up/Down, Home/End, Space ponder, Tab play/analyze, Enter AI move, P pass, Q/W/E/R/T overlays, A/S/D/F/G extra analyses, Ctrl+N/O/S/C/V) guarded so typing in inputs or open modals never gets hijacked!
     - `sound.rs` behind `#[cfg(feature = "audio")]` with clean no-op fallback by default.
   - `app.rs` & `main.rs`:
     - Drag-and-drop `.sgf` file loading (`ui.dropped_files()`), unconditional top-of-frame `ui.file_dialog_result(...)` polling for Open SGF / Save SGF / Engine paths, `UiBus` wiring, CLI SGF file argument support.
   - **Headless Visual Regression Tests (`#[cfg(test)]`)**:
     - Render realistic mid-game 19×19 position (with stones, candidate bubbles, ownership overlay, mistake dots, winrate/score graph curves, branching move tree, and analysis text) via `cpui::Offscreen::new(1360.0, 860.0, 1.0)` in BOTH **Light** and **Dark** themes, plus a **Settings/Report modal**, saving PNGs to `target/visual-review/` (or temp dir) and asserting rich pixel variance & zero panics!

---

## Merge & Final Main-Workspace Verification Protocol

1. Inside each of the 4 worktrees:
   - Implement all assigned modules & unit tests.
   - Verify syntax correctness carefully (`rustfmt --check` and fast syntax verification — **do NOT run `cargo build`/`cargo test` inside the 4 sub-worktrees**!).
   - Commit clean changes on the worktree's branch (`feat/kata-core`, `feat/kata-engine`, `feat/kata-ai`, `feat/kata-ui`).
2. Back in the **main workspace** (`/mnt/s790/project/kata_rs`):
   - Merge all 4 branches cleanly into `main` (or a working integration state on `main`, without pushing).
   - Remove the temporary `.worktrees/wt-*` worktrees (`git worktree remove ...`).
   - Run full workspace compile, lint, and tests:
     1. `cargo check --workspace --all-targets`
     2. `cargo clippy --workspace --all-targets -- -D warnings`
     3. `cargo test --workspace` (confirm 100% pass & rerun for zero flakiness)
     4. Export & inspect Offscreen PNG visual screenshots!
   - **DO NOT** run `git push` or final release packaging; leave final commit/review to the Technical Manager!
