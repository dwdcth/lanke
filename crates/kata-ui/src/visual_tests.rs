//! Headless visual regression suite: renders the studio scenes at 1360x860
//! through `cpui::Offscreen` and writes PNGs into `target/visual-review/`
//! Visual regression PNGs for the analysis layout:
//!
//! 1. `01_analysis_dark.png`   — realistic 19x19 mid-game analysis (dark)
//! 2. `02_analysis_light.png`  — same scene in the light theme
//! 3. `03_play_teaching.png`   — Play / Teaching mode (timer, clean board)
//! 4. `04_overlays_policy_pv_roi.png` — policy heatmap + ROI + hover PV
//! 5. `05_modal_engine.png`    — Engine settings modal
//!    (`05b_modal_engine_downloading.png` — mid-download progress card)
//! 6. `06_modal_ai.png`        — AI settings modal (dynamic ParamSpecs)
//!    (`06b_modal_ai_simple.png` — AI settings on `ai:simple`)
//! 7. `07_modal_new_game.png`  — New game modal
//! 8. `08_modal_report.png`    — Game report modal (buckets + depth tabs)
//! 9. `09_modal_teacher.png`   — Teacher settings modal
//! 10. `10_menu_analysis.png`  — Analysis dropdown menu (dark)
//! 11. `11_menu_main.png` / `11b_menu_main_jp.png` — main menu drawer
//! 12. `12_modal_contribute.png` — contribute dialog (filled, running)
//! 13. `13_modal_new_game_setup.png` — new game dialog in Setup mode
//! 14. `14_zen_mode.png`       — zen level 2 (board only, centered)
//!
//! No engine, no `~/.lanke` access — the analysis data is hand-built
//! through the frozen `GameTree`/`AnalysisData` APIs.

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use cpui::{Context, Offscreen};
use kata_core::{AnalysisData, AppMode, Color, Config, Move, MoveInfo, NodeId, RootInfo};

use crate::KataApp;
use crate::controller::AppController;
use crate::theme::build_theme;
use crate::views::modals::ModalId;

/// 36 well-spaced opening / middle-game points: no two are orthogonally
/// adjacent, so the sequence has no captures and is legal under every ruleset.
const GAME_MOVES: [(u8, u8); 36] = [
    // Even lattice.
    (2, 2),
    (6, 2),
    (10, 2),
    (14, 2),
    (16, 2),
    (2, 6),
    (6, 6),
    (10, 6),
    (14, 6),
    (16, 6),
    (2, 10),
    (6, 10),
    (10, 10),
    (14, 10),
    (16, 10),
    (2, 14),
    (6, 14),
    (10, 14),
    (14, 14),
    (16, 14),
    // Odd lattice interleaved.
    (3, 3),
    (7, 3),
    (11, 3),
    (15, 3),
    (3, 7),
    (7, 7),
    (11, 7),
    (15, 7),
    (3, 11),
    (7, 11),
    (11, 11),
    (15, 11),
    (3, 15),
    (7, 15),
    (11, 15),
    (15, 15),
];

fn base_config() -> Config {
    let mut config = Config::default();
    config.game.size = "19".to_string();
    // New kata-core defaults: Chinese rules, 7.5 komi (Track 3A).
    config.game.komi = 7.5;
    config.game.rules = "chinese".to_string();
    config
}

fn build_midgame_controller() -> AppController {
    let mut ctrl = AppController::new(base_config());
    ctrl.mode = AppMode::Analyze;

    // Main line.
    let mut nodes: Vec<NodeId> = Vec::with_capacity(GAME_MOVES.len() + 1);
    nodes.push(ctrl.game.tree.root);
    for (i, &(x, y)) in GAME_MOVES.iter().enumerate() {
        let color = if i % 2 == 0 {
            Color::Black
        } else {
            Color::White
        };
        if let Ok(child) = ctrl.game.play(Move::play(color, x, y), true) {
            nodes.push(child);
        }
    }
    // A branch variation off move 20 (node index 20).
    let branch_parent = nodes.get(20).copied().unwrap_or(ctrl.game.tree.root);
    let branch = ctrl
        .game
        .tree
        .play_child(branch_parent, Move::play(Color::White, 5, 5));
    ctrl.game
        .tree
        .play_child(branch, Move::play(Color::Black, 8, 8));

    // Wavy winrate / score curve along the main line.
    let n = nodes.len().max(1);
    for (i, &nid) in nodes.iter().enumerate() {
        let t = i as f64 / n as f64;
        let wr =
            (0.45 + 0.22 * (t * std::f64::consts::PI * 2.0).sin() + 0.12 * t).clamp(0.08, 0.92);
        let score = 1.8 * (t * std::f64::consts::PI * 2.4).sin() + t * 3.5;
        let node = ctrl.game.tree.node_mut(nid);
        node.analysis = AnalysisData {
            root: Some(RootInfo {
                score_lead: score,
                score_selfplay: score,
                winrate: wr,
                visits: 600 + i as u64,
                ..RootInfo::default()
            }),
            completed: true,
            ..AnalysisData::default()
        };
    }
    // A blunder near the end: the last (white) move drops White's position by
    // ~7 points, giving Black a clear lead (B+7.2, B 78.5%) and a red eval dot.
    let len = nodes.len();
    if let (Some(last), Some(prev)) = (nodes.last(), nodes.get(len.saturating_sub(2))) {
        let (wr, score) = {
            let prev_node = ctrl.game.tree.node(*prev);
            (
                (prev_node.analysis.winrate().unwrap_or(0.55) + 0.24).clamp(0.05, 0.95),
                prev_node.analysis.score().unwrap_or(0.0) + 7.2,
            )
        };
        let node = ctrl.game.tree.node_mut(*last);
        node.analysis.root = Some(RootInfo {
            score_lead: score,
            winrate: wr,
            visits: 900,
            ..RootInfo::default()
        });
    }
    // The PARENT gets a prediction whose top move matches the played Q16, so
    // the info card reads "推荐最佳选点 Q16" instead of the pass fallback.
    if let Some(&parent) = nodes.iter().rev().nth(1) {
        let node = ctrl.game.tree.node_mut(parent);
        node.analysis.moves.insert(
            "Q16".to_string(),
            MoveInfo {
                move_gtp: "Q16".to_string(),
                order: 0,
                visits: 610,
                prior: 0.42,
                pv: vec!["Q16".to_string(), "C3".to_string(), "E5".to_string()],
                ..MoveInfo::default()
            },
        );
    }
    // Current node = last mainline node, with candidates, ownership, policy.
    let current = *nodes.last().unwrap_or(&ctrl.game.tree.root);
    ctrl.game.current = current;
    let size = 19usize;
    let mut ownership = Vec::with_capacity(size * size);
    let mut policy = Vec::with_capacity(size * size);
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 / size as f32;
            let fy = y as f32 / size as f32;
            ownership.push(((fx - 0.35) * 2.2).sin() * ((fy - 0.55) * 2.6).cos() * 0.85);
            policy.push((((fx - 0.5) * (fy - 0.5) * 12.0).cos() * 0.5 + 0.5) * 0.03);
        }
    }
    // Strong realistic policy peaks on open points so `04_overlays_policy_pv_roi`
    // clearly displays percentage labels (top-row-first indexing: row = 18 - y).
    for (x, y, prob) in [
        (13usize, 15usize, 0.34_f32), // O16
        (3, 13, 0.24),                // D14
        (9, 9, 0.21),                 // K10
        (16, 10, 0.22),               // R11
    ] {
        policy[(18 - y) * size + x] = prob;
    }
    // Unoccupied candidate points with realistic tiered losses & winrates.
    let candidates = [
        ("O16", 0.0_f64, 0_i32),
        ("D14", 0.4, 1),
        ("C6", 1.0, 2),
        ("R11", 2.6, 3),
        ("K10", 4.9, 4),
        ("B3", 8.4, 5),
    ];
    let root_wr = ctrl
        .game
        .tree
        .node(current)
        .analysis
        .winrate()
        .unwrap_or(0.75);
    let root_score = ctrl.game.tree.node(current).analysis.score().unwrap_or(7.2);
    {
        let node = ctrl.game.tree.node_mut(current);
        node.analysis.ownership = Some(ownership);
        node.analysis.policy = Some(policy);
        for (gtp, delta, order) in candidates {
            node.analysis.moves.insert(
                gtp.to_string(),
                MoveInfo {
                    move_gtp: gtp.to_string(),
                    visits: 940 - order as u64 * 130,
                    winrate: (root_wr - delta * 0.03).clamp(0.05, 0.95),
                    score_lead: root_score - delta,
                    prior: (0.34 - order as f64 * 0.05).max(0.02),
                    order,
                    pv: vec![
                        gtp.to_string(),
                        "N15".to_string(),
                        "N16".to_string(),
                        "M14".to_string(),
                    ],
                    ..MoveInfo::default()
                },
            );
        }
    }
    // SGF marks on the current node.
    {
        let node = ctrl.game.tree.node_mut(current);
        node.set_property("MA", "cc");
        node.set_property("SQ", "dd");
        node.set_property("TR", "pp");
        node.set_property("LB", "dd:A");
    }
    // A teaching note + AI thoughts for the info card.
    {
        let node = ctrl.game.tree.node_mut(current);
        node.note = "白 36 挂角，黑应考虑夹击。".to_string();
        node.ai_thoughts = "Top move Q16 (score +0.9, 940 visits)\nPV: Q16, C3, E5".to_string();
    }
    ctrl.bump_board();
    ctrl
}

fn build_play_teaching_controller() -> AppController {
    let mut config = base_config();
    config.timer.main_time = 10;
    config.timer.byo_periods = 3;
    config.timer.byo_length = 30;
    let mut ctrl = AppController::new(config);
    ctrl.mode = AppMode::Play;
    // A short teaching game in progress.
    for (i, &(x, y)) in GAME_MOVES.iter().take(12).enumerate() {
        let color = if i % 2 == 0 {
            Color::Black
        } else {
            Color::White
        };
        let _ = ctrl.game.play(Move::play(color, x, y), true);
    }
    // Black is taught, White is an AI opponent: the teaching badge shows and
    // the board stays clean of analysis clutter.
    {
        let info = ctrl.game.player_info_mut(Color::Black);
        info.subtype = "game:teach".to_string();
    }
    {
        let info = ctrl.game.player_info_mut(Color::White);
        info.player_type = kata_core::PlayerType::Ai;
        info.subtype = "ai:default".to_string();
    }
    let ui = &mut ctrl.config.ui_state;
    ui.play_overlays.show_children = false;
    ui.play_overlays.eval = false;
    ui.play_overlays.hints = false;
    ui.play_overlays.policy = false;
    ui.play_overlays.ownership = false;
    ctrl.bump_board();
    ctrl
}

fn build_overlays_controller() -> AppController {
    let mut ctrl = build_midgame_controller();
    let ui = &mut ctrl.config.ui_state;
    // Policy on (hints auto-hidden while policy is active), ownership on.
    ui.analyze_overlays.policy = true;
    ui.analyze_overlays.hints = true;
    ui.analyze_overlays.ownership = true;
    // ROI selection over the lower-left corner.
    ctrl.game.region_of_interest = Some(kata_core::RegionOfInterest {
        x_min: 1,
        x_max: 8,
        y_min: 1,
        y_max: 8,
    });
    // Hovered PV preview with alternating B/W numbered stones on open points.
    ctrl.animating_pv = Some(vec![
        Move::play(Color::Black, 13, 15), // O16 (#1)
        Move::play(Color::White, 12, 14), // N15 (#2)
        Move::play(Color::Black, 12, 15), // N16 (#3)
        Move::play(Color::White, 11, 13), // M14 (#4)
    ]);
    ctrl.pv_index = 3;
    ctrl.bump_board();
    ctrl
}

fn write_png(path: &Path, width: u32, height: u32, pixels: &[u32]) {
    let file = File::create(path).expect("create png");
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("png header");
    let mut rgba = Vec::with_capacity(pixels.len() * 4);
    for &p in pixels {
        rgba.extend_from_slice(&[
            ((p >> 16) & 0xff) as u8,
            ((p >> 8) & 0xff) as u8,
            (p & 0xff) as u8,
            ((p >> 24) & 0xff) as u8,
        ]);
    }
    writer.write_image_data(&rgba).expect("png data");
}

/// Always the WORKSPACE `target/visual-review` — independent of the cwd the
/// test binary happens to run from (`cargo test` uses the crate root).
fn output_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap_or_else(|| Path::new("."))
        .join("target")
        .join("visual-review")
}

/// Render several frames (layout needs a pass to stabilize) and return the
/// final pixels plus luminance statistics.
fn render(app: &mut KataApp, dark: bool) -> (f64, f64, usize, Vec<u32>) {
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen target + system fonts");
    let mut ctx = Context::new(build_theme(dark, 0x0D9488));
    for _ in 0..4 {
        ctx.frame(&mut target, app);
    }
    let snapshot = target.snapshot();
    let (w, h) = (snapshot.width as usize, snapshot.height as usize);
    assert_eq!(w, 1360);
    assert_eq!(h, 860);
    // Luminance statistics over a sampling grid.
    let mut sum = 0.0;
    let mut sum_sq = 0.0;
    let mut count = 0usize;
    let mut distinct = std::collections::HashSet::new();
    let step = 7usize;
    for y in (0..h).step_by(step) {
        for x in (0..w).step_by(step) {
            let p = snapshot.pixels[y * w + x];
            let lum = 0.299 * ((p >> 16) & 0xff) as f64
                + 0.587 * ((p >> 8) & 0xff) as f64
                + 0.114 * (p & 0xff) as f64;
            sum += lum;
            sum_sq += lum * lum;
            count += 1;
            distinct.insert(p);
        }
    }
    let mean = sum / count as f64;
    let variance = (sum_sq / count as f64 - mean * mean).max(0.0);
    (
        mean,
        variance.sqrt(),
        distinct.len(),
        snapshot.pixels.clone(),
    )
}

