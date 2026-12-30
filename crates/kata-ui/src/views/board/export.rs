//! Publication-quality board diagram PNG export & clipboard copy (pure-CPU `cpui::Offscreen`).

use std::path::Path;

use cpui::{App, Context, Frame, Offscreen, Rect, Sizing, Ui};
use kata_core::RegionOfInterest;

use crate::board_geometry::{BoardGeometry, BoardRect};
use crate::controller::AppController;
use crate::theme::{BoardTheme, build_theme};
use crate::view_model::BoardViewModel;

use super::{BoardInteraction, BoardRenderCache, TAG_BOARD};

pub const FD_EXPORT_BOARD_PNG: &str = "export-board-png";
pub const FD_EXPORT_KIFU_DIR: &str = "export-kifu-dir";
const RENDER_SIDE: u32 = 1024;

#[derive(Debug, Clone, Default)]
pub struct KifuExportSummary {
    pub figures_written: usize,
    pub overlap_notes: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiagramExportOptions {
    pub show_move_numbers: bool,
    pub show_coords: bool,
    pub show_marks: bool,
    pub crop_roi: bool,
}

impl Default for DiagramExportOptions {
    fn default() -> Self {
        Self {
            show_move_numbers: true,
            show_coords: true,
            show_marks: true,
            crop_roi: true,
        }
    }
}

pub fn options_from_edit(edit: &crate::controller::EditControllerState) -> DiagramExportOptions {
    DiagramExportOptions {
        show_move_numbers: edit.export_move_numbers,
        show_coords: edit.export_coords,
        show_marks: edit.export_marks,
        crop_roi: edit.export_crop_roi,
    }
}

/// Build a clean diagram view model honoring explicit [`DiagramExportOptions`]
/// while stripping interactive engine overlays. Returns `(diagram_vm, crop_roi)`.
pub fn build_diagram_view_model_with_options(
    ctrl: &AppController,
    opts: DiagramExportOptions,
) -> (BoardViewModel, Option<RegionOfInterest>) {
    let mut vm = BoardViewModel::build(ctrl);
    let orig_roi = vm.roi.take();
    vm.candidates.clear();
    vm.policy.clear();
    vm.ownership.clear();
    vm.ghosts.clear();
    vm.pv_preview.clear();
    vm.hover_ghost = None;
    vm.end_badge = None;
    vm.dead_marks.clear();
    vm.loss_marks.clear();
    vm.hint_focus_box = None;
    vm.hint_candidates.clear();
    vm.joseki_marks.clear();
    vm.pass_policy = None;
    vm.insert_mode = false;
    vm.show_coords = opts.show_coords;
    vm.show_move_numbers = opts.show_move_numbers;
    if !opts.show_marks {
        vm.marks.clear();
    }
    for stone in &mut vm.stones {
        stone.ownership = None;
        stone.eval_class = None;
        stone.number = None;
    }
    if opts.show_move_numbers {
        crate::view_model::apply_move_numbers(
            &ctrl.game,
            ctrl.game.current,
            ctrl.move_number_mode,
            &mut vm.stones,
        );
    }
    let crop = opts.crop_roi.then_some(orig_roi).flatten();
    (vm, crop)
}

/// Build a clean diagram view model using the current Edit Mode export checkboxes.
pub fn build_diagram_view_model(ctrl: &AppController) -> (BoardViewModel, Option<RegionOfInterest>) {
    build_diagram_view_model_with_options(ctrl, options_from_edit(&ctrl.edit))
}

struct ExportBoardApp {
    vm: BoardViewModel,
    theme: BoardTheme,
    cache: BoardRenderCache,
    interaction: BoardInteraction,
}

impl App for ExportBoardApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.custom_area(TAG_BOARD, Sizing::FILL, Sizing::FILL)
            .revision(1)
            .opaque();
    }

    fn paint(&mut self, tag: u32, frame: &mut Frame<'_>, rect: Rect) {
        if tag != TAG_BOARD {
            return;
        }
        super::paint(
            &self.vm,
            &mut self.cache,
            self.theme,
            &self.interaction,
            frame,
            rect,
        );
    }
}

