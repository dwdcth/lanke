# kata_rs — Deep Source-Code Parity & 1:1 Visual Review Fix Specification

> Produced by 3 parallel read-only reviewers auditing all 4 crates line-by-line against `.ref/katrain/katrain/` (commit `c1dbd286c68737621d3b325fb07dd3bb5dc8d372`) and inspecting `target/visual-review/*.png` side-by-side against `.ref/katrain/screenshots/analysis.png` and `.ref/katrain/themes/*.png`.
>
> All P0 and P1 items below are **mandatory** and must be accompanied by regression tests. Organize fixes cleanly across the 4 crate domains (Track 1: `kata-core`, Track 2: `kata-engine`, Track 3: `kata-ai`, Track 4: `kata-ui` + 1:1 Visual Suite).

---

## Track 1: `crates/kata-core`

### P0 Fixes
1. **Duplicate `"pv"` key in `KT` SGF round-trip (`tree/mod.rs:257-263, 513-525`, `analysis.rs:78-86`)**:
   - In `set_analysis`, build `root_info_move(&rinfo, mv.to_gtp(), pv)` *before* inserting `"pv"` into `rinfo.extra`; inside `root_info_move`, strip `"pv"` (and named `MoveInfo` keys) from cloned `extra` so `encode_kt_analysis` → `decode_kt_analysis` NEVER emits duplicate JSON keys.
   - Add regression test: call `tree.set_analysis` on parent + child, serialize with `save_analysis = true`, re-parse SGF, call `load_sgf_analysis` on both parent and child, verify both succeed!
2. **Japanese `manual_score_with_lang` undercounts dead stones by 2× (`game/mod.rs:536-540`, ref `game.py:368`)**:
   - Fix line 536 to `2.0 * (num_sq[4] as f64 - num_sq[0] as f64) + (num_sq[3] as f64 - num_sq[1] as f64) + prisoners_white - prisoners_black - komi`.
   - Add regression test with dead black and dead white stones in opponent territory!
