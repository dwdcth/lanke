//! Dojo problem model and path-safe local JSON library.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::sgf::patch::write_file_atomic;
use crate::types::{BoardSize, Color, Move};

use super::builtin::{builtin_extended_dojo_problems, builtin_starter_problems};
use super::curriculum::builtin_classroom_lessons;
use super::srs::SrsCard;

/// Metadata and embedded SGF payload for a bundled public-domain classical problem book.
#[derive(Debug, Clone, Copy)]
pub struct BuiltinClassicPack {
    pub id: &'static str,
    pub title_zh: &'static str,
    pub short_name: &'static str,
    pub subtitle_zh: &'static str,
    pub rank_label: &'static str,
    pub topic: DojoTopic,
    pub problem_count: usize,
    pub sgf: &'static str,
}

/// Three centuries-old public-domain classical collections (~149 KB, 1,050 bare positions)
/// paired at runtime with the built-in KataGo ROI dynamic refutation judge.
pub const BUILTIN_CLASSIC_PACKS: &[BuiltinClassicPack] = &[
    BuiltinClassicPack {
        id: "xxqj",
        title_zh: "《玄玄棋经》（347 题）",
        short_name: "玄玄棋经",
        subtitle_zh: "元代严德甫/晏天章 1347 · 公版经典",
        rank_label: "1D+",
        topic: DojoTopic::LifeDeath,
        problem_count: 347,
        sgf: include_str!("../../assets/dojo/xxqj.sgf"),
    },
    BuiltinClassicPack {
        id: "gokyoshumyo",
        title_zh: "《碁经众妙》（520 题）",
        short_name: "碁经众妙",
        subtitle_zh: "林元美 1812 · 公版死活大全",
        rank_label: "3K+",
        topic: DojoTopic::LifeDeath,
        problem_count: 520,
        sgf: include_str!("../../assets/dojo/gokyoshumyo.sgf"),
    },
    BuiltinClassicPack {
        id: "hatsuyoron",
        title_zh: "《围棋发阳论》（183 题）",
        short_name: "发阳论",
        subtitle_zh: "井上道节因硕 1713 · 公版高段名著",
        rank_label: "5D+",
        topic: DojoTopic::Tesuji,
        problem_count: 183,
        sgf: include_str!("../../assets/dojo/hatsuyoron.sgf"),
    },
];

/// Topic classification in traditional Chinese Go terminology.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DojoTopic {
    Classroom,
    LifeDeath,
    Tesuji,
    Endgame,
    Ko,
    FromMistake,
}

impl DojoTopic {
    pub fn label_zh(self) -> &'static str {
        match self {
            DojoTopic::Classroom => "围棋教室",
            DojoTopic::LifeDeath => "死活题",
            DojoTopic::Tesuji => "手筋题",
            DojoTopic::Endgame => "官子题",
            DojoTopic::Ko => "劫争题",
            DojoTopic::FromMistake => "实战错题",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            DojoTopic::Classroom => "Classroom",
            DojoTopic::LifeDeath => "Life & Death",
            DojoTopic::Tesuji => "Tesuji",
            DojoTopic::Endgame => "Endgame",
            DojoTopic::Ko => "Ko",
            DojoTopic::FromMistake => "From Mistake",
        }
    }

    pub fn label(self, lang: crate::Lang) -> &'static str {
        match lang {
            crate::Lang::ZhCn | crate::Lang::ZhTw => self.label_zh(),
            _ => self.label_en(),
        }
    }
}

/// One self-contained dojo problem with optional ROI and SM-2 card state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DojoProblem {
    pub id: String,
    pub title: String,
    pub topic: DojoTopic,
    pub rank_label: String,
    pub board_size: BoardSize,
    pub first_player: Color,
    pub komi: f64,
    /// Optional ROI `(x_min, x_max, y_min, y_max)`.
    pub roi: Option<(u8, u8, u8, u8)>,
    pub setup_stones: Vec<Move>,
    pub solution_tree_sgf: String,
    pub source_note: String,
    pub source_game_gen: Option<u64>,
    /// Optional short pedagogical explanation shown for Classroom lessons.
    #[serde(default)]
    pub lesson_brief: Option<String>,
    #[serde(default)]
    pub srs: SrsCard,
}

