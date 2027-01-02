//! Joseki dictionary lookup, SGF pack import, live AI health-check, and drill
//! session controller (ZERO `cpui`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use kata_core::{
    AnalysisResponse, Color, Coord, DrillOutcome, JosekiDrillSession, JosekiIndex, JosekiMatch,
    Move, NodeId, PRIORITY_EQUALIZE,
};
use kata_engine::{QueryId, QueryOptions};

use crate::controller::AppController;

#[derive(Debug)]
pub struct JosekiControllerState {
    pub index: JosekiIndex,
    pub matches: Vec<JosekiMatch>,
    pub drill: Option<JosekiDrillSession>,
    pub drill_entered_draft: bool,
    pub drill_feedback: String,
    pub drill_hint_coord: Option<Coord>,
    pub drill_last_wrong: bool,
    pub explore_mode: bool,
    pub explore_entered_draft: bool,
    pub explore_title: String,
    pub live_deltas: HashMap<Coord, f64>,
    pub pending_health_queries: HashMap<QueryId, (Coord, Color, u64, NodeId, u64)>,
    pub health_checking: bool,
    pub last_refresh_key: Option<(u64, NodeId)>,
    pub pending_pack_download: Option<String>,
    pub downloading_pack: bool,
    pub pack_status: Option<String>,
    pub last_error: Option<String>,
    /// Persistent cross-filter selections for Joseki catalog entries.
    pub selected_catalog_keys: std::collections::BTreeSet<String>,
}

pub fn joseki_catalog_key(e: &kata_core::JosekiOpeningEntry) -> String {
    format!("{}::{}", e.family, e.label)
}

impl Default for JosekiControllerState {
    fn default() -> Self {
        Self {
            index: JosekiIndex::with_builtin_starter(),
            matches: Vec::new(),
            drill: None,
            drill_entered_draft: false,
            drill_feedback: String::new(),
            drill_hint_coord: None,
            drill_last_wrong: false,
            explore_mode: false,
            explore_entered_draft: false,
            explore_title: String::new(),
            live_deltas: HashMap::new(),
            pending_health_queries: HashMap::new(),
            health_checking: false,
            last_refresh_key: None,
            pending_pack_download: None,
            downloading_pack: false,
            pack_status: None,
            last_error: None,
            selected_catalog_keys: std::collections::BTreeSet::new(),
        }
    }
}

impl AppController {
    pub(crate) fn refresh_joseki(&mut self) {
        let key = (self.game.game_gen, self.game.current);
        if self.joseki.last_refresh_key != Some(key) {
            self.joseki.live_deltas.clear();
            // Keep in-flight `pending_health_queries` so late responses get swallowed cleanly
            // by `(game_gen, node_id)` instead of leaking into `self.game` (P0-1).
            if self.joseki.pending_health_queries.len() > 64 {
                let (gg, cur) = key;
                self.joseki
                    .pending_health_queries
                    .retain(|_, (_, _, g, n, _)| *g == gg && *n == cur);
            }
            self.joseki.health_checking = false;
            self.joseki.last_refresh_key = Some(key);
        }
        let win = self.config.joseki.corner_window_size;
        self.joseki.matches = self.joseki.index.lookup_corners_for_player(
            &self.game.board,
            win,
            Some(self.game.next_player()),
        );
    }

    pub(crate) fn load_joseki_sgf(&mut self, path: &Path) {
        match self.joseki.index.load_sgf_file(path) {
            Ok(added) => {
                self.joseki.last_error = None;
                self.refresh_joseki();
                self.set_status_bi(
                    format!("已导入定式库，新增 {added} 个定式索引项"),
                    format!("Imported joseki library (+{added} entries)"),
                );
            }
            Err(e) => {
                self.joseki.last_error = Some(e.to_string());
                self.set_status_bi(
                    format!("导入定式库失败: {e}"),
                    format!("Failed to import joseki library: {e}"),
                );
            }
        }
    }

