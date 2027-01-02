//! Game state machine.
//! Synced-Upstream-Commit: c1dbd286c68737621d3b325fb07dd3bb5dc8d372

use std::collections::HashMap;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use crate::analysis::format_score;
use crate::board::BoardState;
use crate::config::TrainerConfig;
use crate::error::CoreError;
use crate::i18n::{Lang, tr};
use crate::sgf::SgfSaveOptions;
use crate::tree::{BranchTrash, GameTree, NodeId};
use crate::types::{BoardSize, Color, Coord, Move, PlayerInfo, RegionOfInterest, Ruleset};

mod comment;

pub(crate) use comment::node_comment;

/// Maximum number of cached board snapshots kept on `Game::board_cache`.
const MAX_BOARD_CACHE: usize = 256;

/// 进程内单调递增的对局代号来源：每次构造 `Game`（及退出试下）都取一个
/// 新值，保证 `game_gen` 跨实例唯一。
static GAME_GEN_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 试下（draft）模式的整局快照：退出时原样恢复，草稿期间的一切树操作
/// 都不会泄漏到正式棋局。
#[derive(Debug, Clone)]
pub(crate) struct DraftSnapshot {
    tree: GameTree,
    current: NodeId,
    board: BoardState,
    board_cache: HashMap<NodeId, BoardState>,
}