impl DojoProblem {
    /// Serialize this dojo problem to a self-contained, parseable SGF string.
    /// Preserves solution variations, comments, and annotations when
    /// `solution_tree_sgf` is present; falls back to setup stones for bare
    /// AI-judged problems.
    pub fn to_sgf(&self) -> String {
        let mut tree = if !self.solution_tree_sgf.trim().is_empty()
            && let Ok(parsed) = crate::sgf::parse_sgf(&self.solution_tree_sgf)
        {
            parsed
        } else {
            let mut t = crate::tree::GameTree::new(
                self.board_size,
                self.komi,
                crate::Ruleset::Chinese,
            );
            let note = self
                .lesson_brief
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&self.source_note);
            if !note.trim().is_empty() {
                t.node_mut(t.root).note = note.trim().to_string();
            }
            t
        };

        let root_id = tree.root;
        {
            let root = tree.node_mut(root_id);
            if root.placements.is_empty() && !self.setup_stones.is_empty() {
                root.placements = self.setup_stones.clone();
            }
            if !root.properties.contains_key("AB")
                && !root.properties.contains_key("AW")
                && !root.placements.is_empty()
            {
                let mut ab = Vec::new();
                let mut aw = Vec::new();
                for m in &root.placements {
                    if m.coords.is_some() {
                        match m.player {
                            Color::Black => ab.push(m.to_sgf(self.board_size)),
                            Color::White => aw.push(m.to_sgf(self.board_size)),
                        }
                    }
                }
                if !ab.is_empty() {
                    root.properties.insert("AB".to_string(), ab);
                }
                if !aw.is_empty() {
                    root.properties.insert("AW".to_string(), aw);
                }
            }
            if root
                .get_property("GN")
                .is_none_or(|v| v.trim().is_empty())
                && !self.title.trim().is_empty()
            {
                root.set_property("GN", self.title.trim());
            }
            if root.get_property("PL").is_none() {
                root.set_property("PL", self.first_player.as_str());
            }
            if root.get_property("KM").is_none() {
                root.set_property("KM", format!("{}", self.komi));
            }
        }
        crate::sgf::serialize_sgf(&tree, &crate::sgf::SgfSaveOptions::default())
    }
}

/// Path-safe local repository storing `<id>.dojo.json` problem files.
#[derive(Debug, Clone)]
pub struct DojoLibrary {
    pub root: PathBuf,
}

