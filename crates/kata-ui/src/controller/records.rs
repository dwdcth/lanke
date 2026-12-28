//! Local `RecordLibrary` controller integration (ZERO `cpui`).

use kata_core::{AppMode, Game, RecordEntry, RecordLibrary, patch_comment_at_node, write_file_atomic, write_sgf_preserving_encoding};
use std::path::PathBuf;

use crate::controller::AppController;

#[derive(Debug, Default)]
pub struct RecordsControllerState {
    /// Override directory injected by headless tests; falls back to
    /// `config.records.dir` or `<data_dir>/records`.
    pub dir_override: Option<PathBuf>,
    pub entries: Vec<RecordEntry>,
    pub trash_entries: Vec<kata_core::TrashedRecordEntry>,
    pub active_name: Option<String>,
    /// `(mainline_sig, nodes.len())` captured when `active_name` was loaded or
    /// full-saved, so in-place `C[]` patching never writes the wrong node after
    /// structural tree edits.
    pub loaded_sig: Option<(String, usize)>,
    pub last_error: Option<String>,
}

impl AppController {
    /// Resolve the active records root without touching `~/.katrain` when
    /// tests inject `dir_override`.
    pub fn records_library(&self) -> RecordLibrary {
        if let Some(dir) = &self.records.dir_override {
            return RecordLibrary::new(dir.clone());
        }
        let configured = self.config.records.dir.trim();
        if !configured.is_empty() {
            return RecordLibrary::new(PathBuf::from(configured));
        }
        RecordLibrary::new(kata_engine::local::katrain_data_dir().join("records"))
    }

    pub(crate) fn refresh_records(&mut self) {
        let lib = self.records_library();
        if !lib.root.exists() {
            self.records.entries.clear();
            self.records.trash_entries.clear();
            self.records.last_error = None;
            return;
        }
        match lib.list() {
            Ok(entries) => {
                self.records.entries = entries;
                self.records.trash_entries = lib.list_trash().unwrap_or_default();
                self.records.last_error = None;
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(format!("读取棋谱库失败: {e}"));
            }
        }
    }

