//! Headless visual regression tests: render a realistic mid-game 19x19
//! studio through `cpui::Offscreen` in light + dark themes plus an engine
//! settings modal, write PNGs to `target/visual-review/` and assert rich
//! pixel variance. No engine, no `~/.katrain` access — the analysis data is
//! hand-built through the frozen `GameTree`/`AnalysisData` APIs.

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

fn build_midgame_controller() -> AppController {
    let mut config = Config::default();
    config.game.size = "19".to_string();
    config.game.komi = 6.5;
    config.game.rules = "japanese".to_string();
    let mut ctrl = AppController::new(config);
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
    // A blunder near the end: last node loses ~11 points (red eval dot).
    let len = nodes.len();
    if let (Some(last), Some(prev)) = (nodes.last(), nodes.get(len.saturating_sub(2))) {
        let (wr, score) = {
            let prev_node = ctrl.game.tree.node(*prev);
            (
                prev_node.analysis.winrate().unwrap_or(0.5),
                prev_node.analysis.score().unwrap_or(0.0) - 11.0,
            )
        };
        let node = ctrl.game.tree.node_mut(*last);
        node.analysis.root = Some(RootInfo {
            score_lead: score,
            winrate: wr - 0.07,
            visits: 900,
            ..RootInfo::default()
        });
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
            policy.push((((fx - 0.5) * (fy - 0.5) * 12.0).cos() * 0.5 + 0.5) * 0.05);
        }
    }
    let candidates = [
        ("Q16", 0.9_f64, 0_i32),
        ("D4", 0.4, 1),
        ("C6", -0.9, 2),
        ("R11", -2.6, 3),
        ("K10", -4.9, 4),
        ("B3", -8.4, 5),
    ];
    let root_wr = ctrl
        .game
        .tree
        .node(current)
        .analysis
        .winrate()
        .unwrap_or(0.5);
    let root_score = ctrl.game.tree.node(current).analysis.score().unwrap_or(0.0);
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
                    winrate: root_wr,
                    score_lead: root_score - delta,
                    prior: 0.22 - order as f64 * 0.03,
                    order,
                    pv: vec![gtp.to_string(), "C3".to_string(), "E5".to_string()],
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

fn output_dir() -> std::path::PathBuf {
    std::env::current_dir()
        .expect("cwd")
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

fn studio_app(dark: bool) -> KataApp {
    let controller = build_midgame_controller();
    let mut app = KataApp::new(Config::default(), None);
    app.controller = controller;
    app.controller.config.ui_state.dark_mode = dark;
    app
}

#[test]
fn visual_light_theme_studio_png() {
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    let mut app = studio_app(false);
    let (mean, stddev, distinct, pixels) = render(&mut app, false);
    let path = output_dir().join("studio-light.png");
    write_png(&path, 1360, 860, &pixels);
    assert!(
        stddev > 12.0,
        "light studio render must have rich pixel variance (stddev {stddev:.1})"
    );
    assert!(
        distinct > 1500,
        "expected many distinct colors, got {distinct}"
    );
    assert!(
        mean > 60.0 && mean < 240.0,
        "unexpected mean luminance {mean:.1}"
    );
}

#[test]
fn visual_dark_theme_studio_png() {
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    let mut app = studio_app(true);
    let (mean, stddev, distinct, pixels) = render(&mut app, true);
    let path = output_dir().join("studio-dark.png");
    write_png(&path, 1360, 860, &pixels);
    assert!(
        stddev > 12.0,
        "dark studio render must have rich pixel variance (stddev {stddev:.1})"
    );
    assert!(
        distinct > 1500,
        "expected many distinct colors, got {distinct}"
    );
    assert!(
        mean < 150.0,
        "dark theme should stay darker (mean {mean:.1})"
    );
}

#[test]
fn visual_engine_settings_modal_png() {
    std::fs::create_dir_all(output_dir()).expect("create visual-review dir");
    let mut app = studio_app(false);
    app.ui.modals.settings.engine.katago = "/nonexistent/katago".to_string();
    app.ui.modals.settings.engine.model = "/nonexistent/model.bin".to_string();
    app.ui.modals.settings.engine.config_path = "/nonexistent/analysis.cfg".to_string();
    app.ui.modals.request(ModalId::Engine);
    let (mean, stddev, distinct, pixels) = render(&mut app, false);
    let path = output_dir().join("engine-settings-modal.png");
    write_png(&path, 1360, 860, &pixels);
    assert!(stddev > 8.0, "modal render must vary (stddev {stddev:.1})");
    assert!(distinct > 500, "expected dialog colors, got {distinct}");
    let _ = mean;
}