/// 试下模式起点与实战/AI 推荐的只读对比信息。
#[derive(Debug, Clone, PartialEq)]
pub struct DraftOriginInfo {
    pub origin_depth: usize,
    pub actual_move_gtp: Option<String>,
    pub actual_score_lead: Option<f64>,
    pub actual_winrate: Option<f64>,
    pub ai_best_score_lead: Option<f64>,
    pub ai_best_gtp: Option<String>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct GameCommentOptions {
    pub sgf: bool,
    pub teach: bool,
    pub details: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GameMetadataUpdate {
    pub black_name: String,
    pub black_rank: String,
    pub white_name: String,
    pub white_rank: String,
    pub game_name: String,
    pub event: String,
    pub date: String,
    pub place: String,
    pub result: String,
    pub komi: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MistakeNavigation {
    Previous,
    Next,
}

#[derive(Debug, Clone)]
pub struct Game {
    pub tree: GameTree,
    pub current: NodeId,
    pub board: BoardState,
    /// O(1) board snapshots for wheel navigation / graph clicks: populated
    /// by `play` / `set_current_node`, invalidated wholesale whenever the
    /// tree is mutated (AE clears, branch deletes, insert-mode tail copies).
    pub board_cache: HashMap<NodeId, BoardState>,
    board_cache_lru: HashMap<NodeId, u64>,
    board_cache_tick: u64,
    pub game_id: String,
    pub sgf_filename: Option<PathBuf>,
    pub insert_mode: bool,
    pub insert_after: Option<NodeId>,
    pub region_of_interest: Option<RegionOfInterest>,
    pub external_game: bool,
    pub main_time_used: f64,
    pub players: [PlayerInfo; 2],
    /// 跨实例唯一的对局代号（构造与退出试下时都从全局计数器取新值）。
    pub game_gen: u64,
    /// 结构性树变更代号：`play`/`sync_branch`/`prune_branch`/`delete_branch`/
    /// `delete_branch_undoable`/`restore_branch`/`toggle_insert_mode`（退出且
    /// 发生拷贝时）等改动树结构后自增。[`BranchTrash`] 恢复用它做精确
    /// `+1` 校验。
    pub tree_gen: u64,
    /// 试下模式快照（不在试下时为 `None`）。
    draft: Option<Box<DraftSnapshot>>,
}

impl Game {
    pub fn new(board_size: BoardSize, komi: f64, ruleset: Ruleset, handicap: u8) -> Self {
        let mut tree = GameTree::new(board_size, komi, ruleset);
        if handicap >= 2 {
            tree.place_handicap_stones(handicap);
        }
        let root = tree.root;
        let mut game = Self {
            board: BoardState::new(board_size),
            tree,
            current: root,
            game_id: chrono::Local::now().format("%Y-%m-%d %H %M %S").to_string(),
            sgf_filename: None,
            insert_mode: false,
            insert_after: None,
            region_of_interest: None,
            external_game: false,
            main_time_used: 0.0,
            board_cache: HashMap::new(),
            board_cache_lru: HashMap::new(),
            board_cache_tick: 0,
            players: [
                PlayerInfo::human(Color::Black),
                PlayerInfo::human(Color::White),
            ],
            game_gen: GAME_GEN_COUNTER.fetch_add(1, Ordering::Relaxed) + 1,
            tree_gen: 0,
            draft: None,
        };
        let _ = game.board.rebuild_from_path(&game.tree, root);
        game.board_cache.insert(root, game.board.clone());
        game.touch_board_cache(root);
        game
    }

    /// Build a game from a parsed tree (`BaseGame.__init__` with `move_tree`),
    /// including the handicap fallback for Fox-style SGFs and shortcut
    /// restoration from `KTSID`/`KTSF`.
    pub fn from_tree(mut tree: GameTree, sgf_filename: Option<PathBuf>) -> Result<Self, CoreError> {
        // recognize "LanKe" as our own saves
        let external_game = !tree
            .node(tree.root)
            .get_property("AP")
            .is_some_and(|ap| ap.contains("LanKe"));
        let handicap = tree
            .node(tree.root)
            .get_property("HA")
            .and_then(|ha| ha.trim().parse::<u8>().ok())
            .unwrap_or(0);
        // handicap fallback: SGF claims a handicap but has no stones and the
        // main line does not start with the right number of black moves
        let mut num_starting_moves_black = 0usize;
        let mut node = tree.root;
        while !tree.node(node).children.is_empty() {
            node = tree.node(node).children[0];
            if tree.node(node).player() == Some(Color::Black) {
                num_starting_moves_black += 1;
            } else {
                break;
            }
        }
        let first_child_has_placements = tree
            .node(tree.root)
            .children
            .first()
            .is_some_and(|&c| !tree.node(c).placements.is_empty());
        if handicap >= 2
            && tree.node(tree.root).placements.is_empty()
            && num_starting_moves_black != handicap as usize
            && !first_child_has_placements
        {
            tree.place_handicap_stones(handicap);
        }
        // restore shortcuts from KTSID/KTSF (upstream keys the map by the raw
        // string value, so non-numeric ids work too)
        let nodes = tree.nodes_in_tree();
        let shortcut_ids: HashMap<String, NodeId> = nodes
            .iter()
            .filter_map(|&n| {
                tree.node(n)
                    .get_property("KTSID")
                    .map(|v| (v.trim().to_string(), n))
            })
            .collect();
        for &n in &nodes {
            if let Some(sid) = tree.node(n).get_property("KTSF").map(str::trim)
                && let Some(&from) = shortcut_ids.get(sid)
            {
                tree.add_shortcut(from, n);
            }
        }
        let root = tree.root;
        let board_size = tree.board_size;
        let mut game = Self {
            board: BoardState::new(board_size),
            tree,
            current: root,
            game_id: chrono::Local::now().format("%Y-%m-%d %H %M %S").to_string(),
            sgf_filename,
            insert_mode: false,
            insert_after: None,
            region_of_interest: None,
            external_game,
            main_time_used: 0.0,
            board_cache: HashMap::new(),
            board_cache_lru: HashMap::new(),
            board_cache_tick: 0,
            players: [
                PlayerInfo::human(Color::Black),
                PlayerInfo::human(Color::White),
            ],
            game_gen: GAME_GEN_COUNTER.fetch_add(1, Ordering::Relaxed) + 1,
            tree_gen: 0,
            draft: None,
        };
        game.board.rebuild_from_path(&game.tree, root)?;
        game.board_cache.insert(root, game.board.clone());
        game.touch_board_cache(root);
        Ok(game)
    }

    fn touch_board_cache(&mut self, id: NodeId) {
        self.board_cache_tick = self.board_cache_tick.wrapping_add(1);
        self.board_cache_lru.insert(id, self.board_cache_tick);
    }

    /// Drop all cached board snapshots (call after structural tree mutations
    /// such as branch deletion or insert-mode tail copies).
    pub fn invalidate_board_cache(&mut self) {
        self.board_cache.clear();
        self.board_cache_lru.clear();
        self.board_cache.insert(self.current, self.board.clone());
        self.touch_board_cache(self.current);
    }

    fn cache_board_snapshot(&mut self, id: NodeId, board: &BoardState) {
        if self.board_cache.len() >= MAX_BOARD_CACHE && !self.board_cache.contains_key(&id) {
            let root = self.tree.root;
            let current = self.current;
            let mut evictable: Vec<(NodeId, u64)> = self
                .board_cache
                .keys()
                .copied()
                .filter(|&k| k != root && k != current)
                .map(|k| (k, self.board_cache_lru.get(&k).copied().unwrap_or(0)))
                .collect();
            let evict_count = (MAX_BOARD_CACHE / 2).min(evictable.len());
            if evict_count > 0 {
                evictable.select_nth_unstable_by_key(evict_count - 1, |&(_, t)| t);
                for (k, _) in &evictable[..evict_count] {
                    self.board_cache.remove(k);
                    self.board_cache_lru.remove(k);
                }
            }
        }
        self.board_cache.insert(id, board.clone());
        self.touch_board_cache(id);
    }

    pub fn player_info(&self, color: Color) -> &PlayerInfo {
        &self.players[color.index()]
    }

    pub fn player_info_mut(&mut self, color: Color) -> &mut PlayerInfo {
        &mut self.players[color.index()]
    }

    pub fn next_player(&self) -> Color {
        self.tree.next_player(self.current)
    }

    pub fn play(&mut self, mv: Move, ignore_ko: bool) -> Result<NodeId, CoreError> {
        self.board.play_move(mv, &self.tree.ruleset, ignore_ko)?;
        let child = self.tree.play_child(self.current, mv);
        let child_has_setup = !self.tree.node(child).placements.is_empty()
            || !self.tree.node(child).clear_placements.is_empty();
        if child_has_setup {
            // placements/AE change the board beyond the played move: the
            // incrementally-updated board (and any cached snapshot for this
            // child) would be stale — rebuild from scratch instead
            let _ = self.board.rebuild_from_path(&self.tree, child);
            self.board_cache.remove(&child);
            self.board_cache_lru.remove(&child);
        }
        let snap = self.board.clone();
        self.cache_board_snapshot(child, &snap);
        self.current = child;
        self.tree_gen += 1;
        Ok(child)
    }

    /// Jump to a node, rebuilding the board. Blocked while inserting moves.
    /// Repeated visits are served from the snapshot cache in O(1).
    pub fn set_current_node(&mut self, id: NodeId) -> Result<(), CoreError> {
        if self.insert_mode {
            return Err(CoreError::IllegalMove(tr(
                Lang::default(),
                "finish inserting before navigating",
            )));
        }
        if !self.board_cache.contains_key(&self.current) {
            let snap = self.board.clone();
            self.cache_board_snapshot(self.current, &snap);
        }
        if let Some(cached) = self.board_cache.get(&id).cloned() {
            self.touch_board_cache(id);
            self.current = id;
            self.board = cached;
            return Ok(());
        }
        // rebuild into a scratch board and commit only on success so a failed
        // replay never leaves a half-mutated state
        let mut rebuilt = BoardState::new(self.tree.board_size);
        let result = rebuilt.rebuild_from_path(&self.tree, id);
        if result.is_ok() {
            self.current = id;
            self.board = rebuilt;
            let snap = self.board.clone();
            self.cache_board_snapshot(id, &snap);
        }
        result
    }

    fn set_current_node_inner(&mut self, id: NodeId) {
        if id != self.current {
            let _ = self.set_current_node(id);
        }
    }

    /// Undo `n_times` moves (following shortcuts). In insert mode, undo
    /// deletes the last inserted node instead (`Game.undo` override).
    pub fn undo(&mut self, n_times: usize) {
        if self.insert_mode {
            let cn = self.current;
            if n_times == 1
                && let Some(insert_after) = self.insert_after
            {
                let original_path: HashSet<NodeId> = self
                    .tree
                    .nodes_from_root(insert_after)
                    .into_iter()
                    .collect();
                if !original_path.contains(&cn)
                    && let Some(parent) = self.tree.node(cn).parent
                {
                    self.tree.node_mut(parent).children.retain(|&c| c != cn);
                    self.current = parent;
                    let _ = self.board.rebuild_from_path(&self.tree, parent);
                    self.invalidate_board_cache();
                    self.tree_gen += 1;
                }
            }
            return;
        }
        let mut cn = self.current;
        for _ in 0..n_times {
            let node = self.tree.node(cn);
            if let Some(from) = node.shortcut_from {
                cn = from;
            } else if let Some(parent) = node.parent {
                cn = parent;
            } else {
                break; // root
            }
        }
        self.set_current_node_inner(cn);
    }

    /// Redo `n_times` moves along the main line, jumping over shortcuts.
    pub fn redo(&mut self, n_times: usize) {
        if self.insert_mode {
            return;
        }
        let mut cn = self.current;
        for _ in 0..n_times {
            if self.tree.node(cn).children.is_empty() {
                break; // at a leaf: nothing left to redo (upstream `redo` stops)
            }
            let mut child = self.tree.ordered_children(cn)[0];
            if let Some(&(target, _)) = self
                .tree
                .node(cn)
                .shortcuts_to
                .iter()
                .find(|(_, v)| *v == child)
            {
                child = target;
            }
            cn = child;
        }
        self.set_current_node_inner(cn);
    }

    /// Undo until the nearest branching point below the current node.
    pub fn undo_to_branch(&mut self) {
        let mut cn = self.current;
        loop {
            let node = self.tree.node(cn);
            let next = if let Some(from) = node.shortcut_from {
                from
            } else if let Some(parent) = node.parent {
                parent
            } else {
                break;
            };
            cn = next;
            if self.tree.node(cn).children.len() > 1 {
                break;
            }
        }
        self.set_current_node_inner(cn);
    }

    /// Undo back to where the current line split off the main branch.
    pub fn undo_to_main_branch(&mut self) {
        let mut cn = self.current;
        let mut last_branching = cn;
        loop {
            let previous_cn = cn;
            let node = self.tree.node(cn);
            if let Some(from) = node.shortcut_from {
                cn = from;
            } else if let Some(parent) = node.parent {
                cn = parent;
            } else {
                break;
            }
            if !self.tree.node(cn).children.is_empty()
                && self.tree.ordered_children(cn)[0] != previous_cn
            {
                last_branching = cn;
            }
        }
        self.set_current_node_inner(last_branching);
    }

    /// Prune every branch except the one ending at `node_id`, then move
    /// there (port of `MoveTree.prune_branch`, movetree.py:88-96).
    /// Blocked while inserting moves.
    pub fn prune_branch(&mut self, node_id: NodeId) -> bool {
        if self.insert_mode {
            return false;
        }
        if !self.tree.prune_branch(node_id) {
            return false;
        }
        self.current = node_id;
        let _ = self.board.rebuild_from_path(&self.tree, node_id);
        self.invalidate_board_cache();
        self.tree_gen += 1;
        true
    }

    /// Delete the branch at `id` and its whole subtree (port of
    /// `MoveTree.delete_selected_node`, movetree.py:73-86). Returns the
    /// parent the caller should treat as the new anchor; the current node
    /// moves there when it was inside the deleted subtree — shortcut targets
    /// included, since deleting them removes the entire collapsed `via`
    /// path (see [`GameTree::delete_branch_plan`]).
    pub fn delete_branch(&mut self, id: NodeId) -> Option<NodeId> {
        let (subtree, _, parent) = self.tree.delete_branch_plan(id)?;
        let current_was_deleted = subtree.contains(&self.current);
        self.tree.delete_branch(id)?;
        if current_was_deleted {
            self.current = parent;
            let _ = self.board.rebuild_from_path(&self.tree, parent);
        }
        self.invalidate_board_cache();
        self.tree_gen += 1;
        Some(parent)
    }

    /// 可恢复的分支删除：先快照整树与当前节点，再按 [`Game::delete_branch`]
    /// 的语义剪除（含 shortcut 特例）。产出 [`BranchTrash`] 供
    /// [`Game::restore_branch`] 精确撤销；返回 `None` 的条件与
    /// `delete_branch` 一致（root/越界）。
    pub fn delete_branch_undoable(&mut self, id: NodeId) -> Option<BranchTrash> {
        let (subtree, detach, parent) = self.tree.delete_branch_plan(id)?;
        let child_index = self
            .tree
            .node(parent)
            .children
            .iter()
            .position(|&c| c == detach)?;
        let trash = BranchTrash {
            tree_gen: self.tree_gen,
            tree_snapshot: self.tree.clone(),
            parent,
            child_index,
            branch_root: id,
            current_before: self.current,
        };
        let current_was_deleted = subtree.contains(&self.current);
        self.tree.delete_branch(id)?;
        if current_was_deleted {
            self.current = parent;
            let _ = self.board.rebuild_from_path(&self.tree, parent);
        }
        self.invalidate_board_cache();
        // 快照之后再自增：trash 记录的是删除前的代号
        self.tree_gen += 1;
        Some(trash)
    }

    /// 撤销 [`Game::delete_branch_undoable`]：整树恢复快照、当前节点与
    /// 盘面回到删除前。要求 `trash.parent` 仍在当前树内，且当前
    /// `tree_gen` 恰为 `trash.tree_gen + 1`——中间发生过任何其他结构性
    /// 变更（或把 trash 贴到另一局）都会拒绝，防止错贴污染。成功返回
    /// 被删分支的根节点。
    pub fn restore_branch(&mut self, trash: BranchTrash) -> Result<NodeId, CoreError> {
        if trash.parent.0 >= self.tree.nodes.len() {
            return Err(CoreError::IllegalMove(format!(
                "branch trash stale (parent {} out of range)",
                trash.parent.0
            )));
        }
        if self.tree_gen != trash.tree_gen + 1 {
            return Err(CoreError::IllegalMove(
                "branch trash stale (tree generation mismatch)".into(),
            ));
        }
        self.tree = trash.tree_snapshot;
        self.current = trash.current_before;
        let current = self.current;
        self.board = BoardState::new(self.tree.board_size);
        self.board.rebuild_from_path(&self.tree, current)?;
        self.board_cache.clear();
        self.board_cache_lru.clear();
        self.board_cache.insert(current, self.board.clone());
        self.touch_board_cache(current);
        self.tree_gen += 1;
        Ok(trash.branch_root)
    }

    /// Play a list of moves from the ROOT, reusing existing children when the
    /// move matches (`game.py:225-230`). Called at high frequency by
    /// contribute games, so the board is rebuilt once at the end instead of
    /// being updated move by move.
    ///
    /// The whole line is validated on a scratch board first (upstream
    /// replays through `_calculate_groups`, which raises on illegal moves):
    /// on the first illegal move an error is returned and neither the tree
    /// nor the game state is touched. Blocked while inserting moves.
    pub fn sync_branch(&mut self, moves: &[Move]) -> Result<NodeId, CoreError> {
        if self.insert_mode {
            return Err(CoreError::IllegalMove(tr(
                Lang::default(),
                "finish inserting before navigating",
            )));
        }
        // validate first, mutate after: replay the full line (root setup
        // stones included) so a failure never leaves a half-synced tree
        let mut probe = BoardState::new(self.tree.board_size);
        probe.rebuild_from_path(&self.tree, self.tree.root)?;
        for &mv in moves {
            probe.play_move(mv, &self.tree.ruleset, true)?;
        }
        let mut node = self.tree.root;
        for &mv in moves {
            node = self.tree.play_child(node, mv);
        }
        self.current = node;
        self.board = probe;
        self.invalidate_board_cache();
        self.tree_gen += 1;
        Ok(node)
    }

    /// 进入试下（draft）模式：整树、当前节点、盘面与快照缓存全部存档。
    /// 已在试下或处于插入模式时 Err。试下期间 play/导航照常（改的是
    /// 草稿树），退出时原样恢复、零污染。
    pub fn enter_draft(&mut self) -> Result<(), CoreError> {
        if self.draft.is_some() {
            return Err(CoreError::IllegalMove("already in draft mode".into()));
        }
        if self.insert_mode {
            return Err(CoreError::IllegalMove(
                "cannot enter draft mode while inserting moves".into(),
            ));
        }
        let mut minimal_cache = HashMap::new();
        minimal_cache.insert(self.current, self.board.clone());
        self.draft = Some(Box::new(DraftSnapshot {
            tree: self.tree.clone(),
            current: self.current,
            board: self.board.clone(),
            board_cache: minimal_cache,
        }));
        Ok(())
    }

    /// 退出试下模式：完整恢复快照（tree/current/board/board_cache），
    /// `game_gen` 从全局计数器取新的唯一值（试下期间的对局痕迹彻底翻篇），
    /// `tree_gen += 1`（结构上等价于一次树替换）。不在试下时 Err。
    pub fn exit_draft(&mut self) -> Result<(), CoreError> {
        let Some(boxed) = self.draft.take() else {
            return Err(CoreError::IllegalMove("not in draft mode".into()));
        };
        let draft = *boxed;
        self.tree = draft.tree;
        self.current = draft.current;
        self.board = draft.board;
        self.board_cache = draft.board_cache;
        self.board_cache_lru.clear();
        self.touch_board_cache(self.current);
        self.game_gen = GAME_GEN_COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
        self.tree_gen += 1;
        Ok(())
    }

    /// 是否处于试下模式。
    pub fn is_in_draft(&self) -> bool {
        self.draft.is_some()
    }

    /// 获取试下模式起点的实战与 AI 推荐对比信息（不在试下时为 `None`）。
    pub fn draft_origin_info(&self) -> Option<DraftOriginInfo> {
        let snap = self.draft.as_ref()?;
        let origin = snap.current;
        let origin_node = snap.tree.node(origin);
        let first_child = origin_node
            .children
            .first()
            .map(|&cid| snap.tree.node(cid));
        let actual_move_gtp = first_child
            .and_then(|n| n.primary_move())
            .map(|m| m.to_gtp());
        let actual_node = first_child
            .filter(|n| n.analysis.score().is_some() || n.analysis.winrate().is_some())
            .unwrap_or(origin_node);
        let best = snap.tree.candidate_moves(origin).into_iter().next();
        Some(DraftOriginInfo {
            origin_depth: origin_node.depth,
            actual_move_gtp,
            actual_score_lead: actual_node.analysis.score(),
            actual_winrate: actual_node.analysis.winrate(),
            ai_best_score_lead: best.as_ref().map(|c| c.info.score_lead),
            ai_best_gtp: best.map(|c| c.info.move_gtp),
        })
    }

    /// Navigate to the previous/next mistake (>= `threshold` points lost),
    /// skipping AI moves. Mirrors upstream `undo/redo(stop_on_mistake=...)`.
    pub fn find_mistake(&mut self, dir: MistakeNavigation, threshold: f64) -> bool {
        if self.insert_mode {
            return false;
        }
        let is_player_checked = |game: &Game, node: NodeId| -> bool {
            game.tree
                .node(node)
                .player()
                .is_none_or(|p| !game.player_info(p).is_ai())
        };
        match dir {
            MistakeNavigation::Previous => {
                let mut cn = self.current;
                loop {
                    let pl = self.tree.points_lost(cn);
                    if let Some(pl) = pl
                        && pl >= threshold
                        && is_player_checked(self, cn)
                    {
                        let parent = self.tree.node(cn).parent.unwrap_or(cn);
                        self.set_current_node_inner(parent);
                        return true;
                    }
                    let node = self.tree.node(cn);
                    if let Some(from) = node.shortcut_from {
                        cn = from;
                    } else if let Some(parent) = node.parent {
                        cn = parent;
                    } else {
                        return false;
                    }
                }
            }
            MistakeNavigation::Next => {
                let mut cn = self.current;
                let mut move_index = 0usize;
                loop {
                    if self.tree.node(cn).children.is_empty() {
                        return false;
                    }
                    let mut child = self.tree.ordered_children(cn)[0];
                    if let Some(&(target, _)) = self
                        .tree
                        .node(cn)
                        .shortcuts_to
                        .iter()
                        .find(|(_, v)| *v == child)
                    {
                        child = target;
                    }
                    cn = child;
                    // upstream quirk: the first advance is never checked
                    if move_index > 0
                        && let Some(pl) = self.tree.points_lost(cn)
                        && pl >= threshold
                        && is_player_checked(self, cn)
                    {
                        let parent = self.tree.node(cn).parent.unwrap_or(cn);
                        self.set_current_node_inner(parent);
                        return true;
                    }
                    move_index += 1;
                }
            }
        }
    }

    /// Toggle insert mode; on exit, copies the remaining main line after the
    /// insertion point onto the current line (`game.py:499-546`).
    /// Returns `Some(num_copied)` when leaving insert mode.
    pub fn toggle_insert_mode(&mut self) -> Result<Option<usize>, CoreError> {
        let mode = !self.insert_mode;
        if mode == self.insert_mode {
            return Ok(None);
        }
        self.insert_mode = mode;
        if mode {
            let children = self.tree.ordered_children(self.current);
            if children.is_empty() {
                self.insert_mode = false;
                return Ok(None);
            }
            self.insert_after = Some(children[0]);
            Ok(None)
        } else {
            let Some(insert_after) = self.insert_after else {
                return Ok(Some(0));
            };
            let insert_parent = self.tree.node(insert_after).parent;
            if insert_parent != Some(self.current) {
                let above_insertion_root: HashSet<NodeId> = insert_parent
                    .map(|p| self.tree.nodes_from_root(p).into_iter().collect())
                    .unwrap_or_default();
                let already_inserted: Vec<Move> = self
                    .tree
                    .nodes_from_root(self.current)
                    .into_iter()
                    .filter(|&n| !above_insertion_root.contains(&n))
                    .filter_map(|n| self.tree.node(n).primary_move())
                    .collect();
                let mut copy_from = insert_after;
                let mut copy_to = self.current;
                let mut num_copied = 0usize;
                loop {
                    let node = self.tree.node(copy_from);
                    // upstream deepcopies ALL properties (game.py:528-531),
                    // so AB/AW setup survives the copy as both properties and
                    // placements (already parsed in the same expanded form)
                    let moves: Vec<Move> = node.moves.clone();
                    let properties = node.properties.clone();
                    let placements: Vec<Move> = node.placements.clone();
                    let clear_placements: Vec<Coord> = node.clear_placements.clone();
                    let has_setup = !placements.is_empty() || !clear_placements.is_empty();
                    let mut stop = false;
                    // setup stones apply to the incremental board before the
                    // node's moves (upstream validates move_with_placements);
                    // an illegal placement stops the copy like an illegal
                    // move. AE clears are replayed on the live board so later
                    // moves validate against the edited position.
                    for pm in &placements {
                        if self.board.play_move(*pm, &self.tree.ruleset, true).is_err() {
                            stop = true;
                            break;
                        }
                    }
                    if !stop
                        && !clear_placements.is_empty()
                        && self
                            .board
                            .clear_coords(&clear_placements, &self.tree.ruleset)
                            .is_err()
                    {
                        stop = true;
                    }
                    if !stop {
                        // moves already inserted earlier in this session are
                        // on the board; the node's setup semantics still
                        // apply around them
                        let to_copy: Vec<Move> = moves
                            .iter()
                            .copied()
                            .filter(|m| !already_inserted.contains(m))
                            .collect();
                        if to_copy.is_empty() {
                            // pure setup node (or every move was already
                            // inserted): the placement/clear semantics must
                            // still be written into the tree
                            if has_setup {
                                let id = NodeId(self.tree.nodes.len());
                                let depth = self.tree.node(copy_to).depth + 1;
                                let mut child =
                                    crate::tree::GameNode::new(id, Some(copy_to), depth);
                                // stale move properties of skipped moves do
                                // not belong on a setup-only node
                                let mut props = properties.clone();
                                for key in ["B", "W"] {
                                    props.remove(key);
                                }
                                child.properties = props;
                                child.placements = placements.clone();
                                child.clear_placements = clear_placements.clone();
                                self.tree.nodes.push(child);
                                self.tree.node_mut(copy_to).children.push(id);
                                copy_to = id;
                                num_copied += 1;
                            }
                        } else {
                            // multi-move nodes: only the first copied child
                            // carries the setup; the others are stripped of
                            // AB/AW/AE and the source's stale move properties
                            let mut first = true;
                            for m in to_copy {
                                // this inserts (illegal move = stop, like
                                // upstream)
                                if self.board.play_move(m, &self.tree.ruleset, true).is_err() {
                                    stop = true;
                                    break;
                                }
                                let id = NodeId(self.tree.nodes.len());
                                let depth = self.tree.node(copy_to).depth + 1;
                                let mut child =
                                    crate::tree::GameNode::new(id, Some(copy_to), depth);
                                child.properties = if first {
                                    properties.clone()
                                } else {
                                    let mut stripped = properties.clone();
                                    for key in ["AB", "AW", "AE", "B", "W"] {
                                        stripped.remove(key);
                                    }
                                    stripped
                                };
                                if first {
                                    child.placements = placements.clone();
                                    child.clear_placements = clear_placements.clone();
                                }
                                child.moves.push(m);
                                child.set_property(
                                    m.player.as_str(),
                                    m.to_sgf(self.tree.board_size),
                                );
                                self.tree.nodes.push(child);
                                self.tree.node_mut(copy_to).children.push(id);
                                copy_to = id;
                                num_copied += 1;
                                first = false;
                            }
                        }
                    }
                    if stop {
                        break;
                    }
                    let children = self.tree.ordered_children(copy_from);
                    if children.is_empty() {
                        break;
                    }
                    copy_from = children[0];
                }
                // recompute the board from the (possibly extended) path
                let _ = self.board.rebuild_from_path(&self.tree, self.current);
                self.insert_after = None;
                self.invalidate_board_cache();
                // 退出插入模式且发生了主线尾段的拷贝：树结构变了
                self.tree_gen += 1;
                Ok(Some(num_copied))
            } else {
                self.insert_after = None;
                self.invalidate_board_cache();
                Ok(Some(0))
            }
        }
    }

    pub fn set_region_of_interest(&mut self, x1: u8, x2: u8, y1: u8, y2: u8) {
        self.region_of_interest =
            RegionOfInterest::normalized(x1, x2, y1, y2, self.tree.board_size);
    }

    /// Japanese-style ownership scoring (`game.py:326-375`).
    pub fn manual_score(&self) -> Option<String> {
        self.manual_score_with_lang(Lang::default())
    }

    pub fn manual_score_with_lang(&self, lang: Lang) -> Option<String> {
        let current = self.tree.node(self.current);
        let parent = current.parent;
        let ownership = current.analysis.ownership.as_ref();
        let is_japanese = matches!(self.tree.ruleset, Ruleset::Japanese);
        let parent_ownership = parent.and_then(|p| self.tree.node(p).analysis.ownership.as_ref());
        // upstream game.py:326: missing ownership / non-japanese / no parent
        // ownership all fall back to the rounded score estimate with a "?"
        let (ownership, parent_ownership) = match (ownership, parent_ownership) {
            (Some(o), Some(p)) if is_japanese => (o, p),
            _ => {
                let score = current.analysis.score()?;
                return Some(format!(
                    "{}?",
                    format_score(round_half_even(score * 2.0) / 2.0, lang)
                ));
            }
        };
        let sx = self.tree.board_size.x as usize;
        let sy = self.tree.board_size.y as usize;
        let mean_ownership: Vec<f32> = ownership
            .iter()
            .zip(parent_ownership.iter())
            .map(|(&c, &p)| (c + p) / 2.0)
            .collect();
        let grid = crate::analysis::var_to_grid(&mean_ownership, self.tree.board_size);
        let mut stones = std::collections::HashMap::new();
        for m in self.board.stones() {
            if let Some(c) = m.coords {
                stones.insert(c, m.player);
            }
        }
        let lo = 0.15f32;
        let hi = 0.85f32;
        let max_unknown = 10usize;
        let max_dame = 4 * (sx + sy);
        let mut num_sq = [0usize; 5]; // index = value + 2 for -2..=2
        let mut num_unkn = 0usize;
        for (y, row) in grid.iter().enumerate() {
            for (x, &owner) in row.iter().enumerate() {
                let coord = crate::types::Coord::new(x as u8, y as u8);
                let player = stones.get(&coord).copied();
                let value: Option<f64> = if (player == Some(Color::Black) && owner > hi)
                    || (player == Some(Color::White) && owner < -hi)
                    || owner.abs() < lo
                {
                    Some(0.0) // dame or own stones
                } else if player.is_none() && owner.abs() >= hi {
                    Some(round_half_even(owner as f64)) // surrounded empty intersection
                } else if (player == Some(Color::Black) && owner < -hi)
                    || (player == Some(Color::White) && owner > hi)
                {
                    Some(2.0 * round_half_even(owner as f64)) // captured stone
                } else {
                    None // unknown
                };
                match value {
                    Some(v) => num_sq[(v as i64 + 2) as usize] += 1,
                    None => num_unkn += 1,
                }
            }
        }
        let prisoners_w = self.board.prisoners_white;
        let prisoners_b = self.board.prisoners_black;
        // upstream game.py:368: sum(t * n) = 2*(dead B - dead W counted as
        // ±2) + (territory ±1) — dead stones count double against the owner
        let score = 2.0 * (num_sq[4] as f64 - num_sq[0] as f64)
            + (num_sq[3] as f64 - num_sq[1] as f64)
            + prisoners_w as f64
            - prisoners_b as f64
            - self.tree.komi;
        if num_unkn > max_unknown || num_sq[2].saturating_sub(stones.len()) > max_dame {
            return None;
        }
        Some(format_score(score, lang))
    }

    /// End result from an explicit end state or two consecutive passes.
    pub fn end_result(&self) -> Option<String> {
        self.end_result_with_lang(Lang::default())
    }

    pub fn end_result_with_lang(&self, lang: Lang) -> Option<String> {
        let current = self.tree.node(self.current);
        if let Some(state) = &current.end_state {
            return Some(state.clone());
        }
        if let Some(parent) = current.parent
            && current.is_pass()
            && self.tree.node(parent).is_pass()
        {
            return Some(
                self.manual_score_with_lang(lang)
                    .unwrap_or(tr(lang, "board-game-end")),
            );
        }
        None
    }

    pub fn resign(&mut self, player: Color) {
        let winner = player.opponent();
        self.tree.node_mut(self.current).end_state = Some(format!("{}+R", winner.as_str()));
    }

    /// Update full SGF root metadata (`PB/BR/PW/WR/GN/EV/DT/PC/RE/KM`).
    /// Returns `true` when `komi` changed (in which case all node analyses
    /// are cleared because existing evaluations are invalidated).
    pub fn update_metadata(&mut self, meta: &GameMetadataUpdate) -> bool {
        fn set_or_remove(node: &mut crate::tree::GameNode, key: &str, value: &str) {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                node.properties.remove(key);
            } else {
                node.set_property(key, trimmed);
            }
        }
        let root_id = self.tree.root;
        let komi_changed = (self.tree.komi - meta.komi).abs() > 1e-6;
        {
            let root = self.tree.node_mut(root_id);
            set_or_remove(root, "PB", &meta.black_name);
            set_or_remove(root, "BR", &meta.black_rank);
            set_or_remove(root, "PW", &meta.white_name);
            set_or_remove(root, "WR", &meta.white_rank);
            set_or_remove(root, "GN", &meta.game_name);
            set_or_remove(root, "EV", &meta.event);
            set_or_remove(root, "DT", &meta.date);
            set_or_remove(root, "PC", &meta.place);
            set_or_remove(root, "RE", &meta.result);
            root.set_property("KM", format!("{}", meta.komi));
        }
        self.players[Color::Black.index()].name = meta.black_name.trim().to_string();
        self.players[Color::Black.index()].sgf_rank = {
            let r = meta.black_rank.trim();
            (!r.is_empty()).then(|| r.to_string())
        };
        self.players[Color::White.index()].name = meta.white_name.trim().to_string();
        self.players[Color::White.index()].sgf_rank = {
            let r = meta.white_rank.trim();
            (!r.is_empty()).then(|| r.to_string())
        };
        if komi_changed {
            self.tree.komi = meta.komi;
            for node in &mut self.tree.nodes {
                node.analysis = crate::analysis::AnalysisData::default();
                node.analysis_visits_requested = 0;
            }
        }
        self.tree_gen += 1;
        komi_changed
    }

    fn clear_subtree_analysis(&mut self, start: NodeId) {
        let mut stack = vec![start];
        while let Some(nid) = stack.pop() {
            let node = self.tree.node_mut(nid);
            node.analysis = crate::analysis::AnalysisData::default();
            node.analysis_visits_requested = 0;
            for &child in &node.children {
                stack.push(child);
            }
        }
    }

    fn remove_prop_value(node: &mut crate::tree::GameNode, key: &str, value: &str) {
        if let Some(vals) = node.properties.get_mut(key) {
            vals.retain(|v| v != value);
            if vals.is_empty() {
                node.properties.remove(key);
            }
        }
    }

    fn push_prop_value_unique(node: &mut crate::tree::GameNode, key: &str, value: String) {
        let vals = node.properties.entry(key.to_string()).or_default();
        if !vals.iter().any(|v| v == &value) {
            vals.push(value);
        }
    }

    /// Edit-mode stone placement toggle (`AB`/`AW`/`AE`), preserving multi-value
    /// SGF properties, preventing self-conflicting placements on the current
    /// node's own played move, rolling back cleanly if path replay fails, and
    /// invalidating board caches + subtree analyses.
    pub fn edit_toggle_placement(&mut self, coord: Coord, color: Color) -> Result<(), CoreError> {
        if !self.tree.board_size.contains(coord) {
            return Ok(());
        }
        if self
            .tree
            .node(self.current)
            .primary_move()
            .is_some_and(|m| m.coords == Some(coord))
        {
            return Err(CoreError::IllegalMove(
                "cannot place setup stone on current node's played move".to_string(),
            ));
        }
        let size = self.tree.board_size;
        let sgf_coord = Move::play(color, coord.x, coord.y).to_sgf(size);
        let existing = self.board.at(coord);
        let snapshot = {
            let node = self.tree.node(self.current);
            (
                node.placements.clone(),
                node.clear_placements.clone(),
                node.properties.clone(),
            )
        };
        {
            let node = self.tree.node_mut(self.current);
            let was_placed_same = node
                .placements
                .iter()
                .any(|m| m.coords == Some(coord) && m.player == color);
            if existing == Some(color) {
                node.placements.retain(|m| m.coords != Some(coord));
                Self::remove_prop_value(node, "AB", &sgf_coord);
                Self::remove_prop_value(node, "AW", &sgf_coord);
                if !was_placed_same {
                    if !node.clear_placements.contains(&coord) {
                        node.clear_placements.push(coord);
                    }
                    Self::push_prop_value_unique(node, "AE", sgf_coord);
                }
            } else {
                node.clear_placements.retain(|&c| c != coord);
                Self::remove_prop_value(node, "AE", &sgf_coord);
                node.placements.retain(|m| m.coords != Some(coord));
                Self::remove_prop_value(node, "AB", &sgf_coord);
                Self::remove_prop_value(node, "AW", &sgf_coord);
                node.placements.push(Move::play(color, coord.x, coord.y));
                let key = if color == Color::Black { "AB" } else { "AW" };
                Self::push_prop_value_unique(node, key, sgf_coord);
            }
        }
        let mut rebuilt = BoardState::new(size);
        if let Err(e) = rebuilt.rebuild_from_path(&self.tree, self.current) {
            let node = self.tree.node_mut(self.current);
            node.placements = snapshot.0;
            node.clear_placements = snapshot.1;
            node.properties = snapshot.2;
            return Err(e);
        }
        self.board = rebuilt;
        self.invalidate_board_cache();
        self.clear_subtree_analysis(self.current);
        self.tree_gen += 1;
        Ok(())
    }

    /// Edit-mode eraser: removes any stone placement and mark at `coord` on the
    /// current node, and adds `AE` if a stone from an ancestor node remains.
    pub fn edit_clear_coord(&mut self, coord: Coord) -> Result<(), CoreError> {
        if !self.tree.board_size.contains(coord) {
            return Ok(());
        }
        let size = self.tree.board_size;
        let sgf_coord = Move::play(Color::Black, coord.x, coord.y).to_sgf(size);
        let label_prefix = format!("{sgf_coord}:");
        let snapshot = {
            let node = self.tree.node(self.current);
            (
                node.placements.clone(),
                node.clear_placements.clone(),
                node.properties.clone(),
            )
        };
        {
            let node = self.tree.node_mut(self.current);
            node.placements.retain(|m| m.coords != Some(coord));
            Self::remove_prop_value(node, "AB", &sgf_coord);
            Self::remove_prop_value(node, "AW", &sgf_coord);
            for key in ["TR", "CR", "SQ", "MA"] {
                Self::remove_prop_value(node, key, &sgf_coord);
            }
            if let Some(vals) = node.properties.get_mut("LB") {
                vals.retain(|v| !v.starts_with(&label_prefix));
                if vals.is_empty() {
                    node.properties.remove("LB");
                }
            }
        }
        let mut check_board = BoardState::new(size);
        if let Err(e) = check_board.rebuild_from_path(&self.tree, self.current) {
            let node = self.tree.node_mut(self.current);
            node.placements = snapshot.0;
            node.clear_placements = snapshot.1;
            node.properties = snapshot.2;
            return Err(e);
        }
        if check_board.at(coord).is_some() {
            if self
                .tree
                .node(self.current)
                .primary_move()
                .is_some_and(|m| m.coords == Some(coord))
            {
                let node = self.tree.node_mut(self.current);
                node.placements = snapshot.0;
                node.clear_placements = snapshot.1;
                node.properties = snapshot.2;
                return Err(CoreError::IllegalMove(
                    "cannot erase current node's played move".to_string(),
                ));
            }
            let node = self.tree.node_mut(self.current);
            if !node.clear_placements.contains(&coord) {
                node.clear_placements.push(coord);
            }
            Self::push_prop_value_unique(node, "AE", sgf_coord);
            check_board = BoardState::new(size);
            if let Err(e) = check_board.rebuild_from_path(&self.tree, self.current) {
                let node = self.tree.node_mut(self.current);
                node.placements = snapshot.0;
                node.clear_placements = snapshot.1;
                node.properties = snapshot.2;
                return Err(e);
            }
        }
        self.board = check_board;
        self.invalidate_board_cache();
        self.clear_subtree_analysis(self.current);
        self.tree_gen += 1;
        Ok(())
    }

    /// Edit-mode helper: clear all SGF marks (`TR`/`CR`/`SQ`/`MA`/`LB`) on the current node.
    pub fn edit_clear_all_marks(&mut self) {
        let node = self.tree.node_mut(self.current);
        let mut changed = false;
        for key in ["TR", "CR", "SQ", "MA", "LB"] {
            if node.properties.remove(key).is_some() {
                changed = true;
            }
        }
        if changed {
            self.tree_gen += 1;
        }
    }

    /// Edit-mode SGF markup toggle (`TR`/`CR`/`SQ`/`MA`/`LB`). Removes any
    /// existing mark at `coord` across all 5 keys; if it was already under
    /// `key`, leaves it removed and returns `false`, otherwise inserts the new
    /// mark and returns `true`.
    pub fn edit_toggle_mark(&mut self, coord: Coord, key: &str, label: Option<&str>) -> bool {
        if !self.tree.board_size.contains(coord)
            || !matches!(key, "TR" | "CR" | "SQ" | "MA" | "LB")
        {
            return false;
        }
        let size = self.tree.board_size;
        let sgf_coord = Move::play(Color::Black, coord.x, coord.y).to_sgf(size);
        let label_prefix = format!("{sgf_coord}:");
        let node = self.tree.node_mut(self.current);
        let already_same = node.properties.get(key).is_some_and(|vals| {
            if key == "LB" {
                vals.iter().any(|v| v.starts_with(&label_prefix))
            } else {
                vals.iter().any(|v| v == &sgf_coord)
            }
        });
        for k in ["TR", "CR", "SQ", "MA"] {
            Self::remove_prop_value(node, k, &sgf_coord);
        }
        if let Some(vals) = node.properties.get_mut("LB") {
            vals.retain(|v| !v.starts_with(&label_prefix));
            if vals.is_empty() {
                node.properties.remove("LB");
            }
        }
        let added = if already_same {
            false
        } else {
            let entry = if key == "LB" {
                let cleaned: String = label
                    .unwrap_or("A")
                    .trim()
                    .chars()
                    .filter(|c| !matches!(c, ']' | ':' | '\r' | '\n'))
                    .take(4)
                    .collect();
                let text = if cleaned.is_empty() {
                    "A".to_string()
                } else {
                    cleaned
                };
                format!("{sgf_coord}:{text}")
            } else {
                sgf_coord
            };
            Self::push_prop_value_unique(node, key, entry);
            true
        };
        self.tree_gen += 1;
        added
    }

    /// Edit-mode next-player override (`PL[B]` / `PL[W]`) on the current node.
    pub fn edit_set_next_player(&mut self, color: Color) {
        let node = self.tree.node_mut(self.current);
        node.set_property("PL", color.as_str());
        node.analysis = crate::analysis::AnalysisData::default();
        node.analysis_visits_requested = 0;
        self.tree_gen += 1;
    }

    pub fn node_name(&self, id: NodeId) -> &str {
        if id.0 >= self.tree.nodes.len() {
            return "";
        }
        self.tree.node(id).get_property("N").unwrap_or("")
    }

    pub fn edit_set_node_name(&mut self, name: &str) {
        let trimmed = name.trim();
        let node = self.tree.node_mut(self.current);
        if trimmed.is_empty() {
            node.properties.remove("N");
        } else {
            node.set_property("N", trimmed.to_string());
        }
        self.tree_gen += 1;
    }

    pub fn node_sgf_annotations(&self, id: NodeId) -> Vec<SgfAnnotation> {
        if id.0 >= self.tree.nodes.len() {
            return Vec::new();
        }
        let node = self.tree.node(id);
        let mut out = Vec::new();
        if let Some(v) = node.get_property("TE") {
            if v.trim() == "2" {
                out.push(SgfAnnotation::Brilliant);
            } else {
                out.push(SgfAnnotation::Good);
            }
        } else if node.get_property("IT").is_some() {
            out.push(SgfAnnotation::Interesting);
        } else if node.get_property("DO").is_some() {
            out.push(SgfAnnotation::Doubtful);
        } else if let Some(v) = node.get_property("BM") {
            if v.trim() == "2" {
                out.push(SgfAnnotation::Blunder);
            } else {
                out.push(SgfAnnotation::Mistake);
            }
        }
        if node.get_property("GB").is_some() {
            out.push(SgfAnnotation::GoodForBlack);
        } else if node.get_property("GW").is_some() {
            out.push(SgfAnnotation::GoodForWhite);
        } else if node.get_property("DM").is_some() {
            out.push(SgfAnnotation::Even);
        }
        out
    }

    pub fn edit_toggle_annotation(&mut self, ann: SgfAnnotation) {
        let active = self.node_sgf_annotations(self.current).contains(&ann);
        let (key, val) = ann.sgf_pair();
        let node = self.tree.node_mut(self.current);
        for k in ann.group_keys() {
            node.properties.remove(*k);
        }
        if !active {
            node.set_property(key, val);
        }
        self.tree_gen += 1;
    }

    /// Toggle `MN[1]` move-number reset on the current node. Returns `true` if set.
    pub fn edit_toggle_move_number_reset(&mut self) -> bool {
        let node = self.tree.node_mut(self.current);
        let enabled = if node.properties.contains_key("MN") {
            node.properties.remove("MN");
            false
        } else {
            node.set_property("MN", "1");
            true
        };
        self.tree_gen += 1;
        enabled
    }

    /// Build a standalone setup-rooted tree from `self.current` (preserving live
    /// stones as `AB`/`AW`, `PL`, root metadata, current marks/notes/annotations,
    /// and all descendant variation subtrees).
    pub(crate) fn build_truncated_setup_tree(&self) -> GameTree {
        let size = self.tree.board_size;
        let next_player = self.next_player();
        let mut new_tree = GameTree::new(size, self.tree.komi, self.tree.ruleset.clone());
        new_tree.initial_player = next_player;
        let new_root = new_tree.root;

        // Copy root metadata.
        let src_root = self.tree.node(self.tree.root);
        let dst_root = new_tree.node_mut(new_root);
        for key in [
            "GM", "FF", "CA", "AP", "SZ", "KM", "RU", "GN", "EV", "RO", "DT", "PC", "PB", "PW",
            "BR", "WR", "RE", "TM", "OT", "HA", "KTV",
        ] {
            if let Some(vals) = src_root.properties.get(key) {
                dst_root.properties.insert(key.to_string(), vals.clone());
            }
        }
        // Clear any inherited setup/move properties before replacing with current live board.
        for key in ["AB", "AW", "AE", "B", "W", "PL", "TR", "CR", "SQ", "MA", "LB", "N", "TE", "IT", "DO", "BM", "GB", "GW", "DM", "UC"] {
            dst_root.properties.remove(key);
        }
        dst_root.moves.clear();
        dst_root.placements.clear();
        dst_root.clear_placements.clear();

        let stones = self.board.stones();
        for mv in stones {
            if mv.coords.is_none() {
                continue;
            }
            let key = if mv.player == Color::Black { "AB" } else { "AW" };
            Self::push_prop_value_unique(dst_root, key, mv.to_sgf(size));
            dst_root.placements.push(mv);
        }
        dst_root.set_property("PL", next_player.as_str());

        let cur = self.tree.node(self.current);
        for key in ["TR", "CR", "SQ", "MA", "LB", "N", "TE", "IT", "DO", "BM", "GB", "GW", "DM", "UC"] {
            if let Some(vals) = cur.properties.get(key) {
                dst_root.properties.insert(key.to_string(), vals.clone());
            }
        }
        dst_root.note = cur.note.clone();
        dst_root.depth = 0;
        dst_root.move_number = 0;

        copy_subtree_children(&self.tree, self.current, &mut new_tree, new_root, 0, 0);
        new_tree
    }

    /// Compress all moves up to `self.current` into root `AB`/`AW` setup stones,
    /// keeping all descendant variations below `self.current`.
    pub fn edit_truncate_to_setup(&mut self) -> Result<(), CoreError> {
        if self.current == self.tree.root {
            return Err(CoreError::IllegalMove("already at root node".into()));
        }
        let new_tree = self.build_truncated_setup_tree();
        let mut rebuilt = BoardState::new(new_tree.board_size);
        rebuilt.rebuild_from_path(&new_tree, new_tree.root)?;
        self.tree = new_tree;
        self.current = self.tree.root;
        self.board = rebuilt;
        self.draft = None;
        self.invalidate_board_cache();
        self.game_gen = GAME_GEN_COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
        self.tree_gen += 1;
        Ok(())
    }

    /// Transform every coordinate or stone color in the entire game tree.
    pub fn edit_transform(&mut self, t: BoardTransform) -> Result<(), CoreError> {
        self.edit_transform_with_report(t).map(|_| ())
    }

    /// Transform board coordinates/colors and return the count of malformed
    /// `AR`/`LN` entries left untouched.
    pub fn edit_transform_with_report(&mut self, t: BoardTransform) -> Result<usize, CoreError> {
        let old = self.tree.board_size;
        let new_size = match t {
            BoardTransform::RotateCw90 => BoardSize::new(old.y, old.x),
            _ => old,
        };
        let is_spatial = !matches!(t, BoardTransform::SwapColors);

        self.tree.board_size = new_size;
        if new_size != old {
            let sz_val = if new_size.x == new_size.y {
                format!("{}", new_size.x)
            } else {
                format!("{}:{}", new_size.x, new_size.y)
            };
            self.tree.node_mut(self.tree.root).set_property("SZ", sz_val);
        }

        let mut malformed_ar_ln = 0usize;
        for node in &mut self.tree.nodes {
            if is_spatial {
                for mv in &mut node.moves {
                    if let Some(c) = mv.coords {
                        mv.coords = Some(transform_coord(c, old, t));
                    }
                }
                for mv in &mut node.placements {
                    if let Some(c) = mv.coords {
                        mv.coords = Some(transform_coord(c, old, t));
                    }
                }
                for c in &mut node.clear_placements {
                    *c = transform_coord(*c, old, t);
                }
                for key in ["B", "W", "AB", "AW", "AE", "TR", "CR", "SQ", "MA", "TB", "TW"] {
                    if let Some(vals) = node.properties.get_mut(key) {
                        for v in vals.iter_mut() {
                            if let Ok(mv) = Move::from_sgf(v, old, Color::Black)
                                && let Some(c) = mv.coords
                            {
                                let nc = transform_coord(c, old, t);
                                *v = Move::play(Color::Black, nc.x, nc.y).to_sgf(new_size);
                            }
                        }
                    }
                }
                if let Some(vals) = node.properties.get("DD").cloned() {
                    let expanded = crate::sgf::expand_sgf_points(&vals, old);
                    let transformed = expanded
                        .into_iter()
                        .map(|c| {
                            let nc = transform_coord(c, old, t);
                            Move::play(Color::Black, nc.x, nc.y).to_sgf(new_size)
                        })
                        .collect::<Vec<_>>();
                    if !transformed.is_empty() {
                        node.properties.insert("DD".to_string(), transformed);
                    }
                }
                if let Some(vals) = node.properties.get_mut("LB") {
                    for v in vals.iter_mut() {
                        if let Some((coord_s, label)) = v.split_once(':')
                            && let Ok(mv) = Move::from_sgf(coord_s, old, Color::Black)
                            && let Some(c) = mv.coords
                        {
                            let nc = transform_coord(c, old, t);
                            let nsgf = Move::play(Color::Black, nc.x, nc.y).to_sgf(new_size);
                            *v = format!("{nsgf}:{label}");
                        }
                    }
                }
                for key in ["AR", "LN"] {
                    if let Some(vals) = node.properties.get_mut(key) {
                        for v in vals.iter_mut() {
                            if v.trim().is_empty() {
                                continue;
                            }
                            if let Some((from_s, to_s)) = v.split_once(':')
                                && let Ok(mf) = Move::from_sgf(from_s, old, Color::Black)
                                && let Ok(mt) = Move::from_sgf(to_s, old, Color::Black)
                                && let (Some(cf), Some(ct)) = (mf.coords, mt.coords)
                            {
                                let ncf = transform_coord(cf, old, t);
                                let nct = transform_coord(ct, old, t);
                                let nf = Move::play(Color::Black, ncf.x, ncf.y).to_sgf(new_size);
                                let nt = Move::play(Color::Black, nct.x, nct.y).to_sgf(new_size);
                                *v = format!("{nf}:{nt}");
                            } else {
                                malformed_ar_ln += 1;
                            }
                        }
                    }
                }
            } else {
                for mv in &mut node.moves {
                    mv.player = mv.player.opponent();
                }
                for mv in &mut node.placements {
                    mv.player = mv.player.opponent();
                }
                for (a, b) in [
                    ("B", "W"),
                    ("AB", "AW"),
                    ("PB", "PW"),
                    ("BR", "WR"),
                    ("GB", "GW"),
                    ("TB", "TW"),
                ] {
                    let va = node.properties.remove(a);
                    let vb = node.properties.remove(b);
                    if let Some(v) = vb {
                        node.properties.insert(a.to_string(), v);
                    }
                    if let Some(v) = va {
                        node.properties.insert(b.to_string(), v);
                    }
                }
                if let Some(pl) = node.get_property("PL").map(|s| s.trim().to_string()) {
                    let flipped = if pl.eq_ignore_ascii_case("B") {
                        "W"
                    } else if pl.eq_ignore_ascii_case("W") {
                        "B"
                    } else {
                        ""
                    };
                    if !flipped.is_empty() {
                        node.set_property("PL", flipped);
                    }
                }
            }
            node.analysis = crate::analysis::AnalysisData::default();
            node.analysis_from_sgf = None;
            node.analysis_visits_requested = 0;
            if !is_spatial {
                node.end_state = None;
            }
        }

        if is_spatial {
            if let Some(roi) = self.region_of_interest {
                let c1 = transform_coord(Coord::new(roi.x_min, roi.y_min), old, t);
                let c2 = transform_coord(Coord::new(roi.x_max, roi.y_max), old, t);
                self.region_of_interest =
                    RegionOfInterest::normalized(c1.x, c2.x, c1.y, c2.y, new_size);
            }
        } else {
            self.tree.initial_player = self.tree.initial_player.opponent();
            self.tree.komi = if self.tree.komi == 0.0 {
                0.0
            } else {
                -self.tree.komi
            };
            let new_komi = self.tree.komi;
            let root = self.tree.node_mut(self.tree.root);
            root.set_property("KM", format!("{new_komi}"));
            root.properties.remove("RE");
            root.properties.remove("HA");
            let b_name = self.players[0].name.clone();
            let b_rank = self.players[0].sgf_rank.clone();
            self.players[0].name = self.players[1].name.clone();
            self.players[0].sgf_rank = self.players[1].sgf_rank.clone();
            self.players[1].name = b_name;
            self.players[1].sgf_rank = b_rank;
        }

        let mut rebuilt = BoardState::new(new_size);
        rebuilt.rebuild_from_path(&self.tree, self.current)?;
        self.board = rebuilt;
        self.invalidate_board_cache();
        self.game_gen = GAME_GEN_COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
        self.tree_gen += 1;
        Ok(malformed_ar_ln)
    }

    pub fn restore_edit_snapshot(
        &mut self,
        tree: GameTree,
        current: NodeId,
        board: BoardState,
        players: [PlayerInfo; 2],
        region_of_interest: Option<RegionOfInterest>,
    ) {
        self.tree = tree;
        self.current = current;
        self.board = board;
        self.players = players;
        self.region_of_interest = region_of_interest;
        self.draft = None;
        self.invalidate_board_cache();
        self.game_gen = GAME_GEN_COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
        self.tree_gen += 1;
    }

    /// Teaching auto-undo check on a completed analysis (`game.py:790-815`).
    /// Returns `Some(undid)` when applicable, `None` when not.
    pub fn analyze_undo(&mut self, node_id: NodeId, trainer: &TrainerConfig) -> Option<bool> {
        let mv = self.tree.node(node_id).primary_move()?;
        if node_id != self.current
            || self.tree.node(node_id).auto_undo.is_some()
            || !self.tree.node(node_id).analysis.is_complete()
        {
            return None;
        }
        let points_lost = self.tree.points_lost(node_id)?;
        let thresholds = &trainer.eval_thresholds;
        let num_undo_prompts = &trainer.num_undo_prompts;
        let mut i = 0usize;
        while i < thresholds.len() && points_lost < thresholds[i] {
            i += 1;
        }
        let num_undos = if i < num_undo_prompts.len() {
            num_undo_prompts[i]
        } else {
            0.0
        };
        let parent_children = self
            .tree
            .node(node_id)
            .parent
            .map(|p| self.tree.node(p).children.len())
            .unwrap_or(0);
        let undo = if num_undos == 0.0 {
            false
        } else if num_undos < 1.0 {
            // fractional: probabilistic undo, only without siblings
            self.tree.node(node_id).undo_threshold < num_undos && parent_children == 1
        } else {
            parent_children <= num_undos as usize
        };
        self.tree.node_mut(node_id).auto_undo = Some(undo);
        if undo {
            self.undo(1);
            let _ = mv;
        }
        Some(undo)
    }

    pub fn format_comment(&self, node_id: NodeId, opts: GameCommentOptions) -> String {
        node_comment(&self.tree, node_id, opts, Lang::default())
    }

    pub fn format_comment_lang(
        &self,
        node_id: NodeId,
        opts: GameCommentOptions,
        lang: Lang,
    ) -> String {
        node_comment(&self.tree, node_id, opts, lang)
    }

    /// Suggested save filename (port of `update_root_properties` +
    /// `generate_filename`, game.py:383-408): PB/PW derived from the player
    /// info, stripped of filesystem-hostile characters (plus the hangul
    /// filler / zero-width space of the internal marker and any control
    /// characters), capped at 64 UTF-8 bytes per player name with empty
    /// names falling back to "Black"/"White", then
    /// `LanKe_{B} vs {W} {game_id}.sgf` (the game id is control-scrubbed
    /// through the same path).
    ///
    /// Differences vs upstream, deliberate: the generated type names are not
    /// passed through i18n (raw keys like `player:ai` are used) and do not
    /// carry `SGF_INTERNAL_COMMENTS_MARKER`, and the root properties are not
    /// mutated (this port refreshes them in `write_sgf` instead).
    pub fn generate_filename(&self) -> String {
        let clean = |info: &crate::types::PlayerInfo, fallback: &str| -> String {
            let cleaned: String = player_display_name(info)
                .chars()
                .filter(|c| {
                    !matches!(
                        c,
                        '\u{200b}'
                            | '\u{3164}'
                            | '\''
                            | '<'
                            | '>'
                            | ':'
                            | '"'
                            | '/'
                            | '\\'
                            | '|'
                            | '?'
                            | '*'
                    ) && !c.is_control()
                })
                .collect();
            if cleaned.is_empty() {
                return fallback.to_string();
            }
            truncate_utf8(&cleaned, 64)
        };
        let black = clean(self.player_info(crate::types::Color::Black), "Black");
        let white = clean(self.player_info(crate::types::Color::White), "White");
        let game_id: String = self.game_id.chars().filter(|c| !c.is_control()).collect();
        format!("LanKe_{black} vs {white} {game_id}.sgf")
    }

    pub fn write_sgf(
        &mut self,
        path: &std::path::Path,
        opts: &SgfSaveOptions,
    ) -> Result<(), CoreError> {
        // refresh root player info (upstream does this in save; skipped for
        // external games so their original player names survive)
        if !self.external_game {
            let root = self.tree.root;
            for color in crate::types::Color::ALL {
                let info = self.player_info(color).clone();
                // AI players get the generated marker name too
                // (`player_name`, game.py:383-388)
                self.tree
                    .node_mut(root)
                    .set_property(format!("P{}", color.as_str()), player_display_name(&info));
                if let Some(rank) = info.sgf_rank {
                    self.tree
                        .node_mut(root)
                        .set_property(format!("{}R", color.as_str()), rank);
                }
            }
            // upstream only writes RE when the result actually looks like a
            // score ("+" in the string, game.py:397)
            let end = self
                .tree
                .node(self.current)
                .end_state
                .clone()
                .or_else(|| self.end_result_with_lang(crate::i18n::Lang::default()));
            if let Some(end) = end
                && end.contains('+')
            {
                self.tree.node_mut(root).set_property("RE", end);
            }
        }
        let sgf = crate::sgf::serialize_sgf(&self.tree, opts);
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, sgf)?;
        self.sgf_filename = Some(path.to_path_buf());
        Ok(())
    }
}

/// PB/PW value for saves and filenames (port of upstream `player_name`,
/// game.py:383-388). Differences, deliberate: the type/subtype keys are not
/// translated (upstream runs them through i18n) and the generated name does
/// not carry `SGF_INTERNAL_COMMENTS_MARKER`.
fn player_display_name(info: &crate::types::PlayerInfo) -> String {
    if !info.name.is_empty() && info.is_human() {
        info.name.clone()
    } else {
        let player_type = match info.player_type {
            crate::types::PlayerType::Human => "player:human",
            crate::types::PlayerType::Ai => "player:ai",
        };
        format!("{player_type} ({})", info.subtype)
    }
}

/// Python-style banker's rounding (round half to even).
fn round_half_even(v: f64) -> f64 {
    let floor = v.floor();
    let diff = v - floor;
    if (diff - 0.5).abs() < 1e-9 {
        let even = floor / 2.0;
        if even.fract() == 0.0 {
            floor
        } else {
            floor + 1.0
        }
    } else {
        v.round()
    }
}

/// Cap a string at `max_bytes` bytes without splitting a UTF-8 character.
fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}
/// Standard SGF move- and position-evaluation annotation marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SgfAnnotation {
    Brilliant,
    Good,
    Interesting,
    Doubtful,
    Mistake,
    Blunder,
    GoodForBlack,
    GoodForWhite,
    Even,
}