    pub(crate) fn open_record(&mut self, name: &str) {
        let lib = self.records_library();
        let safe_name = match lib.safe_record_name(name) {
            Ok(n) => n,
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(format!("打开棋谱失败: {e}"));
                return;
            }
        };
        // Ensure canonical containment inside library root (rejects symlink escapes).
        let path = lib.root.join(&safe_name);
        match (lib.root.canonicalize(), path.canonicalize()) {
            (Ok(canon_root), Ok(canon_path)) if canon_path.starts_with(&canon_root) => {}
            _ => {
                let msg = format!("棋谱不存在或越界：{safe_name}");
                self.records.last_error = Some(msg.clone());
                self.set_status(format!("打开棋谱失败: {msg}"));
                return;
            }
        }
        let tree = match kata_core::parse_game_file_with_default_ruleset(
            &path,
            self.config.game.ruleset(),
        ) {
            Ok(t) => t,
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(format!("解析棋谱失败: {e}"));
                return;
            }
        };
        match Game::from_tree(tree, Some(path.clone())) {
            Ok(game) => {
                let sig = (kata_core::mainline_sig(&game.tree), game.tree.nodes.len());
                // P0-3: switch `active_name` AFTER `start_game` so `cancel_coach()` flushes
                // the previous game's sidecar to the previous file, never to the newly opened one.
                self.start_game(game, Some(path), AppMode::Analyze);
                self.records.active_name = Some(safe_name.clone());
                self.records.loaded_sig = Some(sig);
                self.records.last_error = None;
                let fast = self.config.general.load_fast_analysis;
                let rewind = self.config.general.load_sgf_rewind;
                self.after_sgf_load_impl_pub(fast, rewind);
                self.set_status(format!("已打开棋谱：{safe_name}"));
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(format!("载入棋谱失败: {e}"));
            }
        }
    }

    pub(crate) fn save_current_to_records(&mut self, requested_name: Option<String>) {
        let lib = self.records_library();
        let raw_name = requested_name
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.records.active_name.clone())
            .unwrap_or_else(|| self.game.generate_filename());
        let name = if raw_name.ends_with(".sgf")
            || raw_name.ends_with(".ngf")
            || raw_name.ends_with(".gib")
            || raw_name.ends_with(".zgf")
        {
            raw_name
        } else {
            format!("{raw_name}.sgf")
        };
        let text = self.sgf_string();
        match lib.save(&name, &text, encoding_rs::UTF_8) {
            Ok(()) => {
                let sig = (
                    kata_core::mainline_sig(&self.game.tree),
                    self.game.tree.nodes.len(),
                );
                self.records.active_name = Some(name.clone());
                self.records.loaded_sig = Some(sig);
                self.game.sgf_filename = Some(lib.root.join(&name));
                self.records.last_error = None;
                self.refresh_records();
                self.set_status(format!("已保存至棋谱库：{name}"));
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(format!("保存棋谱失败: {e}"));
            }
        }
    }

    pub(crate) fn import_records(&mut self, sources: &[PathBuf]) {
        if sources.is_empty() {
            return;
        }
        let lib = self.records_library();
        match lib.import_files(sources) {
            Ok(imported) => {
                self.records.last_error = None;
                self.refresh_records();
                self.set_status(format!("已导入 {} 份棋谱", imported.len()));
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(format!("导入棋谱失败: {e}"));
            }
        }
    }

    pub(crate) fn rename_record(&mut self, old_name: &str, new_name: &str) {
        let lib = self.records_library();
        match lib.rename(old_name, new_name) {
            Ok(()) => {
                if self.records.active_name.as_deref() == Some(old_name) {
                    self.records.active_name = Some(new_name.to_string());
                    self.game.sgf_filename = Some(lib.root.join(new_name));
                }
                self.records.last_error = None;
                self.refresh_records();
                self.set_status(format!("已重命名为：{new_name}"));
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(format!("重命名失败: {e}"));
            }
        }
    }

    pub(crate) fn delete_record(&mut self, name: &str) {
        let lib = self.records_library();
        match lib.trash_delete(name) {
            Ok(_) => {
                let deleted_path = lib.root.join(name);
                if self.records.active_name.as_deref() == Some(name)
                    || self.game.sgf_filename.as_deref() == Some(deleted_path.as_path())
                {
                    self.records.active_name = None;
                    self.records.loaded_sig = None;
                    self.game.sgf_filename = None;
                }
                self.records.last_error = None;
                self.refresh_records();
                self.set_status(format!("已移入回收站：{name}"));
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(format!("删除棋谱失败: {e}"));
            }
        }
    }

    pub(crate) fn restore_trashed_record(&mut self, name: &str) {
        let lib = self.records_library();
        match lib.restore_from_trash(name) {
            Ok(restored) => {
                self.records.last_error = None;
                self.refresh_records();
                self.set_status(format!("已从回收站恢复：{restored}"));
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(format!("恢复棋谱失败: {e}"));
            }
        }
    }

    pub(crate) fn purge_trashed_record(&mut self, name: &str) {
        let lib = self.records_library();
        match lib.purge_trash_item(name) {
            Ok(()) => {
                self.records.last_error = None;
                self.refresh_records();
                self.set_status(format!("已彻底删除：{name}"));
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(format!("彻底删除失败: {e}"));
            }
        }
    }

    pub(crate) fn empty_records_trash(&mut self) {
        let lib = self.records_library();
        match lib.empty_trash() {
            Ok(removed) => {
                self.records.last_error = None;
                self.refresh_records();
                self.set_status(format!("已清空回收站（共删除 {removed} 份棋谱）"));
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(format!("清空回收站失败: {e}"));
            }
        }
    }

    pub(crate) fn set_record_note(&mut self, name: &str, note: &str) {
        let lib = self.records_library();
        match lib.set_note(name, note) {
            Ok(()) => {
                self.records.last_error = None;
                self.refresh_records();
                self.set_status("已更新棋谱备注");
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(format!("更新备注失败: {e}"));
            }
        }
    }

    pub(crate) fn set_record_players(&mut self, name: &str, black: &str, white: &str) {
        let lib = self.records_library();
        match lib.set_players(name, black, white) {
            Ok(()) => {
                self.records.last_error = None;
                self.refresh_records();
                self.set_status("已更新棋手信息");
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(format!("更新棋手失败: {e}"));
            }
        }
    }

    pub(crate) fn migrate_records_dir(&mut self, target_dir: &std::path::Path) {
        let old_root = self.records_library().root;
        let target_lib = RecordLibrary::new(target_dir.to_path_buf());
        match target_lib.migrate_dir(&old_root) {
            Ok(moved) => {
                self.config.records.dir = target_dir.to_string_lossy().into_owned();
                if self.records.dir_override.is_some() {
                    self.records.dir_override = Some(target_dir.to_path_buf());
                }
                if let Some(active) = &self.records.active_name
                    && !old_root.join(active).exists()
                    && target_dir.join(active).is_file()
                {
                    self.game.sgf_filename = Some(target_dir.join(active));
                }
                self.persist_config();
                self.records.last_error = None;
                self.refresh_records();
                self.set_status(format!("已迁移 {moved} 份棋谱至新目录"));
            }
            Err(e) => {
                self.records.last_error = Some(e.to_string());
                self.set_status(format!("迁移棋谱目录失败: {e}"));
            }
        }
    }

    /// Update current node's comment in memory, and if backed by an `.sgf`
    /// file in the active `RecordLibrary` whose structure still matches
    /// `loaded_sig`, patch `C[]` in place by preorder document index; after
    /// structural tree edits, fall back cleanly to a full atomic SGF save.
    pub(crate) fn save_comment_at_current(&mut self, comment: String) {
        let node = self.game.current;
        self.game.tree.node_mut(node).note = comment.clone();
        if let Some(active) = self.records.active_name.clone() {
            if !active.to_ascii_lowercase().ends_with(".sgf") {
                self.set_status("解说已更新（仅 SGF 棋谱支持写回文件）");
                return;
            }
            let lib = self.records_library();
            let cur_sig = (
                kata_core::mainline_sig(&self.game.tree),
                self.game.tree.nodes.len(),
            );
            let doc_idx = dfs_node_doc_index(&self.game.tree, node);
            if self.records.loaded_sig.as_ref() == Some(&cur_sig)
                && let Some(idx) = doc_idx
                && let Ok(rec) = lib.read(&active)
                && let Ok(patched) = patch_comment_at_node(&rec.text, idx, &comment)
            {
                let encoded = write_sgf_preserving_encoding(&patched, rec.encoding);
                if let Err(e) = write_file_atomic(&lib.root.join(&active), &encoded.bytes) {
                    self.set_status(format!("原位写入解说失败: {e}"));
                } else {
                    self.set_status("已原位保存解说词");
                }
                return;
            }
            let encoding = lib
                .read(&active)
                .map(|r| r.encoding)
                .unwrap_or(encoding_rs::UTF_8);
            match lib.save(&active, &self.sgf_string(), encoding) {
                Ok(()) => {
                    self.records.loaded_sig = Some(cur_sig);
                    self.set_status("树结构已变更，已全量保存解说词");
                }
                Err(e) => self.set_status(format!("保存解说失败: {e}")),
            }
        }
    }
}

/// Preorder DFS index matching `serialize_sgf` / `index_sgf_nodes` order.
fn dfs_node_doc_index(tree: &kata_core::GameTree, target: kata_core::NodeId) -> Option<usize> {
    let mut stack = vec![tree.root];
    let mut idx = 0usize;
    while let Some(nid) = stack.pop() {
        if nid == target {
            return Some(idx);
        }
        idx += 1;
        for &cid in tree.node(nid).children.iter().rev() {
            stack.push(cid);
        }
    }
    None
}
