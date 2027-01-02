//! FoxWQ public game search & batch download controller state machine (ZERO `cpui`).

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use kata_engine::{FoxGameEntry, FoxUser};

use crate::controller::AppController;

#[derive(Debug)]
pub struct PendingFoxSearchJob {
    pub epoch: u64,
    pub query: String,
    pub opponent: String,
    pub full_history: bool,
    pub cancel: Arc<AtomicBool>,
}

#[derive(Debug)]
pub struct PendingFoxDownloadJob {
    pub epoch: u64,
    pub entries: Vec<FoxGameEntry>,
    pub db: Arc<kata_db::GoDatabase>,
    pub fox_collection: String,
    pub default_ruleset: kata_core::Ruleset,
    pub open_after: bool,
    pub cancel: Arc<AtomicBool>,
}

#[derive(Debug, Default)]
pub struct FoxControllerState {
    pub searching: bool,
    pub search_epoch: u64,
    pub user: Option<FoxUser>,
    pub results: Vec<FoxGameEntry>,
    pub selected_ids: BTreeSet<String>,
    pub downloaded_chessids: HashSet<String>,
    pub opponent_filter: String,
    pub search_status: String,
    pub last_error: Option<String>,
    pub search_cancel: Option<Arc<AtomicBool>>,
    pub pending_search_job: Option<PendingFoxSearchJob>,

    pub downloading: bool,
    pub download_epoch: u64,
    pub download_done: usize,
    pub download_total: usize,
    pub download_skipped: usize,
    pub download_failed: usize,
    pub download_status: String,
    pub download_cancel: Option<Arc<AtomicBool>>,
    pub pending_download_job: Option<PendingFoxDownloadJob>,
    pub opened_review_this_job: bool,
}

impl FoxControllerState {
    pub fn cancel_all_threads(&mut self) {
        if let Some(flag) = self.search_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        if let Some(flag) = self.download_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.pending_search_job = None;
        self.pending_download_job = None;
        self.searching = false;
        self.downloading = false;
    }
}

pub fn matches_opponent_filter(entry: &FoxGameEntry, filter_lower: &str) -> bool {
    if filter_lower.is_empty() {
        return true;
    }
    entry.black_name.to_lowercase().contains(filter_lower)
        || entry.white_name.to_lowercase().contains(filter_lower)
        || entry.title.to_lowercase().contains(filter_lower)
}

impl AppController {
    pub fn fox_is_downloaded(&self, chessid: &str) -> bool {
        self.fox.downloaded_chessids.contains(chessid)
    }

    pub(crate) fn refresh_fox_downloaded_ids(&mut self) {
        if let Some(db) = self.records.db.as_ref()
            && let Ok(ids) = db.list_fox_chessids()
        {
            self.fox.downloaded_chessids = ids;
        }
    }

    pub(crate) fn fox_start_search(&mut self, query: String, opponent: String, full_history: bool) {
        let q = query.trim().to_string();
        if q.is_empty() {
            self.fox.last_error = Some(crate::i18n::tr_bi(
                self.config.general.parsed_lang(),
                "请输入野狐昵称或数字 UID",
                "Enter a FoxWQ nickname or numeric UID",
            ));
            return;
        }
        if let Some(flag) = self.fox.search_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.fox.search_epoch = self.fox.search_epoch.wrapping_add(1);
        let epoch = self.fox.search_epoch;
        let cancel = Arc::new(AtomicBool::new(false));
        self.fox.user = None;
        self.fox.results.clear();
        self.fox.selected_ids.clear();
        self.fox.opponent_filter = opponent.trim().to_lowercase();
        self.fox.last_error = None;
        self.fox.searching = true;
        self.fox.search_status = crate::i18n::tr_bi(
            self.config.general.parsed_lang(),
            "正在查询野狐棋谱…",
            "Searching FoxWQ games…",
        );
        self.fox.search_cancel = Some(cancel.clone());
        self.fox.pending_search_job = Some(PendingFoxSearchJob {
            epoch,
            query: q,
            opponent: opponent.trim().to_string(),
            full_history,
            cancel,
        });
    }

    pub(crate) fn fox_cancel_search(&mut self) {
        if let Some(flag) = self.fox.search_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.fox.pending_search_job = None;
        self.fox.searching = false;
        self.fox.search_status = crate::i18n::tr_bi(
            self.config.general.parsed_lang(),
            "已停止搜索",
            "Search stopped",
        );
    }

    pub fn fox_on_search_batch(
        &mut self,
        epoch: u64,
        user: Option<FoxUser>,
        entries: Vec<FoxGameEntry>,
        done: bool,
        truncated: bool,
        error: Option<String>,
    ) {
        if epoch != self.fox.search_epoch {
            return;
        }
        if user.is_some() {
            self.fox.user = user;
        }
        let mut seen: std::collections::HashSet<String> = self
            .fox
            .results
            .iter()
            .map(|e| e.chessid.clone())
            .collect();
        for entry in entries {
            if !matches_opponent_filter(&entry, &self.fox.opponent_filter) {
                continue;
            }
            if seen.insert(entry.chessid.clone()) {
                self.fox.results.push(entry);
            }
        }
        if let Some(err) = error {
            self.fox.last_error = Some(err);
        }
        if done {
            self.fox.searching = false;
            let count = self.fox.results.len();
            let suffix_zh = if truncated { "（仅获取前 20 页）" } else { "" };
            let suffix_en = if truncated { " (first 20 pages only)" } else { "" };
            self.fox.search_status = crate::i18n::tr_bi(
                self.config.general.parsed_lang(),
                &format!("共找到 {count} 局公开棋谱{suffix_zh}"),
                &format!("Found {count} public game(s){suffix_en}"),
            );
        }
    }