impl DojoLibrary {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn safe_problem_id(raw: &str) -> Result<String, CoreError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(CoreError::Config("dojo problem id must not be empty".into()));
        }
        if trimmed.len() > 160 {
            return Err(CoreError::Config("dojo problem id too long".into()));
        }
        if trimmed.starts_with('.')
            || trimmed.contains("..")
            || trimmed.contains('/')
            || trimmed.contains('\\')
            || trimmed.chars().any(|c| c.is_control())
        {
            return Err(CoreError::Config(format!(
                "invalid dojo problem id: {raw:?}"
            )));
        }
        let stem = trimmed.split('.').next().unwrap_or(trimmed).to_ascii_uppercase();
        if matches!(
            stem.as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        ) {
            return Err(CoreError::Config(format!(
                "reserved device name in dojo problem id: {raw:?}"
            )));
        }
        Ok(trimmed.to_string())
    }

    fn problem_path(&self, id: &str) -> Result<PathBuf, CoreError> {
        let safe = Self::safe_problem_id(id)?;
        std::fs::create_dir_all(&self.root)?;
        let canon_root = self.root.canonicalize()?;
        let path = self.root.join(format!("{safe}.dojo.json"));
        let canon = match path.canonicalize() {
            Ok(p) => p,
            Err(_) => {
                let parent = path
                    .parent()
                    .ok_or_else(|| CoreError::Config("dojo path missing parent".into()))?
                    .canonicalize()?;
                parent.join(format!("{safe}.dojo.json"))
            }
        };
        if !canon.starts_with(&canon_root) {
            return Err(CoreError::Config(format!(
                "dojo path escapes root: {id}"
            )));
        }
        Ok(canon)
    }

    /// Seed the 6 original starter problems if the directory is empty.
    pub fn ensure_builtin_starters(&self) -> Result<usize, CoreError> {
        let existing = self.list()?;
        if !existing.is_empty() {
            return Ok(0);
        }
        let starters = builtin_starter_problems();
        let count = starters.len();
        for p in starters {
            self.save(&p)?;
        }
        Ok(count)
    }

    fn quarantine_corrupt_dojo_file(path: &Path) {
        let mut bak_name = path.as_os_str().to_os_string();
        bak_name.push(".corrupt.bak");
        let bak = PathBuf::from(bak_name);
        if !bak.exists() {
            let _ = std::fs::rename(path, &bak);
        } else {
            let _ = std::fs::remove_file(path);
        }
    }

    fn needs_seed(&self, id: &str, path: &Path) -> bool {
        if !path.exists() {
            return true;
        }
        match self.load(id) {
            Ok(_) => false,
            Err(CoreError::Json(_)) | Err(CoreError::Config(_)) => {
                Self::quarantine_corrupt_dojo_file(path);
                true
            }
            // Do not quarantine or overwrite SRS progress on transient IO/lock errors.
            Err(_) => false,
        }
    }

    /// Seed any missing or corrupted extended CC0 Dojo problems without overwriting existing SRS progress.
    pub fn ensure_extended_starters(&self) -> Result<usize, CoreError> {
        let mut added = 0usize;
        for prob in builtin_extended_dojo_problems() {
            let path = self.problem_path(&prob.id)?;
            if self.needs_seed(&prob.id, &path) {
                self.save(&prob)?;
                added += 1;
            }
        }
        Ok(added)
    }

    /// Seed any missing or corrupted CC0 Classroom lessons without overwriting existing SRS progress.
    pub fn ensure_classroom_lessons(&self) -> Result<usize, CoreError> {
        let mut added = 0usize;
        for lesson in builtin_classroom_lessons() {
            let path = self.problem_path(&lesson.id)?;
            if self.needs_seed(&lesson.id, &path) {
                self.save(&lesson)?;
                added += 1;
            }
        }
        Ok(added)
    }

    pub fn list(&self) -> Result<Vec<DojoProblem>, CoreError> {
        if !self.root.is_dir() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&self.root)? {
            let entry = entry?;
            if !entry.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || !name.ends_with(".dojo.json") {
                continue;
            }
            let path = entry.path();
            // Do not quarantine on transient I/O errors (e.g. file locks on Windows);
            // only quarantine genuinely corrupt JSON payloads.
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            match serde_json::from_str::<DojoProblem>(&text) {
                Ok(problem) => out.push(problem),
                Err(_) => Self::quarantine_corrupt_dojo_file(&path),
            }
        }
        out.sort_by(|a, b| a.srs.next_due_ms.cmp(&b.srs.next_due_ms).then_with(|| a.id.cmp(&b.id)));
        Ok(out)
    }

    pub fn load(&self, id: &str) -> Result<DojoProblem, CoreError> {
        let path = self.problem_path(id)?;
        let text = std::fs::read_to_string(&path)?;
        serde_json::from_str(&text)
            .map_err(|e| CoreError::Config(format!("failed to parse dojo problem {id}: {e}")))
    }

    pub fn save(&self, problem: &DojoProblem) -> Result<(), CoreError> {
        let path = self.problem_path(&problem.id)?;
        let bytes = serde_json::to_vec_pretty(problem)
            .map_err(|e| CoreError::Config(format!("failed to serialize dojo problem: {e}")))?;
        write_file_atomic(&path, &bytes)
    }

    /// Save without per-file `fsync`, used during bulk classic-pack import
    /// (still writes atomically via temp file + rename).
    fn save_nosync(&self, problem: &DojoProblem) -> Result<(), CoreError> {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = self.problem_path(&problem.id)?;
        let bytes = serde_json::to_vec(problem)
            .map_err(|e| CoreError::Config(format!("failed to serialize dojo problem: {e}")))?;
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = path.with_extension(format!("dojo.tmp.{}.{seq}", std::process::id()));
        if let Err(e) = std::fs::write(&tmp, &bytes).and_then(|()| std::fs::rename(&tmp, &path)) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok(())
    }

    pub fn delete(&self, id: &str) -> Result<(), CoreError> {
        let path = self.problem_path(id)?;
        if path.exists() {
            std::fs::remove_file(path)?;
        }
        Ok(())
    }

    pub fn due_problems(&self, now_ms: u64) -> Result<Vec<DojoProblem>, CoreError> {
        Ok(self
            .list()?
            .into_iter()
            .filter(|p| p.srs.is_due(now_ms))
            .collect())
    }

    /// Load one embedded public-domain classical collection offline (preserving existing SRS).
    pub fn load_builtin_classic_pack(&self, pack_id: &str) -> Result<usize, CoreError> {
        let pack = BUILTIN_CLASSIC_PACKS
            .iter()
            .find(|p| p.id == pack_id)
            .ok_or_else(|| CoreError::Config(format!("unknown classic pack: {pack_id}")))?;
        let imported = self.import_sgf_str_collection(
            pack.sgf,
            pack.id,
            pack.short_name,
            pack.topic,
            pack.rank_label,
            Some(pack.short_name),
            true,
        )?;
        Ok(imported.len())
    }

    /// Import one or more problems from an SGF text string, supporting BOTH:
    /// 1) chained top-level `(;...)(;...)` trees (zz/101weiqi packs), and
    /// 2) single-root variation collections (`xxqj.sgf` / `gokyoshumyo.sgf` / `hatsuyoron.sgf`).
    #[allow(clippy::too_many_arguments)]
    pub fn import_sgf_str_collection(
        &self,
        text: &str,
        base_stem: &str,
        source_label: &str,
        topic: DojoTopic,
        default_rank: &str,
        title_prefix: Option<&str>,
        skip_existing: bool,
    ) -> Result<Vec<DojoProblem>, CoreError> {
        const MAX_TREES: usize = 600;

        let trees = crate::sgf::patch::split_root_trees(text);
        if trees.is_empty() {
            return Err(CoreError::SgfParse(format!(
                "no SGF game tree found in {source_label}"
            )));
        }
        let sanitized: String = base_stem
            .trim_start_matches('.')
            .replace("..", "_")
            .chars()
            .map(|c| {
                if matches!(c, '/' | '\\' | ' ') || c.is_control() {
                    '_'
                } else {
                    c
                }
            })
            .take(120)
            .collect();
        let safe_stem = if sanitized.is_empty() {
            "imported".to_string()
        } else {
            Self::safe_problem_id(&sanitized).unwrap_or_else(|_| "imported".into())
        };

        // Format 2: single-root variation collection where root is empty and children carry placements.
        if trees.len() == 1
            && let Ok(root_tree) = crate::sgf::parse_sgf(trees[0])
        {
            let root = root_tree.node(root_tree.root);
            let is_variation_collection = root.placements.is_empty()
                && root.children.len() >= 2
                && root.children.iter().all(|&cid| {
                    let cn = root_tree.node(cid);
                    cn.primary_move().is_none() && !cn.placements.is_empty()
                });
            if is_variation_collection {
                let mut imported = Vec::new();
                for (idx, &cid) in root.children.iter().take(MAX_TREES).enumerate() {
                    let safe_id = Self::safe_problem_id(&format!("{safe_stem}-{:03}", idx + 1))?;
                    if skip_existing && self.problem_path(&safe_id)?.exists() {
                        continue;
                    }
                    let cnode = root_tree.node(cid);
                    let first_player = match cnode.get_property("PL").map(|s| s.to_ascii_uppercase()) {
                        Some(ref s) if s == "W" => Color::White,
                        Some(ref s) if s == "B" => Color::Black,
                        _ => root_tree.next_player(cid),
                    };
                    let raw_title = cnode
                        .get_property("GN")
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .or_else(|| {
                            let first_line = cnode.note.lines().next().unwrap_or("").trim();
                            (!first_line.is_empty()).then(|| first_line.chars().take(40).collect())
                        })
                        .unwrap_or_else(|| format!("#{}", idx + 1));
                    let title = match title_prefix {
                        Some(pfx) => format!("{pfx} · {raw_title}"),
                        None => raw_title,
                    };
                    let sgf = synthesize_child_problem_sgf(&root_tree, cid, first_player);
                    let problem = DojoProblem {
                        id: safe_id,
                        title,
                        topic,
                        rank_label: cnode
                            .get_property("BR")
                            .unwrap_or(default_rank)
                            .to_string(),
                        board_size: root_tree.board_size,
                        first_player,
                        komi: 0.0,
                        roi: compute_stone_roi(&cnode.placements, root_tree.board_size),
                        setup_stones: cnode.placements.clone(),
                        solution_tree_sgf: sgf,
                        source_note: source_label.to_string(),
                        source_game_gen: None,
                        lesson_brief: None,
                        srs: SrsCard::default(),
                    };
                    self.save_nosync(&problem)?;
                    imported.push(problem);
                }
                return Ok(imported);
            }
        }

        // Format 1: single or chained top-level `(;...)(;...)` trees.
        let multi = trees.len() > 1;
        let mut imported = Vec::new();
        for (idx, tree_sgf) in trees.into_iter().take(MAX_TREES).enumerate() {
            let tree = crate::sgf::parse_sgf(tree_sgf)?;
            let mut safe_id = if multi {
                format!("{safe_stem}-{:03}", idx + 1)
            } else {
                safe_stem.clone()
            };
            if skip_existing && self.problem_path(&safe_id)?.exists() {
                continue;
            }
            if !multi && !skip_existing {
                let mut suffix = 2usize;
                while self.problem_path(&safe_id)?.exists() {
                    safe_id = format!("{safe_stem}-{suffix}");
                    suffix += 1;
                }
            }
            let safe_id = Self::safe_problem_id(&safe_id)?;
            let root_node = tree.node(tree.root);
            let title = root_node
                .get_property("GN")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| {
                    let first_line = root_node.note.lines().next().unwrap_or("").trim();
                    (!first_line.is_empty()).then(|| first_line.chars().take(32).collect())
                })
                .unwrap_or_else(|| {
                    if multi {
                        format!("{safe_stem} #{}", idx + 1)
                    } else {
                        safe_id.clone()
                    }
                });
            let problem = DojoProblem {
                id: safe_id,
                title,
                topic,
                rank_label: root_node
                    .get_property("BR")
                    .unwrap_or(default_rank)
                    .to_string(),
                board_size: tree.board_size,
                first_player: tree.next_player(tree.root),
                komi: tree.komi,
                roi: compute_stone_roi(&root_node.placements, tree.board_size),
                setup_stones: root_node.placements.clone(),
                solution_tree_sgf: tree_sgf.to_string(),
                source_note: source_label.to_string(),
                source_game_gen: None,
                lesson_brief: None,
                srs: SrsCard::default(),
            };
            self.save_nosync(&problem)?;
            imported.push(problem);
        }
        Ok(imported)
    }

    /// Import one or more problems from a single- or multi-tree SGF file.
    pub fn import_sgf_collection(
        &self,
        path: &Path,
        topic: DojoTopic,
    ) -> Result<Vec<DojoProblem>, CoreError> {
        let (text, _) = crate::sgf::patch::read_sgf_with_encoding(path)?;
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("imported");
        let file_label = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("import.sgf");
        self.import_sgf_str_collection(&text, stem, file_label, topic, "-", None, false)
    }

    /// Import an external SGF problem file into the dojo library (returning the first tree).
    pub fn import_sgf_pack(&self, path: &Path, topic: DojoTopic) -> Result<DojoProblem, CoreError> {
        let mut items = self.import_sgf_collection(path, topic)?;
        items
            .drain(..)
            .next()
            .ok_or_else(|| CoreError::SgfParse("empty SGF problem pack".into()))
    }
}