    pub(crate) fn request_joseki_pack_download(&mut self, pack_id: String) {
        if self.joseki.downloading_pack {
            return;
        }
        let lang = self.config.general.parsed_lang();
        if kata_engine::resource_pack_by_id(&pack_id).is_none() {
            self.joseki.last_error = Some(crate::i18n::tr_bi(
                lang,
                &format!("未知定式资源包: {pack_id}"),
                &format!("Unknown joseki pack: {pack_id}"),
            ));
            return;
        }
        self.joseki.downloading_pack = true;
        self.joseki.pending_pack_download = Some(pack_id);
        self.joseki.pack_status = Some(crate::i18n::tr_bi(
            lang,
            "正在下载定式库（自动识别国内镜像）…",
            "Downloading joseki pack (auto-selecting fastest mirror)…",
        ));
        self.joseki.last_error = None;
    }

    pub fn on_resource_pack_finished(&mut self, res: Result<PathBuf, String>) {
        self.joseki.downloading_pack = false;
        match res {
            Ok(path) => {
                self.load_joseki_sgf(&path);
                let lang = self.config.general.parsed_lang();
                self.joseki.pack_status = Some(crate::i18n::tr_bi(
                    lang,
                    &format!("已下载并导入：{}", path.display()),
                    &format!("Downloaded and imported: {}", path.display()),
                ));
            }
            Err(e) => {
                self.joseki.pack_status = None;
                self.joseki.last_error = Some(e.clone());
                self.set_status_bi(
                    format!("下载定式库失败: {e}"),
                    format!("Failed to download joseki pack: {e}"),
                );
            }
        }
    }

    /// Dispatch fast `next_move` queries for up to 6 matched corner branches.
    pub(crate) fn analyze_joseki_branches(&mut self) {
        if self.is_ogs_analysis_blocked() {
            self.joseki.last_error = Some(crate::controller::OGS_LOCK_MESSAGE.into());
            self.set_status(self.ogs_lock_message());
            return;
        }
        if !self.ensure_engine() {
            let lang = self.config.general.parsed_lang();
            self.joseki.last_error = Some(crate::i18n::tr_bi(
                lang,
                "引擎未启动，无法进行定式 AI 体检",
                "Engine stopped; cannot run joseki AI health check",
            ));
            return;
        }
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let mut seen = HashSet::new();
        let mut targets: Vec<(Coord, Color)> = Vec::new();
        for m in &self.joseki.matches {
            for b in &m.branches {
                if let Some(coord) = b.board_coord
                    && seen.insert(coord)
                {
                    targets.push((coord, b.color));
                    if targets.len() >= 6 {
                        break;
                    }
                }
            }
            if targets.len() >= 6 {
                break;
            }
        }
        if targets.is_empty() {
            self.set_status_bi(
                "当前角落暂无可体检的定式分支",
                "No joseki branches found at current corners",
            );
            return;
        }
        let cur = self.game.current;
        let game_gen = self.game.game_gen;
        let engine_epoch = self.engine_instance_epoch;
        let visits = self.config.engine.fast_visits.max(30);
        self.joseki.live_deltas.clear();
        let mut sent = 0usize;
        for (coord, color) in targets {
            let mut opts = QueryOptions::standard();
            opts.next_move = Some(Move::play(color, coord.x, coord.y));
            opts.visits = Some(visits);
            opts.priority = PRIORITY_EQUALIZE;
            opts.time_limit = false;
            if let Ok(qid) = engine.request_analysis(&self.game.tree, cur, opts, None) {
                self.joseki
                    .pending_health_queries
                    .insert(qid, (coord, color, game_gen, cur, engine_epoch));
                sent += 1;
            }
        }
        self.joseki.health_checking = sent > 0;
        self.joseki.last_error = None;
        self.set_status_bi(
            format!("正在进行 {sent} 个定式分支 AI 体检…"),
            format!("Running AI health check on {sent} joseki branch(es)…"),
        );
    }