/// Render `vm` headlessly via pure-CPU `cpui::Offscreen`, cropping tightly to
/// `crop_roi` (if set) or the full board frame, returning `(png_bytes, w, h)`.
pub fn render_board_diagram_png(
    vm: &BoardViewModel,
    theme: BoardTheme,
    crop_roi: Option<RegionOfInterest>,
) -> Result<(Vec<u8>, u32, u32), String> {
    let mut target = Offscreen::new(RENDER_SIDE as f32, RENDER_SIDE as f32, 1.0)
        .map_err(|e| format!("无法初始化离屏渲染器: {e:?}"))?;
    let mut ctx = Context::new(build_theme(false, 0x0D9488));
    let mut app = ExportBoardApp {
        vm: vm.clone(),
        theme,
        cache: BoardRenderCache::default(),
        interaction: BoardInteraction::default(),
    };
    for _ in 0..2 {
        ctx.frame(&mut target, &mut app);
    }
    let snapshot = target.snapshot();
    let sw = snapshot.width;
    let sh = snapshot.height;

    let area = BoardRect::new(0.0, 0.0, RENDER_SIDE as f32, RENDER_SIDE as f32);
    let geometry = BoardGeometry::compute(area, vm.board_size, vm.rotation, vm.show_coords);
    let board_rect = geometry.board_rect;
    let (cx0, cy0, cx1, cy1) = if let Some(roi) = crop_roi {
        let rr = geometry.roi_to_pixel_rect(roi);
        let pad = (geometry.cell_size * 0.85).max(18.0);
        let bx0 = board_rect.x.max(0.0);
        let by0 = board_rect.y.max(0.0);
        let bx1 = (board_rect.x + board_rect.w).min(sw as f32);
        let by1 = (board_rect.y + board_rect.h).min(sh as f32);
        (
            (rr.x - pad).max(bx0).floor().max(0.0) as u32,
            (rr.y - pad).max(by0).floor().max(0.0) as u32,
            (rr.x + rr.w + pad).min(bx1).ceil().min(sw as f32) as u32,
            (rr.y + rr.h + pad).min(by1).ceil().min(sh as f32) as u32,
        )
    } else {
        (
            (board_rect.x - 4.0).floor().max(0.0) as u32,
            (board_rect.y - 4.0).floor().max(0.0) as u32,
            (board_rect.x + board_rect.w + 4.0).ceil().min(sw as f32) as u32,
            (board_rect.y + board_rect.h + 4.0).ceil().min(sh as f32) as u32,
        )
    };
    let crop_w = cx1.saturating_sub(cx0).max(1);
    let crop_h = cy1.saturating_sub(cy0).max(1);
    let mut rgba = Vec::with_capacity((crop_w * crop_h * 4) as usize);
    for y in cy0..(cy0 + crop_h).min(sh) {
        let row_start = (y * sw) as usize;
        for x in cx0..(cx0 + crop_w).min(sw) {
            let px = snapshot.pixels[row_start + x as usize];
            rgba.push(((px >> 16) & 0xFF) as u8);
            rgba.push(((px >> 8) & 0xFF) as u8);
            rgba.push((px & 0xFF) as u8);
            rgba.push(0xFF);
        }
    }
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, crop_w, crop_h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("PNG 编码失败: {e}"))?;
        writer
            .write_image_data(&rgba)
            .map_err(|e| format!("PNG 写入失败: {e}"))?;
    }
    Ok((png_bytes, crop_w, crop_h))
}

/// Replace `dest` with `tmp` atomically on POSIX and safely on Windows
/// (where `std::fs::rename` fails if the destination already exists).
fn replace_file(tmp: &Path, dest: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    if let Err(e) = std::fs::rename(tmp, dest) {
        let _ = std::fs::remove_file(tmp);
        return Err(e);
    }
    Ok(())
}

/// Export the current board diagram (ROI-cropped when an ROI is active) to `path` atomically.
pub fn export_board_diagram_png(ctrl: &AppController, path: &Path) -> Result<(u32, u32), String> {
    if path.as_os_str().is_empty() || path.is_dir() {
        return Err("无效的棋图输出路径".into());
    }
    let theme = BoardTheme::from_config(&ctrl.config.ui_state.board_theme);
    let (vm, roi) = build_diagram_view_model(ctrl);
    let (png_bytes, w, h) = render_board_diagram_png(&vm, theme, roi)?;
    let tmp = path.with_extension("png.tmp");
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }
    std::fs::write(&tmp, &png_bytes).map_err(|e| format!("写入临时文件失败: {e}"))?;
    replace_file(&tmp, path).map_err(|e| format!("保存 PNG 失败: {e}"))?;
    Ok((w, h))
}