    pub(crate) fn fox_toggle_select(&mut self, chessid: &str) {
        if self.fox.selected_ids.contains(chessid) {
            self.fox.selected_ids.remove(chessid);
        } else {
            self.fox.selected_ids.insert(chessid.to_string());
        }
    }

    pub(crate) fn fox_select_all(&mut self, select: bool) {
        if select {
            self.fox.selected_ids = self
                .fox
                .results
                .iter()
                .map(|e| e.chessid.clone())
                .collect();
        } else {
            self.fox.selected_ids.clear();
        }
    }

    pub(crate) fn fox_start_download(&mut self, entries: Vec<FoxGameEntry>, open_after: bool) {
        if entries.is_empty() {
            return;
        }
        let db = match self.records_db() {
            Ok(d) => d,
            Err(e) => {
                self.fox.last_error = Some(e.clone());
                self.set_status_bi(format!("野狐入库失败：{e}"), format!("FoxWQ DB error: {e}"));
                return;
            }
        };
        if let Some(flag) = self.fox.download_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.refresh_fox_downloaded_ids();
        self.fox.download_epoch = self.fox.download_epoch.wrapping_add(1);
        let epoch = self.fox.download_epoch;
        let cancel = Arc::new(AtomicBool::new(false));
        let fox_collection = crate::i18n::tr_ui(
            self.config.general.parsed_lang(),
            "records:db_coll_fox",
        );
        let default_ruleset = self.config.game.ruleset();
        self.fox.download_done = 0;
        self.fox.download_total = entries.len();
        self.fox.download_skipped = 0;
        self.fox.download_failed = 0;
        self.fox.last_error = None;
        self.fox.downloading = true;
        self.fox.opened_review_this_job = false;
        self.fox.download_status = format!("0/{}", entries.len());
        self.fox.download_cancel = Some(cancel.clone());
        self.fox.pending_download_job = Some(PendingFoxDownloadJob {
            epoch,
            entries,
            db,
            fox_collection,
            default_ruleset,
            open_after,
            cancel,
        });
    }

    pub(crate) fn fox_cancel_download(&mut self) {
        if let Some(flag) = self.fox.download_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        // P2-23: bump epoch so late `finished: true` events never overwrite cancel status.
        self.fox.download_epoch = self.fox.download_epoch.wrapping_add(1);
        self.fox.pending_download_job = None;
        self.fox.downloading = false;
        self.fox.download_status = crate::i18n::tr_bi(
            self.config.general.parsed_lang(),
            "已取消下载",
            "Download cancelled",
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fox_on_download_progress(
        &mut self,
        epoch: u64,
        done: usize,
        total: usize,
        skipped: usize,
        failed: usize,
        saved_game: Option<(u64, u16)>,
        saved_chessids: Vec<String>,
        open_after: bool,
        finished: bool,
        error: Option<String>,
    ) {
        if epoch != self.fox.download_epoch {
            return;
        }
        self.fox.download_done = done;
        self.fox.download_total = total;
        self.fox.download_skipped = skipped;
        self.fox.download_failed = failed;
        self.fox.download_status = format!("{done}/{total}");
        for cid in saved_chessids {
            self.fox.downloaded_chessids.insert(cid);
        }
        if let Some(ref err) = error {
            self.fox.last_error = Some(err.clone());
        }
        if let Some((gid, ed)) = saved_game
            && open_after
        {
            if self.is_ogs_analysis_blocked() {
                let msg = self.ogs_lock_message();
                self.fox.last_error = Some(msg.clone());
                self.set_status(msg);
            } else {
                // Always open FoxWQ review at the final move (`rewind = false`) so the board is never empty.
                let ok = self.open_db_game_with_rewind(gid, ed, false);
                self.fox.opened_review_this_job = ok;
                if !ok
                    && let Some(err) = self.records.last_error.clone()
                {
                    self.fox.last_error = Some(err);
                }
            }
        }
        if finished {
            self.fox.downloading = false;
            if done > 0 {
                self.refresh_db();
            }
            if let Some(err) = error
                && !self.fox.opened_review_this_job
            {
                self.set_status_bi(
                    format!("野狐下载失败：{err}"),
                    format!("FoxWQ download failed: {err}"),
                );
            } else if !self.fox.opened_review_this_job {
                self.set_status_bi(
                    format!("野狐棋谱下载完成：新增 {done}，跳过 {skipped}，失败 {failed}"),
                    format!("FoxWQ download finished: {done} saved, {skipped} skipped, {failed} failed"),
                );
            }
        }
    }
}