    pub(crate) fn on_joseki_health_result(
        &mut self,
        query_id: &QueryId,
        response: &AnalysisResponse,
        partial: bool,
    ) -> bool {
        if !self.joseki.pending_health_queries.contains_key(query_id) {
            return false;
        }
        if partial {
            return true;
        }
        let Some((coord, color, game_gen, node_id, engine_epoch)) =
            self.joseki.pending_health_queries.remove(query_id)
        else {
            return true;
        };
        let cur_epoch = self.engine_instance_epoch;
        let cur_gen = self.game.game_gen;
        let cur_node = self.game.current;
        self.joseki.health_checking = self
            .joseki
            .pending_health_queries
            .values()
            .any(|(_, _, g, n, e)| *g == cur_gen && *n == cur_node && *e == cur_epoch);
        if game_gen != cur_gen || node_id != cur_node || engine_epoch != cur_epoch {
            return true;
        }
        // P2-7: only compute delta when root score exists (never display absolute scoreLead as delta).
        if let (Some(rs), Some(bs)) = (
            self.game.tree.node(node_id).analysis.score(),
            response.root_info.as_ref().map(|r| r.score_lead),
        ) {
            self.joseki
                .live_deltas
                .insert(coord, color.sign() * (bs - rs));
            self.bump_board();
        }
        if !self.joseki.health_checking {
            self.set_status_bi("定式分支 AI 体检完成", "Joseki AI health check completed");
        }
        true
    }

    pub(crate) fn explore_joseki_opening(
        &mut self,
        family: String,
        label: String,
        moves: Vec<(Coord, Color)>,
    ) {
        let already_in_joseki_draft = self.game.is_in_draft()
            && (self.joseki.drill_entered_draft || self.joseki.explore_entered_draft);
        if already_in_joseki_draft {
            if self.guess.active {
                self.stop_guess_mode();
            }
            self.dojo.board_mode = false;
            self.edit.active = false;
            self.joseki.drill = None;
            self.joseki.drill_feedback.clear();
            self.joseki.drill_hint_coord = None;
            if self.joseki.drill_entered_draft {
                self.joseki.drill_entered_draft = false;
                self.joseki.explore_entered_draft = true;
            }
        } else {
            self.exit_all_isolated_modes();
            self.joseki.drill = None;
            self.joseki.drill_feedback.clear();
            self.joseki.drill_hint_coord = None;
            if let Err(e) = self.game.enter_draft() {
                let lang = self.config.general.parsed_lang();
                self.joseki.last_error = Some(crate::i18n::tr_bi(
                    lang,
                    &format!("无法进入隔离研究模式: {e}"),
                    &format!("Failed to enter isolated study mode: {e}"),
                ));
                return;
            }
            self.joseki.explore_entered_draft = true;
        }
        if let Some(engine) = &self.engine {
            engine.terminate_all();
        }
        self.queries_remaining = 0;
        self.force_overwrite_nodes.clear();
        self.suspend_main_game_background();
        let size = self.game.tree.board_size;
        self.game.tree = kata_core::GameTree::new(size, 7.5, kata_core::Ruleset::Chinese);
        self.game.current = self.game.tree.root;
        self.game.board = kata_core::BoardState::new(size);
        self.game.invalidate_board_cache();
        for (coord, color) in moves {
            let _ = self.game.play(Move::play(color, coord.x, coord.y), false);
        }
        self.joseki.explore_mode = true;
        self.joseki.explore_title = if label.is_empty() || label == family {
            family
        } else {
            format!("{family} · {label}")
        };
        self.joseki.last_error = None;
        self.after_board_change();
        self.bump_board();
        self.set_status_bi(
            format!(
                "正在研究定式：{}（已隔离至推演盘，退出后自动复原）",
                self.joseki.explore_title
            ),
            format!(
                "Exploring joseki: {} (isolated draft board; restores on exit)",
                self.joseki.explore_title
            ),
        );
        self.push_toast_bi(
            Some("mode-notice"),
            crate::controller::ToastTone::Info,
            format!("定式研究：{}", self.joseki.explore_title),
            format!("Exploring joseki: {}", self.joseki.explore_title),
            Some("已隔离至推演盘，原对局完整保留，退出后自动恢复"),
            Some("Isolated on draft board; original game restores on exit"),
            Some(5),
        );
    }

    pub(crate) fn stop_joseki_explore(&mut self) {
        self.joseki.explore_mode = false;
        self.joseki.explore_title.clear();
        if self.joseki.explore_entered_draft {
            self.joseki.explore_entered_draft = false;
            if let Some(engine) = &self.engine {
                engine.terminate_all();
            }
            self.queries_remaining = 0;
            self.force_overwrite_nodes.clear();
            let _ = self.game.exit_draft();
            self.after_board_change();
            self.bump_board();
            self.set_status_bi(
                "已退出定式研究，原对局已恢复",
                "Exited joseki explore; original game restored",
            );
            self.push_toast_bi(
                Some("mode-notice"),
                crate::controller::ToastTone::Success,
                "已退出定式研究，原对局已恢复",
                "Exited joseki explore; original game restored",
                None,
                None,
                Some(4),
            );
        }
    }

