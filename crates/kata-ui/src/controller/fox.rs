//! FoxWQ public game search & batch download controller state machine (ZERO `cpui`).

use std::collections::BTreeSet;
use std::path::PathBuf;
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
    pub library_root: PathBuf,
    pub existing_names: Vec<String>,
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
        let suffix = format!("_{chessid}.sgf");
        let exact = format!("fox_{chessid}.sgf");
        self.records
            .entries
            .iter()
            .any(|e| e.name == exact || e.name.ends_with(&suffix))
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
        for entry in entries {
            if !matches_opponent_filter(&entry, &self.fox.opponent_filter) {
                continue;
            }
            if !self.fox.results.iter().any(|e| e.chessid == entry.chessid) {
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
        if let Some(flag) = self.fox.download_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.refresh_records();
        self.fox.download_epoch = self.fox.download_epoch.wrapping_add(1);
        let epoch = self.fox.download_epoch;
        let cancel = Arc::new(AtomicBool::new(false));
        let library_root = self.records_library().root;
        let existing_names: Vec<String> = self
            .records
            .entries
            .iter()
            .map(|e| e.name.clone())
            .collect();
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
            library_root,
            existing_names,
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
        saved_name: Option<String>,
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
        if let Some(ref err) = error {
            self.fox.last_error = Some(err.clone());
        }
        if let Some(name) = saved_name {
            // Best-effort ingest into the fjall GoDatabase under localized FoxWQ collection.
            let sgf_path = self.records_library().root.join(&name);
            let fox_coll = crate::i18n::tr_ui(
                self.config.general.parsed_lang(),
                "records:db_coll_fox",
            );
            if sgf_path.is_file()
                && let Ok(db) = self.records_db()
            {
                let _ = kata_db::import_path(&db, &sgf_path, Some(&fox_coll));
            }
            // P1-5: only rescan immediately for single-game actions; batches refresh once at `finished`.
            if total == 1 {
                self.refresh_records();
            }
            if open_after {
                if self.is_ogs_analysis_blocked() {
                    let msg = self.ogs_lock_message();
                    self.fox.last_error = Some(msg.clone());
                    self.set_status(msg);
                } else {
                    // Always open FoxWQ review at the final move (`rewind = false`) so the board is never empty.
                    let ok = self.open_record_with_rewind(&name, false);
                    self.fox.opened_review_this_job = ok;
                    if !ok
                        && let Some(err) = self.records.last_error.clone()
                    {
                        self.fox.last_error = Some(err);
                    }
                }
            }
        }
        if finished {
            self.fox.downloading = false;
            if total > 1 {
                self.refresh_records();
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
