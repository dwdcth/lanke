//! 本地棋谱库：以一个根目录为边界的 `.sgf`/`.ngf`/`.gib`/`.zgf` 收藏管理。
//!
//! 提供列出（含 sidecar 与根属性嗅探）、按原编码读写、导入、联动改名、
//! 回收站式删除（绝不硬删）、复盘/教练 sidecar JSON 与目录迁移。所有
//! 名字先过 [`RecordLibrary::safe_record_name`]，路径再经 canonicalize
//! 校验必须落在根目录内，防路径穿越与符号链接逃逸。

use std::path::{Path, PathBuf};

use crate::error::CoreError;
use crate::sgf::patch::{
    backup_record_once, node_property_first_value, patch_root_property, read_sgf_with_encoding,
    write_file_atomic, write_sgf_preserving_encoding,
};

/// 棋谱库收录的扩展名（小写比较）。
const GAME_EXTENSIONS: &[&str] = &["sgf", "mgt", "ngf", "gib", "zgf"];

fn is_game_extension(name: &str) -> bool {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    GAME_EXTENSIONS.contains(&ext.as_str())
}

fn file_stem_of(name: &str) -> String {
    Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(name)
        .to_string()
}

fn now_unix_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// 在扩展名前插入 `infix`（无扩展名则直接追加）。
fn insert_before_extension(name: &str, infix: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext)) => format!("{stem}{infix}.{ext}"),
        None => format!("{name}{infix}"),
    }
}

fn sibling_bak(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".bak");
    PathBuf::from(os)
}

/// 棋谱库中的一条记录（嗅探自文件系统与文件内容的根属性）。
#[derive(Debug, Clone)]
pub struct RecordEntry {
    /// 含扩展名的文件名。
    pub name: String,
    pub path: PathBuf,
    pub size_bytes: u64,
    /// 修改时间（Unix 毫秒）。
    pub modified_ms: u64,
    /// `<stem>.review.json` 是否存在。
    pub has_review: bool,
    /// `<stem>.coach.json` 是否存在。
    pub has_coach: bool,
    /// 只读教练 sidecar 前 400 字节嗅探出的 `"cv":<数字>`。
    pub coach_version: Option<u32>,
    /// 根节点 `GN`（读不出为空串）。
    pub note: String,
    /// 根节点 `PB`（读不出为空串）。
    pub black: String,
    /// 根节点 `PW`（读不出为空串）。
    pub white: String,
}

/// 回收站（`root/.trash/`）内的一条棋谱记录。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TrashedRecordEntry {
    pub name: String,
    pub size_bytes: u64,
    pub modified_ms: u64,
    pub has_review: bool,
    pub has_coach: bool,
}

/// 读回的棋谱文本与它所用的编码（保存时按原编码写回）。
#[derive(Debug, Clone)]
pub struct RecordText {
    pub text: String,
    pub encoding: &'static encoding_rs::Encoding,
}

/// 以 `root` 为根的棋谱库。`new` 不做任何 IO。
#[derive(Debug, Clone)]
pub struct RecordLibrary {
    pub root: PathBuf,
}