    pub(crate) fn start_joseki_drill(&mut self, family: Option<String>) {
        let lang = self.config.general.parsed_lang();
        let size = self.game.tree.board_size;
        let Some(session) =
            JosekiDrillSession::start(&self.joseki.index, family.as_deref(), size)
        else {
            self.joseki.last_error = Some(crate::i18n::tr_bi(
                lang,
                "未找到可用于闯关的定式序列",
                "No joseki sequence available for drill",
            ));
            return;
        };
        let already_in_joseki_draft = self.game.is_in_draft()
            && (self.joseki.drill_entered_draft || self.joseki.explore_entered_draft);
        if already_in_joseki_draft {
            if self.guess.active {
                self.stop_guess_mode();
            }
            self.dojo.board_mode = false;
            self.edit.active = false;
            self.joseki.explore_mode = false;
            self.joseki.explore_title.clear();
            self.joseki.drill_hint_coord = None;
            self.joseki.drill_last_wrong = false;
            if self.joseki.explore_entered_draft {
                self.joseki.explore_entered_draft = false;
                self.joseki.drill_entered_draft = true;
            }
        } else {
            self.exit_all_isolated_modes();
            self.joseki.explore_mode = false;
            self.joseki.explore_title.clear();
            self.joseki.drill_hint_coord = None;
            self.joseki.drill_last_wrong = false;
            // Isolate the drill inside a Draft snapshot on a clean empty board so
            // drill moves never collide with or pollute the user's real game.
            if let Err(e) = self.game.enter_draft() {
                self.joseki.last_error = Some(crate::i18n::tr_bi(
                    lang,
                    &format!("无法进入隔离演练模式: {e}"),
                    &format!("Failed to enter isolated drill mode: {e}"),
                ));
                return;
            }
            self.joseki.drill_entered_draft = true;
        }
        self.suspend_main_game_background();
        self.game.tree = kata_core::GameTree::new(size, 7.5, kata_core::Ruleset::Chinese);
        self.game.current = self.game.tree.root;
        self.game.board = kata_core::BoardState::new(size);
        self.game.invalidate_board_cache();

        let name = session.family.clone();
        let total = session.sequence.len();
        self.joseki.drill = Some(session);
        self.joseki.drill_feedback = crate::i18n::tr_bi(
            lang,
            &format!("定式闯关开始：{name}（共 {total} 步，已隔离至空盘推演）"),
            &format!("Joseki drill started: {name} ({total} moves on isolated board)"),
        );
        self.joseki.last_error = None;
        self.after_board_change();
        self.bump_board();
        self.set_status(self.joseki.drill_feedback.clone());
        self.push_toast_bi(
            Some("mode-notice"),
            crate::controller::ToastTone::Info,
            format!("定式闯关：{name}（共 {total} 步）"),
            format!("Joseki drill: {name} ({total} moves)"),
            Some("已隔离至空盘演练，原对局完整保留，退出后自动恢复"),
            Some("Isolated on clean board; original game restores on exit"),
            Some(5),
        );
    }

    pub(crate) fn show_joseki_drill_hint(&mut self) {
        let lang = self.config.general.parsed_lang();
        let Some((coord, _, label)) = self
            .joseki
            .drill
            .as_ref()
            .and_then(|d| d.expected_next().into_iter().next())
        else {
            return;
        };
        let gtp = Move::play(self.game.next_player(), coord.x, coord.y).to_gtp();
        self.joseki.drill_hint_coord = Some(coord);
        self.joseki.drill_last_wrong = false;
        self.joseki.drill_feedback = crate::i18n::tr_bi(
            lang,
            &format!("提示下一手：{gtp}（{label}）"),
            &format!("Next move hint: {gtp} ({label})"),
        );
        self.bump_board();
    }