/// Export multi-figure kifu PNGs (`moves_per_figure` per diagram, e.g. 50 or 100)
/// plus `kifu_overlaps.txt` when recaptures / ko overlaps occur inside a figure.
pub fn export_kifu_figures_to_dir(
    ctrl: &AppController,
    dir: &Path,
    moves_per_figure: usize,
) -> Result<KifuExportSummary, String> {
    if dir.as_os_str().is_empty() {
        return Err("无效的图谱输出目录".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("创建图谱目录失败: {e}"))?;
    let step = moves_per_figure.clamp(20, 200);
    let tree = &ctrl.game.tree;
    let size = tree.board_size;
    let mut mainline_moves: Vec<(kata_core::NodeId, u32, Option<kata_core::Coord>)> = Vec::new();
    let mut cur = tree.root;
    let mut mv_num = 0u32;
    while let Some(&next) = tree.ordered_children(cur).first() {
        let node = tree.node(next);
        if let Some(mv) = node.primary_move() {
            mv_num += 1;
            mainline_moves.push((next, mv_num, mv.coords));
        }
        cur = next;
    }
    if mainline_moves.is_empty() {
        return Err("当前棋谱没有可导出的主线手数".into());
    }

    let theme = BoardTheme::from_config(&ctrl.config.ui_state.board_theme);
    let mut figures_written = 0usize;
    let mut overlap_notes = Vec::new();

    for (fig_idx, chunk) in mainline_moves.chunks(step).enumerate() {
        let fig_num = fig_idx + 1;
        let start_m = chunk[0].1;
        let end_m = chunk[chunk.len() - 1].1;
        let end_node = chunk[chunk.len() - 1].0;

        let mut board = kata_core::BoardState::new(size);
        board
            .rebuild_from_path(tree, end_node)
            .map_err(|e| format!("重建第 {fig_num} 谱盘面失败: {e}"))?;

        let mut first_num_at: std::collections::HashMap<kata_core::Coord, u32> =
            std::collections::HashMap::new();
        for &(_, n, coord_opt) in chunk {
            if let Some(c) = coord_opt {
                if let Some(&prev_n) = first_num_at.get(&c) {
                    overlap_notes.push(format!("Fig {fig_num} ({start_m}-{end_m}): #{n} at #{prev_n}"));
                } else {
                    first_num_at.insert(c, n);
                }
            }
        }
        let stones = board
            .stones()
            .into_iter()
            .filter_map(|m| {
                let c = m.coords?;
                Some(crate::view_model::StoneView {
                    coord: c,
                    color: m.player,
                    number: first_num_at.get(&c).copied(),
                    last_move: false,
                    eval_class: None,
                    eval_dot_scale: 0.0,
                    ownership: None,
                })
            })
            .collect();
        let vm = BoardViewModel {
            board_size: size,
            rotation: ctrl.rotation,
            show_coords: true,
            show_move_numbers: true,
            show_children: false,
            show_eval_dots: false,
            show_hints: false,
            show_policy: false,
            show_ownership: false,
            stones,
            last_move: None,
            marks: Vec::new(),
            candidates: Vec::new(),
            policy: Vec::new(),
            ownership: Vec::new(),
            ghosts: Vec::new(),
            pv_preview: Vec::new(),
            roi: None,
            crop: None,
            insert_mode: false,
            next_player: kata_core::Color::Black,
            prisoners_black: board.prisoners_black,
            prisoners_white: board.prisoners_white,
            hover_ghost: None,
            end_badge: None,
            dead_marks: Vec::new(),
            last_move_is_pass: false,
            ownership_style: crate::view_model::OwnershipStyle::Blended,
            teaching_loss: Vec::new(),
            loss_marks: Vec::new(),
            colourblind: false,
            pass_policy: None,
            hint_focus_box: None,
            hint_candidates: Vec::new(),
            joseki_marks: Vec::new(),
            guess_marker: None,
            display_mode: crate::actions::BoardDisplayMode::Normal,
        };
        let (png_bytes, _, _) = render_board_diagram_png(&vm, theme, None)?;
        let out_path = dir.join(format!("kifu_fig_{fig_num:02}_m{start_m}-{end_m}.png"));
        let tmp = out_path.with_extension("png.tmp");
        std::fs::write(&tmp, &png_bytes).map_err(|e| format!("写入图谱临时文件失败: {e}"))?;
        replace_file(&tmp, &out_path).map_err(|e| format!("保存图谱失败: {e}"))?;
        figures_written += 1;
    }

    if !overlap_notes.is_empty() {
        let report_path = dir.join("kifu_overlaps.txt");
        let tmp = report_path.with_extension("txt.tmp");
        let body = overlap_notes.join("\n") + "\n";
        std::fs::write(&tmp, body).map_err(|e| format!("写入重叠说明失败: {e}"))?;
        replace_file(&tmp, &report_path).map_err(|e| format!("保存重叠说明失败: {e}"))?;
    }

    Ok(KifuExportSummary {
        figures_written,
        overlap_notes,
    })
}