fn compute_stone_roi(stones: &[Move], size: BoardSize) -> Option<(u8, u8, u8, u8)> {
    let mut coords = stones.iter().filter_map(|m| m.coords);
    let first = coords.next()?;
    let (mut min_x, mut max_x) = (first.x, first.x);
    let (mut min_y, mut max_y) = (first.y, first.y);
    for c in coords {
        min_x = min_x.min(c.x);
        max_x = max_x.max(c.x);
        min_y = min_y.min(c.y);
        max_y = max_y.max(c.y);
    }
    Some((
        min_x.saturating_sub(2),
        (max_x + 2).min(size.x.saturating_sub(1)),
        min_y.saturating_sub(2),
        (max_y + 2).min(size.y.saturating_sub(1)),
    ))
}

fn escape_sgf_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch == '\\' || ch == ']' {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn synthesize_child_problem_sgf(
    tree: &crate::tree::GameTree,
    root_cid: crate::tree::NodeId,
    first_player: Color,
) -> String {
    let size = tree.board_size;
    let sz_prop = if size.x == size.y {
        format!("SZ[{}]", size.x)
    } else {
        format!("SZ[{}:{}]", size.x, size.y)
    };
    let pl_str = if first_player == Color::White { "W" } else { "B" };
    let mut out = String::from("(;GM[1]FF[4]");
    out.push_str(&sz_prop);
    out.push_str("PL[");
    out.push_str(pl_str);
    out.push(']');
    format_node_body(tree, root_cid, true, &mut out);
    out.push(')');
    out
}

fn format_node_body(
    tree: &crate::tree::GameTree,
    root: crate::tree::NodeId,
    root_is_synth: bool,
    out: &mut String,
) {
    enum Step {
        Visit(crate::tree::NodeId, bool),
        OpenParen,
        CloseParen,
    }
    let mut stack = vec![Step::Visit(root, root_is_synth)];
    while let Some(step) = stack.pop() {
        match step {
            Step::OpenParen => out.push('('),
            Step::CloseParen => out.push(')'),
            Step::Visit(nid, is_synth_root) => {
                let node = tree.node(nid);
                if !is_synth_root {
                    out.push(';');
                }
                for (k, vals) in &node.properties {
                    if is_synth_root && matches!(k.as_str(), "GM" | "FF" | "SZ" | "PL") {
                        continue;
                    }
                    if vals.is_empty() {
                        continue;
                    }
                    out.push_str(k);
                    for v in vals {
                        out.push('[');
                        out.push_str(&escape_sgf_text(v));
                        out.push(']');
                    }
                }
                if node.children.len() == 1 {
                    stack.push(Step::Visit(node.children[0], false));
                } else {
                    for &cid in node.children.iter().rev() {
                        stack.push(Step::CloseParen);
                        stack.push(Step::Visit(cid, false));
                        stack.push(Step::OpenParen);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_seed_quarantines_corrupt_json_only() {
        let dir = std::env::temp_dir().join(format!(
            "kata-core-dojo-seed-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let lib = DojoLibrary::new(dir.clone());
        let id = "ext_seed_test";
        let path = lib.problem_path(id).unwrap();

        // Missing file needs seeding.
        assert!(lib.needs_seed(id, &path));

        // Corrupt JSON is quarantined and re-seeded.
        std::fs::write(&path, "{ bad json").unwrap();
        assert!(lib.needs_seed(id, &path));
        assert!(!path.exists());
        assert!(PathBuf::from(format!("{}.corrupt.bak", path.display())).exists());

        // Valid problem does NOT get re-seeded.
        let sample = builtin_starter_problems().into_iter().next().unwrap();
        let mut copy = sample;
        copy.id = id.to_string();
        lib.save(&copy).unwrap();
        assert!(!lib.needs_seed(id, &path));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn to_sgf_preserves_setup_stones_without_solution_tree() {
        let p = DojoProblem {
            id: "setup_only".into(),
            title: "Setup Only".into(),
            topic: DojoTopic::Tesuji,
            rank_label: "2k".into(),
            board_size: BoardSize::square(9),
            first_player: Color::Black,
            komi: 0.0,
            roi: None,
            setup_stones: vec![
                Move::play(Color::Black, 2, 3),
                Move::play(Color::White, 4, 5),
            ],
            solution_tree_sgf: String::new(),
            source_note: "test".into(),
            source_game_gen: None,
            lesson_brief: None,
            srs: SrsCard::default(),
        };
        let sgf = p.to_sgf();
        let parsed = crate::sgf::parse_sgf(&sgf).expect("parse exported SGF");
        let root = parsed.node(parsed.root);
        assert_eq!(root.placements.len(), 2, "expected AB/AW setup stones in {sgf}");
        assert!(root.placements.iter().any(|m| m.player == Color::Black && m.coords == Some(crate::Coord::new(2, 3))));
        assert!(root.placements.iter().any(|m| m.player == Color::White && m.coords == Some(crate::Coord::new(4, 5))));
    }
}