    pub(crate) fn stop_joseki_drill(&mut self) {
        self.joseki.drill = None;
        self.joseki.drill_feedback.clear();
        self.joseki.drill_hint_coord = None;
        self.joseki.drill_last_wrong = false;
        if self.joseki.drill_entered_draft {
            self.joseki.drill_entered_draft = false;
            if let Some(engine) = &self.engine {
                engine.terminate_all();
            }
            self.queries_remaining = 0;
            self.force_overwrite_nodes.clear();
            let _ = self.game.exit_draft();
            self.after_board_change();
            self.bump_board();
            self.set_status_bi(
                "已退出定式闯关，原对局已恢复",
                "Exited joseki drill; original game restored",
            );
            self.push_toast_bi(
                Some("mode-notice"),
                crate::controller::ToastTone::Success,
                "已退出定式闯关，原对局已恢复",
                "Exited joseki drill; original game restored",
                None,
                None,
                Some(4),
            );
        }
    }

    pub(crate) fn play_joseki_branch(&mut self, coord: Coord) {
        let lang = self.config.general.parsed_lang();
        if let Some(mut drill) = self.joseki.drill.take() {
            match drill.step(coord) {
                DrillOutcome::CorrectContinue { next_index, label } => {
                    self.joseki.drill_hint_coord = None;
                    self.joseki.drill_last_wrong = false;
                    self.joseki.drill_feedback = crate::i18n::tr_bi(
                        lang,
                        &format!("第 {next_index} 步正确：{label}"),
                        &format!("Step {next_index} correct: {label}"),
                    );
                    self.joseki.drill = Some(drill);
                    self.play_intersection(coord);
                }
                DrillOutcome::Completed {
                    moves_played,
                    mistakes,
                } => {
                    self.joseki.drill_hint_coord = None;
                    self.joseki.drill_last_wrong = false;
                    self.joseki.drill_feedback = crate::i18n::tr_bi(
                        lang,
                        &format!("闯关完成！共 {moves_played} 步，失误 {mistakes} 次。"),
                        &format!("Drill complete! {moves_played} moves, {mistakes} mistake(s)."),
                    );
                    self.joseki.drill = Some(drill);
                    self.play_intersection(coord);
                }
                DrillOutcome::WrongMove { expected, hint } => {
                    let next = self.game.next_player();
                    let gtp = Move::play(next, expected.x, expected.y).to_gtp();
                    self.joseki.drill_hint_coord = Some(expected);
                    self.joseki.drill_last_wrong = true;
                    self.joseki.drill_feedback = crate::i18n::tr_bi(
                        lang,
                        &format!("偏离定式：提示正着在 {gtp}（{hint}）"),
                        &format!("Off joseki: expected {gtp} ({hint})"),
                    );
                    self.joseki.drill = Some(drill);
                    self.bump_board();
                }
            }
            self.refresh_joseki();
            return;
        }
        self.play_intersection(coord);
        self.refresh_joseki();
    }

    pub(crate) fn batch_export_joseki_catalog(
        &mut self,
        keys: &[String],
        path: &std::path::Path,
        as_zip: bool,
    ) {
        if keys.is_empty() {
            return;
        }
        let key_set: std::collections::HashSet<&str> = keys.iter().map(String::as_str).collect();
        let size = self.game.tree.board_size;
        let catalog = self.joseki.index.opening_catalog(size);
        let mut items = Vec::new();
        for entry in catalog {
            let k = joseki_catalog_key(&entry);
            if key_set.contains(k.as_str()) {
                let name = if entry.label.is_empty() || entry.label == entry.family {
                    format!("{}.sgf", entry.family)
                } else {
                    format!("{}_{}.sgf", entry.family, entry.label)
                };
                items.push((name, entry.to_sgf(size).into_bytes()));
            }
        }
        if items.is_empty() {
            self.set_status_bi("未找到所选定式条目", "No matching joseki entries found");
            return;
        }
        let res = if as_zip {
            kata_db::export_sgf_bundle_zip(&items, path)
        } else {
            kata_db::export_sgf_bundle_dir(&items, path)
        };
        match res {
            Ok(n) => self.set_status_bi(
                format!("已批量导出 {n} 条定式：{}", path.display()),
                format!("Exported {n} joseki pattern(s): {}", path.display()),
            ),
            Err(e) => {
                self.joseki.last_error = Some(e.to_string());
                self.set_status_bi(format!("批量导出失败: {e}"), format!("Batch export failed: {e}"));
            }
        }
    }
}