impl RecordLibrary {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// 校验记录名：拒绝空名、含 `..`/`/`/`\`、控制字符、超过 255 字节、
    /// 以 `.` 开头（隐藏文件 / `.` / `..`）的名字。通过则原样返回。
    pub fn safe_record_name(&self, raw: &str) -> Result<String, CoreError> {
        if raw.is_empty() {
            return Err(CoreError::Config("record name must not be empty".into()));
        }
        if raw.len() > 255 {
            return Err(CoreError::Config(format!(
                "record name longer than 255 bytes: {raw:?}"
            )));
        }
        if raw.starts_with('.') {
            return Err(CoreError::Config(format!(
                "record name must not be hidden/dot-prefixed: {raw:?}"
            )));
        }
        if raw.contains("..") || raw.contains('/') || raw.contains('\\') {
            return Err(CoreError::Config(format!(
                "record name must be a plain file name without separators: {raw:?}"
            )));
        }
        if raw.chars().any(|c| c.is_control()) {
            return Err(CoreError::Config(format!(
                "record name contains control characters: {raw:?}"
            )));
        }
        // Windows 保留设备名（大小写不敏感，取首个 '.' 之前的主干校验）
        let stem = raw.split('.').next().unwrap_or(raw).to_ascii_uppercase();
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
                "record name uses a reserved device name: {raw:?}"
            )));
        }
        Ok(raw.to_string())
    }

    /// canonicalize（文件不存在时 canonicalize 父目录再接回文件名），结果
    /// 必须严格位于 canonical 根目录之内，否则 Err（防穿越/符号链接逃逸）。
    fn ensure_within_root(&self, path: &Path) -> Result<PathBuf, CoreError> {
        let canon_root = self.root.canonicalize()?;
        let canon = match path.canonicalize() {
            Ok(p) => p,
            Err(_) => {
                let parent = path
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("."));
                let canon_parent = parent.canonicalize()?;
                match path.file_name() {
                    Some(name) => canon_parent.join(name),
                    None => {
                        return Err(CoreError::Config(format!(
                            "record path has no file name: {}",
                            path.display()
                        )));
                    }
                }
            }
        };
        if canon.starts_with(&canon_root) {
            Ok(canon)
        } else {
            Err(CoreError::Config(format!(
                "record path escapes the library root: {}",
                path.display()
            )))
        }
    }

    fn game_path(&self, name: &str) -> Result<PathBuf, CoreError> {
        let safe = self.safe_record_name(name)?;
        self.ensure_within_root(&self.root.join(safe))
    }

    fn sidecar_path(&self, name: &str, suffix: &str) -> Result<PathBuf, CoreError> {
        let safe = self.safe_record_name(name)?;
        self.ensure_within_root(&self.root.join(format!("{}{suffix}", file_stem_of(&safe))))
    }

    /// 非递归列出根目录下的棋谱，按修改时间降序（同名兜底）。根目录不
    /// 存在返回空 Vec。每条记录附带 sidecar 探测与根属性嗅探。
    pub fn list(&self) -> Result<Vec<RecordEntry>, CoreError> {
        if !self.root.is_dir() {
            return Ok(Vec::new());
        }
        let mut out: Vec<RecordEntry> = Vec::new();
        for entry in std::fs::read_dir(&self.root)? {
            let entry = entry?;
            if !entry.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || !is_game_extension(&name) {
                continue;
            }
            let path = entry.path();
            let metadata = match entry.metadata() {
                Ok(m) => m,
                Err(_) => continue,
            };
            let modified_ms = metadata
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let stem = file_stem_of(&name);
            let has_review = self.root.join(format!("{stem}.review.json")).is_file();
            let coach_path = self.root.join(format!("{stem}.coach.json"));
            let has_coach = coach_path.is_file();
            let coach_version = if has_coach {
                sniff_coach_version(&coach_path)
            } else {
                None
            };
            let (note, black, white) = sniff_root_properties(&path);
            out.push(RecordEntry {
                name,
                path,
                size_bytes: metadata.len(),
                modified_ms,
                has_review,
                has_coach,
                coach_version,
                note,
                black,
                white,
            });
        }
        out.sort_by(|a, b| {
            b.modified_ms
                .cmp(&a.modified_ms)
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(out)
    }

    /// 读取一份棋谱（safe name + 越界校验 + 编码探测解码）。
    pub fn read(&self, name: &str) -> Result<RecordText, CoreError> {
        let path = self.game_path(name)?;
        let (text, encoding) = read_sgf_with_encoding(&path)?;
        Ok(RecordText { text, encoding })
    }

    /// 保存一份棋谱：safe name → 建根目录 → 首次自动 `.bak` → 按原编码
    /// 编码 → 原子写。
    pub fn save(
        &self,
        name: &str,
        text: &str,
        encoding: &'static encoding_rs::Encoding,
    ) -> Result<(), CoreError> {
        let safe = self.safe_record_name(name)?;
        std::fs::create_dir_all(&self.root)?;
        let path = self.ensure_within_root(&self.root.join(safe))?;
        if path.is_file() {
            backup_record_once(&path)?;
        }
        let encoded = write_sgf_preserving_encoding(text, encoding);
        write_file_atomic(&path, &encoded.bytes)
    }

    /// 把源文件**原字节**拷贝进根目录（目标名 = 源文件名，须过 safe name）。
    /// 目标已存在先 backup_once 再覆盖。返回成功导入的名字列表；非法名或
    /// 源缺失即 Err。
    pub fn import_files(&self, sources: &[PathBuf]) -> Result<Vec<String>, CoreError> {
        std::fs::create_dir_all(&self.root)?;
        let mut imported = Vec::with_capacity(sources.len());
        for src in sources {
            let raw = src.file_name().and_then(|n| n.to_str()).ok_or_else(|| {
                CoreError::Config(format!(
                    "source file name is not valid UTF-8: {}",
                    src.display()
                ))
            })?;
            let name = self.safe_record_name(raw)?;
            if !src.is_file() {
                return Err(CoreError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("source record not found: {}", src.display()),
                )));
            }
            let dst = self.ensure_within_root(&self.root.join(&name))?;
            if dst.is_file() {
                backup_record_once(&dst)?;
            }
            std::fs::copy(src, &dst)?;
            imported.push(name);
        }
        Ok(imported)
    }

    /// 联动改名：主文件 + `.review.json`/`.coach.json` sidecar + 主文件
    /// `.bak`（存在才改）。`new` 已存在时 Err。
    pub fn rename(&self, old: &str, new: &str) -> Result<(), CoreError> {
        let old_path = self.game_path(old)?;
        let new_path = self.game_path(new)?;
        if !old_path.is_file() {
            return Err(CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("record to rename not found: {}", old_path.display()),
            )));
        }
        if new_path.exists() {
            return Err(CoreError::Config(format!(
                "record name already exists: {new:?}"
            )));
        }
        std::fs::rename(&old_path, &new_path)?;
        let old_stem = file_stem_of(old);
        let new_stem = file_stem_of(new);
        for suffix in [".review.json", ".coach.json"] {
            let from = self.root.join(format!("{old_stem}{suffix}"));
            if from.is_file() {
                std::fs::rename(&from, self.root.join(format!("{new_stem}{suffix}")))?;
            }
        }
        let old_bak = sibling_bak(&old_path);
        if old_bak.is_file() {
            std::fs::rename(&old_bak, sibling_bak(&new_path))?;
        }
        Ok(())
    }

    /// 回收站删除：移入 `root/.trash/`（sidecar 与 `.bak` 联动；`.trash`
    /// 内撞名则在扩展名前加 `-<unix毫秒>` 后缀）。**绝不硬删**；返回
    /// `.trash` 内的主文件新路径。
    pub fn trash_delete(&self, name: &str) -> Result<PathBuf, CoreError> {
        let path = self.game_path(name)?;
        if !path.is_file() {
            return Err(CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("record to delete not found: {}", path.display()),
            )));
        }
        let trash_dir = self.root.join(".trash");
        std::fs::create_dir_all(&trash_dir)?;
        let safe = self.safe_record_name(name)?;
        let trashed = move_into_trash(&path, &trash_dir, &safe)?;
        let stem = file_stem_of(&safe);
        for suffix in [".review.json", ".coach.json"] {
            let from = self.root.join(format!("{stem}{suffix}"));
            if from.is_file() {
                let sidecar_name = format!("{stem}{suffix}");
                move_into_trash(&from, &trash_dir, &sidecar_name)?;
            }
        }
        let bak = sibling_bak(&path);
        if bak.is_file()
            && let Some(bak_name) = bak.file_name().and_then(|n| n.to_str())
        {
            move_into_trash(&bak, &trash_dir, bak_name)?;
        }
        Ok(trashed)
    }

    fn trash_path(&self, name: &str) -> Result<PathBuf, CoreError> {
        let safe = self.safe_record_name(name)?;
        let trash_dir = self.root.join(".trash");
        let canon_trash = trash_dir.canonicalize()?;
        let candidate = trash_dir.join(&safe);
        let canon = candidate.canonicalize()?;
        if !canon.starts_with(&canon_trash) {
            return Err(CoreError::Config(format!(
                "trash path escapes .trash: {name}"
            )));
        }
        Ok(canon)
    }

    /// 列出 `.trash/` 中的棋谱（按修改时间倒序）。
    pub fn list_trash(&self) -> Result<Vec<TrashedRecordEntry>, CoreError> {
        let trash_dir = self.root.join(".trash");
        if !trash_dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&trash_dir)? {
            let entry = entry?;
            if !entry.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || !is_game_extension(&name) {
                continue;
            }
            if self.safe_record_name(&name).is_err() {
                continue;
            }
            let meta = entry.metadata()?;
            let modified_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let stem = file_stem_of(&name);
            out.push(TrashedRecordEntry {
                name,
                size_bytes: meta.len(),
                modified_ms,
                has_review: trash_dir.join(format!("{stem}.review.json")).is_file(),
                has_coach: trash_dir.join(format!("{stem}.coach.json")).is_file(),
            });
        }
        out.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms).then_with(|| a.name.cmp(&b.name)));
        Ok(out)
    }

    /// 将回收站中的棋谱（及存在的伴随 sidecar / `.bak`）恢复至根目录。
    /// 若根目录已有同名文件，则在扩展名前附加 `-restored-<unix毫秒>`，绝不覆盖现有棋谱。
    pub fn restore_from_trash(&self, name: &str) -> Result<String, CoreError> {
        let src = self.trash_path(name)?;
        if !src.is_file() {
            return Err(CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("trashed record not found: {name}"),
            )));
        }
        std::fs::create_dir_all(&self.root)?;
        let safe = self.safe_record_name(name)?;
        let mut target_name = safe.clone();
        let mut dst = self.game_path(&target_name)?;
        if dst.exists() {
            target_name = insert_before_extension(&safe, &format!("-restored-{}", now_unix_ms()));
            dst = self.game_path(&target_name)?;
        }
        std::fs::rename(&src, &dst)?;
        let trash_dir = self.root.join(".trash");
        let old_stem = file_stem_of(&safe);
        let new_stem = file_stem_of(&target_name);
        for suffix in [".review.json", ".coach.json"] {
            let csrc = trash_dir.join(format!("{old_stem}{suffix}"));
            let cdst = self.root.join(format!("{new_stem}{suffix}"));
            if csrc.is_file() && !cdst.exists() {
                let _ = std::fs::rename(&csrc, &cdst);
            }
        }
        let bak_src = trash_dir.join(format!("{safe}.bak"));
        let bak_dst = sibling_bak(&dst);
        if bak_src.is_file() && !bak_dst.exists() {
            let _ = std::fs::rename(&bak_src, &bak_dst);
        }
        Ok(target_name)
    }

    /// 彻底删除回收站内的单条棋谱（仅限 `.trash/` 目录内，同步删除伴随 sidecar / `.bak`）。
    pub fn purge_trash_item(&self, name: &str) -> Result<(), CoreError> {
        let src = self.trash_path(name)?;
        let safe = self.safe_record_name(name)?;
        if src.is_file() {
            std::fs::remove_file(&src)?;
        }
        let trash_dir = self.root.join(".trash");
        let stem = file_stem_of(&safe);
        for companion in [
            format!("{stem}.review.json"),
            format!("{stem}.coach.json"),
            format!("{safe}.bak"),
        ] {
            let p = trash_dir.join(&companion);
            if p.is_file() {
                let _ = std::fs::remove_file(&p);
            }
        }
        Ok(())
    }

    /// 清空 `.trash/` 内全部棋谱记录，返回已彻底删除的条数。
    pub fn empty_trash(&self) -> Result<usize, CoreError> {
        let items = self.list_trash()?;
        let mut removed = 0usize;
        for item in items {
            self.purge_trash_item(&item.name)?;
            removed += 1;
        }
        Ok(removed)
    }

    /// 原位改根节点 `GN`（其余字节不动），按原编码写回。
    pub fn set_note(&self, name: &str, note: &str) -> Result<(), CoreError> {
        let record = self.read(name)?;
        let patched = patch_root_property(&record.text, "GN", note)?;
        self.save(name, &patched, record.encoding)
    }

    /// 原位改根节点 `PB`/`PW`（其余字节不动），按原编码写回。
    pub fn set_players(&self, name: &str, black: &str, white: &str) -> Result<(), CoreError> {
        let record = self.read(name)?;
        let patched = patch_root_property(&record.text, "PB", black)?;
        let patched = patch_root_property(&patched, "PW", white)?;
        self.save(name, &patched, record.encoding)
    }

    /// 写 `<stem>.review.json`（原子写）。
    pub fn save_review(&self, name: &str, value: &serde_json::Value) -> Result<(), CoreError> {
        self.save_sidecar(name, ".review.json", value)
    }

    /// 读 `<stem>.review.json`；缺文件返回 `None`。
    pub fn read_review(&self, name: &str) -> Result<Option<serde_json::Value>, CoreError> {
        self.read_sidecar(name, ".review.json")
    }

    /// 写 `<stem>.coach.json`（原子写）。
    pub fn save_coach(&self, name: &str, value: &serde_json::Value) -> Result<(), CoreError> {
        self.save_sidecar(name, ".coach.json", value)
    }

    /// 读 `<stem>.coach.json`；缺文件返回 `None`。
    pub fn read_coach(&self, name: &str) -> Result<Option<serde_json::Value>, CoreError> {
        self.read_sidecar(name, ".coach.json")
    }

    fn save_sidecar(
        &self,
        name: &str,
        suffix: &str,
        value: &serde_json::Value,
    ) -> Result<(), CoreError> {
        std::fs::create_dir_all(&self.root)?;
        let path = self.sidecar_path(name, suffix)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string(value)?;
        write_file_atomic(&path, text.as_bytes())
    }

    fn read_sidecar(
        &self,
        name: &str,
        suffix: &str,
    ) -> Result<Option<serde_json::Value>, CoreError> {
        let path = self.sidecar_path(name, suffix)?;
        match std::fs::read_to_string(&path) {
            Ok(text) => Ok(Some(serde_json::from_str(&text)?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// 把 `from` 目录下的所有棋谱文件及伴随 sidecar（`.review.json` /
    /// `.coach.json` / `.bak`）移入根目录（根目录已有同名则跳过），返回
    /// 移动的棋谱数。跨文件系统时退化为拷贝 + 删除源文件。
    pub fn migrate_dir(&self, from: &Path) -> Result<usize, CoreError> {
        if !from.is_dir() {
            return Ok(0);
        }
        std::fs::create_dir_all(&self.root)?;
        if let (Ok(canon_from), Ok(canon_root)) = (from.canonicalize(), self.root.canonicalize())
            && canon_from == canon_root
        {
            return Ok(0);
        }
        let move_file = |src: &Path, dst: &Path| -> Result<(), CoreError> {
            if std::fs::rename(src, dst).is_err() {
                std::fs::copy(src, dst)?;
                std::fs::remove_file(src)?;
            }
            Ok(())
        };
        let mut moved = 0usize;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            if !entry.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || !is_game_extension(&name) {
                continue;
            }
            // 名字过不了安全校验的源文件直接跳过，不中断整个迁移
            if self.safe_record_name(&name).is_err() {
                continue;
            }
            let dst = self.root.join(&name);
            if dst.exists() {
                continue;
            }
            let src = entry.path();
            move_file(&src, &dst)?;
            let stem = file_stem_of(&name);
            for companion in [
                format!("{stem}.review.json"),
                format!("{stem}.coach.json"),
                format!("{name}.bak"),
            ] {
                let csrc = from.join(&companion);
                let cdst = self.root.join(&companion);
                if csrc.is_file() && !cdst.exists() {
                    let _ = move_file(&csrc, &cdst);
                }
            }
            moved += 1;
        }
        Ok(moved)
    }
}

fn move_into_trash(src: &Path, trash_dir: &Path, name: &str) -> Result<PathBuf, CoreError> {
    let mut dst = trash_dir.join(name);
    if dst.exists() {
        dst = trash_dir.join(insert_before_extension(
            name,
            &format!("-{}", now_unix_ms()),
        ));
    }
    std::fs::rename(src, &dst)?;
    Ok(dst)
}

/// 只读教练 sidecar 的前 400 字节，找 `"cv":<数字>`。
fn sniff_coach_version(path: &Path) -> Option<u32> {
    use std::io::Read;

    const CAP: usize = 400;
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = [0u8; CAP];
    let n = file.read(&mut buf).ok()?;
    let hay = &buf[..n];
    let pat = b"\"cv\"";
    let is_ws = |b: u8| matches!(b, b' ' | b'\t' | b'\r' | b'\n');
    let mut i = 0usize;
    while i + pat.len() <= hay.len() {
        if &hay[i..i + pat.len()] != pat {
            i += 1;
            continue;
        }
        let mut j = i + pat.len();
        while j < hay.len() && is_ws(hay[j]) {
            j += 1;
        }
        if j < hay.len() && hay[j] == b':' {
            j += 1;
            while j < hay.len() && is_ws(hay[j]) {
                j += 1;
            }
            let start = j;
            while j < hay.len() && hay[j].is_ascii_digit() {
                j += 1;
            }
            if j > start
                && let Ok(value) = std::str::from_utf8(&hay[start..j])
                    .unwrap_or_default()
                    .parse::<u32>()
            {
                return Some(value);
            }
        }
        i += 1;
    }
    None
}

/// 仅读文件头 4 KiB、解码后扫首个（根）节点的 GN/PB/PW；若头 4 KiB 被大段 AB/AW 填满且仍缺属性，回退再读最多 128 KiB。
fn sniff_root_properties(path: &Path) -> (String, String, String) {
    use std::io::Read as _;
    const CAP: u64 = 4096;
    const FALLBACK_CAP: u64 = 128 * 1024;
    let empty = (String::new(), String::new(), String::new());
    let parse = |bytes: &[u8]| {
        let text = crate::sgf::decode_sgf_bytes(bytes);
        let get = |key: &str| node_property_first_value(&text, 0, key).unwrap_or_default();
        (get("GN"), get("PB"), get("PW"))
    };
    let Ok(mut file) = std::fs::File::open(path) else {
        return empty;
    };
    let mut bytes = Vec::with_capacity(CAP as usize);
    if file.by_ref().take(CAP).read_to_end(&mut bytes).is_err() {
        return empty;
    }
    fn safe_slice(buf: &[u8]) -> &[u8] {
        if buf.len() == CAP as usize {
            // Trim trailing incomplete UTF-8 continuation bytes so CAP never splits a codepoint
            let mut end = buf.len();
            let mut back = 0usize;
            while end > 0 && back < 4 && (buf[end - 1] & 0b1100_0000) == 0b1000_0000 {
                end -= 1;
                back += 1;
            }
            if end > 0 && back < 4 && buf[end - 1] >= 0xC0 {
                let expected = if buf[end - 1] >= 0xF0 {
                    4
                } else if buf[end - 1] >= 0xE0 {
                    3
                } else {
                    2
                };
                if back + 1 < expected {
                    return &buf[..end - 1];
                }
            }
        }
        buf
    }
    let first = parse(safe_slice(&bytes));
    if bytes.len() == CAP as usize
        && (first.0.is_empty() || first.1.is_empty() || first.2.is_empty())
        && file
            .take(FALLBACK_CAP - CAP)
            .read_to_end(&mut bytes)
            .is_ok()
    {
        return parse(&bytes);
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_library(tag: &str) -> (RecordLibrary, PathBuf) {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "kata-core-records-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        (RecordLibrary::new(root.clone()), root)
    }

    const SAMPLE: &str =
        "(;GM[1]FF[4]CA[UTF-8]SZ[19]RU[japanese]GN[note0]PB[黑方]PW[白方];B[pd];W[dp])";

    #[test]
    fn safe_record_name_rejects_traversal_and_junk() {
        let (lib, root) = temp_library("safe");
        for bad in [
            "",
            "../x.sgf",
            "..",
            "/etc/passwd",
            "sub/dir/x.sgf",
            "a\\b.sgf",
            ".hidden.sgf",
            ".",
            "x\u{7}y.sgf",
            "aaaa\u{0}.sgf",
        ] {
            assert!(
                lib.safe_record_name(bad).is_err(),
                "{bad:?} must be rejected"
            );
        }
        let too_long = format!("{}.sgf", "a".repeat(252));
        assert!(lib.safe_record_name(&too_long).is_err());
        for good in ["ok.sgf", "棋谱 01.zgf", "a.b.ngf", "x".repeat(200).as_str()] {
            assert_eq!(lib.safe_record_name(good).unwrap(), good);
        }
        // save / read 同样拒绝（防穿越的第二道闸在 ensure_within_root）
        assert!(lib.save("../evil.sgf", SAMPLE, encoding_rs::UTF_8).is_err());
        assert!(
            lib.save("/tmp/evil.sgf", SAMPLE, encoding_rs::UTF_8)
                .is_err()
        );
        assert!(
            lib.save("sub/evil.sgf", SAMPLE, encoding_rs::UTF_8)
                .is_err()
        );
        assert!(lib.read("../evil.sgf").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ensure_within_root_blocks_symlink_escape() {
        let (lib, root) = temp_library("symlink");
        let _ = (&lib, &root); // 非 unix 构建下也消耗这两个绑定
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc", root.join("escape")).unwrap();
        #[cfg(unix)]
        {
            let inside = lib.ensure_within_root(&root.join("escape/passwd"));
            assert!(inside.is_err());
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn save_backs_up_once_and_preserves_gbk_encoding() {
        let (lib, root) = temp_library("save");
        let text = "(;GM[1]FF[4]CA[gbk]GN[古谱]PB[施襄夏]PW[范西屏];B[pd];W[dp])";
        lib.save("game.sgf", text, encoding_rs::GBK).unwrap();
        // 无 .bak（首次保存前文件不存在）
        assert!(!root.join("game.sgf.bak").exists());
        let v2 = text.replace("古谱", "新谱");
        lib.save("game.sgf", &v2, encoding_rs::GBK).unwrap();
        let bak = root.join("game.sgf.bak");
        assert!(bak.exists(), "second save creates the one-time backup");
        let (bak_bytes, _, _) = encoding_rs::GBK.encode(text);
        assert_eq!(std::fs::read(&bak).unwrap(), bak_bytes.as_ref());
        // 第三次保存不再换备份
        lib.save("game.sgf", text, encoding_rs::GBK).unwrap();
        assert_eq!(std::fs::read(&bak).unwrap(), bak_bytes.as_ref());
        // 读回：内容与编码都保真
        let record = lib.read("game.sgf").unwrap();
        assert_eq!(record.text, text);
        assert_eq!(record.encoding, encoding_rs::GBK);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn list_sniffs_sidecars_root_props_and_coach_version() {
        let (lib, root) = temp_library("list");
        std::fs::write(root.join("a.sgf"), SAMPLE).unwrap();
        std::fs::write(root.join("a.review.json"), r#"{"k":1}"#).unwrap();
        std::fs::write(root.join("a.coach.json"), r#"{"cv":10,"moves":[]}"#).unwrap();
        std::fs::write(root.join("b.zgf"), "(;GM[1];B[dd])").unwrap();
        std::fs::write(root.join("ignore.txt"), "x").unwrap();

        let entries = lib.list().unwrap();
        assert_eq!(entries.len(), 2, "only game extensions are listed");
        let a = entries.iter().find(|e| e.name == "a.sgf").unwrap();
        assert!(a.has_review && a.has_coach);
        assert_eq!(a.coach_version, Some(10));
        assert_eq!(a.note, "note0");
        assert_eq!(a.black, "黑方");
        assert_eq!(a.white, "白方");
        assert_eq!(a.path, root.join("a.sgf"));
        assert!(a.size_bytes > 0);
        let b = entries.iter().find(|e| e.name == "b.zgf").unwrap();
        assert!(!b.has_review && !b.has_coach && b.coach_version.is_none());
        assert_eq!(b.note, "");

        // cv 藏在 400 字节之后 → 嗅探不到
        let mut fat = String::from(r#"{"pad":""#);
        fat.push_str(&"x".repeat(450));
        fat.push_str(r#","cv":7}"#);
        std::fs::write(root.join("a.coach.json"), &fat).unwrap();
        let entries = lib.list().unwrap();
        let a = entries.iter().find(|e| e.name == "a.sgf").unwrap();
        assert_eq!(
            a.coach_version, None,
            "cv beyond the first 400 bytes is invisible"
        );
        // cv 在前 400 字节内（带空白的宽松 JSON）仍可嗅探
        std::fs::write(root.join("a.coach.json"), b"{ \"cv\" : 42 }").unwrap();
        let entries = lib.list().unwrap();
        let a = entries.iter().find(|e| e.name == "a.sgf").unwrap();
        assert_eq!(a.coach_version, Some(42));

        // 根目录不存在 → 空 Vec
        let missing = RecordLibrary::new(root.join("nope"));
        assert!(missing.list().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn list_orders_by_modified_desc() {
        let (lib, root) = temp_library("order");
        std::fs::write(root.join("old.sgf"), SAMPLE).unwrap();
        std::fs::write(root.join("new.sgf"), SAMPLE).unwrap();
        // 显式把 new.sgf 的 mtime 拨到未来，避免同秒 mtime 的排序抖动
        let future = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
        set_mtime(&root.join("new.sgf"), future);
        let names: Vec<String> = lib.list().unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(names.first().map(String::as_str), Some("new.sgf"));
        let _ = std::fs::remove_dir_all(&root);
    }

    fn set_mtime(path: &Path, t: std::time::SystemTime) {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(t))
            .unwrap();
    }

    #[test]
    fn rename_moves_sidecars_and_bak() {
        let (lib, root) = temp_library("rename");
        std::fs::write(root.join("a.sgf"), SAMPLE).unwrap();
        std::fs::write(root.join("a.review.json"), r#"{"k":1}"#).unwrap();
        std::fs::write(root.join("a.coach.json"), r#"{"cv":3}"#).unwrap();
        std::fs::write(root.join("a.sgf.bak"), "old bytes").unwrap();

        lib.rename("a.sgf", "b.sgf").unwrap();
        assert!(!root.join("a.sgf").exists());
        assert!(root.join("b.sgf").is_file());
        assert!(root.join("b.review.json").is_file());
        assert!(root.join("b.coach.json").is_file());
        assert!(root.join("b.sgf.bak").is_file());
        assert!(!root.join("a.review.json").exists());
        assert!(!root.join("a.coach.json").exists());
        assert!(!root.join("a.sgf.bak").exists());

        // 目标已存在 → Err
        std::fs::write(root.join("c.sgf"), SAMPLE).unwrap();
        assert!(lib.rename("b.sgf", "c.sgf").is_err());
        // 源不存在 → Err
        assert!(lib.rename("ghost.sgf", "d.sgf").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn trash_delete_moves_without_deleting() {
        let (lib, root) = temp_library("trash");
        std::fs::write(root.join("a.sgf"), SAMPLE).unwrap();
        std::fs::write(root.join("a.review.json"), r#"{"k":1}"#).unwrap();
        let trashed = lib.trash_delete("a.sgf").unwrap();
        assert_eq!(trashed, root.join(".trash").join("a.sgf"));
        assert!(trashed.is_file(), "record moved, not deleted");
        assert!(root.join(".trash").join("a.review.json").is_file());
        assert!(!root.join("a.sgf").exists());
        assert!(!root.join("a.review.json").exists());

        // 再次删除同名记录 → 扩展名前加 -毫秒 后缀，不覆盖
        std::fs::write(root.join("a.sgf"), SAMPLE).unwrap();
        let trashed2 = lib.trash_delete("a.sgf").unwrap();
        let name2 = trashed2.file_name().unwrap().to_string_lossy().to_string();
        assert!(
            name2.starts_with("a-") && name2.ends_with(".sgf"),
            "{name2}"
        );
        assert!(trashed2.is_file());
        assert!(trashed.is_file(), "earlier trashed copy survives");
        assert!(lib.trash_delete("ghost.sgf").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn set_note_and_players_patch_in_place() {
        let (lib, root) = temp_library("setnote");
        lib.save("a.sgf", SAMPLE, encoding_rs::UTF_8).unwrap();
        lib.set_note("a.sgf", "座子制古谱").unwrap();
        let updated = std::fs::read_to_string(root.join("a.sgf")).unwrap();
        assert!(updated.contains("GN[座子制古谱]"));
        // GN 之后的属性链逐字节不动
        assert!(updated.contains("GN[座子制古谱]PB[黑方]PW[白方];B[pd];W[dp]"));
        assert!(updated.contains("RU[japanese]"));
        assert_eq!(lib.read("a.sgf").unwrap().text, updated);

        lib.set_players("a.sgf", "新黑", "新白").unwrap();
        let updated = std::fs::read_to_string(root.join("a.sgf")).unwrap();
        assert!(updated.contains("PB[新黑]"));
        assert!(updated.contains("PW[新白]"));
        assert!(updated.contains("GN[座子制古谱]"));
        assert!(updated.contains("RU[japanese]"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn review_and_coach_sidecar_roundtrip() {
        let (lib, root) = temp_library("sidecar");
        lib.save("a.sgf", SAMPLE, encoding_rs::UTF_8).unwrap();
        assert!(lib.read_review("a.sgf").unwrap().is_none());
        assert!(lib.read_coach("a.sgf").unwrap().is_none());

        let review = serde_json::json!({"moves": [1, 2, 3], "done": true});
        lib.save_review("a.sgf", &review).unwrap();
        assert_eq!(lib.read_review("a.sgf").unwrap(), Some(review));
        assert!(root.join("a.review.json").is_file());

        let coach = serde_json::json!({"cv": 5, "entries": []});
        lib.save_coach("a.sgf", &coach).unwrap();
        assert_eq!(lib.read_coach("a.sgf").unwrap(), Some(coach));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn import_files_copies_bytes_and_backs_up_existing() {
        let (lib, root) = temp_library("import");
        let src_dir = root.join("src");
        std::fs::create_dir_all(&src_dir).unwrap();
        let s1 = src_dir.join("in.sgf");
        std::fs::write(&s1, SAMPLE.as_bytes()).unwrap();
        // 非法名（点前缀）源 → Err，不产生任何半拷贝
        let s_bad = src_dir.join("..evil.sgf");
        std::fs::write(&s_bad, b"x").unwrap();

        let imported = lib.import_files(std::slice::from_ref(&s1)).unwrap();
        assert_eq!(imported, vec!["in.sgf".to_string()]);
        assert_eq!(
            std::fs::read(root.join("in.sgf")).unwrap(),
            SAMPLE.as_bytes()
        );
        assert!(lib.import_files(&[s_bad]).is_err());
        assert!(lib.import_files(&[src_dir.join("missing.sgf")]).is_err());

        // 覆盖已存在目标前先备份
        std::fs::write(&s1, "(;GM[1]CHANGED)").unwrap();
        lib.import_files(&[s1]).unwrap();
        assert!(root.join("in.sgf.bak").is_file());
        assert_eq!(
            std::fs::read(root.join("in.sgf")).unwrap(),
            b"(;GM[1]CHANGED)"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn migrate_dir_moves_game_files_and_skips_duplicates() {
        let (lib, root) = temp_library("migrate");
        let from = root.join("from");
        std::fs::create_dir_all(&from).unwrap();
        std::fs::write(from.join("m1.sgf"), SAMPLE).unwrap();
        std::fs::write(from.join("m2.ngf"), "WE1\nGR1\n").unwrap();
        std::fs::write(from.join("skip.txt"), "x").unwrap();
        std::fs::write(root.join("dup.sgf"), "already here").unwrap();
        std::fs::write(from.join("dup.sgf"), SAMPLE).unwrap();

        assert_eq!(lib.migrate_dir(&from).unwrap(), 2);
        assert!(root.join("m1.sgf").is_file());
        assert!(root.join("m2.ngf").is_file());
        assert!(!root.join("skip.txt").exists(), "txt is not migrated");
        assert!(!from.join("m1.sgf").exists(), "source moved away");
        assert_eq!(
            std::fs::read_to_string(root.join("dup.sgf")).unwrap(),
            "already here",
            "existing name wins"
        );
        assert!(from.join("dup.sgf").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reserved_windows_device_names_rejected_and_hidden_files_skipped() {
        let (lib, root) = temp_library("reserved_hidden");
        for bad in ["CON.sgf", "nul.sgf", "com1", "LPT9.ngf", "aux.gib"] {
            assert!(lib.safe_record_name(bad).is_err(), "should reject {bad}");
        }
        assert!(lib.safe_record_name("console.sgf").is_ok());

        std::fs::write(root.join(".hidden.sgf"), SAMPLE).unwrap();
        std::fs::write(root.join("visible.sgf"), SAMPLE).unwrap();
        let names: Vec<String> = lib.list().unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(names, vec!["visible.sgf".to_string()]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn trash_list_restore_collision_purge_and_empty() {
        let (lib, root) = temp_library("trash_ops");
        lib.save("a.sgf", SAMPLE, encoding_rs::UTF_8).unwrap();
        lib.save_review("a.sgf", &serde_json::json!({"ok": true}))
            .unwrap();
        lib.save("b.sgf", SAMPLE, encoding_rs::UTF_8).unwrap();
        lib.save("c.sgf", SAMPLE, encoding_rs::UTF_8).unwrap();

        lib.trash_delete("a.sgf").unwrap();
        lib.trash_delete("b.sgf").unwrap();
        lib.trash_delete("c.sgf").unwrap();
        assert!(lib.list().unwrap().is_empty());

        let trashed = lib.list_trash().unwrap();
        assert_eq!(trashed.len(), 3);
        let a_entry = trashed.iter().find(|e| e.name == "a.sgf").unwrap();
        assert!(a_entry.has_review);
        assert!(!a_entry.has_coach);

        // Path traversal rejected.
        assert!(lib.restore_from_trash("../a.sgf").is_err());
        assert!(lib.purge_trash_item("../a.sgf").is_err());

        // Restore with collision does NOT overwrite existing file.
        lib.save("a.sgf", "(;GM[1]GN[active])", encoding_rs::UTF_8)
            .unwrap();
        let restored_name = lib.restore_from_trash("a.sgf").unwrap();
        assert!(restored_name.starts_with("a-restored-"));
        assert!(root.join(&restored_name).is_file());
        assert_eq!(
            std::fs::read_to_string(root.join("a.sgf")).unwrap(),
            "(;GM[1]GN[active])"
        );

        // Purge single item.
        lib.purge_trash_item("b.sgf").unwrap();
        assert_eq!(lib.list_trash().unwrap().len(), 1);

        // Empty remaining trash.
        assert!(lib.empty_trash().unwrap() == 1);
        assert!(lib.list_trash().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sniff_root_properties_falls_back_past_4kib() {
        let (_lib, root) = temp_library("sniff_fallback");
        let filler = "[aa]".repeat(1200); // ~4.8 KiB of AB values before GN/PB/PW
        let sgf = format!("(;GM[1]FF[4]SZ[19]AB{filler}GN[大谱标题]PB[甲]PW[乙];B[pd])");
        let p = root.join("large_root.sgf");
        std::fs::write(&p, sgf.as_bytes()).unwrap();
        let (gn, pb, pw) = sniff_root_properties(&p);
        assert_eq!(gn, "大谱标题");
        assert_eq!(pb, "甲");
        assert_eq!(pw, "乙");
        let _ = std::fs::remove_dir_all(&root);
    }
}