3. **Handicap `initial_player` & `next_player` precedence (`tree/mod.rs:144-160, 341-428`, `game/mod.rs:56-60, 115-122`)**:
   - When `place_handicap_stones(h)` places `h >= 2` black stones (and no explicit `PL` / `AW` / first-B-move), update `self.initial_player = Color::White` so KataGo receives `"initialPlayer": "W"`!
   - In `GameTree::next_player(id)`: check explicit `PL` property *before* `node.player()` (matching `pysgf`), and on root return `self.initial_player` cleanly (don't override explicit/tsumego `initial_player = Black` when `AB` has ≥2 stones and first child is `B`).
   - Add regression tests for both 4-stone handicap game (`initial_player == White`) and tsumego SGF with `AB[dd][pd];B[qf]` (`initial_player == Black`, `next_player(root) == Black`).

### P1 Fixes
4. **Preserve `MoveInfo` metadata in `update_move_analysis` (`analysis.rs:155-182`, ref `game_node.py:194-209`)**:
   - When merging a higher-visit `MoveInfo` built from `RootInfo` (where `prior == 0.0`, `lcb == 0.0`, `utility_lcb == 0.0`, `edge_visits == 0`, `score_mean == 0.0`, `human_prior == None`, `ownership == None`), preserve the existing non-zero / `Some` fields instead of wiping them out.
5. **Random `undo_threshold` (`tree/mod.rs:51`, ref `game_node.py:51`)**:
   - Initialize `GameNode::undo_threshold` using `rand::Rng::gen::<f64>(&mut rand::thread_rng())` instead of hardcoded `0.5` so fractional `num_undo_prompts` (default `0.5`) actually triggers probabilistically! (Keep `undo_threshold` mutable for deterministic unit tests.)
6. **Non-clobbering `Config::migrate` (`config.rs:475-545`)**:
   - After migrating `ui_state.extra["play"]["analysis_controls"]` / `["analyze"]["analysis_controls"]`, remove `"analysis_controls"` from `ui_state.extra` (or mark migrated) so subsequent restarts do NOT overwrite user's saved overlay toggles! Also align numeric types in default AI settings (`pda: 0.0`, `kyu_rank: 4`, `opening_moves: 22`, populate `ai:settle` defaults matching `ParamSpec`).
7. **`TsumegoFrameResult::analysis_region` (`tsumego.rs:14-19, 67`, ref `tsumego_frame.py:25-27`)**:
   - Return `pub analysis_region: Option<RegionOfInterest>` (additive field) computed from `get_analysis_region(&region_pos)` instead of discarding `_analysis_region`.
8. **`Game::write_sgf` root properties & bare filenames (`game/mod.rs:629-640`, `config.rs:505-512`)**:
   - Update root `PB`/`PW`/`BR`/`WR`/`RE` (respecting `!self.external_game`) before serializing in `write_sgf`.
   - Guard `if let Some(parent) = path.parent() && !parent.as_os_str().is_empty()` in both `Game::write_sgf` and `Config::save_to` so bare relative filenames (`"out.sgf"`) succeed.
9. **`Game::board_cache` safety & `toggle_insert_mode` (`game/mod.rs:168-205, 418-445`)**:
   - In `set_current_node`, rebuild into a temporary `BoardState` and commit `self.current` / `self.board` / `board_cache` ONLY on `Ok`.
   - In `play`, if matching an existing child that has `placements` or `clear_placements`, rebuild instead of caching stale state.
   - Call `self.invalidate_board_cache()` on structural edits (`undo` in insert mode, `toggle_insert_mode`, `delete_branch`).
   - In `toggle_insert_mode`, preserve `AB`/`AW` placements separately from `moves`, and clear `self.insert_after = None` when leaving insert mode.
10. **Color-aware Ko check (`board.rs:20, 155-160`, ref `game.py:124, 155`)**:
    - Track captured stone color (e.g. `last_capture_move: Option<Move>` or `last_capture_color: Option<Color>` alongside `last_capture: Vec<Coord>` so frozen field type stays intact!) and only reject Ko when `mv.player` matches the single captured stone's color & coord!
11. **`Game::from_tree` external detection (`game/mod.rs:88-90`)**:
    - Check `!ap.contains("KaTrain")` (recognizes both `"KaTrain"` and `"KaTrainRS"`).
12. **P2 quick cleanups in `kata-core`**:
    - Strip leading UTF-8 BOM `\u{FEFF}` in `sgf/parser.rs`; skip empty normalized property keys; ensure `Move::from_sgf` rejects trailing extra chars (`chars.next().is_none()`); strip whitespace before base64 decoding `KT` chunks in `analysis.rs`; match `KTSID`/`KTSF` as strings in `HashMap`; guard `if self.insert_mode { return false; }` in `find_mistake` (and `undo_to_branch`/`undo_to_main_branch`); don't fabricate all-zero `RootInfo` when `response.root_info` is `None` in `set_analysis`; clean Kivy `[u]SGF Comments:[/u]` BBCode in `game/comment.rs:158` to plain text `"SGF Comments:"`; support `"tromp_taylor"` / `"new_zealand"` and `Color::from_str_code` for `PL`.

---

## Track 2: `crates/kata-engine`

### P0 Fixes
1. **`wss://` runtime panic — missing `rustls` `CryptoProvider` (`Cargo.toml`, `crates/kata-engine/Cargo.toml`, `remote.rs:342`)**:
   - Enable `rustls = { version = "0.23", default-features = false, features = ["ring", "std", "tls12"] }` (note `ring` is already in `Cargo.lock`) and install `rustls::crypto::ring::default_provider().install_default()` via `std::sync::Once` before `client_tls_with_config`.
   - Add a unit test verifying `rustls::ClientConfig::builder()` succeeds without panicking!
2. **KataGo `terminate` / `terminate_all` wire format missing required `"id"` (`protocol.rs:230-237`, `client.rs:176-197`, ref `engine.py:233, 406-408`)**:
   - Update `terminate_query_json` to include a fresh string `"id"` (`{"id": req_id, "action": "terminate", "terminateId": terminate_id}`) allocated from `query_counter` in `AnalysisClient`!
   - Update `terminate_all_json` to emit `{"id": req_id, "action": "terminate_all"}`!
   - Add `AnalysisEngine::terminate_all(&self)` (additive default or trait method with clean implementation) so `Stop Analysis` truly cancels whole-game queues!
   - Update tests asserting `"id"` is present and non-empty on every terminate command.

### P1 Fixes
3. **`LocalProcessTransport` non-UTF-8 resilience & pipe safety (`local.rs:256-330`, ref `engine.py:293, 309`)**:
   - Replace `BufReader::lines()` with `read_until(b'\n', &mut buf)` + `String::from_utf8_lossy(&buf)` in both stdout and stderr readers; check `intentional` before emitting `Disconnected`.
4. **GPU Tuning → `Ready` recovery & zombie-free `report_exit` (`local.rs:146-149, 320-367`)**:
   - Transition status back to `EngineStatus::Ready` when stderr prints KataGo ready line (e.g. `"ready to begin handling requests"`) OR in `client.rs` on first valid `JsonLine` while `status == EngineStatus::Starting`.
   - In `report_exit`, poll `try_wait()` with short bounded retries (up to 500ms in 10ms steps, releasing child lock between sleeps) so exit codes are not missed and child processes are reaped cleanly.
5. **Expand `~/` & resolve `humanlike_model` (`local.rs:58-76, 396-460`)**:
   - Expand leading `~/` via `dirs::home_dir()` in `find_katago` and `resolve_resource`, pass `humanlike_model` through `resolve_resource` before `is_file()`, and include macOS `katago-osx` bundled name fallback (`engine.py:88`).
6. **`AnalysisClient` lifecycle fixes (`client.rs:146-366, 440-467`)**:
   - Mark `terminated: bool` on `QueryContext` in `terminate_keep_results` so `TransportEvent::Reconnected` NEVER resends stopped 10M-visit ponder queries!
   - On `TransportEvent::Disconnected` (permanent death), drain `state.queries`, emit `QueryError` for pending `ai_request_id`s and `QueriesRemaining(0)`.
   - Guard `restart()` with `if !self.inner.running.load(Ordering::Acquire) { return Err(EngineError::NotRunning); }`.
   - Guard `.join()` in `shutdown_inner` with `h.thread().id() != std::thread::current().id()` (prevents self-join panic from callback).
   - If `transport.start()` fails inside `AnalysisClient::start`, tear down writer/reader threads cleanly before returning `Err`.
7. **`WebSocketTransport` reconnect & responsiveness (`remote.rs:212-365`)**:
   - Drain stale `outgoing` queue before emitting `TransportEvent::Reconnected` (prevents duplicate query IDs).
   - Reset `attempt = 0` after each successful reconnect so long sessions don't exhaust `MAX_RECONNECT_ATTEMPTS`.
   - Check `closing` inside `connect()` across TCP & handshake loops so `stop()` returns promptly.
   - Reduce idle `POLL` from `200ms` to `25ms` and preserve `Message::Close` reason string.

---

## Track 3: `crates/kata-ai`

### P0 Fixes
1. **`HumanStyleStrategy` `u8` overflow panic on 19×19 (`strategies/human.rs:76`)**:
   - Fix `let idx = (size.y - 1 - y) as usize * size.x as usize + x as usize;`.
   - Add 19×19 regression tests for both `ai:human` and `ai:pro` verifying all 361 intersections including `A1 (0,0)` and `T19 (18,18)`!
2. **`PickBasedStrategy::get_n_moves` ignores `settings["pick_n"]` (`strategies/pick.rs:73-96`)**:
   - Read `let pick_n = s_f64(settings, "pick_n", defaults.pick_n);` and use it in `(pick_frac * legal_count as f64 + pick_n).trunc()`.
   - Add regression test verifying changing `pick_n` (`1` vs `20`) on `ai:p:local` with `pick_frac = 0.0` changes the sampled subset size!
3. **`SettleStonesStrategy` rectangular board panic & transposed coordinates (`strategies/ownership.rs:60-71`)**:
   - Guard bounds cleanly (`if coord.x as usize >= sx || coord.y as usize >= sy`) and use actual stone coordinates `policy_grid_value(ownership, size, coord.x, coord.y)` (or if documenting upstream bug, fix to real stone coordinates since `kata_rs` exposes `ai:settle` in `AI_STRATEGIES_RECOMMENDED_ORDER` — real stone ownership is strictly better and safe on rectangular boards!). Add `9x5` and `5x9` rectangular board tests.
4. **`OwnershipBaseStrategy::is_tenuki` De Morgan inversion (`strategies/ownership.rs:115-122`, ref `ai.py:657-662`)**:
   - Fix to `recent.iter().all(|prev| prev.is_some_and(|p| chebyshev(coord, p) >= 5))` (returns `false` on Move 1, Move 2, or after a pass, matching upstream). Update test accordingly.
5. **`round_half_even` stack overflow on `NaN`/`±Inf` (`strategies/mod.rs:42-54`, `pick.rs:69`)**:
   - Replace recursive `round_half_even` with `x.round_ties_even()` and guard `!n_moves.is_finite() || denominator <= 0.0` → `1` in `rank_n_moves`. Add `NaN`/`Inf`/`kyu_rank=36.3` regression tests.

### P1 Fixes
6. **`HandicapStrategy::automatic_pda` filter Black placements only (`strategies/engine.rs:92`, ref `ai.py:409`)**:
   - Count `placements.iter().filter(|m| m.player == Color::Black).count()`.
7. **`OwnershipBaseStrategy` root handicap `cn_player` fallback (`strategies/ownership.rs:149, 196, 203`)**:
   - Use `let opp = cn_player.unwrap_or_else(|| next.opponent());` so attachments/settledness work on Move 1 of handicap games!
8. **Align fallback defaults with `config.json` / `ParamSpec` (`strategies/policy.rs:146-167, 231-245`, `ownership.rs:151`)**:
   - `WeightedStrategy`: `pick_override = 1.0`, `lower_bound = 0.001`, `weaken_fac = 1.25`; `PolicyStrategy`: `opening_moves = 22.0`; `OwnershipBaseStrategy`: `min_visits = 3`.
9. **`report.rs` parity upgrades (`report.rs:34-42, 125-198`, ref `ai.py:111-175`)**:
   - Traverse `tree.ordered_children(cur).first()` (not raw `children.first()`) so teaching-mode undone branches are skipped!
   - Add additive fields `pub complexity: f64` and `pub ai_top5_matches: usize` on `PlayerReportStats`, and helper `depth_filter_from_fractions(board_size: BoardSize, lo: f64, hi: f64) -> (usize, usize)` for Opening `(0.0, 0.14)`, Midgame `(0.14, 0.4)`, Endgame `(0.4, 10.0)`.
   - Guard `estimate_player_rank` when `e_lo <= e_hi + 1e-12` → `None`; check `node.parent` before pushing to `point_losses`/`buckets`.
   - Document `mistake_buckets` order clearly (ascending severity `[0]=best .. [n-1]=worst`).
10. **P2 edge-case hardening in `kata-ai`**:
    - `s_usize` fallback to `as_f64()`; `policy_grid_value` check `x as usize >= sx`; `pass_policy` use `policy.get(size.len())` (not `.last()`); guard `line_weight <= 0.0` in Influence/Territory; `format_rank_label` use `1i32.saturating_sub(rounded)`; sanitize NaN/negative weights in `weighted_selection_without_replacement`; guard `!analysis.moves.is_empty()` in `override_analysis_decision`.

---

## Track 4: `crates/kata-ui` (Parity Fixes + 1:1 Visual Comparison Suite)

### P0 Fixes
1. **Board coordinates double `rect.x`/`rect.y` offset & rotation (`views/board.rs:212-282`, `board_geometry.rs:219-235`)**:
   - Remove the duplicate `rect.x +` / `rect.y +` when calling `frame.text(...)` for top/bottom/left/right coordinates!
   - Place coordinates symmetrically at `± cell * 0.90` outside the outer grid lines (centered in the `1.6 * cell` margin, bold & readable, zero collision with 1st-line stones).
   - Rotate `edge_labels()` according to `self.rotation % 4` matching `badukpan.py:567-588`!
2. **Candidate bubbles, Candidate table & PV hover colors (`views/controls.rs:614-615`, `view_model.rs:99-137`, `views/board.rs:428-484`)**:
   - `controls.rs:614-615`: remove duplicate `* next.sign()` on `points_lost` (format `-c.points_lost` / `"0.0"` near zero), and display mover winrate (`if next == White { 1.0 - wr } else { wr }`) or `format_winrate`.
   - `view_model.rs:102-104`: `TopMoveDisplay::Score` uses `next.sign() * cand.info.score_lead`; `DeltaScore` formats `abs < 0.05` as `"0.0"` and honors `trainer.extra_precision`.
   - `view_model.rs:132-137`: alternate PV move colors `(i % 2 == 0 => next else next.opponent())`!
   - `views/board.rs`: render opaque board-colored backing disc + colored translucent candidate bubble + crisp dark/contrasting 2-line text (`0.0` / `6.9k`), dashed/double ring on best move (`order == 0`), and scaled smaller dots for low-visit candidates (`badukpan.py:936-965`).
3. **Mistake evaluation dots — authentic centered KaTrain discs (`views/board.rs:358-378`, `view_model.rs:182-227`)**:
   - Fix off-by-one: compute `realized` from `path.get(idx + 1)` (`parent_realized_points_lost`), scale via `badukpan.py:652-657` (`if loss <= 0.5 && realized <= 1.5 { 0.0 } else { (realized / loss).clamp(0.0, 1.0) }`, default `1.0` for current leaf move).
   - Draw a **centered filled disc** on the stone at `(rect.x + x, rect.y + y)` with radius `(cell * 0.47) * (0.25 + eval_dot_scale.sqrt() * 0.25)`!
   - Also draw **filled** star points (`frame.fill_path`) and contrasting last-move ring (white ring on black stone, black ring on white stone, `badukpan.py:307`).
4. **Fix ALL 9 Modals layout (`views/modals/settings.rs` & `views/modals.rs`)**:
   - Change every modal outer column to `.w_fill()` (never `.w(520..560)` exceeding CPUI's `DIALOG_WIDTH = 512.0`).
   - Add `.w_fill().items_center()` to EVERY `ui.row()` containing `.w_fill()` text inputs / sliders / selects (`path_row`, Remote URL, Custom command, AI Float sliders, Teacher sliders, Tsumego margin slider, NewGame AI select, Report player cards) AND `.w_fill().gap(8).justify_end()` on ALL 9 dialog button footers!
   - Add `ui.key(i, ...)` to Teacher thresholds loop, render `show_dots` & `save_feedback` checkboxes, normalize JSON int/float comparison (`as_f64()`) in AI Settings `Choice` dropdowns (`pda`/`kyu_rank` no longer reset!), load saved `ctrl.config.ai.strategies` overrides in `sync_ai`, and reset `ctrl.clocks` when saving Timer settings!
5. **Replace `ui.menu_bar()` in top bar (`views/controls.rs:24-71`)**:
   - Replace `ui.menu_bar()` inside the horizontal top bar with a compact `ui.button("文件").small().ghost()` + `ui.dropdown_menu(&file_btn)` (no more 250px empty rectangle!).
6. **Teaching auto-undo guard & AI turn sequencing (`controller/analysis.rs:468-480`, `controller.rs:412-419`)**:
   - Only run `analyze_undo` when `self.game.player_info(mv.player).is_being_taught() && children.is_empty() && end_result().is_none()`.
   - When the human who just moved `is_being_taught()`, defer `maybe_trigger_ai_turn()` until the move's analysis completes and is NOT auto-undone!
   - When `ai_request_id.is_some()` in `on_analysis_result`, pass a standalone `AnalysisData` to `select_from_analysis` WITHOUT overwriting `node.analysis`! Also preflight `uses_human_model && capabilities.human_model_configured == Some(false)` cleanly.
7. **Fix `GameReport` mistake buckets order (`views/modals.rs:518-525`)**:
   - Reverse bucket index mapping (`thresholds.iter().rev()` or `len - 1 - i`) so `< 0.5` good moves and `≥ 12.0` blunders align with their real counts, add All / Opening / Midgame / Endgame depth tabs (using `depth_filter_from_fractions`), show `AI Top1%` / `Top5%` / `Complexity`, and use active `lang`!
8. **Align keyboard shortcuts 1:1 with KaTrain (`shortcuts.rs`, ref `theme.py:194-230` & `__main__.py:745-852`)**:
   - Overlays: `Q=Children`, `W=Eval`, `E=Hints`, `R=Policy`, `T=Ownership`, `M=MoveNumbers`, `K=Coordinates`.
   - Navigation & Branches: `Left`/`Right`/`Z`/`X` (±1), `Shift+Left`/`Shift+Right` (±10), `Home`/`Ctrl+Left` (start), `End`/`Ctrl+Right` (end), `Up`/`Down` (`SwitchBranch(-1/+1)`), `B` (`UndoToBranch`), `Shift+B` (`UndoToMainBranch`), `N` / `Shift+N` (`NextMistake` / `PrevMistake`), `PageUp` (`MakeMainline`), `C` (`ToggleCollapseBranch`), `Ctrl+Delete` (`DeleteBranch`).
   - Analysis & Game: `Tab` (`ToggleMode`, guarded so it NEVER fires while a text input has focus!), `Space` (`TogglePonder`), `Enter` (`RequestAiMove`), `P` (`Pass`), `A` (`Extra`), `S` (`Equalize`), `D` (`Sweep`), `F` (`Alternative`), `G` (`ToggleRoiMode`), `Ctrl+H` (`ResetCurrent`), `I` (`ToggleInsertMode`), `L` (`SelfplayToEnd`), `O` (`RotateBoard`), `Escape` (`StopAnalysis` when no modal is open).
   - File & Popups: `Ctrl+N` (New Game), `Ctrl+O`/`Ctrl+L` (Open SGF), `Ctrl+S` (Save), `Ctrl+D` (Save As), `Ctrl+C`/`Ctrl+V` (Copy/Paste SGF), `F2` (Teacher), `F3` (AI), `F5` (Timer), `F6` (New Game), `F7` (General/Engine), `F8` (Engine Settings).
9. **Controller & Analysis Core Fixes**:
   - Thread `find_alternatives` into `on_analysis_result` (`additional_moves = find_alternatives`).
   - Update `node.analysis_visits_requested = visits.max(existing)` on every analysis request so `Extra` (`A`) cumulatively adds visits (`500 → 1000 → 1500`).
   - `DeleteBranch`: check if `id` is ancestor of `current`, call `invalidate_board_cache()`, navigate cleanly via `set_current_node(parent)`.
   - `StopAnalysis`: call `engine.stop_pondering()` + `engine.terminate_all()` (cancels whole-game queues too!).
   - Fix PV animation timing (`anim_pv_time` is seconds-per-move, NOT divided by `anim_pv_moves`!).
   - Call `config.migrate()` on startup (`lib.rs`) and persist `config.save_to(&config_path)` whenever settings/preferences change AND on `close_requested` (also call `engine.shutdown()` cleanly on close).

### P1 KaTrain Parity & Layout Alignment (Matching `.ref/katrain/screenshots/analysis.png`!)
10. **Studio Layout Parity (`app.rs`, `views/controls.rs`)**:
    - **Top Bar**: Compact `[≡ 文件]` dropdown + the 5 quick board overlay toggles (`子节点`/`评价`/`提示`/`Policy`/`领地`) + `[分析选项 ▾]` dropdown (Extra/Equalize/Sweep/Alt/ROI/Insert/Reset/Re-analyze/Report/Tsumego) + right-aligned `[对弈 | 分析]` segmented switch + compact Settings/Theme/Lang/Engine-Status badge!
    - **Left Main Area (Board + Bottom Playback Bar)**:
      - Goban `custom_area` centered cleanly;
      - Directly below the board: compact KaTrain playback bar (`[虚着]`, `<<失误`, `|<`, `<<`, `<`, `[AI 落子]`, `>`, `>>`, `>|`, `失误>>`, `旋转`, `认输`, engine activity indicator)!
    - **Right Resizable Studio Panel (`340..480px`)** — EVERY core KaTrain widget visible at 1360×860 without scrolling away:
      1. Compact **side-by-side Black | White player cards** (stone badge + capture count + Human/Teaching/AI label + rank + timer);
      2. **Interactive Scrollable Horizontal Move Tree** (fixed ~24px readable numbered stones, orthogonal L-branch lines, fixed sibling row allocation for ≥3 branches, collapsed shortcut folding, insert-mode colors, right-click `ui.context_menu` for Make Mainline / Collapse / Delete, auto-scroll to current node);
      3. **Dual-Curve Score & WinRate Graph** (plots full mainline through `ordered_children` even when rewound! Simultaneous `目数` blue + `胜率` green toggles, dynamic `B+5 / Jigo / W+5` & `70% / 30%` labels, vertical cursor + drag-scrub);
      4. **Stats Strip** (`胜率`, `目差`, `损目/得目`);
      5. **Tabbed Info / Candidates / Notes Card** (`分析详情` using `Game::format_comment_lang` + clickable PV link | `候选着法` table | `棋谱批注` auto-saving on `resp.changed()`!).
    - **Bottom Status Bar**: Engine status (with GPU Tuning message), queue count, total visits + `v/s`, ruleset & komi.
11. **Board Interactions & Overlays (`views/board.rs`)**:
    - Draw translucent **hover ghost stone** on empty hovered intersection!
    - Support **mouse wheel** over board (step PV when animating PV, else `Redo(1)`/`Undo(1)`), **middle-click** to play hovered PV into tree, and **click/double-click on existing stone** (select info / double-click jump to parent instead of `"非法落子"`).
    - Draw **Pass / Game-End center badge** (`Pass` / `B+R` / `W+3.5`), **dead-stone ownership marks** above stones, **Policy heatmap** with percentages (and hiding Hints when Policy is active), and full-shaded **PV preview stones** with move numbers!
    - Support **smart 2-ply Undo** in Play vs AI mode, **Tsumego Frame** (keeps tree / enters Analyze / sets `analysis_region` ROI / triggers analysis), **Selfplay to End (`L`)**, **SGF load** calling `load_sgf_analysis` + populating `PB`/`PW`/`BR`/`WR` + honoring `load_sgf_rewind`, and **bilingual `tr(lang, ...)` wiring** so the Language toggle actually switches Chinese ↔ English!
    - Fix timer ticking (ONLY tick in `Play` mode when human turn and not paused/ended; reset `byo_left` on move; beep in byo-yomi; `request_repaint_after` ONLY when timer actively ticking or PV animating → **0% idle CPU in Analyze mode**!).
    - Fix Engine Settings auto-detection (use `kata_engine::local::find_katago` + `~/.katrain` / `.ref/katrain` scan, only set `*_autofilled = true` when non-empty, reset cancelled drafts on re-open) and fix `sound.rs` (don't `mem::forget` `OutputStream` on every sound).

---

## Mandatory 1:1 Screenshot Comparison Suite (`crates/kata-ui/src/visual_tests.rs`)

After fixing all items above, expand `visual_tests.rs` to export a comprehensive set of `1360×860` Offscreen PNGs into `target/visual-review/`:
1. `01_analysis_dark.png` — Realistic 19×19 mid-game analysis (unoccupied valid candidate moves `0.0`, `-0.4`, `-1.0`, `-2.6`, `-4.9`, `-8.4` with matching winrates & tiered eval colors, centered eval dots scaled by realized loss, ownership overlay, branching move tree, dual Score+WinRate graph, Stats strip, Info + PV, bottom playback bar) — **compared 1:1 against `.ref/katrain/screenshots/analysis.png`**!
2. `02_analysis_light.png` — Same scene in Light theme!
3. `03_play_teaching.png` — Play / Teaching mode (timer active, teaching badge, clean board without analysis clutter).
4. `04_overlays_policy_pv_roi.png` — Policy heatmap percentages + ROI selection box + Hover PV alternating B/W numbered stones!
5. `05_modal_engine.png` — Engine Settings modal (verifying full-width path inputs, status badges, right-aligned footer).
6. `06_modal_ai.png` — AI Settings modal (verifying dynamic `ParamSpec` sliders/selects & rank readout, zero clipping).
7. `07_modal_new_game.png` — New Game modal (full-width controls).
8. `08_modal_report.png` — Game Report modal (verifying correct non-inverted mistake buckets, depth tabs, B/W stats).
9. `09_modal_teacher.png` — Teacher Settings modal (verifying thresholds, undo prompts, `show_dots` & `save_feedback` checkboxes).

Claude Code MUST open and visually inspect ALL 9 PNGs side-by-side against `.ref/katrain/screenshots/analysis.png` and `.ref/katrain/themes/*.png`, fix any remaining alignment/clipping/contrast flaw, and re-export until all 9 screenshots pass visual inspection!