/// Render two layout frames, click the button returned by `pick_rect`, and
/// let the opened menu stabilize (icon-column reservation runs a relayout pass).
fn render_click_open(
    app: &mut KataApp,
    dark: bool,
    pick_rect: impl FnOnce(&KataApp) -> cpui::Rect,
) -> (f64, f64, usize, Vec<u32>) {
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen target + system fonts");
    let mut ctx = Context::new(build_theme(dark, 0x0F766E));
    for _ in 0..2 {
        ctx.frame(&mut target, app);
    }
    let r = pick_rect(app);
    assert!(
        r.w > 1.0 && r.h > 1.0,
        "menu trigger rect must be laid out: {r:?}"
    );
    let (cx, cy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
    ctx.input.pointer = Some((cx, cy));
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.input.released = false;
    ctx.frame(&mut target, app);

    ctx.input.pressed = false;
    ctx.input.down = false;
    ctx.input.released = true;
    ctx.frame(&mut target, app);

    ctx.input.released = false;
    std::thread::sleep(std::time::Duration::from_millis(260));
    for _ in 0..4 {
        ctx.frame(&mut target, app);
    }

    let snapshot = target.snapshot();
    let (w, h) = (snapshot.width as usize, snapshot.height as usize);
    let mut sum = 0.0;
    let mut sum_sq = 0.0;
    let mut count = 0usize;
    let mut distinct = std::collections::HashSet::new();
    for y in (0..h).step_by(7) {
        for x in (0..w).step_by(7) {
            let p = snapshot.pixels[y * w + x];
            let lum = 0.299 * ((p >> 16) & 0xff) as f64
                + 0.587 * ((p >> 8) & 0xff) as f64
                + 0.114 * (p & 0xff) as f64;
            sum += lum;
            sum_sq += lum * lum;
            count += 1;
            distinct.insert(p);
        }
    }
    let mean = sum / count as f64;
    let variance = (sum_sq / count as f64 - mean * mean).max(0.0);
    (
        mean,
        variance.sqrt(),
        distinct.len(),
        snapshot.pixels.clone(),
    )
}

fn studio_app(controller: AppController, dark: bool) -> KataApp {
    let mut app = KataApp::new(Config::default(), None);
    app.controller = controller;
    app.controller.config.ui_state.dark_mode = dark;
    app
}

/// Render + write one scene, asserting rich pixel variance.
fn snapshot_scene(name: &str, app: &mut KataApp, dark: bool, min_stddev: f64, min_colors: usize) {
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    let (mean, stddev, distinct, pixels) = render(app, dark);
    let path = output_dir().join(name);
    write_png(&path, 1360, 860, &pixels);
    assert!(
        stddev > min_stddev,
        "{name} render must have rich pixel variance (stddev {stddev:.1})"
    );
    assert!(
        distinct > min_colors,
        "{name}: expected at least {min_colors} distinct colors, got {distinct}"
    );
    assert!(
        mean > 20.0 && mean < 235.0,
        "{name}: unexpected mean luminance {mean:.1}"
    );
}

#[test]
fn visual_01_analysis_dark() {
    let mut app = studio_app(build_midgame_controller(), true);
    snapshot_scene("01_analysis_dark.png", &mut app, true, 12.0, 1500);
}

#[test]
fn visual_02_analysis_light() {
    let mut app = studio_app(build_midgame_controller(), false);
    snapshot_scene("02_analysis_light.png", &mut app, false, 12.0, 1500);
}

#[test]
fn visual_03_play_teaching() {
    let mut app = studio_app(build_play_teaching_controller(), true);
    snapshot_scene("03_play_teaching.png", &mut app, true, 10.0, 800);
}

#[test]
fn visual_04_overlays_policy_pv_roi() {
    let mut app = studio_app(build_overlays_controller(), false);
    snapshot_scene("04_overlays_policy_pv_roi.png", &mut app, false, 12.0, 1500);
}

#[test]
fn visual_05_modal_engine() {
    let mut app = studio_app(build_midgame_controller(), false);
    app.ui.modals.settings.engine.katago = "/nonexistent/katago".to_string();
    app.ui.modals.settings.engine.model = "/nonexistent/model.bin".to_string();
    app.ui.modals.settings.engine.config_path = "/nonexistent/analysis.cfg".to_string();
    app.ui.modals.request(ModalId::Engine);
    snapshot_scene("05_modal_engine.png", &mut app, false, 8.0, 500);
}

#[test]
fn visual_05b_modal_engine_downloading() {
    let mut app = studio_app(build_midgame_controller(), false);
    // Keep all 4 path fields empty so we verify zero placeholder truncation.
    app.ui.modals.settings.engine.katago_autofilled = true;
    app.ui.modals.settings.engine.model_autofilled = true;
    app.ui.modals.settings.engine.human_autofilled = true;
    app.ui.modals.settings.engine.config_autofilled = true;
    app.ui.modals.settings.download.running = true;
    app.ui.modals.settings.download.progress = Some(kata_engine::download::DownloadProgress {
        item: "KataGo 引擎".to_string(),
        step_index: 1,
        step_total: 3,
        downloaded: 12_400_000,
        total: Some(18_754_424),
        mirror_label: "gh-proxy.com".to_string(),
        phase: kata_engine::download::DownloadPhase::Downloading,
        is_cn_ip: Some(true),
    });
    app.ui.modals.request(ModalId::Engine);
    snapshot_scene(
        "05b_modal_engine_downloading.png",
        &mut app,
        false,
        8.0,
        500,
    );
}

#[test]
fn visual_06_modal_ai() {
    let mut app = studio_app(build_midgame_controller(), false);
    // Open with default selection (calibrated rank `ai:p:rank`, 4k slider).
    app.ui.modals.request(ModalId::Ai);
    snapshot_scene("06_modal_ai.png", &mut app, false, 8.0, 500);
}

#[test]
fn visual_06b_modal_ai_simple() {
    let mut app = studio_app(build_midgame_controller(), false);
    app.controller.config.ui_state.ai_strategy = "ai:simple".to_string();
    app.ui.modals.request(ModalId::Ai);
    snapshot_scene("06b_modal_ai_simple.png", &mut app, false, 8.0, 500);
}

#[test]
fn visual_07_modal_new_game() {
    let mut app = studio_app(build_midgame_controller(), false);
    app.ui.modals.request(ModalId::NewGame);
    snapshot_scene("07_modal_new_game.png", &mut app, false, 8.0, 500);

    // New Game with saved Engine Profiles + White AI + calibrated rank strength card.
    let mut ctrl = build_midgame_controller();
    ctrl.config.engine.profiles.push(kata_core::EngineProfile {
        id: "fast10b".into(),
        name: "快析10b".into(),
        backend: "local".into(),
        katago: "/bin/katago".into(),
        model: "/models/10b.bin.gz".into(),
        humanlike_model: String::new(),
        config: String::new(),
        remote_url: String::new(),
        altcommand: String::new(),
        max_visits: 200,
        fast_visits: 20,
        max_time: 4.0,
    });
    ctrl.config.engine.profiles.push(kata_core::EngineProfile {
        id: "strong40b".into(),
        name: "精析40b".into(),
        backend: "remote".into(),
        katago: String::new(),
        model: String::new(),
        humanlike_model: String::new(),
        config: String::new(),
        remote_url: "wss://example.com/katago".into(),
        altcommand: String::new(),
        max_visits: 2000,
        fast_visits: 100,
        max_time: 15.0,
    });
    ctrl.config.engine.active_profile_id = "fast10b".into();
    ctrl.config.ui_state.ai_strategy = "ai:p:rank".into();
    let mut app_ai = studio_app(ctrl, false);
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    app_ai.ui.modals.request(ModalId::NewGame);
    for _ in 0..2 {
        let _ = ctx.frame(&mut target, &mut app_ai);
    }
    app_ai.ui.modals.new_game.white_kind = 2;
    app_ai.ui.modals.new_game.ai_strategy = "ai:p:rank".into();
    app_ai
        .ui
        .modals
        .new_game
        .ai_values
        .insert("ai:p:rank/kyu_rank".into(), serde_json::json!(5));
    for _ in 0..4 {
        let _ = ctx.frame(&mut target, &mut app_ai);
    }
    let snapshot = target.snapshot();
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    write_png(
        &output_dir().join("07b_modal_new_game_ai_profiles.png"),
        1360,
        860,
        &snapshot.pixels,
    );
}

#[test]
fn visual_08_modal_report() {
    let mut app = studio_app(build_midgame_controller(), false);
    app.ui.modals.request(ModalId::Report);
    snapshot_scene("08_modal_report.png", &mut app, false, 8.0, 500);
}

#[test]
fn visual_09_modal_teacher() {
    let mut app = studio_app(build_midgame_controller(), false);
    app.ui.modals.request(ModalId::Teacher);
    snapshot_scene("09_modal_teacher.png", &mut app, false, 8.0, 500);
}

#[test]
fn visual_10_menu_analysis() {
    let mut app = studio_app(build_midgame_controller(), true);
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    let (_mean, stddev, distinct, pixels) =
        render_click_open(&mut app, true, |a| a.ui.analysis_menu_rect);
    write_png(
        &output_dir().join("10_menu_analysis.png"),
        1360,
        860,
        &pixels,
    );
    assert!(stddev > 10.0, "expected rich contrast: {stddev:.1}");
    assert!(distinct > 1000, "expected rich colors: {distinct}");
}

#[test]
fn visual_11_menu_main() {
    let mut app = studio_app(build_midgame_controller(), false);
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    let (_mean, stddev, distinct, pixels) =
        render_click_open(&mut app, false, |a| a.ui.file_menu_rect);
    write_png(&output_dir().join("11_menu_main.png"), 1360, 860, &pixels);
    assert!(stddev > 10.0, "expected rich contrast: {stddev:.1}");
    assert!(distinct > 1000, "expected rich colors: {distinct}");
}

#[test]
fn visual_11b_menu_main_jp() {
    let mut app = studio_app(build_midgame_controller(), true);
    app.controller.config.general.lang = "jp".to_string();
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    let (_mean, stddev, distinct, pixels) =
        render_click_open(&mut app, true, |a| a.ui.file_menu_rect);
    write_png(
        &output_dir().join("11b_menu_main_jp.png"),
        1360,
        860,
        &pixels,
    );
    assert!(stddev > 10.0, "expected rich contrast: {stddev:.1}");
    assert!(distinct > 1000, "expected rich colors: {distinct}");
}

/// M5-54: contribute dialog with a filled form and a "running" engine state
/// (locked inputs, live status line). The engine is a stub constructed
/// against a fake executable in a temp dir — it is never started, so no
/// subprocess is spawned.
#[test]
fn visual_12_modal_contribute() {
    if !cfg!(unix) {
        // The fake-executable trick needs the unix exec bit.
        return;
    }
    let mut app = studio_app(build_midgame_controller(), false);
    // Filled form: set the persisted config (the dialog open path syncs the
    // draft from it, so the values survive the open).
    {
        let c = &mut app.controller.config.contribute;
        c.username = "example_user".to_string();
        c.password = "hunter2".to_string();
        c.maxgames = 8;
        c.ownership = true;
        c.savesgf = true;
        c.savepath = "./dist_sgf/".to_string();
        c.movespeed = 1.5;
        c.katago = "/opt/katago/katago".to_string();
        c.config = "lanke/KataGo/contribute_config.cfg".to_string();
    }
    let root = std::env::temp_dir().join(format!("kata-vis-contrib-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&root);
    let exe = root.join("katago");
    std::fs::write(&exe, b"#!/bin/sh\n").expect("write stub executable");
    // The unix exec bit: `PermissionsExt` does not exist on Windows, so the
    // chmod (and only it) is compiled out — the runtime `cfg!(unix)` gate
    // above already returns before this point there.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755))
            .expect("chmod stub executable");
    }
    let mut cc = app.controller.config.contribute.clone();
    cc.katago = exe.display().to_string();
    let engine = kata_engine::contribute::KataGoContributeEngine::new(
        &cc,
        &root,
        std::sync::Arc::new(|_| {}),
    );
    if let Ok(engine) = engine {
        app.controller
            .contribute
            .active_games
            .insert("game-1".to_string(), app.controller.game.clone());
        app.controller
            .contribute
            .active_games
            .insert("game-2".to_string(), app.controller.game.clone());
        app.controller
            .contribute
            .finished_games
            .insert("game-0".to_string());
        app.controller.contribute.engine = Some(engine);
    }
    app.ui.modals.request(ModalId::Contribute);
    snapshot_scene("12_modal_contribute.png", &mut app, false, 8.0, 500);
    let _ = std::fs::remove_dir_all(root);
}

/// M9-12: new game dialog in Setup Position mode. The open-sync resets
/// `mode` to 0 and dialog state lives in the Context, so the mode switch
/// must happen between frames of ONE Context (a separate context would
/// drop the open dialog while the one-shot request is already consumed).
#[test]
fn visual_13_modal_new_game_setup() {
    let mut app = studio_app(build_midgame_controller(), false);
    app.ui.modals.request(ModalId::NewGame);
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen target + system fonts");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    // Two frames: consume the request, open + lay out the dialog.
    for _ in 0..2 {
        ctx.frame(&mut target, &mut app);
    }
    app.ui.modals.new_game.mode = 1; // Setup Position
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    let snapshot = target.snapshot();
    let (w, h) = (snapshot.width as usize, snapshot.height as usize);
    assert_eq!((w, h), (1360, 860));
    let mut sum = 0.0;
    let mut sum_sq = 0.0;
    let mut count = 0usize;
    let mut distinct = std::collections::HashSet::new();
    for y in (0..h).step_by(7) {
        for x in (0..w).step_by(7) {
            let p = snapshot.pixels[y * w + x];
            let lum = 0.299 * ((p >> 16) & 0xff) as f64
                + 0.587 * ((p >> 8) & 0xff) as f64
                + 0.114 * (p & 0xff) as f64;
            sum += lum;
            sum_sq += lum * lum;
            count += 1;
            distinct.insert(p);
        }
    }
    let mean = sum / count as f64;
    let stddev = (sum_sq / count as f64 - mean * mean).max(0.0).sqrt();
    write_png(
        &output_dir().join("13_modal_new_game_setup.png"),
        1360,
        860,
        &snapshot.pixels,
    );
    assert!(stddev > 8.0, "13: expected rich variance: {stddev:.1}");
    assert!(
        distinct.len() > 500,
        "13: expected rich colors: {}",
        distinct.len()
    );
    assert!(mean > 20.0 && mean < 235.0, "13: mean luminance {mean:.1}");
}

/// M9-47: zen level 2 — top bar, playback bar, status bar and studio panel
/// all hidden, only a centered enlarged board remains.
#[test]
fn visual_14_zen_mode() {
    let mut app = studio_app(build_midgame_controller(), true);
    app.ui.zen_mode = 2;
    snapshot_scene("14_zen_mode.png", &mut app, true, 10.0, 800);
}

/// Phase A: studio panel Coach tab showing offline verified geometric facts
/// and verdict without requiring any running LLM backend.
#[test]
fn visual_15_coach_tab() {
    let mut ctrl = build_midgame_controller();
    ctrl.dispatch(crate::actions::UserAction::ExplainCurrentMove);
    let mut app = studio_app(ctrl, true);
    app.ui.set_info_tab_index(2); // Coach tab
    snapshot_scene("15_coach_tab.png", &mut app, true, 10.0, 800);
}

/// Phase A: RecordLibrary right-side `ui.sheet` with sample records in a
/// temp dir (zero `~/.lanke` touches) and review/coach badges.
#[test]
fn visual_16_sheet_records() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("kata_rs_vis_records_{}_{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp records dir");
    let _ = std::fs::write(
        dir.join("古谱名局_当湖十局.sgf"),
        "(;GM[1]FF[4]SZ[19]RU[ancient-area]KM[0]PB[范西屏]PW[施襄夏]GN[当湖十局选段];B[pd];W[dp])",
    );
    let _ = std::fs::write(
        dir.join("AlphaGo_vs_Lee_G4.sgf"),
        "(;GM[1]FF[4]SZ[19]RU[chinese]KM[7.5]PB[AlphaGo]PW[Lee Sedol]GN[神之一手复盘];B[pd];W[dp])",
    );
    let _ = std::fs::write(dir.join("AlphaGo_vs_Lee_G4.review.json"), "{}");
    let _ = std::fs::write(dir.join("AlphaGo_vs_Lee_G4.coach.json"), r#"{"cv":10}"#);

    let mut ctrl = build_midgame_controller();
    ctrl.records.dir_override = Some(dir.clone());
    let mut app = studio_app(ctrl, false);
    app.ui.modals.request(ModalId::Records);
    snapshot_scene("16_sheet_records.png", &mut app, false, 8.0, 500);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Phase A: Coach & Diagnostics modal (LocalLlama backend showing CC BY-NC 4.0
/// notice, LoGos-7B catalog, diagnostics lines, update status & pinned footer).
#[test]
fn visual_17_modal_coach_diag() {
    let mut ctrl = build_midgame_controller();
    ctrl.config.coach.backend = kata_core::CoachBackend::LocalLlama;
    ctrl.config.coach.llama_server_path = "/usr/local/bin/llama-server".into();
    ctrl.config.coach.model_path = "/models/LoGos-7B-Dyn-4.8bpw.gguf".into();
    ctrl.coach.compat_lines = vec![
        "GPU: Nvidia RTX 2080 Ti (22528 MB)".into(),
        "KataGo: KataGo v1.16.0 OpenCL".into(),
        "llama-server: CUDA0: RTX 2080 Ti".into(),
    ];
    ctrl.coach.update_status = Some("已是最新版本（v0.1.0）".into());
    let mut app = studio_app(ctrl, true);
    app.ui.modals.request(ModalId::CoachSettings);
    snapshot_scene("17_modal_coach_diag.png", &mut app, true, 8.0, 500);
}

/// Phase B: Tier-1 5x5 progressive hint focus box on board + studio Joseki tab.
#[test]
fn visual_18_hint_focus_box() {
    let mut ctrl = build_midgame_controller();
    ctrl.dispatch(crate::actions::UserAction::RefreshJoseki);
    ctrl.dispatch(crate::actions::UserAction::RequestProgressiveHint);
    let mut app = studio_app(ctrl, true);
    app.ui.set_info_tab_index(3); // Joseki tab
    snapshot_scene("18_hint_focus_box.png", &mut app, true, 10.0, 800);
}

/// Phase B: Joseki Dictionary & Drill right sheet (showing active match card + drill progress).
#[test]
fn visual_19_sheet_joseki() {
    let mut ctrl = build_midgame_controller();
    ctrl.dispatch(crate::actions::UserAction::StartJosekiDrill(Some("星位".into())));
    if let Some(expected0) = ctrl
        .joseki
        .drill
        .as_ref()
        .and_then(|d| d.expected_next().first().map(|(c, _, _)| *c))
    {
        ctrl.dispatch(crate::actions::UserAction::PlayIntersection(expected0));
    }
    ctrl.dispatch(crate::actions::UserAction::RefreshJoseki);
    let mut app = studio_app(ctrl, false);
    app.ui.modals.request(ModalId::Joseki);
    snapshot_scene("19_sheet_joseki.png", &mut app, false, 8.0, 500);
}

/// Phase B: Life & Death Dojo right sheet (temp-dir isolated starters + active solver).
#[test]
fn visual_20_sheet_dojo() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("kata_rs_vis_dojo_{}_{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dojo dir");
    let mut ctrl = build_midgame_controller();
    ctrl.dojo.dir_override = Some(dir.clone());
    ctrl.dispatch(crate::actions::UserAction::RefreshDojo);
    ctrl.dispatch(crate::actions::UserAction::OpenDojoProblem("builtin_ld_01_eye_point".into()));
    ctrl.dispatch(crate::actions::UserAction::PlayDojoMove(kata_core::Coord::new(1, 0)));
    let mut app = studio_app(ctrl, false);
    app.ui.modals.request(ModalId::Dojo);
    snapshot_scene("20_sheet_dojo.png", &mut app, false, 8.0, 500);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Phase C: Glicko-2 rating, campaign presets & self-play right sheet.
#[test]
fn visual_21_sheet_rating() {
    let mut ctrl = build_midgame_controller();
    for (i, (opp, score)) in [(1420.0, 1.0), (1540.0, 1.0), (1680.0, 0.0), (1600.0, 1.0), (1710.0, 1.0)]
        .into_iter()
        .enumerate()
    {
        ctrl.rating.profile.record_rated_game(
            i as u64,
            "AI 对手".into(),
            opp,
            100.0,
            score,
            0,
            "chinese".into(),
            Some("handicap_ladder".into()),
            Some(kata_core::SkillRadarPoint {
                timestamp_ms: i as u64,
                opening: 78.0,
                fighting: 72.0,
                whole_board: 81.0,
                endgame: 69.0,
                stability: 75.0,
                estimated_rank_label: "2段".into(),
            }),
        );
    }
    let mut app = studio_app(ctrl, false);
    app.ui.modals.request(ModalId::Rating);
    snapshot_scene("21_sheet_rating.png", &mut app, false, 8.0, 500);
}

/// Phase C: Pure-CPU vector 5-axis pentagon radar Battle Card right sheet.
#[test]
fn visual_22_battle_card() {
    let mut ctrl = build_midgame_controller();
    ctrl.rating.profile.badges.push("初登让子关".into());
    ctrl.rating.profile.glicko.rating = 1840.0;
    ctrl.rating.profile.glicko.rd = 86.0;
    let mut app = studio_app(ctrl, true);
    app.ui.modals.request(ModalId::BattleCard);
    snapshot_scene("22_battle_card.png", &mut app, true, 8.0, 500);
}

/// Phase C: OGS optional spectator & anti-cheat kernel lock right sheet.
#[test]
fn visual_23_sheet_ogs() {
    let mut ctrl = build_midgame_controller();
    ctrl.dispatch(crate::actions::UserAction::EnterOgsActiveGame {
        game_id: 123456,
        player_color: Color::Black,
        opponent_name: "KGS_DanPlayer".into(),
    });
    let mut app = studio_app(ctrl, false);
    app.ui.modals.request(ModalId::Ogs);
    snapshot_scene("23_sheet_ogs.png", &mut app, false, 8.0, 500);
}

/// Phase D: Batch Coach Ask dialog + studio Coach tab progress readout.
#[test]
fn visual_24_dialog_batch_coach() {
    let mut ctrl = build_midgame_controller();
    ctrl.coach.ask_prompt = Some(crate::controller::BatchAskDialogPrompt::CoachResume {
        completed: 8,
        total: 24,
        restart_reason: None,
    });
    ctrl.coach.batch = Some(crate::controller::BatchCoachState {
        active: false,
        game_gen: ctrl.game.game_gen,
        mainline_nodes: Vec::new(),
        next_idx: 8,
        completed: 8,
        total: 24,
        record_file: kata_ai::CoachRecordFile::new("sig"),
        since_last_flush: 0,
        current_grade: kata_ai::VerdictGrade::Ok,
    });
    let mut app = studio_app(ctrl, true);
    app.ui.set_info_tab_index(2); // Coach tab
    app.ui.modals.request(ModalId::BatchAskCoach);
    snapshot_scene("24_dialog_batch_coach.png", &mut app, true, 8.0, 500);
}

/// Phase D: Enlarged MoveTree sheet (`DLG_TREE_ZOOM`) with green ancestor path & `+N` branch badges.
#[test]
fn visual_25_sheet_tree_zoom() {
    let mut ctrl = build_midgame_controller();
    let branch_root = ctrl.game.current;
    let _ = ctrl.game.play(kata_core::Move::play(Color::Black, 2, 2), true);
    let _ = ctrl.game.play(kata_core::Move::play(Color::White, 4, 4), true);
    let _ = ctrl.game.set_current_node(branch_root);
    let _ = ctrl.game.play(kata_core::Move::play(Color::Black, 16, 2), true);
    let _ = ctrl.game.play(kata_core::Move::play(Color::White, 14, 4), true);
    let _ = ctrl.game.set_current_node(branch_root);
    let _ = ctrl.game.play(kata_core::Move::play(Color::Black, 9, 9), true);
    let mut app = studio_app(ctrl, false);
    app.ui.modals.request(ModalId::TreeZoom);
    snapshot_scene("25_sheet_tree_zoom.png", &mut app, false, 8.0, 500);
}

/// Phase D: Draft side-by-side comparison bar on the main 19×19 board (Draft and Dojo are mutually exclusive).
#[test]
fn visual_26_draft_compare_dojo_board() {
    let mut ctrl = build_midgame_controller();
    let origin = ctrl.game.current;
    let resp_origin = kata_core::AnalysisResponse {
        id: "vis-origin".into(),
        root_info: Some(kata_core::RootInfo {
            current_player: "B".into(),
            score_lead: 0.4,
            winrate: 0.52,
            visits: 200,
            ..kata_core::RootInfo::default()
        }),
        move_infos: vec![kata_core::MoveInfo {
            move_gtp: "Q16".into(),
            visits: 160,
            winrate: 0.55,
            score_lead: 1.1,
            order: 0,
            ..kata_core::MoveInfo::default()
        }],
        ..kata_core::AnalysisResponse::default()
    };
    ctrl.game
        .tree
        .set_analysis(origin, &resp_origin, None, false, None, false);
    ctrl.dispatch(crate::actions::UserAction::ToggleDraftMode);
    let _ = ctrl.game.play(kata_core::Move::play(Color::Black, 10, 10), true);
    let draft_node = ctrl.game.current;
    let resp = kata_core::AnalysisResponse {
        id: "vis-draft".into(),
        root_info: Some(kata_core::RootInfo {
            current_player: "W".into(),
            score_lead: 1.8,
            winrate: 0.58,
            visits: 320,
            ..kata_core::RootInfo::default()
        }),
        ..kata_core::AnalysisResponse::default()
    };
    ctrl.game
        .tree
        .set_analysis(draft_node, &resp, None, false, None, false);
    let mut app = studio_app(ctrl, true);
    snapshot_scene("26_draft_compare_dojo_board.png", &mut app, true, 8.0, 500);
}

/// Active Dojo solving workspace projected onto the main 9×9 board with dedicated right panel.
#[test]
fn visual_27_dojo_board_solving() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir =
        std::env::temp_dir().join(format!("kata_rs_vis_dojo_board_{}_{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dojo dir");
    let mut ctrl = build_midgame_controller();
    ctrl.dojo.dir_override = Some(dir.clone());
    ctrl.dispatch(crate::actions::UserAction::RefreshDojo);
    ctrl.dispatch(crate::actions::UserAction::OpenDojoProblem(
        "builtin_ld_01_eye_point".into(),
    ));
    ctrl.dispatch(crate::actions::UserAction::SetDojoBoardMode(true));
    let mut app = studio_app(ctrl, true);
    snapshot_scene("27_dojo_board_solving.png", &mut app, true, 8.0, 500);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Active Joseki Explore workspace showing NE corner A/B/C markers and study banner.
#[test]
fn visual_28_joseki_explore_board() {
    let mut ctrl = build_midgame_controller();
    let entry = ctrl
        .joseki
        .index
        .opening_catalog(ctrl.game.tree.board_size)
        .into_iter()
        .next()
        .expect("builtin joseki catalog entry");
    ctrl.dispatch(crate::actions::UserAction::ExploreJosekiOpening {
        family: entry.family,
        label: entry.label,
        moves: entry.setup_moves,
    });
    let mut app = studio_app(ctrl, true);
    snapshot_scene("28_joseki_explore_board.png", &mut app, true, 8.0, 500);
}

/// P1-2: Records sheet Trash tab showing Restore / Delete / Empty Trash buttons.
#[test]
fn visual_29_records_trash() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir =
        std::env::temp_dir().join(format!("kata_rs_vis_trash_{}_{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp records dir");
    let mut ctrl = build_midgame_controller();
    ctrl.records.dir_override = Some(dir.clone());
    let lib = ctrl.records_library();
    let sample = "(;GM[1]FF[4]SZ[19]PB[黑方]PW[白方]GN[复盘对局];B[pd];W[dp])";
    lib.save("alpha_game.sgf", sample, encoding_rs::UTF_8)
        .unwrap();
    lib.save_review("alpha_game.sgf", &serde_json::json!({"ok": true}))
        .unwrap();
    lib.save("beta_game.sgf", sample, encoding_rs::UTF_8)
        .unwrap();
    lib.save_coach("beta_game.sgf", &serde_json::json!({"cv": 10}))
        .unwrap();
    lib.trash_delete("alpha_game.sgf").unwrap();
    lib.trash_delete("beta_game.sgf").unwrap();
    ctrl.dispatch(crate::actions::UserAction::RefreshRecords);
    let mut app = studio_app(ctrl, false);
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen target + system fonts");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    app.ui.modals.request(ModalId::Records);
    for _ in 0..2 {
        ctx.frame(&mut target, &mut app);
    }
    app.ui.modals.records.tab = 1;
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    let snapshot = target.snapshot();
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    write_png(
        &output_dir().join("29_records_trash.png"),
        1360,
        860,
        &snapshot.pixels,
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// P1-3: Dojo sheet filtered to Go Classroom showing 8 lessons & progress badge.
#[test]
fn visual_30_dojo_classroom() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir =
        std::env::temp_dir().join(format!("kata_rs_vis_class_{}_{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dojo dir");
    let mut ctrl = build_midgame_controller();
    ctrl.dojo.dir_override = Some(dir.clone());
    ctrl.dispatch(crate::actions::UserAction::RefreshDojo);
    ctrl.dispatch(crate::actions::UserAction::OpenDojoProblem(
        "lesson_01_capture".into(),
    ));
    let mut app = studio_app(ctrl, false);
    app.ui.modals.dojo.topic_filter = 1;
    app.ui.modals.request(ModalId::Dojo);
    snapshot_scene("30_dojo_classroom.png", &mut app, false, 8.0, 500);
    let _ = std::fs::remove_dir_all(&dir);
}

/// P1-3: Go Classroom lesson projected on main 9×9 board showing the Key Concept callout.
#[test]
fn visual_31_classroom_board() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir =
        std::env::temp_dir().join(format!("kata_rs_vis_class_bd_{}_{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dojo dir");
    let mut ctrl = build_midgame_controller();
    ctrl.dojo.dir_override = Some(dir.clone());
    ctrl.dispatch(crate::actions::UserAction::RefreshDojo);
    ctrl.dispatch(crate::actions::UserAction::OpenDojoProblem(
        "lesson_01_capture".into(),
    ));
    ctrl.dispatch(crate::actions::UserAction::SetDojoBoardMode(true));
    let mut app = studio_app(ctrl, true);
    snapshot_scene("31_classroom_board.png", &mut app, true, 8.0, 500);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Coach modal configured for general-purpose LLM (OpenAI-compat + Direct masked key + Auto -> GeneralLlm).
#[test]
fn visual_32_modal_coach_general_llm() {
    let mut ctrl = build_midgame_controller();
    ctrl.config.coach.backend = kata_core::CoachBackend::OpenAiCompat;
    ctrl.config.coach.api_base_url = "https://api.example.com/v1".into();
    ctrl.config.coach.api_model = "agnes-3.0-flash".into();
    ctrl.config.coach.api_key = "sk-demo-masked-key-123456".into();
    ctrl.config.coach.prompt_profile = kata_core::CoachPromptProfile::Auto;
    ctrl.config.coach.audience_level = kata_core::CoachAudienceLevel::Intermediate;
    let mut app = studio_app(ctrl, false);
    app.ui.modals.request(ModalId::CoachSettings);
    snapshot_scene("32_modal_coach_general_llm.png", &mut app, false, 8.0, 500);
}

/// Spacious right slide-out AI Go Coach workspace (`DLG_COACH_PANEL`).
#[test]
fn visual_33_sheet_coach_panel() {
    let mut ctrl = build_midgame_controller();
    ctrl.config.coach.backend = kata_core::CoachBackend::OpenAiCompat;
    ctrl.config.coach.api_base_url = "https://api.example.com/v1".into();
    ctrl.config.coach.api_model = "agnes-3.0-flash".into();
    ctrl.config.coach.api_key = "sk-demo-masked-key-123456".into();
    ctrl.config.coach.prompt_profile = kata_core::CoachPromptProfile::Auto;
    ctrl.dispatch(crate::actions::UserAction::ExplainCurrentMove);
    ctrl.coach.running = false;
    ctrl.coach.pending_job = None;
    ctrl.coach.display_text = concat!(
        "这一手在局部急所处略显缓手，主要问题在于没有及时抢占右边的大场与要点。\n\n",
        "1. 局势与失目：KataGo 评估本手相比首选亏约 7.2 目，黑棋胜率出现明显下滑。\n",
        "2. 推荐着点：优先考虑回到推荐点，既能加固自身薄形，又能对白棋形成牵制。\n",
        "3. 后续变化：若白棋继续侵消，可顺势借攻取势，避免局部陷入被动单关。"
    )
    .into();
    let mut app = studio_app(ctrl, false);
    app.ui.modals.request(ModalId::CoachPanel);
    snapshot_scene("33_sheet_coach_panel.png", &mut app, false, 8.0, 500);
}

/// Customizable keyboard shortcuts settings right sheet (`DLG_SHORTCUTS`).
#[test]
fn visual_34_sheet_shortcuts() {
    let mut ctrl = build_midgame_controller();
    ctrl.config.shortcuts.insert("open_dojo".into(), "f11".into());
    ctrl.config.shortcuts.insert("open_joseki".into(), String::new());
    let mut app = studio_app(ctrl, false);
    app.ui.modals.request(ModalId::Shortcuts);
    snapshot_scene("34_sheet_shortcuts.png", &mut app, false, 8.0, 500);
}

/// Dojo main-board solving workspace with inline AI problem commentary card.
#[test]
fn visual_35_dojo_board_with_coach() {
    let dir = std::env::temp_dir().join(format!(
        "kata-visual-dojo-coach-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dojo dir");
    let mut ctrl = build_midgame_controller();
    ctrl.dojo.dir_override = Some(dir.clone());
    ctrl.dispatch(crate::actions::UserAction::RefreshDojo);
    let first_id = ctrl.dojo.problems[0].id.clone();
    ctrl.dispatch(crate::actions::UserAction::OpenDojoProblem(first_id));
    ctrl.dispatch(crate::actions::UserAction::SetDojoBoardMode(true));
    ctrl.dispatch(crate::actions::UserAction::ExplainDojoProblem);
    ctrl.coach.running = false;
    ctrl.coach.pending_job = None;
    ctrl.coach.display_text = concat!(
        "本题要点在于先手缩小对方眼位并紧气。\n",
        "建议观察角部关键交点，比较直接打吃与先点破眼的次序差异；\n",
        "若顺序颠倒，白棋容易形成打劫或反杀。"
    )
    .into();
    let mut app = studio_app(ctrl, true);
    snapshot_scene("35_dojo_board_with_coach.png", &mut app, true, 8.0, 500);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Dojo main-board solved state (Light theme) with Hint panel expanded alongside AI Coach card.
#[test]
fn visual_36_dojo_solved_hint_open() {
    let dir = std::env::temp_dir().join(format!(
        "kata-visual-dojo-solved-hint-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dojo dir");
    let mut ctrl = build_midgame_controller();
    ctrl.dojo.dir_override = Some(dir.clone());
    ctrl.dispatch(crate::actions::UserAction::RefreshDojo);
    ctrl.dispatch(crate::actions::UserAction::OpenDojoProblem(
        "lesson_01_capture".into(),
    ));
    ctrl.dispatch(crate::actions::UserAction::SetDojoBoardMode(true));
    let e6 = kata_core::Move::from_gtp("E6", kata_core::Color::Black)
        .unwrap()
        .coords
        .unwrap();
    ctrl.dispatch(crate::actions::UserAction::PlayDojoMove(e6));
    ctrl.coach.context_kind = crate::controller::CoachContextKind::Dojo;
    ctrl.coach.running = false;
    ctrl.coach.pending_job = None;
    ctrl.coach.display_text = concat!(
        "这道题的核心在于理解“气”的概念，即棋子上下左右相邻的空交叉点。\n",
        "参考正解 E6 直接占据了白棋仅剩的最后一口气，从而立即提走白子。"
    )
    .into();
    let mut app = studio_app(ctrl, false);
    app.ui.dojo_hint_problem = Some("lesson_01_capture".into());
    snapshot_scene("36_dojo_solved_hint_open.png", &mut app, false, 8.0, 500);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Headless check verifying `.selectable()` text can be triple-clicked and copied via `Key::Copy`.
#[test]
fn selectable_text_triple_click_and_copy_works() {
    struct LabelApp;
    impl cpui::App for LabelApp {
        fn ui(&mut self, ui: &mut cpui::Ui<'_>) {
            ui.column().p(10).children(|ui| {
                ui.text("可复制围棋讲解文本 Q16").selectable();
            });
        }
    }
    let mut target = cpui::Offscreen::new(320.0, 80.0, 1.0).expect("offscreen");
    let mut ctx = cpui::Context::new(cpui::Theme::light());
    let mut app = LabelApp;
    let base = std::time::Instant::now();
    ctx.input.time = Some(base);
    let _ = ctx.frame(&mut target, &mut app);
    for i in 0..3u64 {
        ctx.input.time = Some(base + std::time::Duration::from_millis(50 + i * 80));
        ctx.input.pointer = Some((40.0, 20.0));
        ctx.input.pressed = true;
        let _ = ctx.frame(&mut target, &mut app);
        ctx.input.pressed = false;
        ctx.input.released = true;
        let _ = ctx.frame(&mut target, &mut app);
        ctx.input.released = false;
    }
    ctx.input.time = Some(base + std::time::Duration::from_millis(400));
    ctx.input.push_key(cpui::Key::Copy);
    let out = ctx.frame(&mut target, &mut app);
    assert_eq!(out.clipboard.as_deref(), Some("可复制围棋讲解文本 Q16"));
}

/// Phase E: BookPrint pure-white theme + Edit mode toolbox + expanded SGF preview + Mini Eval Board.
#[test]
fn visual_37_book_print_edit_mode() {
    let mut ctrl = build_midgame_controller();
    ctrl.config.ui_state.board_theme = "theme:book".into();
    ctrl.config.ui_state.show_mini_eval_board = true;
    ctrl.dispatch(crate::actions::UserAction::SetEditMode(true));
    ctrl.edit.show_sgf_preview = true;
    ctrl.dispatch(crate::actions::UserAction::SetEditTool(
        crate::actions::EditTool::Triangle,
    ));
    ctrl.dispatch(crate::actions::UserAction::EditApplyAt {
        coord: kata_core::Coord::new(3, 3),
        right_click: false,
    });
    ctrl.dispatch(crate::actions::UserAction::SetEditTool(
        crate::actions::EditTool::Circle,
    ));
    ctrl.dispatch(crate::actions::UserAction::EditApplyAt {
        coord: kata_core::Coord::new(15, 15),
        right_click: false,
    });
    ctrl.dispatch(crate::actions::UserAction::SetEditTool(
        crate::actions::EditTool::Square,
    ));
    ctrl.dispatch(crate::actions::UserAction::EditApplyAt {
        coord: kata_core::Coord::new(3, 15),
        right_click: false,
    });
    ctrl.dispatch(crate::actions::UserAction::SetEditTool(
        crate::actions::EditTool::Cross,
    ));
    ctrl.dispatch(crate::actions::UserAction::EditApplyAt {
        coord: kata_core::Coord::new(15, 3),
        right_click: false,
    });
    ctrl.dispatch(crate::actions::UserAction::SetEditTool(
        crate::actions::EditTool::Label,
    ));
    ctrl.dispatch(crate::actions::UserAction::EditApplyAt {
        coord: kata_core::Coord::new(9, 9),
        right_click: false,
    });
    ctrl.dispatch(crate::actions::UserAction::SetEditTool(
        crate::actions::EditTool::BlackStone,
    ));
    // Showcase inline node title, note, and manual SGF annotation on Tab 0.
    ctrl.dispatch(crate::actions::UserAction::EditSetNodeName("AI 推荐要点".into()));
    ctrl.dispatch(crate::actions::UserAction::SetNote("黑棋守角兼逼住，后续瞄准三三渗透。".into()));
    ctrl.dispatch(crate::actions::UserAction::EditToggleAnnotation(
        kata_core::SgfAnnotation::Good,
    ));
    ctrl.dispatch(crate::actions::UserAction::EditToggleAnnotation(
        kata_core::SgfAnnotation::GoodForBlack,
    ));
    // Snapshot Tab 0: 3x3 nine-grid + Annotations & Move No. + Inline Note Card.
    let mut app = studio_app(ctrl, false);
    snapshot_scene("37_book_print_edit_mode.png", &mut app, false, 8.0, 500);

    // Snapshot Tab 1: Board Transforms & Structure.
    app.controller.edit.active_tab = 1;
    snapshot_scene("37d_edit_tab_board.png", &mut app, false, 8.0, 250);

    // Snapshot Tab 2: Diagram PNG Export & Save to Dojo.
    app.controller.edit.active_tab = 2;
    snapshot_scene("37e_edit_tab_export.png", &mut app, false, 8.0, 250);

    // Snapshot Save to Dojo dialog.
    app.ui.modals.request(crate::views::modals::ModalId::SaveDojo);
    snapshot_scene("37f_modal_save_dojo.png", &mut app, false, 8.0, 450);

    // Also snapshot BookPrint with Mini Eval Board visible above the fold (no Edit toolbox).
    let mut ctrl_mini = build_midgame_controller();
    ctrl_mini.config.ui_state.board_theme = "theme:book".into();
    ctrl_mini.config.ui_state.show_mini_eval_board = true;
    // Collapse graph/stats panels so Mini Eval Board renders right below MoveTree.
    ctrl_mini.config.ui_state.extra.insert(
        "panels".into(),
        serde_json::json!({
            "graph_panel": ["closed", {}],
            "stats_panel": ["open", {}]
        }),
    );
    let mut app_mini = studio_app(ctrl_mini, false);
    snapshot_scene("37b_mini_eval_board.png", &mut app_mini, false, 8.0, 500);

    // Also snapshot Dark UI × BookPrint board + Mini Eval Board.
    let mut ctrl_dark = build_midgame_controller();
    ctrl_dark.config.ui_state.board_theme = "theme:book".into();
    ctrl_dark.config.ui_state.show_mini_eval_board = true;
    ctrl_dark.config.ui_state.extra.insert(
        "panels".into(),
        serde_json::json!({
            "graph_panel": ["closed", {}],
            "stats_panel": ["open", {}]
        }),
    );
    let mut app_dark = studio_app(ctrl_dark, true);
    snapshot_scene("37c_book_print_dark_ui.png", &mut app_dark, true, 8.0, 500);
}

/// Phase E: Full SGF game metadata dialog & Engine Event Log right sheet.
#[test]
fn visual_38_modal_game_info_and_engine_log() {
    let mut ctrl = build_midgame_controller();
    ctrl.dispatch(crate::actions::UserAction::UpdateGameMetadata(
        kata_core::GameMetadataUpdate {
            black_name: "柯洁".into(),
            black_rank: "9P".into(),
            white_name: "申真谞".into(),
            white_rank: "9P".into(),
            game_name: "决赛第一局".into(),
            event: "世界围棋锦标赛".into(),
            date: "2026-12-29".into(),
            place: "首尔".into(),
            result: "B+R".into(),
            komi: 7.5,
        },
    ));
    let mut app_a = studio_app(ctrl, false);
    app_a.ui.modals.request(crate::views::modals::ModalId::GameInfo);
    snapshot_scene("38a_modal_game_info.png", &mut app_a, false, 8.0, 500);

    let mut ctrl_b = build_midgame_controller();
    use crate::controller::EngineLogCategory;
    ctrl_b
        .engine_log
        .push(EngineLogCategory::Info, "Engine starting (backend=local, epoch=1)", None);
    ctrl_b.engine_log.push(
        EngineLogCategory::Analysis,
        "node=4 visits=500 score=+1.2 best=Q16",
        None,
    );
    ctrl_b
        .engine_log
        .push(EngineLogCategory::Play, "AI W -> D16", None);
    ctrl_b.engine_log.push(
        EngineLogCategory::Warning,
        "Remote warning: transient latency spike",
        None,
    );
    ctrl_b.engine_log.push(
        EngineLogCategory::Error,
        "Query error: backend restarted",
        Some("detail=redacted-ok".into()),
    );
    let mut app_b = studio_app(ctrl_b, false);
    app_b.ui.modals.request(crate::views::modals::ModalId::EngineLog);
    snapshot_scene("38b_sheet_engine_log.png", &mut app_b, false, 8.0, 500);

    // Engine Settings General tab showing the 10-language selector moved from top bar.
    let ctrl_c = build_midgame_controller();
    let mut app_c = studio_app(ctrl_c, false);
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen target + system fonts");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    app_c.ui.modals.request(ModalId::Engine);
    for _ in 0..2 {
        ctx.frame(&mut target, &mut app_c);
    }
    app_c.ui.modals.settings.engine.backend = 3;
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app_c);
    }
    let snapshot = target.snapshot();
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    write_png(
        &output_dir().join("38c_settings_general_lang.png"),
        1360,
        860,
        &snapshot.pixels,
    );
}

/// Phase E: Records drawer 3rd tab (FoxWQ public search & batch download).
#[test]
fn visual_39_records_fox_tab() {
    let dir = std::env::temp_dir().join(format!(
        "kata-visual-fox-tab-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("create temp records dir");
    std::fs::write(dir.join("fox_20260301_900001.sgf"), "(;GM[1]FF[4]SZ[19];B[pd])").unwrap();
    let mut ctrl = build_midgame_controller();
    ctrl.records.dir_override = Some(dir.clone());
    ctrl.dispatch(crate::actions::UserAction::RefreshRecords);
    ctrl.fox.user = Some(kata_engine::FoxUser {
        uid: "408617".into(),
        username: "潜伏".into(),
        english_name: "Qianfu".into(),
        dan: 27,
        total_win: 1643,
        total_loss: 828,
    });
    ctrl.fox.results = (1..=6)
        .map(|i| kata_engine::FoxGameEntry {
            chessid: format!("90000{i}"),
            black_uid: "408617".into(),
            white_uid: format!("{i}"),
            black_name: "潜伏".into(),
            white_name: format!("对手{i}号"),
            black_rank: "10D".into(),
            white_rank: "9D".into(),
            winner: if i % 2 == 0 { 2 } else { 1 },
            result_text: if i % 2 == 0 { "W+2.5" } else { "B+R" }.into(),
            move_count: 150 + i * 12,
            end_time: format!("2026-03-0{i} 20:00:00"),
            title: format!("潜伏 vs 对手{i}号"),
        })
        .collect();
    ctrl.fox.selected_ids.insert("900002".into());
    ctrl.fox.selected_ids.insert("900003".into());
    let mut app = studio_app(ctrl, false);
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen target + system fonts");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    app.ui.modals.request(ModalId::Records);
    for _ in 0..2 {
        ctx.frame(&mut target, &mut app);
    }
    app.ui.modals.records.tab = 2;
    app.ui.modals.records.fox_query = "潜伏".into();
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    let snapshot = target.snapshot();
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    write_png(
        &output_dir().join("39_records_fox_tab.png"),
        1360,
        860,
        &snapshot.pixels,
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Real headless Offscreen double-click regression test verifying that
/// clicking & double-clicking directly on the row text activates:
/// 1. Records Library (`OpenRecord` landing at final move)
/// 2. Dojo (`OpenDojoProblem` + `SetDojoBoardMode(true)`)
/// 3. Joseki Catalog (`ExploreJosekiOpening`)
#[test]
fn table_double_click_opens_records_dojo_and_joseki() {
    fn click_at(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut KataApp,
        pos: (f32, f32),
        t: std::time::Instant,
    ) {
        ctx.input.pointer = Some(pos);
        ctx.input.time = Some(t);
        let _ = ctx.frame(target, app);
        ctx.input.pressed = true;
        ctx.input.down = true;
        ctx.input.time = Some(t + std::time::Duration::from_millis(5));
        let _ = ctx.frame(target, app);
        ctx.input.pressed = false;
        ctx.input.down = false;
        ctx.input.released = true;
        ctx.input.time = Some(t + std::time::Duration::from_millis(10));
        let _ = ctx.frame(target, app);
        ctx.input.released = false;
    }

    fn double_click_at(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut KataApp,
        pos: (f32, f32),
        base: std::time::Instant,
    ) {
        click_at(ctx, target, app, pos, base);
        click_at(
            ctx,
            target,
            app,
            pos,
            base + std::time::Duration::from_millis(80),
        );
        for i in 1..=2 {
            ctx.input.time = Some(base + std::time::Duration::from_millis(120 + i * 20));
            let _ = ctx.frame(target, app);
        }
    }

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base = std::time::Instant::now();
    let mut clock_ms = 0u64;
    let mut next_time = |step_ms: u64| {
        clock_ms += step_ms;
        base + std::time::Duration::from_millis(clock_ms)
    };

    // 1. Records Library
    let rec_dir =
        std::env::temp_dir().join(format!("kata-vis-dbl-rec-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&rec_dir).expect("create temp records dir");
    std::fs::write(
        rec_dir.join("double_click_demo.sgf"),
        "(;GM[1]FF[4]SZ[19]PB[A]PW[B];B[pd];W[dp];B[pp])",
    )
    .unwrap();
    {
        let mut ctrl = build_midgame_controller();
        ctrl.records.dir_override = Some(rec_dir.clone());
        ctrl.dispatch(crate::actions::UserAction::RefreshRecords);
        let mut app = studio_app(ctrl, false);
        let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));
        app.ui.modals.request(ModalId::Records);
        for _ in 0..8 {
            ctx.input.time = Some(next_time(60));
            let _ = ctx.frame(&mut target, &mut app);
        }
        let mut row0_pos = None;
        for y in (224..400).step_by(8) {
            let p = (720.0, y as f32);
            click_at(&mut ctx, &mut target, &mut app, p, next_time(600));
            if app.ui.modals.records.selected_library == Some(0) {
                row0_pos = Some(p);
                break;
            }
        }
        let pos = row0_pos.expect("locate Records Library row 0 by clicking title text");
        double_click_at(&mut ctx, &mut target, &mut app, pos, next_time(600));
        assert_eq!(
            app.controller.records.active_name.as_deref(),
            Some("double_click_demo.sgf")
        );
        assert_eq!(
            app.controller
                .game
                .tree
                .node(app.controller.game.current)
                .depth,
            3
        );
    }
    let _ = std::fs::remove_dir_all(&rec_dir);

    // 2. Dojo
    let dojo_dir =
        std::env::temp_dir().join(format!("kata-vis-dbl-dojo-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dojo_dir).expect("create temp dojo dir");
    {
        let mut ctrl = build_midgame_controller();
        ctrl.dojo.dir_override = Some(dojo_dir.clone());
        ctrl.dispatch(crate::actions::UserAction::RefreshDojo);
        let mut app = studio_app(ctrl, false);
        let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));
        app.ui.modals.request(ModalId::Dojo);
        for _ in 0..8 {
            ctx.input.time = Some(next_time(60));
            let _ = ctx.frame(&mut target, &mut app);
        }
        let mut row0_pos = None;
        for y in (260..460).step_by(8) {
            let p = (720.0, y as f32);
            click_at(&mut ctx, &mut target, &mut app, p, next_time(600));
            if app.ui.modals.dojo.selected_row == Some(0) {
                row0_pos = Some(p);
                break;
            }
        }
        let pos = row0_pos.expect("locate Dojo row 0 by clicking title text");
        double_click_at(&mut ctx, &mut target, &mut app, pos, next_time(600));
        assert!(app.controller.dojo.board_mode);
        assert!(app.controller.dojo.active_problem.is_some());
    }
    let _ = std::fs::remove_dir_all(&dojo_dir);

    // 3. Joseki Catalog
    {
        let ctrl = build_midgame_controller();
        let mut app = studio_app(ctrl, false);
        let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));
        app.ui.modals.request(ModalId::Joseki);
        for _ in 0..8 {
            ctx.input.time = Some(next_time(60));
            let _ = ctx.frame(&mut target, &mut app);
        }
        let mut row0_pos = None;
        for y in (320..520).step_by(8) {
            let p = (780.0, y as f32);
            click_at(&mut ctx, &mut target, &mut app, p, next_time(600));
            if app.ui.modals.joseki.selected_row == Some(0) {
                row0_pos = Some(p);
                break;
            }
        }
        let pos = row0_pos.expect("locate Joseki row 0 by clicking title text");
        double_click_at(&mut ctx, &mut target, &mut app, pos, next_time(600));
        assert!(app.controller.joseki.explore_mode);
    }
}

/// Interactive JSON-driven onboarding tour + spotlight + rich hover tooltip.
#[test]
fn visual_40_onboarding_tour() {
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    let ctrl = build_midgame_controller();
    let mut app = studio_app(ctrl, false);
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    let mut clock = std::time::Instant::now();
    let mut tick = |ms: u64| {
        clock += std::time::Duration::from_millis(ms);
        clock
    };

    // Warm up layout so all named anchors are populated.
    for _ in 0..3 {
        ctx.input.time = Some(tick(40));
        let _ = ctx.frame(&mut target, &mut app);
    }
    assert!(app.ui.onboarding_anchors.contains_key("edit"));
    assert!(app.ui.onboarding_anchors.contains_key("studio_movetree"));

    // 40a: Welcome centered card (Step 0).
    app.controller.dispatch(crate::actions::UserAction::StartOnboardingTour);
    for _ in 0..3 {
        ctx.input.time = Some(tick(60));
        let _ = ctx.frame(&mut target, &mut app);
    }
    write_png(
        &output_dir().join("40a_onboarding_welcome.png"),
        1360,
        860,
        &target.snapshot().pixels,
    );

    // 40b: Spotlight on top-bar `编辑` button (Step 5).
    app.controller.onboarding.step_index = 5;
    for _ in 0..3 {
        ctx.input.time = Some(tick(60));
        let _ = ctx.frame(&mut target, &mut app);
    }
    write_png(
        &output_dir().join("40b_onboarding_spotlight_edit.png"),
        1360,
        860,
        &target.snapshot().pixels,
    );

    // 40c: Spotlight on right-side `变化树` (Step 10).
    app.controller.onboarding.step_index = 10;
    for _ in 0..3 {
        ctx.input.time = Some(tick(60));
        let _ = ctx.frame(&mut target, &mut app);
    }
    write_png(
        &output_dir().join("40c_onboarding_spotlight_studio.png"),
        1360,
        860,
        &target.snapshot().pixels,
    );

    // 40d: Skip onboarding and hover pointer over `编辑` button to show rich JSON tooltip.
    app.controller.dispatch(crate::actions::UserAction::OnboardingSkip);
    assert!(!app.controller.onboarding.active);
    let edit_rect = app.ui.onboarding_anchors["edit"];
    ctx.input.pointer = Some((edit_rect.x + edit_rect.w * 0.5, edit_rect.y + edit_rect.h * 0.5));
    for wait_ms in [50u64, 150, 350, 150] {
        ctx.input.time = Some(tick(wait_ms));
        let _ = ctx.frame(&mut target, &mut app);
    }
    write_png(
        &output_dir().join("40d_tooltip_edit_hover.png"),
        1360,
        860,
        &target.snapshot().pixels,
    );
}

#[test]
fn visual_42_contextual_onboarding_overlay() {
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("kata_rs_vis_ctx_onb_{}_{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp records dir");
    let _ = std::fs::write(
        dir.join("AlphaGo_vs_Lee_G4.sgf"),
        "(;GM[1]FF[4]SZ[19]RU[chinese]KM[7.5]PB[AlphaGo]PW[Lee Sedol]GN[神之一手复盘];B[pd];W[dp])",
    );

    let mut ctrl = build_midgame_controller();
    ctrl.records.dir_override = Some(dir.clone());
    ctrl.config.ui_state.onboarding_completed = true;
    ctrl.config.ui_state.onboarding_version = ctrl.onboarding.guide.version;
    ctrl.enable_contextual_onboarding();

    let mut app = studio_app(ctrl, false);
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
    let mut theme = build_theme(false, 0x0D9488);
    theme.motion = 0.0;
    let mut ctx = Context::new(theme);
    let mut clock = std::time::Instant::now();
    let mut tick = |ms: u64| {
        clock += std::time::Duration::from_millis(ms);
        clock
    };

    // Open Records modal -> should trigger contextual guide `ctx_records` once.
    app.ui.modals.request(crate::views::modals::ModalId::Records);
    for _ in 0..10 {
        ctx.input.time = Some(tick(60));
        let _ = ctx.frame(&mut target, &mut app);
    }
    assert!(
        app.controller.onboarding.active,
        "opening Records should trigger contextual onboarding"
    );
    assert_eq!(
        app.controller.onboarding.mode,
        crate::onboarding::OnboardingMode::Contextual("ctx_records".to_string())
    );
    let tabs_rect = app
        .ui
        .onboarding_anchors
        .get("records_tabs")
        .copied()
        .expect("expected records_tabs spotlight anchor to be populated");
    assert!(
        tabs_rect.x >= 0.0 && tabs_rect.x + tabs_rect.w <= 1360.0 + 4.0,
        "records_tabs should settle on-screen, got {tabs_rect:?}"
    );
    write_png(
        &output_dir().join("42_contextual_onboarding_records.png"),
        1360,
        860,
        &target.snapshot().pixels,
    );

    // Verify Escape dismisses ONLY the contextual guide, leaving DLG_RECORDS open.
    ctx.input.keys.push(cpui::Key::Escape);
    ctx.input.time = Some(tick(40));
    let _ = ctx.frame(&mut target, &mut app);
    ctx.input.keys.clear();
    for _ in 0..2 {
        ctx.input.time = Some(tick(40));
        let _ = ctx.frame(&mut target, &mut app);
    }
    assert!(
        !app.controller.onboarding.active,
        "Escape must dismiss contextual onboarding"
    );
    assert!(
        app.controller.has_seen_onboarding_topic("ctx_records"),
        "ctx_records must be marked seen after Escape"
    );
    assert!(
        app.controller.ui_modal_open && app.ui.onboarding_anchors.contains_key("records_tabs"),
        "DLG_RECORDS must remain open after dismissing the contextual guide"
    );

    // Close DLG_RECORDS and reopen it -> must NOT trigger `ctx_records` again.
    ctx.input.keys.push(cpui::Key::Escape);
    ctx.input.time = Some(tick(40));
    let _ = ctx.frame(&mut target, &mut app);
    ctx.input.keys.clear();
    for _ in 0..2 {
        ctx.input.time = Some(tick(40));
        let _ = ctx.frame(&mut target, &mut app);
    }
    assert!(
        !app.controller.ui_modal_open,
        "second Escape should close DLG_RECORDS"
    );
    app.ui.modals.request(crate::views::modals::ModalId::Records);
    for _ in 0..3 {
        ctx.input.time = Some(tick(40));
        let _ = ctx.frame(&mut target, &mut app);
    }
    assert!(
        app.controller.ui_modal_open,
        "DLG_RECORDS should reopen cleanly"
    );
    assert!(
        !app.controller.onboarding.active,
        "ctx_records must not re-trigger after dismissal"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn visual_41_narrow_1024_playback() {
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    let mut ctrl = build_midgame_controller();
    ctrl.show_move_numbers = true;
    ctrl.move_number_mode = crate::actions::MoveNumberMode::Last(10);
    let mut app = studio_app(ctrl, false);
    let mut target = Offscreen::new(1024.0, 700.0, 1.0).expect("offscreen");
    let mut theme = build_theme(false, 0x0D9488);
    theme.motion = 0.0;
    let mut ctx = Context::new(theme);
    let mut clock = std::time::Instant::now();
    for _ in 0..3 {
        clock += std::time::Duration::from_millis(40);
        ctx.input.time = Some(clock);
        let _ = ctx.frame(&mut target, &mut app);
    }
    let snap = target.snapshot();
    write_png(
        &output_dir().join("41_narrow_1024_playback.png"),
        1024,
        700,
        &snap.pixels,
    );
    assert!(
        app.ui.board.rect.w >= 400.0 && app.ui.board.rect.h >= 400.0,
        "narrow 1024x700 layout must preserve a usable board rect: {:?}",
        app.ui.board.rect
    );
    let mut sum = 0.0f64;
    let mut sum_sq = 0.0f64;
    let mut count = 0usize;
    for &p in &snap.pixels {
        let lum = 0.299 * ((p >> 16) & 0xff) as f64
            + 0.587 * ((p >> 8) & 0xff) as f64
            + 0.114 * (p & 0xff) as f64;
        sum += lum;
        sum_sq += lum * lum;
        count += 1;
    }
    let mean = sum / count as f64;
    let stddev = (sum_sq / count as f64 - mean * mean).max(0.0).sqrt();
    assert!(
        stddev > 10.0 && mean > 20.0 && mean < 235.0,
        "narrow 1024x700 render must have rich non-blank content (mean={mean:.1}, stddev={stddev:.1})"
    );
}

#[test]
fn visual_42_records_players_style_radar() {
    let dir = std::env::temp_dir().join(format!(
        "lanke_visual_players_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let mut ctrl = build_midgame_controller();
    ctrl.records.dir_override = Some(dir.clone());
    // Seed 2 realistic games into isolated temp DB so Shin Jinseo vs Ke Jie overlay renders.
    let db = ctrl.records_db().expect("open temp db");
    let make_sgf = |pb: &str, pw: &str, dt: &str, re: &str, off: u8| {
        let mut s = format!("(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[{pb}]PW[{pw}]DT[{dt}]RE[{re}]");
        for i in 0..32u8 {
            let color = if i % 2 == 0 {
                kata_core::Color::Black
            } else {
                kata_core::Color::White
            };
            let idx = i + off * 3;
            let x = 2 + (idx % 15);
            let y = 2 + (idx / 15) * 3 + usize::from(i % 2 == 1) as u8;
            let m = kata_core::Move::to_sgf(
                kata_core::Move::play(color, x.min(18), y.min(18)),
                kata_core::BoardSize::square(19),
            );
            s.push_str(&format!(";{}[{m}]", if i % 2 == 0 { 'B' } else { 'W' }));
        }
        s.push(')');
        s
    };
    let sgf1 = make_sgf("申真谞", "柯洁", "2024-05-01", "B+R", 0);
    let sgf2 = make_sgf("柯洁", "申真谞", "2025-02-10", "W+R", 1);
    let t1 = kata_core::parse_sgf(&sgf1).unwrap();
    let t2 = kata_core::parse_sgf(&sgf2).unwrap();
    db.ingest_game(
        kata_db::PreparedGame::from_tree(&t1, sgf1.as_bytes(), sgf1.clone(), kata_db::GameSource::ImportFile, "g1".into()),
        None,
    ).unwrap();
    db.ingest_game(
        kata_db::PreparedGame::from_tree(&t2, sgf2.as_bytes(), sgf2.clone(), kata_db::GameSource::ImportFile, "g2".into()),
        None,
    ).unwrap();
    // Add a 3rd game with Chinese opening + comment + 2 editions to verify Tab 0 badges never clip!
    let ch1 = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[申真谞]PW[柯洁]DT[2025-03-01]EV[春兰杯]RE[B+R]C[开局解说];B[pd];W[dp];B[qp];W[dd];B[qn];W[nq];B[pj])";
    let ch2 = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[申真谞]PW[柯洁]DT[2025-03-01]EV[春兰杯]RE[B+R]C[第二注本解说];B[pd];W[dp];B[qp];W[dd];B[qn];W[nq];B[pj])";
    let tc1 = kata_core::parse_sgf(ch1).unwrap();
    let tc2 = kata_core::parse_sgf(ch2).unwrap();
    db.ingest_game(
        kata_db::PreparedGame::from_tree(&tc1, ch1.as_bytes(), ch1.into(), kata_db::GameSource::ImportFile, "ch1".into()),
        None,
    ).unwrap();
    db.ingest_game(
        kata_db::PreparedGame::from_tree(&tc2, ch2.as_bytes(), ch2.into(), kata_db::GameSource::ImportFile, "ch2".into()),
        None,
    ).unwrap();
    ctrl.dispatch(crate::actions::UserAction::RefreshDb);
    ctrl.dispatch(crate::actions::UserAction::SelectDbPlayer(Some(1)));
    ctrl.dispatch(crate::actions::UserAction::CompareDbPlayer(Some(28)));

    let mut app = studio_app(ctrl, false);
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen target + system fonts");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    app.ui.modals.request(ModalId::Records);
    for _ in 0..2 {
        ctx.frame(&mut target, &mut app);
    }
    app.ui.modals.records.tab = 4;
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    let snapshot = target.snapshot();
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    write_png(
        &output_dir().join("42_records_players_style_radar.png"),
        1360,
        860,
        &snapshot.pixels,
    );

    // Also capture Tab 0 (db_games_table) with opening prefix + Ed×2 + C badges + player filter pill.
    app.controller.dispatch(crate::actions::UserAction::FilterDbByPlayer(Some(1)));
    app.ui.modals.records.tab = 0;
    for _ in 0..3 {
        ctx.frame(&mut target, &mut app);
    }
    write_png(
        &output_dir().join("42b_records_db_games_table.png"),
        1360,
        860,
        &target.snapshot().pixels,
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn visual_43_notes_bilingual_translation() {
    let mut ctrl = build_midgame_controller();
    let sgf = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[申真谞]PW[柯洁]EV[三星杯];B[pd]C[黑Q16星位开局，思路宽广。];W[dd]C[白D16应以星位。])";
    ctrl.dispatch(crate::actions::UserAction::LoadSgfContent(sgf.into()));
    let n1 = ctrl.game.tree.node(ctrl.game.tree.root).children[0];
    ctrl.dispatch(crate::actions::UserAction::JumpToNode(n1));
    let (_, cur_hash) = kata_db::collect_translatable_units(&ctrl.game.tree);
    let mut node_comments = std::collections::BTreeMap::new();
    node_comments.insert(
        "0".to_string(),
        "Black opens at the Q16 star point with a broad, flexible framework.".to_string(),
    );
    ctrl.records.active_translation = Some(kata_db::GameTranslation {
        edition_id: 0,
        target_lang_id: kata_db::lang_to_id(kata_core::Lang::En),
        source_content_hash: cur_hash,
        model_name: "mock".into(),
        event: Some("Samsung Cup".into()),
        game_name: None,
        game_comment: None,
        node_comments,
        updated_ms: 0,
    });
    ctrl.dispatch(crate::actions::UserAction::SetTranslationViewMode(
        kata_db::TranslationViewMode::Bilingual,
    ));
    let mut app = studio_app(ctrl, false);
    app.ui.set_info_tab_index(4); // Notes tab
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    write_png(
        &output_dir().join("43_notes_bilingual_translation.png"),
        1360,
        860,
        &target.snapshot().pixels,
    );
}

#[test]
fn visual_43b_notes_translated_only() {
    let mut ctrl = build_midgame_controller();
    let sgf = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[申真谞]PW[柯洁]EV[三星杯];B[pd]C[黑Q16星位开局，思路宽广。];W[dd]C[白D16应以星位。])";
    ctrl.dispatch(crate::actions::UserAction::LoadSgfContent(sgf.into()));
    let n1 = ctrl.game.tree.node(ctrl.game.tree.root).children[0];
    ctrl.dispatch(crate::actions::UserAction::JumpToNode(n1));
    let (_, cur_hash) = kata_db::collect_translatable_units(&ctrl.game.tree);
    let long_comment = (1..=14)
        .map(|i| format!("Line {i}: Black maintains a balanced framework around Q16 and prepares follow-up play."))
        .collect::<Vec<_>>()
        .join("\n");
    let mut node_comments = std::collections::BTreeMap::new();
    node_comments.insert("0".to_string(), long_comment);
    ctrl.records.active_translation = Some(kata_db::GameTranslation {
        edition_id: 0,
        target_lang_id: kata_db::lang_to_id(kata_core::Lang::En),
        source_content_hash: cur_hash,
        model_name: "mock".into(),
        event: Some("Samsung Cup".into()),
        game_name: None,
        game_comment: None,
        node_comments,
        updated_ms: 0,
    });
    ctrl.dispatch(crate::actions::UserAction::SetTranslationViewMode(
        kata_db::TranslationViewMode::Translated,
    ));
    let mut app = studio_app(ctrl, false);
    app.ui.set_info_tab_index(4); // Notes tab
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    write_png(
        &output_dir().join("43b_notes_translated_only.png"),
        1360,
        860,
        &target.snapshot().pixels,
    );
}

#[test]
fn visual_44_graph_blunder_rings() {
    let mut ctrl = build_midgame_controller();
    let sgf = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[Shin]PW[Ke];B[pd];W[dd];B[pp];W[dp];B[fc];W[cf];B[nc];W[qf];B[qh];W[of];B[nd];W[rd])";
    ctrl.dispatch(crate::actions::UserAction::LoadSgfContent(sgf.into()));
    let nodes = kata_db::collect_mainline_nodes(&ctrl.game.tree);
    // Construct a dramatic 45pt swing with finite score_stdev.
    // Note `collect_mainline_nodes` includes root at index 0:
    //   nodes[0] = root, nodes[1] = B[pd], nodes[2] = W[dd], nodes[3] = B[pp],
    //   nodes[4] = W[dp] -> White loses 3.3 pts => violet inaccuracy ring
    //   nodes[5] = B[fc] -> Black loses 6.0 pts (wr drop 0.12 < 0.15) => amber mistake ring
    //   nodes[6] = W[cf] -> White loses 14.0 pts (wr drop 0.36) => crimson blunder ring
    let series: &[(f64, f64, f64)] = &[
        (0.50, 0.0, 12.0),   // nodes[0]: root
        (0.51, 0.5, 12.0),   // nodes[1]: B[pd]
        (0.52, 0.8, 12.5),   // nodes[2]: W[dd]
        (0.52, 0.8, 12.5),   // nodes[3]: B[pp] (neutral)
        (0.60, 4.1, 13.0),   // nodes[4]: W[dp] (White loses 3.3 pts -> violet inaccuracy ring)
        (0.48, -1.9, 14.0),  // nodes[5]: B[fc] (Black loses 6.0 pts -> amber mistake ring)
        (0.84, 12.1, 15.0),  // nodes[6]: W[cf] (White loses 14.0 pts -> crimson blunder ring)
        (0.85, 16.0, 14.0),
        (0.86, 17.5, 13.0),
        (0.91, 32.0, 11.0),
        (0.93, 33.0, 9.0),
        (0.96, 45.0, 8.0),
        (0.96, 44.5, 7.5),
    ];
    for (i, &nid) in nodes.iter().enumerate() {
        let (wr, lead, sd) = series[i.min(series.len() - 1)];
        let n = ctrl.game.tree.node_mut(nid);
        n.analysis.root = Some(kata_core::RootInfo {
            current_player: if i % 2 == 0 { "B" } else { "W" }.into(),
            winrate: wr,
            score_lead: lead,
            score_stdev: sd,
            visits: 300,
            ..kata_core::RootInfo::default()
        });
        n.analysis.completed = true;
    }
    ctrl.dispatch(crate::actions::UserAction::JumpToNode(nodes[6]));
    let mut app = studio_app(ctrl, false);
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    let snap = target.snapshot();
    // Verify crimson blunder ring (0xE03131), amber mistake ring (0xF59E0B),
    // and violet inaccuracy ring (0x8B5CF6) pixels render in the graph panel.
    let mut crimson_px = 0usize;
    let mut amber_px = 0usize;
    let mut violet_px = 0usize;
    for y in 260..520 {
        for x in 960..1340 {
            let p = snap.pixels[y * 1360 + x];
            let (r, g, b) = (
                ((p >> 16) & 0xff) as u8,
                ((p >> 8) & 0xff) as u8,
                (p & 0xff) as u8,
            );
            if r > 180 && g < 90 && b < 90 {
                crimson_px += 1;
            }
            if r > 200 && (110..=200).contains(&g) && b < 80 {
                amber_px += 1;
            }
            if r > 100 && b > 190 && g < 150 && b > r + 40 {
                violet_px += 1;
            }
        }
    }
    assert!(crimson_px > 0, "expected crimson blunder ring pixels in graph");
    assert!(amber_px > 0, "expected amber mistake ring pixels in graph");
    assert!(violet_px > 0, "expected violet inaccuracy ring pixels in graph");
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    write_png(
        &output_dir().join("44_graph_blunder_rings.png"),
        1360,
        860,
        &snap.pixels,
    );
}

#[test]
fn visual_44b_graph_labels_above_curves() {
    let mut ctrl = build_midgame_controller();
    let sgf = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[Shin]PW[Ke];B[pd];W[dd];B[pp];W[dp];B[fc];W[cf];B[nc];W[qf];B[qh];W[of];B[nd];W[rd];B[qc];W[qd];B[rc];W[qe];B[re];W[rf];B[pe];W[od];B[oe];W[pc];B[pb];W[ob])";
    ctrl.dispatch(crate::actions::UserAction::LoadSgfContent(sgf.into()));
    let nodes = kata_db::collect_mainline_nodes(&ctrl.game.tree);
    for (i, &nid) in nodes.iter().enumerate() {
        let (wr, lead) = if i == 0 {
            (0.50, 0.0)
        } else if i % 2 == 1 {
            (0.49, -0.4)
        } else {
            (0.51, 0.4)
        };
        let n = ctrl.game.tree.node_mut(nid);
        n.analysis.root = Some(kata_core::RootInfo {
            current_player: if i % 2 == 0 { "B" } else { "W" }.into(),
            winrate: wr,
            score_lead: lead,
            score_stdev: 14.0,
            visits: 300,
            ..kata_core::RootInfo::default()
        });
        n.analysis.completed = true;
    }
    // Persist points=true so declare() does not clear show_pointloss each frame.
    crate::views::controls::studio::save_panel_state(
        &mut ctrl,
        crate::views::controls::studio::PANEL_GRAPH,
        true,
        &[("score", true), ("winrate", true), ("points", true)],
    );
    ctrl.dispatch(crate::actions::UserAction::JumpToNode(nodes[nodes.len() / 2]));
    let mut app = studio_app(ctrl, false);
    app.ui.graph.show_score = true;
    app.ui.graph.show_winrate = true;
    app.ui.graph.show_pointloss = true;
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    let snap = target.snapshot();
    // Verify score (blue) and pointloss (gold) both render in the graph panel
    // while neutral dark/slate axis text pixels remain crisp on top.
    let mut blue_px = 0usize;
    let mut gold_px = 0usize;
    let mut text_px = 0usize;
    for y in 260..520 {
        for x in 940..1340 {
            let p = snap.pixels[y * 1360 + x];
            let (r, g, b) = (
                ((p >> 16) & 0xff) as u8,
                ((p >> 8) & 0xff) as u8,
                (p & 0xff) as u8,
            );
            if b > 200 && g > 90 && r < 90 {
                blue_px += 1;
            }
            if r > 180 && g > 130 && b < 60 {
                gold_px += 1;
            }
            if r < 120 && g < 130 && b < 140 {
                text_px += 1;
            }
        }
    }
    assert!(blue_px > 0, "expected blue score curve pixels in graph");
    assert!(gold_px > 0, "expected gold pointloss curve pixels in graph");
    assert!(text_px > 0, "expected axis label text pixels in graph");
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    write_png(
        &output_dir().join("44b_graph_labels_above_curves.png"),
        1360,
        860,
        &snap.pixels,
    );
}

#[test]
fn visual_45_db_badges() {
    let dir = std::env::temp_dir().join(format!("lanke-vis45-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut ctrl = build_midgame_controller();
    ctrl.records.dir_override = Some(dir.clone());
    let db = ctrl.records_db().unwrap();
    let s1 = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[申真谞]PW[柯洁]DT[2025-04-01]EV[应氏杯]C[第一注本];B[pd];W[dd];B[pp])";
    let s2 = "(;GM[1]FF[4]CA[UTF-8]SZ[19]PB[申真谞]PW[柯洁]DT[2025-04-01]EV[应氏杯]C[第二注本];B[pd];W[dd];B[pp])";
    let t1 = kata_core::parse_sgf(s1).unwrap();
    let t2 = kata_core::parse_sgf(s2).unwrap();
    let kata_db::IngestOutcome::Inserted(gid) = db
        .ingest_game(
            kata_db::PreparedGame::from_tree(&t1, s1.as_bytes(), s1.into(), kata_db::GameSource::ImportFile, "e1".into()),
            None,
        )
        .unwrap()
    else {
        panic!("insert");
    };
    db.ingest_game(
        kata_db::PreparedGame::from_tree(&t2, s2.as_bytes(), s2.into(), kata_db::GameSource::ImportFile, "e2".into()),
        None,
    )
    .unwrap();
    let (_, hash) = kata_db::collect_translatable_units(&t1);
    db.put_game_translation(
        gid,
        &kata_db::GameTranslation {
            edition_id: 0,
            target_lang_id: kata_db::lang_to_id(kata_core::Lang::En),
            source_content_hash: hash,
            model_name: "mock".into(),
            event: None,
            game_name: None,
            game_comment: None,
            node_comments: std::collections::BTreeMap::new(),
            updated_ms: 1,
        },
    )
    .unwrap();
    let coach_bytes = serde_json::to_vec(&kata_ai::CoachRecordFile::new(&kata_core::mainline_sig(&t1))).unwrap();
    db.put_game_coach_json(gid, &coach_bytes).unwrap();
    db.put_ext(kata_db::EXT_AI_EVAL, gid, b"stub").unwrap();
    ctrl.dispatch(crate::actions::UserAction::RefreshDb);

    let mut app = studio_app(ctrl, false);
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    app.ui.modals.request(ModalId::Records);
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    write_png(
        &output_dir().join("45_db_badges.png"),
        1360,
        860,
        &target.snapshot().pixels,
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn visual_46_dojo_db_browser() {
    let dir = std::env::temp_dir().join(format!("lanke-vis46-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut ctrl = build_midgame_controller();
    ctrl.records.dir_override = Some(dir.clone());
    let db = ctrl.records_db().unwrap();
    let p1 = db.create_or_get_dojo_pack("101books_22k_cn", false).unwrap();
    let p2 = db.create_or_get_dojo_pack("lee_changho_selected", true).unwrap();
    for i in 0..8u8 {
        let topic = match i % 4 {
            0 => kata_core::DojoTopic::LifeDeath,
            1 => kata_core::DojoTopic::Tesuji,
            2 => kata_core::DojoTopic::Endgame,
            _ => kata_core::DojoTopic::Ko,
        };
        let pk = if i < 5 { p1 } else { p2 };
        db.ingest_dojo_problem(
            pk,
            kata_core::DojoProblem {
                id: format!("db-{i}"),
                title: format!("Classic Problem #{i:03} — Corner Life & Death"),
                topic,
                rank_label: if i < 5 { "3k" } else { "5d" }.into(),
                board_size: kata_core::BoardSize::square(9),
                first_player: kata_core::Color::Black,
                komi: 0.0,
                roi: None,
                setup_stones: vec![kata_core::Move::play(kata_core::Color::Black, i % 7, i / 2 + 1)],
                solution_tree_sgf: "(;GM[1]SZ[9];B[cd]C[【正解】])".into(),
                source_note: String::new(),
                source_game_gen: None,
                lesson_brief: None,
                srs: kata_core::SrsCard {
                    reps: if i % 3 == 0 { 1 } else { 0 },
                    ..kata_core::SrsCard::default()
                },
            },
            i >= 5,
        )
        .unwrap();
    }
    ctrl.dispatch(crate::actions::UserAction::SetDojoUseDb(true));
    let mut app = studio_app(ctrl, false);
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    app.ui.modals.request(ModalId::Dojo);
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    write_png(
        &output_dir().join("46_dojo_db_browser.png"),
        1360,
        860,
        &target.snapshot().pixels,
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn visual_47_players_h2h_and_trend() {
    let dir = std::env::temp_dir().join(format!("lanke-vis47-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut ctrl = build_midgame_controller();
    ctrl.records.dir_override = Some(dir.clone());
    let db = ctrl.records_db().unwrap();
    for (idx, (date, re, ds)) in [
        ("2016-04-01", "B+R", ";B[pd];W[dp];B[pp];W[dd]"),
        ("2018-08-15", "W+2.5", ";B[pd];W[dp];B[qp];W[dd]"),
        ("2020-11-02", "B+5.5", ";B[pd];W[dp];B[pp];W[dd]"),
        ("2022-05-19", "B+R", ";B[pd];W[dp];B[qp];W[dd]"),
        ("2024-09-10", "W+R", ";B[pd];W[dp];B[pp];W[dd]"),
    ]
    .iter()
    .enumerate()
    {
        let mut s = format!("(;GM[1]FF[4]SZ[19]PB[Shin Jinseo]PW[Ke Jie]DT[{date}]RE[{re}]{ds}");
        let cols = b"abcdefghjklmnopqrst";
        for k in 0..32usize {
            let c = cols[(k + idx) % 15] as char;
            let r = (b'a' + ((k / 15) * 3 + 1) as u8) as char;
            let col = if k % 2 == 0 { "B" } else { "W" };
            let mv = format!("{c}{r}");
            if !["pd", "dp", "pp", "qp", "dd"].contains(&mv.as_str()) {
                s.push_str(&format!(";{col}[{mv}]"));
            }
        }
        s.push(')');
        let t = kata_core::parse_sgf(&s).unwrap();
        db.ingest_game(
            kata_db::PreparedGame::from_tree(&t, s.as_bytes(), s.clone(), kata_db::GameSource::ImportFile, format!("g{idx}")),
            None,
        )
        .unwrap();
    }
    ctrl.dispatch(crate::actions::UserAction::RefreshDb);
    ctrl.dispatch(crate::actions::UserAction::SelectDbPlayer(Some(1)));
    ctrl.dispatch(crate::actions::UserAction::CompareDbPlayer(Some(28)));

    let mut app = studio_app(ctrl, false);
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    app.ui.modals.request(ModalId::Records);
    for _ in 0..2 {
        ctx.frame(&mut target, &mut app);
    }
    app.ui.modals.records.tab = 4;
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    write_png(
        &output_dir().join("47_players_h2h_and_trend.png"),
        1360,
        860,
        &target.snapshot().pixels,
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Full-height Players tab snapshot confirming the Career Trend sparkline renders
/// cleanly (not clipped below the fold) with colored curves (P1-4).
#[test]
fn visual_47b_players_full_analytics() {
    let dir = std::env::temp_dir().join(format!("lanke-vis47b-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut ctrl = build_midgame_controller();
    ctrl.records.dir_override = Some(dir.clone());
    let db = ctrl.records_db().unwrap();
    for (idx, (date, re, ds)) in [
        ("2016-04-01", "B+R", ";B[pd];W[dp];B[pp];W[dd]"),
        ("2018-08-15", "W+2.5", ";B[pd];W[dp];B[qp];W[dd]"),
        ("2020-11-02", "B+5.5", ";B[pd];W[dp];B[pp];W[dd]"),
        ("2022-05-19", "B+R", ";B[pd];W[dp];B[qp];W[dd]"),
        ("2024-09-10", "W+R", ";B[pd];W[dp];B[pp];W[dd]"),
    ]
    .iter()
    .enumerate()
    {
        let mut s = format!("(;GM[1]FF[4]SZ[19]PB[Shin Jinseo]PW[Ke Jie]DT[{date}]RE[{re}]{ds}");
        let cols = b"abcdefghjklmnopqrst";
        for k in 0..32usize {
            let c = cols[(k + idx) % 15] as char;
            let r = (b'a' + ((k / 15) * 3 + 1) as u8) as char;
            let col = if k % 2 == 0 { "B" } else { "W" };
            let mv = format!("{c}{r}");
            if !["pd", "dp", "pp", "qp", "dd"].contains(&mv.as_str()) {
                s.push_str(&format!(";{col}[{mv}]"));
            }
        }
        s.push(')');
        let t = kata_core::parse_sgf(&s).unwrap();
        db.ingest_game(
            kata_db::PreparedGame::from_tree(&t, s.as_bytes(), s.clone(), kata_db::GameSource::ImportFile, format!("g{idx}")),
            None,
        )
        .unwrap();
    }
    ctrl.dispatch(crate::actions::UserAction::RefreshDb);
    ctrl.dispatch(crate::actions::UserAction::SelectDbPlayer(Some(1)));
    ctrl.dispatch(crate::actions::UserAction::CompareDbPlayer(Some(28)));

    let mut app = studio_app(ctrl, false);
    let mut target = Offscreen::new(1360.0, 1040.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    app.ui.modals.request(ModalId::Records);
    for _ in 0..2 {
        ctx.frame(&mut target, &mut app);
    }
    app.ui.modals.records.tab = 4;
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    let snap = target.snapshot();
    // Verify colored trend curve pixels exist inside the right-sheet sparkline band.
    let mut teal_or_amber = 0usize;
    for y in 740..920usize {
        for x in 650..1300usize {
            let px = snap.pixels[y * 1360 + x];
            let r = (px >> 16) & 0xFF;
            let g = (px >> 8) & 0xFF;
            let b = px & 0xFF;
            if (g > r + 40 && b > r + 30) || (r > b + 60 && g > b + 30) {
                teal_or_amber += 1;
            }
        }
    }
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    write_png(
        &output_dir().join("47b_players_full_analytics.png"),
        1360,
        1040,
        &snap.pixels,
    );
    assert!(
        teal_or_amber > 120,
        "expected Career Trend sparkline curves in 47b PNG, got only {teal_or_amber} colored pixels"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn visual_47c_players_l2_deep_stats() {
    let dir = std::env::temp_dir().join(format!("lanke-vis47c-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut ctrl = build_midgame_controller();
    ctrl.records.dir_override = Some(dir.clone());
    let db = ctrl.records_db().unwrap();
    let mut gids = Vec::new();
    for (idx, (date, re, ds)) in [
        ("2018-04-01", "B+R", ";B[pd];W[dp];B[pp];W[dd]"),
        ("2021-08-15", "W+2.5", ";B[pd];W[dp];B[qp];W[dd]"),
        ("2024-09-10", "B+R", ";B[pd];W[dp];B[pp];W[dd]"),
    ]
    .iter()
    .enumerate()
    {
        let mut s = format!("(;GM[1]FF[4]SZ[19]PB[Shin Jinseo]PW[Ke Jie]DT[{date}]RE[{re}]{ds}");
        let cols = b"abcdefghjklmnopqrst";
        for k in 0..32usize {
            let c = cols[(k + idx) % 15] as char;
            let r = (b'a' + ((k / 15) * 3 + 1) as u8) as char;
            let col = if k % 2 == 0 { "B" } else { "W" };
            let mv = format!("{c}{r}");
            if !["pd", "dp", "pp", "qp", "dd"].contains(&mv.as_str()) {
                s.push_str(&format!(";{col}[{mv}]"));
            }
        }
        s.push(')');
        let t = kata_core::parse_sgf(&s).unwrap();
        let kata_db::IngestOutcome::Inserted(gid) = db
            .ingest_game(
                kata_db::PreparedGame::from_tree(&t, s.as_bytes(), s.clone(), kata_db::GameSource::ImportFile, format!("g{idx}")),
                None,
            )
            .unwrap()
        else {
            panic!("expected insert");
        };
        gids.push(gid);
    }
    let mk_eval = |mid_wr: f32, own_v: i8| kata_db::GameAiEval {
        edition_id: 0,
        mainline_sig: "vis".into(),
        visits_per_turn: 200,
        board_x: 19,
        board_y: 19,
        turns: (0..55)
            .map(|ply| kata_db::TurnAiCompact {
                black_winrate: if ply == 45 { mid_wr } else { 0.52 },
                black_score_lead: 0.5,
                score_stdev: 9.0,
                point_loss: 0.4,
                played_order: 0,
                candidates: Vec::new(),
            })
            .collect(),
        ownership_snapshots: vec![(100, vec![own_v; 361])],
        updated_ms: 1,
    };
    let patch = |acpl: f32, top1: f32| kata_db::L2StylePatch {
        avg_delta_stdev: 0.05,
        opening_acpl: acpl,
        middlegame_acpl: acpl + 0.25,
        endgame_acpl: acpl + 0.1,
        top1_match_ratio: top1,
    };
    db.put_game_ai_eval_and_backfill(gids[0], &mk_eval(0.14, 72), patch(0.45, 0.72), patch(0.85, 0.58))
        .unwrap();
    db.put_game_ai_eval_and_backfill(gids[1], &mk_eval(0.86, -68), patch(0.75, 0.62), patch(0.55, 0.68))
        .unwrap();

    ctrl.dispatch(crate::actions::UserAction::RefreshDb);
    ctrl.dispatch(crate::actions::UserAction::SelectDbPlayer(Some(1)));
    ctrl.dispatch(crate::actions::UserAction::CompareDbPlayer(Some(28)));

    let mut app = studio_app(ctrl, false);
    let mut target = Offscreen::new(1360.0, 1040.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    app.ui.modals.request(ModalId::Records);
    for _ in 0..2 {
        ctx.frame(&mut target, &mut app);
    }
    app.ui.modals.records.tab = 4;
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    write_png(
        &output_dir().join("47c_players_l2_deep_stats.png"),
        1360,
        1040,
        &target.snapshot().pixels,
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn visual_48_records_adaptive_pagination() {
    let dir = std::env::temp_dir().join(format!("lanke-vis48-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut ctrl = build_midgame_controller();
    ctrl.records.dir_override = Some(dir.clone());
    let db = ctrl.records_db().unwrap();
    let cid = db
        .create_or_get_collection("ProGames", kata_db::CollectionKind::Book)
        .unwrap();
    for i in 0..60usize {
        let col = (b'a' + (i % 19) as u8) as char;
        let row = (b'f' + (i / 19) as u8) as char;
        let sgf = format!(
            "(;GM[1]FF[4]SZ[19]PB[PlayerA{i:02}]PW[PlayerB{i:02}]DT[2024-01-{:02}]EV[Cup #{i:02}]RE[B+R];B[pd];W[dd];B[pp];W[{col}{row}])",
            (i % 28) + 1
        );
        let t = kata_core::parse_sgf(&sgf).unwrap();
        db.ingest_game(
            kata_db::PreparedGame::from_tree(
                &t,
                sgf.as_bytes(),
                sgf.clone(),
                kata_db::GameSource::ImportFile,
                format!("g{i:02}.sgf"),
            ),
            Some(cid),
        )
        .unwrap();
    }
    let pk = db.create_or_get_dojo_pack("Vis48Pack", false).unwrap();
    for i in 0..55usize {
        let x = (i % 9) as u8;
        let y = (i / 9) as u8;
        let mv_x = ((i + 1) % 9) as u8;
        let mv_y = ((i + 2) % 9) as u8;
        let sgf_x = (b'a' + mv_x) as char;
        let sgf_y = (b'a' + mv_y) as char;
        db.ingest_dojo_problem(
            pk,
            kata_core::DojoProblem {
                id: format!("v48-dojo-{i:02}"),
                title: format!("Dojo Problem #{i:02} — Life & Death"),
                topic: match i % 4 {
                    0 => kata_core::DojoTopic::LifeDeath,
                    1 => kata_core::DojoTopic::Tesuji,
                    2 => kata_core::DojoTopic::Endgame,
                    _ => kata_core::DojoTopic::Ko,
                },
                rank_label: "3k".into(),
                board_size: kata_core::BoardSize::square(9),
                first_player: kata_core::Color::Black,
                komi: 0.0,
                roi: None,
                setup_stones: vec![kata_core::Move::play(kata_core::Color::Black, x, y)],
                solution_tree_sgf: format!("(;GM[1]SZ[9];B[{sgf_x}{sgf_y}]C[OK])"),
                source_note: String::new(),
                source_game_gen: None,
                lesson_brief: None,
                srs: kata_core::SrsCard::default(),
            },
            false,
        )
        .unwrap();
    }
    ctrl.records.db_player_page_size = 50;
    ctrl.records.db_page_size = 50;
    ctrl.dispatch(crate::actions::UserAction::RefreshDb);
    ctrl.dispatch(crate::actions::UserAction::SelectDbPlayer(None));
    assert_eq!(ctrl.records.db_items.len(), 50);
    assert_eq!(ctrl.records.db_total_matching, 60);
    ctrl.fox.results = (0..65usize)
        .map(|i| kata_engine::FoxGameEntry {
            chessid: format!("fox-{i:03}"),
            black_uid: format!("{}", 1000 + i),
            white_uid: format!("{}", 2000 + i),
            black_name: format!("KeJie{i:02}"),
            white_name: format!("Shin{i:02}"),
            black_rank: "9d".into(),
            white_rank: "9d".into(),
            winner: 1,
            result_text: "B+R".into(),
            move_count: 180 + (i as u32),
            end_time: format!("2026-12-{:02} 12:00:00", (i % 28) + 1),
            title: format!("Fox Game #{i:02}"),
        })
        .collect();

    let mut app = studio_app(ctrl, false);
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    app.ui.modals.request(ModalId::Records);
    for _ in 0..2 {
        ctx.frame(&mut target, &mut app);
    }
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");

    // 48: Players tab (50 rows on page 1/3).
    app.ui.modals.records.tab = 4;
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    write_png(
        &output_dir().join("48_records_adaptive_pagination.png"),
        1360,
        860,
        &target.snapshot().pixels,
    );

    // 48b: DB Games tab (50 rows on page 1/2 — reproduces user's scenario).
    app.ui.modals.records.tab = 0;
    for _ in 0..3 {
        ctx.frame(&mut target, &mut app);
    }
    write_png(
        &output_dir().join("48b_records_games_filters_pager.png"),
        1360,
        860,
        &target.snapshot().pixels,
    );

    // 48c: FoxWQ tab (65 mock entries, page_size=25 -> page 1/3).
    app.ui.modals.records.tab = 2;
    app.ui.modals.records.fox_page = 0;
    app.ui.modals.records.fox_page_size = 25;
    for _ in 0..3 {
        ctx.frame(&mut target, &mut app);
    }
    write_png(
        &output_dir().join("48c_records_fox_pager.png"),
        1360,
        860,
        &target.snapshot().pixels,
    );

    // 48d: DB Games tab with show_db_manager expanded.
    app.ui.modals.records.tab = 0;
    app.ui.modals.records.show_db_manager = true;
    for _ in 0..3 {
        ctx.frame(&mut target, &mut app);
    }
    write_png(
        &output_dir().join("48d_records_games_with_db_manager.png"),
        1360,
        860,
        &target.snapshot().pixels,
    );
    app.ui.modals.records.show_db_manager = false;
    app.ui.modals.records.tab = 0;

    // 48e: Dojo sheet in DB mode (50 rows on page 1/2).
    // Close Records and reuse the same `app` so we never open a second fjall handle on `dir`.
    app.controller
        .dispatch(crate::actions::UserAction::SetDojoUseDb(true));
    app.ui.modals.request(ModalId::Dojo);
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    write_png(
        &output_dir().join("48e_dojo_db_adaptive_pager.png"),
        1360,
        860,
        &target.snapshot().pixels,
    );
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_fox_pagination_slicing_and_reset() {
    let mut draft = crate::views::modals::records::RecordsDraft::default();
    assert_eq!(draft.fox_page_size_effective(), 50);
    draft.fox_page_size = 25;
    let total = 65usize;
    let pages = total.div_ceil(draft.fox_page_size_effective()).max(1);
    assert_eq!(pages, 3);
    let slice_len = |page: usize, total: usize, ps: usize| {
        let pages = total.div_ceil(ps).max(1);
        let cur = page.min(pages - 1);
        let start = cur.saturating_mul(ps);
        let end = (start + ps).min(total);
        (cur, end - start)
    };
    assert_eq!(slice_len(0, 65, 25), (0, 25));
    assert_eq!(slice_len(1, 65, 25), (1, 25));
    assert_eq!(slice_len(2, 65, 25), (2, 15));
    // Clamp when result set shrinks.
    assert_eq!(slice_len(2, 10, 25), (0, 10));
    draft.fox_page = 2;
    draft.selected_fox = Some(5);
    draft.reset();
    assert_eq!(draft.fox_page, 0);
    assert_eq!(draft.selected_fox, None);
    assert_eq!(draft.fox_page_size_effective(), 25);
}

#[test]
fn test_search_enter_key_submits_and_requests_repaint() {
    let dir = std::env::temp_dir().join(format!("lanke-enter-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut ctrl = build_midgame_controller();
    ctrl.records.dir_override = Some(dir.clone());
    let db = ctrl.records_db().unwrap();
    let cid = db
        .create_or_get_collection("EnterTest", kata_db::CollectionKind::Book)
        .unwrap();
    for (i, (pb, pw, mv4)) in [
        ("KeJie", "Shin", "af"),
        ("Lee", "Park", "bf"),
        ("GuLi", "Cho", "cf"),
    ]
    .iter()
    .enumerate()
    {
        let sgf = format!(
            "(;GM[1]FF[4]SZ[19]PB[{pb}]PW[{pw}]DT[2024-02-0{}]RE[B+R];B[pd];W[dd];B[pp];W[{mv4}])",
            i + 1
        );
        let t = kata_core::parse_sgf(&sgf).unwrap();
        db.ingest_game(
            kata_db::PreparedGame::from_tree(
                &t,
                sgf.as_bytes(),
                sgf.clone(),
                kata_db::GameSource::ImportFile,
                format!("enter-{i}.sgf"),
            ),
            Some(cid),
        )
        .unwrap();
    }
    ctrl.dispatch(crate::actions::UserAction::RefreshDb);
    assert_eq!(ctrl.records.db_items.len(), 3);

    let mut app = studio_app(ctrl, false);
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
    let mut theme = build_theme(false, 0x0D9488);
    theme.motion = 0.0;
    let mut ctx = Context::new(theme);
    let vnow = std::cell::Cell::new(std::time::Instant::now());
    let step = |ctx: &mut Context, target: &mut Offscreen, app: &mut KataApp, ms: u64| {
        let t = vnow.get() + std::time::Duration::from_millis(ms);
        vnow.set(t);
        ctx.input.time = Some(t);
        ctx.frame(target, app)
    };
    app.ui.modals.request(ModalId::Records);
    for _ in 0..3 {
        step(&mut ctx, &mut target, &mut app, 50);
    }

    // Focus top library search box inside the right sheet (x ~ 612..820, y ~ 65..100).
    let click =
        |ctx: &mut Context, target: &mut Offscreen, app: &mut KataApp, x: f32, y: f32| {
            let t1 = vnow.get() + std::time::Duration::from_millis(600);
            vnow.set(t1);
            ctx.input.time = Some(t1);
            ctx.input.pointer = Some((x, y));
            ctx.input.pressed = true;
            ctx.input.down = true;
            ctx.frame(target, app);
            let t2 = vnow.get() + std::time::Duration::from_millis(50);
            vnow.set(t2);
            ctx.input.time = Some(t2);
            ctx.input.pointer = Some((x, y));
            ctx.input.released = true;
            ctx.input.down = false;
            ctx.frame(target, app);
        };
    click(&mut ctx, &mut target, &mut app, 680.0, 80.0);

    // Switch to Tab 4 first to also verify submitting top search switches back to Tab 0.
    app.ui.modals.records.tab = 4;
    ctx.input.pointer = None;
    step(&mut ctx, &mut target, &mut app, 50);
    // Re-click top search to guarantee focus.
    click(&mut ctx, &mut target, &mut app, 680.0, 80.0);
    app.ui.modals.records.search = "KeJie".to_string();
    ctx.input.push_key(cpui::Key::Enter);
    let out = step(&mut ctx, &mut target, &mut app, 50);
    // CPUI runs a settle pass (`resume()` resets `self.repaint = false`) after
    // Pass 1 dispatches deferred actions, so assert the drawn settled state
    // rather than relying on transient `out.repaint` (which only stayed true
    // while `ui.sheet`'s slide-in animation was still running).
    assert!(out.drawn, "frame handling Enter in library search must draw");
    assert_eq!(app.ui.modals.records.tab, 0);
    assert_eq!(app.controller.records.db_query_text, "KeJie");
    step(&mut ctx, &mut target, &mut app, 50);
    assert_eq!(app.controller.records.db_items.len(), 1);
    assert_eq!(app.controller.records.db_items[0].meta.pb_raw, "KeJie");

    // Verify Enter in FoxWQ query starts searching and resets fox_page to 0.
    // Note: in headless `studio_app` (`bus == None`), `poll_fox_jobs` clears `searching`
    // immediately after taking `pending_search_job`, so assert on `search_epoch` & `search_status`.
    app.ui.modals.records.tab = 2;
    app.ui.modals.records.fox_page = 2;
    app.ui.modals.records.fox_query = "KeJie".to_string();
    ctx.input.pointer = None;
    let prev_epoch = app.controller.fox.search_epoch;
    for _ in 0..3 {
        step(&mut ctx, &mut target, &mut app, 50);
    }
    // Click FoxWQ query input inside right sheet below toolbar + segmented tabs.
    click(&mut ctx, &mut target, &mut app, 680.0, 165.0);
    ctx.input.push_key(cpui::Key::Enter);
    let fox_out = step(&mut ctx, &mut target, &mut app, 50);
    // Pass 1 dispatches `FoxStartSearch` and Pass 2 (`resume()` resets
    // `repaint`) immediately renders the post-dispatch state in the same frame.
    assert!(
        fox_out.drawn,
        "frame handling Enter in fox_query must draw"
    );
    assert_eq!(
        app.controller.fox.search_epoch,
        prev_epoch + 1,
        "Enter in fox_query must dispatch FoxStartSearch"
    );
    assert_eq!(app.ui.modals.records.fox_page, 0);
    assert!(
        !app.controller.fox.search_status.is_empty(),
        "FoxStartSearch must update search_status"
    );
    app.controller.fox.cancel_all_threads();
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn visual_49_assessment_sheet_and_report() {
    let mut ctrl = build_midgame_controller();
    let mk_rec = |id: &str, ts: u64, rating: f64, rd: f64, mode: kata_core::AssessmentMode| {
        let (rz, re, bz, be) = kata_core::format_rank_band(rating, rd);
        kata_core::AssessmentRecord {
            id: id.into(),
            timestamp_ms: ts,
            mode,
            rating,
            rd,
            estimated_rank_zh: rz.clone(),
            estimated_rank_en: re,
            band_zh: bz,
            band_en: be,
            confidence: kata_core::AssessmentConfidence::from_rd(rd),
            sample_count: 12,
            avg_acpl: Some(2.1),
            top1_rate: Some(0.54),
            blunders_per_100: Some(3.2),
            radar: kata_core::SkillRadarPoint {
                timestamp_ms: ts,
                opening: 78.0,
                fighting: 61.0,
                whole_board: 72.0,
                endgame: 66.0,
                stability: 74.0,
                estimated_rank_label: rz,
            },
            weaknesses: vec![
                kata_core::AssessmentDimension::Fighting,
                kata_core::AssessmentDimension::Endgame,
            ],
            coach_summary: Some(
                "【实战棋谱体检】预估棋力：业余 1 段。建议重点强化中盘战斗计算与官子先手判断。"
                    .into(),
            ),
            synced_to_glicko: false,
        }
    };
    let r1 = mk_rec("a1", 1, 1780.0, 145.0, kata_core::AssessmentMode::AdaptiveExam);
    let r2 = mk_rec("a2", 2, 1890.0, 115.0, kata_core::AssessmentMode::PlacementMatch);
    let r3 = mk_rec("a3", 3, 2010.0, 88.0, kata_core::AssessmentMode::BatchGamesCheckup);
    ctrl.rating.profile.record_assessment(r1);
    ctrl.rating.profile.record_assessment(r2);
    ctrl.rating.profile.record_assessment(r3.clone());
    ctrl.assessment.latest_report = Some(r3.clone());
    ctrl.assessment.coach_diag_text = r3.coach_summary.clone().unwrap();

    let mut app = studio_app(ctrl, false);
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    app.ui.modals.assessment.tab = 3;
    app.ui.modals.request(ModalId::Assessment);
    for _ in 0..5 {
        ctx.frame(&mut target, &mut app);
    }
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    write_png(
        &output_dir().join("49_assessment_sheet_and_report.png"),
        1360,
        860,
        &target.snapshot().pixels,
    );

    // Verify pure-CPU certificate PNG export produces a valid non-blank PNG.
    let cert_path = std::env::temp_dir().join(format!("lanke-cert-{}.png", std::process::id()));
    crate::views::modals::assessment::export_assessment_certificate_png(
        &r3,
        "测试棋手",
        &cert_path,
        kata_core::Lang::ZhCn,
        false,
    )
    .expect("certificate PNG export");
    let bytes = std::fs::read(&cert_path).expect("read cert PNG");
    assert!(bytes.len() > 8_000, "cert PNG unexpectedly small: {}", bytes.len());
    assert_eq!(&bytes[0..8], b"\x89PNG\r\n\x1a\n");
    let _ = std::fs::remove_file(&cert_path);
}

#[test]
fn visual_50_assessment_board_exam() {
    let mut ctrl = build_midgame_controller();
    ctrl.dispatch(crate::actions::UserAction::StartAdaptiveAssessment {
        start_kyu: 8.0,
        question_count: 12,
    });
    assert!(ctrl.assessment.board_exam_active);

    let mut app = studio_app(ctrl, false);
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    for _ in 0..4 {
        ctx.frame(&mut target, &mut app);
    }
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    write_png(
        &output_dir().join("50_assessment_board_exam.png"),
        1360,
        860,
        &target.snapshot().pixels,
    );
}

#[test]
fn test_movetree_and_tree_zoom_scrolled_hit_test() {
    let mut ctrl = build_midgame_controller();
    // Play enough moves to make the horizontal move-tree extend well past a narrow viewport.
    for i in 0..35u8 {
        let x = i % 19;
        let y = (i / 19) + 6;
        let _ = ctrl.game.play(kata_core::Move::play(ctrl.game.next_player(), x, y), false);
    }
    let vm = crate::view_model::MoveTreeViewModel::build(&ctrl);
    let dots = crate::views::movetree::layout_scaled(&vm, 14.0, 28.0, 24.0, 10.0);
    let target_dot = dots.iter().copied().last().expect("last dot");
    // Simulate a viewport scrolled right by `ox = 500.0`, left edge at `rect_x = 100.0`,
    // and vertically scrolled by `oy = 40.0` (tree_zoom 2D scroll).
    let ox = 500.0;
    let oy = 40.0;
    let rect_x = 100.0;
    let rect_y = 50.0;
    let px = rect_x + target_dot.x - ox;
    let py = rect_y + target_dot.y - oy;
    // Uncompensated viewport coords miss the target node.
    assert_ne!(
        crate::views::movetree::hit_scaled(&dots, px - rect_x, py - rect_y).map(|d| d.node),
        Some(target_dot.node),
    );
    // Compensated content coords hit the exact target node.
    assert_eq!(
        crate::views::movetree::hit_scaled(&dots, px - rect_x + ox, py - rect_y + oy)
            .map(|d| d.node),
        Some(target_dot.node),
    );
}

#[test]
fn test_exam_drill_dojo_and_placement_guards() {
    // 1) P1-3 / P1-4 / P2-15: Exam suspends background PV/overlays & blocks Edit / ToggleMode.
    let mut ctrl = build_midgame_controller();
    ctrl.animating_pv = Some(vec![kata_core::Move::play(kata_core::Color::Black, 3, 3)]);
    ctrl.teaching_loss_grid = Some(vec![0.0; 361]);
    let pre_exam_moves = ctrl.game.tree.nodes.len();
    ctrl.dispatch(crate::actions::UserAction::StartAdaptiveAssessment {
        start_kyu: 8.0,
        question_count: 6,
    });
    assert!(ctrl.assessment.board_exam_active);
    assert!(ctrl.animating_pv.is_none());
    assert!(ctrl.teaching_loss_grid.is_none());
    let mode_during_exam = ctrl.mode;
    ctrl.dispatch(crate::actions::UserAction::ToggleEditMode);
    assert!(!ctrl.edit.active, "exam must block ToggleEditMode");
    ctrl.dispatch(crate::actions::UserAction::ToggleMode);
    assert_eq!(ctrl.mode, mode_during_exam, "exam must block ToggleMode");
    // Even if animating_pv were forced, BoardViewModel suppresses pv_preview during exam.
    ctrl.animating_pv = Some(vec![kata_core::Move::play(kata_core::Color::Black, 4, 4)]);
    let vm = crate::view_model::BoardViewModel::build(&ctrl);
    assert!(vm.pv_preview.is_empty());
    ctrl.dispatch(crate::actions::UserAction::ExitAssessmentExam);
    assert_eq!(ctrl.game.tree.nodes.len(), pre_exam_moves);

    // 2) P1-5 / P2-17: Joseki drill suppresses engine candidate bubbles & sets drill_last_wrong.
    let mut jctrl = build_midgame_controller();
    jctrl.config.trainer.eval_thresholds = kata_core::Config::default().trainer.eval_thresholds;
    jctrl.dispatch(crate::actions::UserAction::StartJosekiDrill(None));
    assert!(jctrl.joseki.drill.is_some());
    assert!(!jctrl.joseki.drill_last_wrong);
    let jvm = crate::view_model::BoardViewModel::build(&jctrl);
    assert!(jvm.candidates.is_empty(), "joseki drill must hide candidate hints");
    // Play an obviously wrong center point (9,9).
    jctrl.dispatch(crate::actions::UserAction::PlayJosekiBranch(kata_core::Coord {
        x: 9,
        y: 9,
    }));
    assert!(jctrl.joseki.drill_last_wrong, "wrong move must set structured flag");
    jctrl.dispatch(crate::actions::UserAction::StopJosekiDrill);
    assert!(!jctrl.joseki.drill_last_wrong);

    // 3) P2-16: Dojo SM-2 rating ignores duplicate click on same attempt.
    let dir = std::env::temp_dir().join(format!("lanke-dojo-sm2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut dctrl = build_midgame_controller();
    dctrl.dojo.dir_override = Some(dir.clone());
    let prob = kata_core::DojoProblem {
        id: "sm2-guard".into(),
        title: "SM2 Guard".into(),
        topic: kata_core::DojoTopic::LifeDeath,
        rank_label: "5k".into(),
        board_size: kata_core::BoardSize::square(9),
        first_player: kata_core::Color::Black,
        komi: 0.0,
        roi: None,
        setup_stones: vec![kata_core::Move::play(kata_core::Color::Black, 2, 2)],
        solution_tree_sgf: "(;GM[1]SZ[9];B[dd]C[OK])".into(),
        source_note: String::new(),
        source_game_gen: None,
        lesson_brief: None,
        srs: kata_core::SrsCard::default(),
    };
    dctrl.dojo_library().save(&prob).unwrap();
    dctrl.dispatch(crate::actions::UserAction::OpenDojoProblem("sm2-guard".into()));
    assert!(!dctrl.dojo.rated_this_attempt);
    dctrl.dispatch(crate::actions::UserAction::RateDojoProblem(
        kata_core::ReviewRating::Good,
    ));
    assert!(dctrl.dojo.rated_this_attempt);
    let reps_once = dctrl.dojo.active_problem.as_ref().unwrap().srs.reps;
    dctrl.dispatch(crate::actions::UserAction::RateDojoProblem(
        kata_core::ReviewRating::Good,
    ));
    assert_eq!(
        dctrl.dojo.active_problem.as_ref().unwrap().srs.reps,
        reps_once,
        "duplicate rating on same attempt must be ignored"
    );
    dctrl.dispatch(crate::actions::UserAction::ResetDojoProblem);
    assert!(!dctrl.dojo.rated_this_attempt, "reset clears rated_this_attempt");
    let _ = std::fs::remove_dir_all(&dir);

    // 4) P2-19: cancel_placement_match restores pre-placement game & mode snapshot.
    let mut pctrl = build_midgame_controller();
    let orig_nodes = pctrl.game.tree.nodes.len();
    let orig_mode = pctrl.mode;
    pctrl.dispatch(crate::actions::UserAction::StartPlacementMatch {
        start_kyu: 5.0,
        board_size: 19,
        total_games: 3,
    });
    assert!(pctrl.assessment.placement_active);
    pctrl.dispatch(crate::actions::UserAction::CancelPlacementMatch);
    assert!(!pctrl.assessment.placement_active);
    assert_eq!(pctrl.mode, orig_mode);
    assert_eq!(pctrl.game.tree.nodes.len(), orig_nodes);

    // 5) P2-1: SetDbFilterOpening resets db_page = 0.
    let mut rctrl = build_midgame_controller();
    rctrl.records.db_page = 4;
    rctrl.dispatch(crate::actions::UserAction::SetDbFilterOpening(Some(1)));
    assert_eq!(rctrl.records.db_page, 0);
}

#[test]
fn test_players_tab_double_click_keeps_stable_table_id() {
    let dir = std::env::temp_dir().join(format!("lanke-pl-dbl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut ctrl = build_midgame_controller();
    ctrl.records.dir_override = Some(dir.clone());
    let db = ctrl.records_db().unwrap();
    let cid = db
        .create_or_get_collection("DblTest", kata_db::CollectionKind::Book)
        .unwrap();
    for i in 0..8usize {
        let col = (b'a' + (i % 19) as u8) as char;
        let sgf = format!(
            "(;GM[1]FF[4]SZ[19]PB[Alpha{i:02}]PW[Beta{i:02}]DT[2024-03-0{}]RE[B+R];B[pd];W[dd];B[pp];W[{col}f])",
            i + 1
        );
        let t = kata_core::parse_sgf(&sgf).unwrap();
        db.ingest_game(
            kata_db::PreparedGame::from_tree(
                &t,
                sgf.as_bytes(),
                sgf.clone(),
                kata_db::GameSource::ImportFile,
                format!("pl-{i}.sgf"),
            ),
            Some(cid),
        )
        .unwrap();
    }
    ctrl.dispatch(crate::actions::UserAction::RefreshDb);

    let mut app = studio_app(ctrl, false);
    let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    app.ui.modals.request(ModalId::Records);
    for _ in 0..2 {
        ctx.frame(&mut target, &mut app);
    }
    app.ui.modals.records.tab = 4;
    for _ in 0..10 {
        ctx.frame(&mut target, &mut app);
    }
    assert_eq!(app.ui.modals.records.tab, 4);

    // Double-click the first player row name cell (dead center of row 0 below header/filters).
    let (x, y) = (720.0, 308.0);
    ctx.input.pointer = Some((x, y));
    ctx.frame(&mut target, &mut app);
    for _ in 0..2 {
        ctx.input.pointer = Some((x, y));
        ctx.input.pressed = true;
        ctx.input.down = true;
        ctx.frame(&mut target, &mut app);
        ctx.input.pointer = Some((x, y));
        ctx.input.released = true;
        ctx.input.down = false;
        ctx.frame(&mut target, &mut app);
    }
    for _ in 0..2 {
        ctx.frame(&mut target, &mut app);
    }
    assert_eq!(
        app.ui.modals.records.tab, 0,
        "double-clicking a player row must not lose table Id on first click and must jump to tab 0"
    );
    assert!(app.controller.records.db_filter_player.is_some());
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn visual_51_records_bookshelf() {
    use kata_db::{CollectionKind, CollectionMeta};

    let sample_collections = || {
        vec![
            CollectionMeta { id: 1, name: "alphago_all".into(), kind: CollectionKind::Book, parent_id: None, game_count: 118 },
            CollectionMeta { id: 2, name: "alphago_teach_book".into(), kind: CollectionKind::Book, parent_id: None, game_count: 1 },
            CollectionMeta { id: 3, name: "cwi_games".into(), kind: CollectionKind::Book, parent_id: None, game_count: 94585 },
            CollectionMeta { id: 4, name: "foxwq_pro_10k".into(), kind: CollectionKind::Book, parent_id: None, game_count: 10332 },
            CollectionMeta { id: 5, name: "katago_rating_latest".into(), kind: CollectionKind::Book, parent_id: None, game_count: 2162 },
            CollectionMeta { id: 6, name: "lucidtree_pro_23k".into(), kind: CollectionKind::Book, parent_id: None, game_count: 23329 },
            CollectionMeta { id: 7, name: "open_classroom_sgf".into(), kind: CollectionKind::Book, parent_id: None, game_count: 160 },
            CollectionMeta { id: 8, name: "open_joseki_bundle".into(), kind: CollectionKind::Book, parent_id: None, game_count: 7 },
            CollectionMeta { id: 9, name: "qipu_classroom_annotated".into(), kind: CollectionKind::Book, parent_id: None, game_count: 113 },
            CollectionMeta { id: 10, name: "qipu_joseki_classic".into(), kind: CollectionKind::Book, parent_id: None, game_count: 507 },
            CollectionMeta { id: 11, name: "qipu_pro_and_classic".into(), kind: CollectionKind::Book, parent_id: None, game_count: 16814 },
            CollectionMeta { id: 12, name: "yenw_pro_ai".into(), kind: CollectionKind::Book, parent_id: None, game_count: 73522 },
            CollectionMeta { id: 13, name: "本地棋谱迁移".into(), kind: CollectionKind::Folder, parent_id: None, game_count: 4 },
            CollectionMeta { id: 14, name: "野狐围棋".into(), kind: CollectionKind::Book, parent_id: None, game_count: 1 },
        ]
    };

    let out_dir = output_dir();
    std::fs::create_dir_all(&out_dir).unwrap();

    for (filename, lang_code, dark, active_id) in [
        ("51_records_bookshelf_zh_light.png", "zh-CN", false, Some(3)),
        ("51b_records_bookshelf_zh_dark.png", "zh-CN", true, Some(1)),
        ("51c_records_bookshelf_en_light.png", "en", false, Some(14)),
    ] {
        let mut ctrl = build_midgame_controller();
        let tmp_dir = std::env::temp_dir().join(format!(
            "lanke-vis51-{}-{lang_code}-{dark}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        ctrl.records.dir_override = Some(tmp_dir.clone());
        ctrl.config.general.lang = lang_code.to_string();
        ctrl.config.ui_state.dark_mode = dark;
        let mut app = studio_app(ctrl, dark);
        let mut target = Offscreen::new(1280.0, 800.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(dark, 0x0D9488));
        app.ui.modals.request(ModalId::Records);
        for _ in 0..2 {
            ctx.frame(&mut target, &mut app);
        }
        // Populate realistic collection counts AFTER the modal-open RefreshDb runs.
        app.controller.records.db_collections = sample_collections();
        app.controller.records.db_filter_collection = active_id;
        app.controller.records.db_stats.total_games = 154_849;
        app.controller.records.db_stats.total_players = 9_857;
        app.ui.modals.records.tab = 3;
        for _ in 0..10 {
            ctx.frame(&mut target, &mut app);
        }
        let pixels = target.snapshot().pixels.to_vec();
        let first = pixels[0];
        assert!(pixels.iter().any(|&p| p != first), "{filename} must not be blank");
        write_png(&out_dir.join(filename), 1280, 800, &pixels);
        drop(app);
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}

#[test]
fn visual_52_engine_recovery_dialogs() {
    use crate::controller::{EngineRecovery, EngineRecoveryKind};
    let out_dir = output_dir();
    std::fs::create_dir_all(&out_dir).unwrap();

    let scenarios = [
        (
            "52a_engine_not_installed_zh.png",
            "zh-CN",
            false,
            EngineRecovery {
                kind: EngineRecoveryKind::NotInstalled,
                message: String::new(),
                code: None,
                engine_type: "local".into(),
                allow_recovery: true,
            },
        ),
        (
            "52b_engine_not_installed_en_dark.png",
            "en",
            true,
            EngineRecovery {
                kind: EngineRecoveryKind::NotInstalled,
                message: String::new(),
                code: None,
                engine_type: "local".into(),
                allow_recovery: true,
            },
        ),
        (
            "52c_engine_crashed_zh.png",
            "zh-CN",
            false,
            EngineRecovery {
                kind: EngineRecoveryKind::Crashed,
                message: "Uncaught exception: CUDA out of memory while allocating workspace".into(),
                code: Some("1".into()),
                engine_type: "local".into(),
                allow_recovery: true,
            },
        ),
    ];

    for (filename, lang_code, dark, recovery) in scenarios {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = lang_code.to_string();
        ctrl.config.ui_state.dark_mode = dark;
        ctrl.engine_recovery = Some(recovery);
        let mut app = studio_app(ctrl, dark);
        let mut target = Offscreen::new(1280.0, 800.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(dark, 0x0D9488));
        ctx.frame(&mut target, &mut app);
        std::thread::sleep(std::time::Duration::from_millis(350));
        for _ in 0..2 {
            ctx.frame(&mut target, &mut app);
        }
        let pixels = target.snapshot().pixels.to_vec();
        let first = pixels[0];
        assert!(
            pixels.iter().any(|&p| p != first),
            "{filename} must not be blank"
        );
        write_png(&out_dir.join(filename), 1280, 800, &pixels);
    }
}

#[test]
fn visual_53_stage1_features() {
    use crate::views::modals::ModalId;
    let out_dir = output_dir();
    std::fs::create_dir_all(&out_dir).unwrap();

    // 53a: ROI zoomed corner sub-board + locked PV bar in Info tab (light ZH).
    {
        let mut ctrl = build_midgame_controller();
        let size = ctrl.game.tree.board_size;
        let roi = kata_core::RegionOfInterest::normalized(10, 18, 10, 18, size);
        ctrl.game.region_of_interest = roi;
        ctrl.zoom_to_roi = true;
        ctrl.start_pv_animation(vec![
            kata_core::Move::play(kata_core::Color::Black, 15, 13),
            kata_core::Move::play(kata_core::Color::White, 14, 13),
            kata_core::Move::play(kata_core::Color::Black, 15, 12),
        ]);
        ctrl.toggle_pv_lock();
        ctrl.config.general.lang = "zh-CN".into();
        let mut app = studio_app(ctrl, false);
        let mut target = Offscreen::new(1280.0, 800.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));
        for _ in 0..3 {
            ctx.frame(&mut target, &mut app);
        }
        let pixels = target.snapshot().pixels.to_vec();
        let first = pixels[0];
        assert!(pixels.iter().any(|&p| p != first));
        write_png(&out_dir.join("53a_roi_zoom_locked_pv_zh.png"), 1280, 800, &pixels);
    }

    // 53b & 53c: Upgraded Game Report dialog with Hawk Eye score & side filter.
    for (filename, lang_code, dark) in [
        ("53b_report_hawk_eye_zh.png", "zh-CN", false),
        ("53c_report_hawk_eye_en_dark.png", "en", true),
    ] {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = lang_code.into();
        ctrl.config.ui_state.dark_mode = dark;
        let mut app = studio_app(ctrl, dark);
        let mut target = Offscreen::new(1280.0, 800.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(dark, 0x0D9488));
        app.ui.modals.request(ModalId::Report);
        ctx.frame(&mut target, &mut app);
        std::thread::sleep(std::time::Duration::from_millis(350));
        for _ in 0..2 {
            ctx.frame(&mut target, &mut app);
        }
        let pixels = target.snapshot().pixels.to_vec();
        let first = pixels[0];
        assert!(pixels.iter().any(|&p| p != first));
        write_png(&out_dir.join(filename), 1280, 800, &pixels);
    }

    // 53d: Scrolled Game Report dialog exposing mistake tier rows, side filter & clickable list.
    {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = "zh-CN".into();
        let mut app = studio_app(ctrl, false);
        let mut target = Offscreen::new(1280.0, 800.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));
        app.ui.modals.request(ModalId::Report);
        ctx.frame(&mut target, &mut app);
        std::thread::sleep(std::time::Duration::from_millis(350));
        ctx.frame(&mut target, &mut app);
        ctx.input.pointer = Some((640.0, 400.0));
        ctx.input.scroll = 600.0;
        ctx.frame(&mut target, &mut app);
        ctx.input.scroll = 0.0;
        ctx.frame(&mut target, &mut app);
        let pixels = target.snapshot().pixels.to_vec();
        let first = pixels[0];
        assert!(pixels.iter().any(|&p| p != first));
        write_png(&out_dir.join("53d_report_mistakes_zh.png"), 1280, 800, &pixels);
    }
}

#[test]
fn visual_54_stage2_replay() {
    let out_dir = output_dir();
    std::fs::create_dir_all(&out_dir).unwrap();

    // 54a: Slim scrubber + auto-replay controls + Notes tab with JumpNote & bookmark chips (ZH light).
    {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = "zh-CN".into();
        ctrl.dispatch(crate::actions::UserAction::JumpToMoveNumber(12));
        ctrl.dispatch(crate::actions::UserAction::ToggleBookmark);
        ctrl.dispatch(crate::actions::UserAction::JumpToMoveNumber(24));
        ctrl.dispatch(crate::actions::UserAction::ToggleBookmark);
        ctrl.dispatch(crate::actions::UserAction::JumpToMoveNumber(18));
        ctrl.dispatch(crate::actions::UserAction::ToggleAutoReplay);
        let mut app = studio_app(ctrl, false);
        app.ui.set_info_tab_index(4);
        let mut target = Offscreen::new(1280.0, 800.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));
        for _ in 0..3 {
            ctx.frame(&mut target, &mut app);
        }
        let pixels = target.snapshot().pixels.to_vec();
        let first = pixels[0];
        assert!(pixels.iter().any(|&p| p != first));
        write_png(
            &out_dir.join("54a_replay_scrubber_bookmarks_zh.png"),
            1280,
            800,
            &pixels,
        );
    }

    // 54b & 54c: Guess-Next-Move active HUD + warm ring + hint region + spoiler-free graph/tree.
    for (filename, lang_code, dark) in [
        ("54b_guess_mode_hud_zh.png", "zh-CN", false),
        ("54c_guess_mode_hud_en_dark.png", "en", true),
    ] {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = lang_code.into();
        ctrl.config.ui_state.dark_mode = dark;
        ctrl.dispatch(crate::actions::UserAction::JumpToMoveNumber(16));
        ctrl.dispatch(crate::actions::UserAction::StartGuessMode(
            crate::controller::GuessSide::Both,
        ));
        // Produce a realistic streak + warm feedback marker + hint region.
        ctrl.guess.attempts = 8;
        ctrl.guess.hits = 6;
        ctrl.guess.streak = 3;
        ctrl.guess.last_guess = Some((
            kata_core::Coord::new(5, 5),
            crate::controller::GuessFeedbackKind::Warm,
        ));
        ctrl.dispatch(crate::actions::UserAction::GuessHintRegion);
        let mut app = studio_app(ctrl, dark);
        let mut target = Offscreen::new(1280.0, 800.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(dark, 0x0D9488));
        for _ in 0..3 {
            ctx.frame(&mut target, &mut app);
        }
        let pixels = target.snapshot().pixels.to_vec();
        let first = pixels[0];
        assert!(pixels.iter().any(|&p| p != first));
        write_png(&out_dir.join(filename), 1280, 800, &pixels);
    }
}

#[test]
fn visual_55_stage3_pro_replay() {
    use crate::actions::{BoardDisplayMode, MoveNumberMode, UserAction};
    let out_dir = output_dir();
    std::fs::create_dir_all(&out_dir).unwrap();

    // 55a: Moves tab + multi-game collection switcher + AR/LN/DD marks on board (ZH light).
    {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = "zh-CN".into();
        let cur = ctrl.game.current;
        {
            let node = ctrl.game.tree.node_mut(cur);
            node.properties.insert("AR".into(), vec!["pd:dd".into()]);
            node.properties.insert("LN".into(), vec!["dp:pp".into()]);
            node.properties.insert("DD".into(), vec!["aa:bc".into()]);
        }
        ctrl.collection = crate::controller::GameCollectionState {
            sgf_games: vec!["(;SZ[19])".into(), "(;SZ[19])".into(), "(;SZ[19])".into()],
            db_game_ids: Vec::new(),
            source_label: "Collection.sgf".into(),
            index: 1,
        };
        ctrl.dispatch(UserAction::ToggleBookmark);
        let mut app = studio_app(ctrl, false);
        app.ui.set_info_tab_index(5);
        let mut target = Offscreen::new(1280.0, 800.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));
        for _ in 0..3 {
            ctx.frame(&mut target, &mut app);
        }
        let pixels = target.snapshot().pixels.to_vec();
        let first = pixels[0];
        assert!(pixels.iter().any(|&p| p != first));
        write_png(
            &out_dir.join("55a_moves_tab_collection_ar_ln_dd_zh.png"),
            1280,
            800,
            &pixels,
        );
    }

    // 55b: One-color Go (all black) + FromBranch move numbering + reset pill (ZH light).
    {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = "zh-CN".into();
        ctrl.dispatch(UserAction::SetBoardDisplayMode(BoardDisplayMode::OneColorBlack));
        ctrl.dispatch(crate::actions::UserAction::SetMoveNumberMode {
            show: true,
            mode: MoveNumberMode::FromBranch,
        });
        let mut app = studio_app(ctrl, false);
        let mut target = Offscreen::new(1280.0, 800.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));
        for _ in 0..3 {
            ctx.frame(&mut target, &mut app);
        }
        let pixels = target.snapshot().pixels.to_vec();
        let first = pixels[0];
        assert!(pixels.iter().any(|&p| p != first));
        write_png(
            &out_dir.join("55b_one_color_branch_numbers_zh.png"),
            1280,
            800,
            &pixels,
        );
    }

    // 55c: Moves tab & 6-tab bar in English dark mode (verify zero clipping).
    {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = "en".into();
        ctrl.config.ui_state.dark_mode = true;
        ctrl.dispatch(UserAction::ToggleBookmark);
        let mut app = studio_app(ctrl, true);
        app.ui.set_info_tab_index(5);
        let mut target = Offscreen::new(1280.0, 800.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(true, 0x0D9488));
        for _ in 0..3 {
            ctx.frame(&mut target, &mut app);
        }
        let pixels = target.snapshot().pixels.to_vec();
        let first = pixels[0];
        assert!(pixels.iter().any(|&p| p != first));
        write_png(&out_dir.join("55c_moves_tab_en_dark.png"), 1280, 800, &pixels);
    }
}

#[test]
fn visual_56_stage4_engine_gpu_tip() {
    use crate::views::modals::{DLG_ENGINE, DLG_RECOVERY, ModalId};
    let out_dir = output_dir();
    std::fs::create_dir_all(&out_dir).unwrap();

    // 56a: Engine Settings light ZH with NVIDIA RTX 4070 + OpenCL banner.
    {
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.config.general.lang = "zh-CN".into();
        let mut app = studio_app(ctrl, false);
        app.ui.detected_gpus = vec![kata_engine::GpuDevice {
            vendor: kata_engine::GpuVendor::Nvidia,
            name: "NVIDIA GeForce RTX 4070".into(),
            backend_hint: "CUDA (TensorRT/OpenCL)".into(),
        }];
        app.ui.katago_backend_banner = "KataGo v1.19.0 Using OpenCL backend".into();
        app.ui.modals.request(ModalId::Engine);
        let mut target = Offscreen::new(1280.0, 800.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));
        for _ in 0..3 {
            ctx.frame(&mut target, &mut app);
        }
        assert!(app.ui.modals.settings.engine.backend == 0);
        let _ = DLG_ENGINE;
        let pixels = target.snapshot().pixels.to_vec();
        let first = pixels[0];
        assert!(pixels.iter().any(|&p| p != first));
        write_png(&out_dir.join("56a_engine_gpu_tip_zh.png"), 1280, 800, &pixels);
    }

    // 56b: Engine Settings dark EN with NVIDIA RTX 4070 + OpenCL banner.
    {
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.config.general.lang = "en".into();
        ctrl.config.ui_state.dark_mode = true;
        let mut app = studio_app(ctrl, true);
        app.ui.detected_gpus = vec![kata_engine::GpuDevice {
            vendor: kata_engine::GpuVendor::Nvidia,
            name: "NVIDIA GeForce RTX 4070".into(),
            backend_hint: "CUDA (TensorRT/OpenCL)".into(),
        }];
        app.ui.katago_backend_banner = "KataGo v1.19.0 Using OpenCL backend".into();
        app.ui.modals.request(ModalId::Engine);
        let mut target = Offscreen::new(1280.0, 800.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(true, 0x0D9488));
        for _ in 0..3 {
            ctx.frame(&mut target, &mut app);
        }
        let pixels = target.snapshot().pixels.to_vec();
        let first = pixels[0];
        assert!(pixels.iter().any(|&p| p != first));
        write_png(
            &out_dir.join("56b_engine_gpu_tip_en_dark.png"),
            1280,
            800,
            &pixels,
        );
    }

    // 56c: OpenCL crash recovery dialog with 1-click Eigen AVX2 CPU fallback button.
    {
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.config.general.lang = "zh-CN".into();
        let mut app = studio_app(ctrl, false);
        app.ui.modals.recovery_kind = crate::controller::EngineRecoveryKind::Crashed;
        app.ui.modals.recovery_message =
            "KataGo engine failed to start: missing DLL (0xC0000135)".into();
        app.ui.modals.recovery_code = Some("-1073741515".into());
        app.ui.modals.recovery_engine_type = "local".into();
        app.ui.modals.request(ModalId::Recovery);
        let mut target = Offscreen::new(1280.0, 800.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));
        for _ in 0..3 {
            ctx.frame(&mut target, &mut app);
        }
        let _ = DLG_RECOVERY;
        let pixels = target.snapshot().pixels.to_vec();
        let first = pixels[0];
        assert!(pixels.iter().any(|&p| p != first));
        write_png(
            &out_dir.join("56c_opencl_recovery_fallback_zh.png"),
            1280,
            800,
            &pixels,
        );
    }
}

#[test]
fn visual_57_candidate_3line_and_teacher_shortcuts() {
    use crate::views::modals::ModalId;
    use kata_core::TopMoveDisplay as T;
    let out_dir = output_dir();
    std::fs::create_dir_all(&out_dir).unwrap();

    // 57a: Midgame board with 3-line candidate bubbles ([Winrate, Score, Visits])
    // and Candidate Table showing both Winrate and DeltaScore distinctly.
    {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = "zh-CN".into();
        ctrl.config
            .trainer
            .set_top_move_displays(&[T::Winrate, T::Score, T::Visits]);
        ctrl.bump_board();
        let mut app = studio_app(ctrl, false);
        app.ui.set_info_tab_index(1);
        let mut target = Offscreen::new(1280.0, 800.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));
        for _ in 0..3 {
            ctx.frame(&mut target, &mut app);
        }
        let pixels = target.snapshot().pixels.to_vec();
        let first = pixels[0];
        assert!(pixels.iter().any(|&p| p != first));
        write_png(
            &out_dir.join("57a_board_3line_candidates_zh.png"),
            1280,
            800,
            &pixels,
        );
        // Verify CandidateLine.score keeps DeltaScore even when bubble primary is Winrate.
        let info = crate::view_model::InfoViewModel::build(&app.controller);
        assert!(
            info.candidates
                .first()
                .is_some_and(|c| !c.score.contains('%')),
            "candidate table score should be point loss, got {:?}",
            info.candidates.first().map(|c| &c.score)
        );
    }

    // 57b: F6 Teacher Settings showing custom order [Score, Winrate, Visits]
    // with native drag-to-reorder panel and live mini bubble preview.
    {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = "zh-CN".into();
        ctrl.config
            .trainer
            .set_top_move_displays(&[T::Score, T::Winrate, T::Visits]);
        let mut app = studio_app(ctrl, false);
        app.ui.modals.request(ModalId::Teacher);
        let mut target = Offscreen::new(1280.0, 800.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));
        for _ in 0..3 {
            ctx.frame(&mut target, &mut app);
        }
        let pixels = target.snapshot().pixels.to_vec();
        let first = pixels[0];
        assert!(pixels.iter().any(|&p| p != first));
        write_png(
            &out_dir.join("57b_teacher_3line_modal_zh.png"),
            1280,
            800,
            &pixels,
        );

        // 57d: Scroll down inside the Teacher dialog so the full drag-reorder
        // list + live mini candidate bubble preview are clearly visible.
        ctx.input.pointer = Some((640.0, 420.0));
        ctx.input.scroll = 260.0;
        ctx.frame(&mut target, &mut app);
        ctx.input.scroll = 0.0;
        for _ in 0..2 {
            ctx.frame(&mut target, &mut app);
        }
        let pixels_scrolled = target.snapshot().pixels.to_vec();
        write_png(
            &out_dir.join("57d_teacher_reorder_scrolled_zh.png"),
            1280,
            800,
            &pixels_scrolled,
        );
    }

    // 57c: Shortcuts sheet showing EditUndo under Navigation.
    {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = "zh-CN".into();
        let mut app = studio_app(ctrl, false);
        app.ui.modals.request(ModalId::Shortcuts);
        let mut target = Offscreen::new(1280.0, 800.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));
        for _ in 0..8 {
            ctx.frame(&mut target, &mut app);
        }
        let pixels = target.snapshot().pixels.to_vec();
        let first = pixels[0];
        assert!(pixels.iter().any(|&p| p != first));
        write_png(
            &out_dir.join("57c_shortcuts_edit_undo_zh.png"),
            1280,
            800,
            &pixels,
        );
    }
}

#[test]
fn visual_58_menu_layout_reorg() {
    let out_dir = output_dir();
    std::fs::create_dir_all(&out_dir).expect("create visual-review dir");

    // 58a: Display dropdown (light, zh-CN) showing 4 labeled groups.
    {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = "zh-CN".into();
        let mut app = studio_app(ctrl, false);
        let (_mean, stddev, distinct, pixels) =
            render_click_open(&mut app, false, |a| a.ui.display_menu_rect);
        write_png(&out_dir.join("58a_menu_display_zh.png"), 1360, 860, &pixels);
        assert!(stddev > 10.0 && distinct > 1000);
    }

    // 58b: Clean Settings/Engine dropdown (dark, zh-CN) with zero duplicated study modules.
    {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = "zh-CN".into();
        let mut app = studio_app(ctrl, true);
        let (_mean, stddev, distinct, pixels) =
            render_click_open(&mut app, true, |a| a.ui.settings_menu_rect);
        write_png(&out_dir.join("58b_menu_settings_dark.png"), 1360, 860, &pixels);
        assert!(stddev > 10.0 && distinct > 1000);
    }

    // 58c: Narrow 1024x700 English layout verifying wrapped top bar & compact playback bar.
    {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = "en".into();
        let mut app = studio_app(ctrl, false);
        let mut target = Offscreen::new(1024.0, 700.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));
        for _ in 0..4 {
            ctx.frame(&mut target, &mut app);
        }
        let pixels = target.snapshot().pixels.to_vec();
        assert!(pixels.iter().any(|&p| p != pixels[0]));
        write_png(
            &out_dir.join("58c_topbar_narrow_1024_en.png"),
            1024,
            700,
            &pixels,
        );
    }

    // 58d: Studio panel with Graph collapsed and Moves tab pinned `.h_fill()` to bottom.
    {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = "zh-CN".into();
        ctrl.config.ui_state.extra.insert(
            "panels".into(),
            serde_json::json!({
                "graph_panel": ["closed", {"score": true, "winrate": true, "points": false}],
                "stats_panel": ["open", {}],
                "notes_panel": ["open", {"info-details": false}]
            }),
        );
        let mut app = studio_app(ctrl, false);
        app.ui.set_info_tab_index(5);
        let (_mean, stddev, distinct, pixels) = render(&mut app, false);
        write_png(
            &out_dir.join("58d_studio_pinned_tabs_zh.png"),
            1360,
            860,
            &pixels,
        );
        assert!(stddev > 10.0 && distinct > 1000);
    }

    // 58e: Playback bar split button [手数][▴] upward pull-up menu (6 modes).
    {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = "zh-CN".into();
        ctrl.dispatch(crate::actions::UserAction::SetMoveNumberMode {
            show: true,
            mode: crate::actions::MoveNumberMode::Last(10),
        });
        let mut app = studio_app(ctrl, false);
        let (_mean, stddev, distinct, pixels) =
            render_click_open(&mut app, false, |a| a.ui.move_numbers_menu_rect);
        write_png(
            &out_dir.join("58e_playback_move_numbers_pullup_zh.png"),
            1360,
            860,
            &pixels,
        );
        assert!(stddev > 10.0 && distinct > 1000);
    }

    // 58f: TopCenter Toast below top bar + Guess Mode HUD after starting Guess Mode at end of line.
    {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = "zh-CN".into();
        let mut end = ctrl.game.current;
        while let Some(&first) = ctrl.game.tree.ordered_children(end).first() {
            end = first;
        }
        let _ = ctrl.game.set_current_node(end);
        ctrl.after_board_change();
        ctrl.dispatch(crate::actions::UserAction::StartGuessMode(
            crate::controller::GuessSide::Both,
        ));
        let mut app = studio_app(ctrl, false);
        let mut target = Offscreen::new(1360.0, 860.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));
        ctx.frame(&mut target, &mut app);
        for _ in 0..4 {
            std::thread::sleep(std::time::Duration::from_millis(120));
            ctx.frame(&mut target, &mut app);
        }
        let pixels = target.snapshot().pixels.to_vec();
        assert!(pixels.iter().any(|&p| p != pixels[0]));
        write_png(
            &out_dir.join("58f_guess_rewind_toast_zh.png"),
            1360,
            860,
            &pixels,
        );
    }

    // 58g: Empty brand-new game showing the muted non-interactive scrubber track.
    {
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.config.general.lang = "zh-CN".into();
        let mut app = studio_app(ctrl, false);
        let (_mean, stddev, distinct, pixels) = render(&mut app, false);
        write_png(
            &out_dir.join("58g_empty_game_stable_bar_zh.png"),
            1360,
            860,
            &pixels,
        );
        assert!(stddev > 10.0 && distinct > 1000);
    }

    // 58h: Compact 640x560 ZH midgame (auto-collapsed sidebar, 2-row top bar & playback bar).
    {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = "zh-CN".into();
        let mut app = studio_app(ctrl, false);
        let mut target = Offscreen::new(640.0, 560.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));
        for _ in 0..4 {
            ctx.frame(&mut target, &mut app);
        }
        let pixels = target.snapshot().pixels.to_vec();
        assert!(pixels.iter().any(|&p| p != pixels[0]));
        write_png(&out_dir.join("58h_compact_640x560_zh.png"), 640, 560, &pixels);
    }

    // 58i: Compact 640x560 ZH with slide-over Studio panel opened via top-bar button.
    {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = "zh-CN".into();
        let mut app = studio_app(ctrl, false);
        let mut target = Offscreen::new(640.0, 560.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));
        for _ in 0..2 {
            ctx.frame(&mut target, &mut app);
        }
        let r = app.ui.compact_studio_btn_rect;
        assert!(r.w > 1.0 && r.h > 1.0, "compact studio toggle must be laid out: {r:?}");
        ctx.input.pointer = Some((r.x + r.w * 0.5, r.y + r.h * 0.5));
        ctx.input.pressed = true;
        ctx.input.down = true;
        ctx.input.released = false;
        ctx.frame(&mut target, &mut app);
        ctx.input.pressed = false;
        ctx.input.down = false;
        ctx.input.released = true;
        ctx.frame(&mut target, &mut app);
        ctx.input.released = false;
        std::thread::sleep(std::time::Duration::from_millis(260));
        for _ in 0..4 {
            ctx.frame(&mut target, &mut app);
        }
        let pixels = target.snapshot().pixels.to_vec();
        assert!(pixels.iter().any(|&p| p != pixels[0]));
        write_png(
            &out_dir.join("58i_compact_640x560_studio_sheet_zh.png"),
            640,
            560,
            &pixels,
        );
    }

    // 58j: Compact 640x560 ZH with New Game dialog open (verifies dynamic max_h & visible footer).
    {
        let mut ctrl = build_midgame_controller();
        ctrl.config.general.lang = "zh-CN".into();
        let mut app = studio_app(ctrl, false);
        app.ui.modals.request(crate::views::modals::ModalId::NewGame);
        let mut target = Offscreen::new(640.0, 560.0, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));
        for _ in 0..4 {
            ctx.frame(&mut target, &mut app);
        }
        let pixels = target.snapshot().pixels.to_vec();
        assert!(pixels.iter().any(|&p| p != pixels[0]));
        write_png(
            &out_dir.join("58j_compact_640x560_dialog_zh.png"),
            640,
            560,
            &pixels,
        );
    }
}

#[test]
fn board_rect_is_invariant_across_moves_and_modes() {
    use crate::actions::UserAction;
    use crate::controller::GuessSide;
    use kata_core::{Color, Coord};
    use kata_engine::EngineStatus;

    let min_check_app = studio_app(AppController::new(kata_core::Config::default()), false);
    assert_eq!(
        min_check_app.main_window_options().min_size,
        Some((crate::app::MIN_WINDOW_W, crate::app::MIN_WINDOW_H))
    );

    let assert_same = |label: &str, vp: &str, base: cpui::Rect, cur: cpui::Rect| {
        assert!(
            (cur.x - base.x).abs() < 0.1
                && (cur.y - base.y).abs() < 0.1
                && (cur.w - base.w).abs() < 0.1
                && (cur.h - base.h).abs() < 0.1,
            "[{vp}] board rect drifted at '{label}': base={base:?}, cur={cur:?}"
        );
    };

    for (w, h, lang) in [
        (1360.0_f32, 860.0_f32, "zh-CN"),
        (1280.0_f32, 800.0_f32, "zh-CN"),
        (1280.0_f32, 800.0_f32, "en"),
        (1024.0_f32, 700.0_f32, "en"),
        (960.0_f32, 640.0_f32, "zh-CN"),
        (960.0_f32, 640.0_f32, "en"),
        (640.0_f32, 560.0_f32, "zh-CN"),
        (640.0_f32, 560.0_f32, "en"),
        (1280.0_f32, 800.0_f32, "de"),
        (1024.0_f32, 700.0_f32, "de"),
        (640.0_f32, 560.0_f32, "de"),
        (1024.0_f32, 700.0_f32, "ru"),
        (640.0_f32, 560.0_f32, "ru"),
    ] {
        let vp = format!("{w}x{h} {lang}");
        let mut ctrl = AppController::new(kata_core::Config::default());
        ctrl.config.general.lang = lang.into();
        let mut app = studio_app(ctrl, false);
        let mut target = Offscreen::new(w, h, 1.0).expect("offscreen");
        let mut ctx = Context::new(build_theme(false, 0x0D9488));

        let mut settle = |a: &mut KataApp| {
            for _ in 0..3 {
                ctx.frame(&mut target, a);
            }
            a.ui.board.rect
        };

        let base = settle(&mut app);
        assert!(
            base.w > 200.0 && base.h > 200.0,
            "[{vp}] invalid base rect: {base:?}"
        );

        // Empty -> 1st move (scrubber track activates)
        app.controller
            .dispatch(UserAction::PlayIntersection(Coord::new(3, 3)));
        assert_same("move 1", &vp, base, settle(&mut app));

        // 4 more moves
        for (x, y) in [(15, 3), (15, 15), (3, 15), (9, 9)] {
            app.controller
                .dispatch(UserAction::PlayIntersection(Coord::new(x, y)));
        }
        assert_same("move 5", &vp, base, settle(&mut app));

        // Play / Analyze mode toggle (Resign button appears)
        app.controller.dispatch(UserAction::ToggleMode);
        assert_same("play mode", &vp, base, settle(&mut app));
        app.controller.dispatch(UserAction::ToggleMode);
        assert_same("analyze mode", &vp, base, settle(&mut app));

        // Guess Mode enter -> wrong guess -> exit
        app.controller
            .dispatch(UserAction::StartGuessMode(GuessSide::Both));
        assert_same("guess enter", &vp, base, settle(&mut app));
        app.controller
            .dispatch(UserAction::SubmitGuessMove(Coord::new(10, 10)));
        assert_same("guess wrong", &vp, base, settle(&mut app));
        app.controller.dispatch(UserAction::StopGuessMode);
        assert_same("guess exit", &vp, base, settle(&mut app));

        // Draft Mode enter -> exit
        app.controller.dispatch(UserAction::ToggleDraftMode);
        assert_same("draft enter", &vp, base, settle(&mut app));
        app.controller.dispatch(UserAction::ToggleDraftMode);
        assert_same("draft exit", &vp, base, settle(&mut app));

        // Edit Mode enter -> exit
        app.controller.dispatch(UserAction::SetEditMode(true));
        assert_same("edit enter", &vp, base, settle(&mut app));
        app.controller.dispatch(UserAction::SetEditMode(false));
        assert_same("edit exit", &vp, base, settle(&mut app));

        // Joseki Explore enter -> exit
        app.controller.dispatch(UserAction::ExploreJosekiOpening {
            family: "星位".into(),
            label: "小飞挂".into(),
            moves: vec![
                (Coord::new(15, 15), Color::Black),
                (Coord::new(13, 16), Color::White),
            ],
        });
        assert_same("joseki explore enter", &vp, base, settle(&mut app));
        app.controller.dispatch(UserAction::StopJosekiExplore);
        assert_same("joseki explore exit", &vp, base, settle(&mut app));

        // Assessment Exam enter -> exit
        app.controller
            .dispatch(UserAction::StartAdaptiveAssessment {
                start_kyu: 5.0,
                question_count: 6,
            });
        assert_same("exam enter", &vp, base, settle(&mut app));
        app.controller.dispatch(UserAction::ExitAssessmentExam);
        assert_same("exam exit", &vp, base, settle(&mut app));

        // Dojo board mode (only if a problem activated)
        app.controller.dispatch(UserAction::SetDojoBoardMode(true));
        if app.controller.dojo.board_mode {
            assert_same("dojo enter", &vp, base, settle(&mut app));
            app.controller.dispatch(UserAction::SetDojoBoardMode(false));
            assert_same("dojo exit", &vp, base, settle(&mut app));
        }

        // Move numbers cycling + move jump editor + active engine stress case
        for i in 0..3 {
            app.controller.dispatch(UserAction::CycleMoveNumbers);
            assert_same(&format!("cycle mn {i}"), &vp, base, settle(&mut app));
        }
        app.ui.move_jump_editing = true;
        app.ui.move_jump_draft = "3".into();
        assert_same("move jump editing", &vp, base, settle(&mut app));
        app.ui.move_jump_editing = false;

        // Stress case: Draft + Hint 2/3 + Engine Ready + queue 12 simultaneously
        app.controller.dispatch(UserAction::ToggleDraftMode);
        app.controller.hint.tier = 2;
        app.controller.engine_status = EngineStatus::Ready;
        app.controller.queries_remaining = 12;
        assert_same("stress draft+hint+analyzing", &vp, base, settle(&mut app));
        app.controller.hint.tier = 0;
        app.controller.engine_status = EngineStatus::Stopped;
        app.controller.queries_remaining = 0;
        app.controller.dispatch(UserAction::ToggleDraftMode);
        assert_same("stress cleared", &vp, base, settle(&mut app));
        drop(settle);

        // Verify compact slide-over Studio sheet opens cleanly with 0px board drift
        // and auto-closes when widening past COMPACT_SIDEBAR_BREAKPOINT.
        if w < crate::app::COMPACT_SIDEBAR_BREAKPOINT {
            let r = app.ui.compact_studio_btn_rect;
            assert!(
                r.w > 1.0 && r.h > 1.0,
                "[{vp}] compact studio button must be laid out"
            );
            ctx.input.pointer = Some((r.x + r.w * 0.5, r.y + r.h * 0.5));
            ctx.input.pressed = true;
            ctx.input.down = true;
            ctx.input.released = false;
            ctx.frame(&mut target, &mut app);
            ctx.input.pressed = false;
            ctx.input.down = false;
            ctx.input.released = true;
            ctx.frame(&mut target, &mut app);
            ctx.input.released = false;
            for _ in 0..3 {
                ctx.frame(&mut target, &mut app);
            }
            assert_same("compact studio sheet open", &vp, base, app.ui.board.rect);
            assert!(
                !app.controller.ui_modal_open,
                "[{vp}] compact studio drawer must NOT pause clocks/replay via ui_modal_open"
            );

            let mut wide_target = Offscreen::new(960.0, 640.0, 1.0).expect("offscreen");
            for _ in 0..3 {
                ctx.frame(&mut wide_target, &mut app);
            }
            assert!(
                app.ui.compact_studio_btn_rect.w == 0.0,
                "[{vp}] compact studio toggle should hide when widened to 960x640"
            );
        }
    }
}
