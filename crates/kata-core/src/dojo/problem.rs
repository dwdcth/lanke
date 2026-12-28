//! Dojo problem model and path-safe local JSON library.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::sgf::patch::write_file_atomic;
use crate::types::{BoardSize, Color, Move};

use super::builtin::builtin_starter_problems;
use super::srs::SrsCard;

/// Topic classification in traditional Chinese Go terminology.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DojoTopic {
    LifeDeath,
    Tesuji,
    Endgame,
    Ko,
    FromMistake,
}

impl DojoTopic {
    pub fn label_zh(self) -> &'static str {
        match self {
            DojoTopic::LifeDeath => "死活题",
            DojoTopic::Tesuji => "手筋题",
            DojoTopic::Endgame => "官子题",
            DojoTopic::Ko => "劫争题",
            DojoTopic::FromMistake => "实战错题",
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
    #[serde(default)]
    pub srs: SrsCard,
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
            if let Ok(text) = std::fs::read_to_string(entry.path())
                && let Ok(problem) = serde_json::from_str::<DojoProblem>(&text)
            {
                out.push(problem);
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

    /// Import an external SGF problem file into the dojo library.
    pub fn import_sgf_pack(&self, path: &Path, topic: DojoTopic) -> Result<DojoProblem, CoreError> {
        let (text, _) = crate::sgf::patch::read_sgf_with_encoding(path)?;
        let tree = crate::sgf::parse_sgf(&text)?;
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("imported")
            .replace(['/', '\\', ' '], "_");
        let safe_id = Self::safe_problem_id(&stem)?;
        let root_node = tree.node(tree.root);
        let title = root_node
            .get_property("GN")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&safe_id)
            .to_string();
        let problem = DojoProblem {
            id: safe_id,
            title,
            topic,
            rank_label: root_node
                .get_property("BR")
                .unwrap_or("-")
                .to_string(),
            board_size: tree.board_size,
            first_player: tree.next_player(tree.root),
            komi: tree.komi,
            roi: None,
            setup_stones: root_node.placements.clone(),
            solution_tree_sgf: text,
            source_note: path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("import")
                .to_string(),
            source_game_gen: None,
            srs: SrsCard::default(),
        };
        self.save(&problem)?;
        Ok(problem)
    }
}