impl SgfAnnotation {
    pub const fn sgf_pair(self) -> (&'static str, &'static str) {
        match self {
            SgfAnnotation::Brilliant => ("TE", "2"),
            SgfAnnotation::Good => ("TE", "1"),
            SgfAnnotation::Interesting => ("IT", "1"),
            SgfAnnotation::Doubtful => ("DO", "1"),
            SgfAnnotation::Mistake => ("BM", "1"),
            SgfAnnotation::Blunder => ("BM", "2"),
            SgfAnnotation::GoodForBlack => ("GB", "1"),
            SgfAnnotation::GoodForWhite => ("GW", "1"),
            SgfAnnotation::Even => ("DM", "1"),
        }
    }

    pub const fn group_keys(self) -> &'static [&'static str] {
        match self {
            SgfAnnotation::Brilliant
            | SgfAnnotation::Good
            | SgfAnnotation::Interesting
            | SgfAnnotation::Doubtful
            | SgfAnnotation::Mistake
            | SgfAnnotation::Blunder => &["TE", "IT", "DO", "BM"],
            SgfAnnotation::GoodForBlack
            | SgfAnnotation::GoodForWhite
            | SgfAnnotation::Even => &["GB", "GW", "DM", "UC"],
        }
    }
}

/// Real SGF-rewriting board transformations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BoardTransform {
    FlipHorizontal,
    FlipVertical,
    RotateCw90,
    SwapColors,
}

fn transform_coord(c: Coord, old: BoardSize, t: BoardTransform) -> Coord {
    match t {
        BoardTransform::FlipHorizontal => Coord::new(old.x.saturating_sub(1).saturating_sub(c.x), c.y),
        BoardTransform::FlipVertical => Coord::new(c.x, old.y.saturating_sub(1).saturating_sub(c.y)),
        BoardTransform::RotateCw90 => Coord::new(c.y, old.x.saturating_sub(1).saturating_sub(c.x)),
        BoardTransform::SwapColors => c,
    }
}

fn copy_subtree_children(
    src_tree: &GameTree,
    src_parent: NodeId,
    dst_tree: &mut GameTree,
    dst_parent: NodeId,
    parent_depth: usize,
    parent_mn: usize,
) {
    let children = src_tree.node(src_parent).children.clone();
    for src_cid in children {
        let src = src_tree.node(src_cid);
        let new_id = NodeId(dst_tree.nodes.len());
        let depth = parent_depth + 1;
        let move_number = if !src.moves.is_empty() {
            parent_mn + 1
        } else {
            parent_mn
        };
        let mut node = crate::tree::GameNode::new(new_id, Some(dst_parent), depth);
        node.properties = src.properties.clone();
        node.moves = src.moves.clone();
        node.placements = src.placements.clone();
        node.clear_placements = src.clear_placements.clone();
        node.auto_undo = src.auto_undo;
        node.note = src.note.clone();
        node.move_number = move_number;
        node.time_used = src.time_used;
        node.end_state = src.end_state.clone();
        node.analysis = crate::analysis::AnalysisData::default();
        node.analysis_from_sgf = None;
        node.analysis_visits_requested = 0;
        node.shortcuts_to.clear();
        node.shortcut_from = None;
        dst_tree.nodes.push(node);
        dst_tree.node_mut(dst_parent).children.push(new_id);
        copy_subtree_children(src_tree, src_cid, dst_tree, new_id, depth, move_number);
    }
}

#[cfg(test)]
mod tests;
