//! Binary schema, keyspace constants, and big-endian key encoders for `kata-db`.
//!
//! All numeric keys are big-endian (`to_be_bytes()`) so `fjall`'s lexicographic
//! byte order matches numeric and chronological order.

use serde::{Deserialize, Serialize};

pub const DB_SCHEMA_VERSION: u16 = 1;
pub const UNKNOWN_PLAYER_ID: u32 = 0;
pub const SEED_PLAYER_ID_MAX: u32 = 999_999;
pub const DYNAMIC_PLAYER_ID_START: u32 = 1_000_000;

/// Threshold below which compact metadata summaries are cached in memory for
/// instant multi-facet filtering; above this count queries stream over `sys_idx`.
pub const IN_MEMORY_SUMMARY_CAP: usize = 100_000;

// Keyspace names (7 keyspaces total).
pub const KS_GAMES_META: &str = "games_meta";
pub const KS_GAMES_SGF: &str = "games_sgf";
pub const KS_GAMES_EXT: &str = "games_ext";
pub const KS_DEDUP_IDX: &str = "dedup_idx";
pub const KS_PLAYER_GAMES: &str = "player_games";
pub const KS_PLAYERS: &str = "players";
pub const KS_SYS_IDX: &str = "sys_idx";

// `games_ext` key prefixes (KV separated).
pub const EXT_AI_EVAL: u8 = b'A';
pub const EXT_COACH: u8 = b'C';
pub const EXT_TRANSLATION: u8 = b'T';

// `dedup_idx` key prefixes.
pub const DEDUP_RAW: u8 = b'R';
pub const DEDUP_CANONICAL: u8 = b'C';
pub const DEDUP_PREFIX60: u8 = b'P';

// `sys_idx` namespace prefixes.
pub const SYS_DATE_IDX: u8 = b'D';
pub const SYS_TRASH_IDX: u8 = b'T';
pub const SYS_COLL_MEMBER: u8 = b'L';
pub const SYS_COLL_META: u8 = b'K';
pub const SYS_PLAYER_ALIAS: u8 = b'A';
pub const SYS_PHRASE_CACHE: u8 = b'P';
pub const SYS_META: u8 = b'M';
pub const SYS_DOJO_ITEM: u8 = b'J';
pub const SYS_DOJO_TOPIC_IDX: u8 = b'j';
pub const SYS_DOJO_DEDUP: u8 = b'H';
pub const SYS_DOJO_PACK: u8 = b'k';
pub const SYS_DOJO_DUE_IDX: u8 = b'u';
pub const SYS_PLAYER_OPENING_IDX: u8 = b'o';
pub const SYS_FOX_CHESSID: u8 = b'F';

// `GameMeta::flags` bit constants.
pub const FLAG_HAS_COMMENTS: u32 = 1 << 0;
pub const FLAG_HAS_VARIATIONS: u32 = 1 << 1;
pub const FLAG_AI_ANALYZED: u32 = 1 << 2;
pub const FLAG_HAS_COACH: u32 = 1 << 3;
pub const FLAG_HAS_I18N: u32 = 1 << 4;
pub const FLAG_TRASHED: u32 = 1 << 5;
pub const FLAG_IS_HANDICAP: u32 = 1 << 6;
pub const FLAG_USER_EDITED: u32 = 1 << 7;

// `PerGameStyleVec::valid_mask` bits (used by Phase 2 aggregator).
pub const VALID_GAME_SAMPLE: u8 = 1 << 0;
pub const VALID_OPENING_LOW: u8 = 1 << 1;
pub const VALID_CONTACT: u8 = 1 << 2;
pub const VALID_TENUKI: u8 = 1 << 3;
pub const VALID_CORNER_PREF: u8 = 1 << 4;

// `PerGameStyleVec::flags` bits (O(1) W/L/D & trash filtering without reading `games_meta`).
pub const STYLE_FLAG_HANDICAP: u8 = 1 << 0;
pub const STYLE_FLAG_STD19: u8 = 1 << 1;
pub const STYLE_FLAG_WIN: u8 = 1 << 2;
pub const STYLE_FLAG_LOSS: u8 = 1 << 3;
pub const STYLE_FLAG_DRAW: u8 = 1 << 4;
pub const STYLE_FLAG_TRASHED: u8 = 1 << 7;

// `GameMeta::opening_code` values (Phase 2 D4-invariant opening classifier).
pub const OPENING_UNKNOWN: u16 = 0;
pub const OPENING_DOUBLE_STAR: u16 = 1;
pub const OPENING_SANRENSEI: u16 = 2;
pub const OPENING_CHINESE: u16 = 3;
pub const OPENING_MINI_CHINESE: u16 = 4;
pub const OPENING_KOBAYASHI: u16 = 5;
pub const OPENING_SHUSAKU: u16 = 6;
pub const OPENING_STAR_KOMOKU: u16 = 7;
pub const OPENING_CROSS_FUSEKI: u16 = 8;
pub const OPENING_SAN_SAN: u16 = 9;
pub const OPENING_TAKAMOKU_MOKUHAZUSHI: u16 = 10;
pub const OPENING_MIRROR_GO: u16 = 11;

pub fn opening_i18n_key(code: u16) -> Option<&'static str> {
    match code {
        OPENING_DOUBLE_STAR => Some("opening:code_double_star"),
        OPENING_SANRENSEI => Some("opening:code_sanrensei"),
        OPENING_CHINESE => Some("opening:code_chinese"),
        OPENING_MINI_CHINESE => Some("opening:code_mini_chinese"),
        OPENING_KOBAYASHI => Some("opening:code_kobayashi"),
        OPENING_SHUSAKU => Some("opening:code_shusaku"),
        OPENING_STAR_KOMOKU => Some("opening:code_star_komoku"),
        OPENING_CROSS_FUSEKI => Some("opening:code_cross_fuseki"),
        OPENING_SAN_SAN => Some("opening:code_san_san"),
        OPENING_TAKAMOKU_MOKUHAZUSHI => Some("opening:code_takamoku"),
        OPENING_MIRROR_GO => Some("opening:code_mirror_go"),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Big-endian key encoders
// ---------------------------------------------------------------------------

#[inline]
pub fn game_key(game_id: u64) -> [u8; 8] {
    game_id.to_be_bytes()
}

#[inline]
pub fn edition_key(game_id: u64, edition_id: u16) -> [u8; 10] {
    let mut k = [0u8; 10];
    k[0..8].copy_from_slice(&game_id.to_be_bytes());
    k[8..10].copy_from_slice(&edition_id.to_be_bytes());
    k
}

#[inline]
pub fn ext_key(kind: u8, game_id: u64) -> [u8; 9] {
    let mut k = [0u8; 9];
    k[0] = kind;
    k[1..9].copy_from_slice(&game_id.to_be_bytes());
    k
}

#[inline]
pub fn ext_lang_key(kind: u8, game_id: u64, lang_id: u8) -> [u8; 10] {
    let mut k = [0u8; 10];
    k[0] = kind;
    k[1..9].copy_from_slice(&game_id.to_be_bytes());
    k[9] = lang_id;
    k
}

#[inline]
pub fn dedup_key(tag: u8, hash: &[u8; 32]) -> [u8; 33] {
    let mut k = [0u8; 33];
    k[0] = tag;
    k[1..33].copy_from_slice(hash);
    k
}

/// 17-byte covering index key: `player_id(4B) + yyyymmdd(4B) + is_white(1B) + game_id(8B)`.
#[inline]
pub fn player_game_key(player_id: u32, yyyymmdd: u32, is_white: bool, game_id: u64) -> [u8; 17] {
    let mut k = [0u8; 17];
    k[0..4].copy_from_slice(&player_id.to_be_bytes());
    k[4..8].copy_from_slice(&yyyymmdd.to_be_bytes());
    k[8] = u8::from(is_white);
    k[9..17].copy_from_slice(&game_id.to_be_bytes());
    k
}

#[inline]
pub fn player_game_prefix(player_id: u32) -> [u8; 4] {
    player_id.to_be_bytes()
}

#[inline]
pub fn player_game_range(player_id: u32, min_date: u32, max_date: u32) -> ([u8; 17], [u8; 17]) {
    let mut start = [0u8; 17];
    start[0..4].copy_from_slice(&player_id.to_be_bytes());
    start[4..8].copy_from_slice(&min_date.to_be_bytes());
    let mut end = [0xFFu8; 17];
    end[0..4].copy_from_slice(&player_id.to_be_bytes());
    end[4..8].copy_from_slice(&max_date.to_be_bytes());
    (start, end)
}

#[inline]
pub fn player_key(player_id: u32) -> [u8; 4] {
    player_id.to_be_bytes()
}

#[inline]
pub fn player_alias_key(norm_alias: &str) -> Vec<u8> {
    let mut k = Vec::with_capacity(1 + norm_alias.len());
    k.push(SYS_PLAYER_ALIAS);
    k.extend_from_slice(norm_alias.as_bytes());
    k
}

/// Key mapping a FoxWQ `chessid` to its `(game_id, edition_id)` in `sys_idx`.
#[inline]
pub fn fox_chessid_key(chessid: &str) -> Vec<u8> {
    let mut k = Vec::with_capacity(1 + chessid.len());
    k.push(SYS_FOX_CHESSID);
    k.extend_from_slice(chessid.as_bytes());
    k
}

/// Stable persisted language IDs for `games_ext[EXT_TRANSLATION]` and `SYS_PHRASE_CACHE`.
/// Never rely on enum discriminant order.
pub fn lang_to_id(lang: kata_core::Lang) -> u8 {
    match lang {
        kata_core::Lang::ZhCn => 1,
        kata_core::Lang::ZhTw => 2,
        kata_core::Lang::En => 3,
        kata_core::Lang::Jp => 4,
        kata_core::Lang::Ko => 5,
        kata_core::Lang::De => 6,
        kata_core::Lang::Fr => 7,
        kata_core::Lang::Ru => 8,
        kata_core::Lang::Ua => 9,
        kata_core::Lang::Tr => 10,
    }
}

#[inline]
pub fn phrase_cache_key(lang_id: u8, phrase_hash: &[u8; 32]) -> [u8; 34] {
    let mut k = [0u8; 34];
    k[0] = SYS_PHRASE_CACHE;
    k[1] = lang_id;
    k[2..34].copy_from_slice(phrase_hash);
    k
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TranslationViewMode {
    #[default]
    Original,
    Translated,
    Bilingual,
}

/// Cached on-demand LLM translation for one game edition & target language.
/// Keyed in `games_ext` under `ext_lang_key(EXT_TRANSLATION, game_id, target_lang_id)`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GameTranslation {
    pub edition_id: u16,
    pub target_lang_id: u8,
    pub source_content_hash: [u8; 32],
    pub model_name: String,
    pub event: Option<String>,
    pub game_name: Option<String>,
    pub game_comment: Option<String>,
    /// Deterministic DFS child-index paths (`""` = root, `"0"` = first child, `"0.1"` = second child of first child).
    pub node_comments: std::collections::BTreeMap<String, String>,
    pub updated_ms: u64,
}

#[inline]
pub fn date_idx_key(yyyymmdd: u32, game_id: u64) -> [u8; 13] {
    let mut k = [0u8; 13];
    k[0] = SYS_DATE_IDX;
    k[1..5].copy_from_slice(&yyyymmdd.to_be_bytes());
    k[5..13].copy_from_slice(&game_id.to_be_bytes());
    k
}

#[inline]
pub fn trash_idx_key(yyyymmdd: u32, game_id: u64) -> [u8; 13] {
    let mut k = [0u8; 13];
    k[0] = SYS_TRASH_IDX;
    k[1..5].copy_from_slice(&yyyymmdd.to_be_bytes());
    k[5..13].copy_from_slice(&game_id.to_be_bytes());
    k
}

#[inline]
pub fn coll_member_key(collection_id: u32, yyyymmdd: u32, game_id: u64) -> [u8; 17] {
    let mut k = [0u8; 17];
    k[0] = SYS_COLL_MEMBER;
    k[1..5].copy_from_slice(&collection_id.to_be_bytes());
    k[5..9].copy_from_slice(&yyyymmdd.to_be_bytes());
    k[9..17].copy_from_slice(&game_id.to_be_bytes());
    k
}

#[inline]
pub fn coll_member_prefix(collection_id: u32) -> [u8; 5] {
    let mut k = [0u8; 5];
    k[0] = SYS_COLL_MEMBER;
    k[1..5].copy_from_slice(&collection_id.to_be_bytes());
    k
}

#[inline]
pub fn coll_meta_key(collection_id: u32) -> [u8; 5] {
    let mut k = [0u8; 5];
    k[0] = SYS_COLL_META;
    k[1..5].copy_from_slice(&collection_id.to_be_bytes());
    k
}

#[inline]
pub fn dojo_item_key(dojo_id: u64) -> [u8; 9] {
    let mut k = [0u8; 9];
    k[0] = SYS_DOJO_ITEM;
    k[1..9].copy_from_slice(&dojo_id.to_be_bytes());
    k
}

#[inline]
pub fn dojo_topic_key(topic: u8, pack_id: u32, dojo_id: u64) -> [u8; 14] {
    let mut k = [0u8; 14];
    k[0] = SYS_DOJO_TOPIC_IDX;
    k[1] = topic;
    k[2..6].copy_from_slice(&pack_id.to_be_bytes());
    k[6..14].copy_from_slice(&dojo_id.to_be_bytes());
    k
}

#[inline]
pub fn dojo_dedup_key(hash: &[u8; 32]) -> [u8; 33] {
    let mut k = [0u8; 33];
    k[0] = SYS_DOJO_DEDUP;
    k[1..33].copy_from_slice(hash);
    k
}

#[inline]
pub fn dojo_pack_key(pack_id: u32) -> [u8; 5] {
    let mut k = [0u8; 5];
    k[0] = SYS_DOJO_PACK;
    k[1..5].copy_from_slice(&pack_id.to_be_bytes());
    k
}

#[inline]
pub fn dojo_due_key(next_due_ms: u64, dojo_id: u64) -> [u8; 17] {
    let mut k = [0u8; 17];
    k[0] = SYS_DOJO_DUE_IDX;
    k[1..9].copy_from_slice(&next_due_ms.to_be_bytes());
    k[9..17].copy_from_slice(&dojo_id.to_be_bytes());
    k
}

#[inline]
pub fn dojo_due_range(max_due_ms: u64) -> ([u8; 17], [u8; 17]) {
    (dojo_due_key(0, 0), dojo_due_key(max_due_ms, u64::MAX))
}

#[inline]
pub fn player_opening_key(
    pid: u32,
    opening_code: u16,
    yyyymmdd: u32,
    is_white: bool,
    game_id: u64,
) -> [u8; 20] {
    let mut k = [0u8; 20];
    k[0] = SYS_PLAYER_OPENING_IDX;
    k[1..5].copy_from_slice(&pid.to_be_bytes());
    k[5..7].copy_from_slice(&opening_code.to_be_bytes());
    k[7..11].copy_from_slice(&yyyymmdd.to_be_bytes());
    k[11] = u8::from(is_white);
    k[12..20].copy_from_slice(&game_id.to_be_bytes());
    k
}

#[inline]
pub fn player_opening_range(pid: u32, opening_code: u16) -> ([u8; 20], [u8; 20]) {
    (
        player_opening_key(pid, opening_code, 0, false, 0),
        player_opening_key(pid, opening_code, u32::MAX, true, u64::MAX),
    )
}

#[inline]
pub fn sys_meta_key(name: &str) -> Vec<u8> {
    let mut k = Vec::with_capacity(1 + name.len());
    k.push(SYS_META);
    k.extend_from_slice(name.as_bytes());
    k
}

// ---------------------------------------------------------------------------
// Core records & enums
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GameResultCode {
    #[default]
    Unknown,
    BlackResign,
    WhiteResign,
    BlackTime,
    WhiteTime,
    BlackForfeit,
    WhiteForfeit,
    BlackPoints(i16), // tenths of a point (e.g. 35 = B+3.5)
    WhitePoints(i16),
    Jigo,
    Void,
}

impl GameResultCode {
    pub fn parse_sgf(raw: &str) -> Self {
        let s = raw.trim();
        if s.is_empty() {
            return Self::Unknown;
        }
        let u = s.to_ascii_uppercase();
        if u == "0" || u == "DRAW" || u == "JIGO" || s.contains("和棋") || s.contains("无胜负") {
            return Self::Jigo;
        }
        if u == "VOID" || s == "?" {
            return Self::Void;
        }
        if let Some(rest) = u.strip_prefix("B+") {
            return match rest.trim() {
                "R" | "RESIGN" => Self::BlackResign,
                "T" | "TIME" => Self::BlackTime,
                "F" | "FORFEIT" => Self::BlackForfeit,
                pts => pts
                    .parse::<f64>()
                    .ok()
                    .map(|p| Self::BlackPoints((p * 10.0).round() as i16))
                    .unwrap_or(Self::Unknown),
            };
        }
        if let Some(rest) = u.strip_prefix("W+") {
            return match rest.trim() {
                "R" | "RESIGN" => Self::WhiteResign,
                "T" | "TIME" => Self::WhiteTime,
                "F" | "FORFEIT" => Self::WhiteForfeit,
                pts => pts
                    .parse::<f64>()
                    .ok()
                    .map(|p| Self::WhitePoints((p * 10.0).round() as i16))
                    .unwrap_or(Self::Unknown),
            };
        }
        if s.contains("黑中盘") || s.contains("黑胜") || s.contains("흑 불계") {
            return Self::BlackResign;
        }
        if s.contains("白中盘") || s.contains("白胜") || s.contains("백 불계") {
            return Self::WhiteResign;
        }
        Self::Unknown
    }

    pub fn format_short(self) -> String {
        match self {
            Self::Unknown => String::new(),
            Self::BlackResign => "B+R".into(),
            Self::WhiteResign => "W+R".into(),
            Self::BlackTime => "B+T".into(),
            Self::WhiteTime => "W+T".into(),
            Self::BlackForfeit => "B+F".into(),
            Self::WhiteForfeit => "W+F".into(),
            Self::BlackPoints(t) => format!("B+{:.1}", f64::from(t) / 10.0),
            Self::WhitePoints(t) => format!("W+{:.1}", f64::from(t) / 10.0),
            Self::Jigo => "Jigo".into(),
            Self::Void => "Void".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GameSource {
    #[default]
    Manual,
    ImportFile,
    ImportZip,
    LegacyRecords,
    FoxWq,
    Ogs,
    LocalPlay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CollectionKind {
    #[default]
    Folder,
    Book,
    Tag,
    UserFolder,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectionMeta {
    pub id: u32,
    pub name: String,
    pub kind: CollectionKind,
    pub parent_id: Option<u32>,
    pub game_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameMeta {
    pub schema_version: u16,
    pub game_id: u64,
    pub black_id: u32,
    pub white_id: u32,
    pub pb_raw: String,
    pub pw_raw: String,
    pub br_raw: String,
    pub wr_raw: String,
    /// `YYYYMMDD` integer (0 when unknown).
    pub played_date: u32,
    pub event: String,
    pub game_name: String,
    pub board_x: u8,
    pub board_y: u8,
    pub komi_tenths: i16,
    pub handicap: u8,
    pub ruleset: u8,
    pub result: GameResultCode,
    pub result_raw: String,
    pub move_count: u16,
    pub richness_score: u32,
    pub default_edition_id: u16,
    pub edition_count: u16,
    pub source: GameSource,
    pub collections: Vec<u32>,
    pub opening_code: u16,
    pub flags: u32,
    pub created_ms: u64,
    pub updated_ms: u64,
}

impl GameMeta {
    #[inline]
    pub fn is_trashed(&self) -> bool {
        self.flags & FLAG_TRASHED != 0
    }
    #[inline]
    pub fn has_comments(&self) -> bool {
        self.flags & FLAG_HAS_COMMENTS != 0
    }
    #[inline]
    pub fn has_variations(&self) -> bool {
        self.flags & FLAG_HAS_VARIATIONS != 0
    }
    #[inline]
    pub fn is_ai_analyzed(&self) -> bool {
        self.flags & FLAG_AI_ANALYZED != 0
    }
    #[inline]
    pub fn has_coach(&self) -> bool {
        self.flags & FLAG_HAS_COACH != 0
    }
    #[inline]
    pub fn has_i18n(&self) -> bool {
        self.flags & FLAG_HAS_I18N != 0
    }
}

/// One stored SGF edition attached to a canonical `game_id`.
///
/// Edition `0` is always the canonical baseline (upgraded when a fuller game
/// replaces a partial game). Distinct commentaries or variation trees are
/// stored as separate editions with their native coordinate orientation plus
/// relative `d4_sym`, so commentary coordinates remain accurate.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameEdition {
    pub edition_id: u16,
    pub d4_sym: u8,
    pub source_label: String,
    pub collection_id: Option<u32>,
    /// 0=unknown/ASCII, 1=zh, 2=ja, 3=ko, 4=en/latin
    pub lang_hint: u8,
    pub comment_count: u16,
    pub branch_count: u16,
    pub move_count: u16,
    pub richness_score: u32,
    pub raw_hash: [u8; 32],
    pub canonical_hash: [u8; 32],
    pub prefix_60_hash: Option<[u8; 32]>,
    pub content_hash: [u8; 32],
    pub utf8_sgf: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditionSummary {
    pub edition_id: u16,
    pub d4_sym: u8,
    pub source_label: String,
    pub collection_id: Option<u32>,
    pub lang_hint: u8,
    pub comment_count: u16,
    pub branch_count: u16,
    pub move_count: u16,
    pub richness_score: u32,
}

/// Compact per-game style vector stored inside `player_games` covering index.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PerGameStyleVec {
    pub move_count: u16,
    pub player_plies: u16,
    pub corners_occupied: u8,
    pub valid_mask: u8,
    pub flags: u8,
    // L1 geometric features (populated in Phase 2)
    pub opening_low_line_ratio: f32,
    pub contact_move_ratio: f32,
    pub first_contact_ply: f32,
    pub tenuki_ratio: f32,
    pub star_point_ratio: f32,
    pub early_sansan_invasions: f32,
    pub ko_move_ratio: f32,
    pub ko_fights_initiated: f32,
    // L2 AI features (populated in Phase 4)
    pub ai_analyzed: bool,
    pub avg_delta_stdev: f32,
    pub opening_acpl: f32,
    pub middlegame_acpl: f32,
    pub endgame_acpl: f32,
    pub top1_match_ratio: f32,
}

/// Multi-language player entity record persisted in `players`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlayerEntity {
    pub player_id: u32,
    pub canonical_name: String,
    pub zh_hans: Option<String>,
    pub zh_hant: Option<String>,
    pub ja: Option<String>,
    pub ko: Option<String>,
    pub en: Option<String>,
    pub country: String,
    pub active_from: Option<u16>,
    pub active_to: Option<u16>,
    pub custom_aliases: Vec<String>,
}

impl PlayerEntity {
    /// Resolve the best display name for the active UI locale following the
    /// East-Asian cultural affinity fallback chain.
    pub fn resolve_name(&self, lang: kata_core::Lang) -> &str {
        fn pick<'a>(chain: &[&'a Option<String>]) -> Option<&'a str> {
            chain
                .iter()
                .filter_map(|o| o.as_deref())
                .find(|s| !s.is_empty())
        }
        let chosen = match lang {
            kata_core::Lang::ZhCn => pick(&[&self.zh_hans, &self.zh_hant, &self.ja, &self.en]),
            kata_core::Lang::ZhTw => pick(&[&self.zh_hant, &self.ja, &self.zh_hans, &self.en]),
            kata_core::Lang::Jp => pick(&[&self.ja, &self.zh_hant, &self.zh_hans, &self.en]),
            kata_core::Lang::Ko => pick(&[&self.ko, &self.en, &self.zh_hans, &self.ja]),
            _ => pick(&[&self.en, &self.zh_hans, &self.ja, &self.ko]),
        };
        chosen.unwrap_or(&self.canonical_name)
    }
}

#[derive(Debug, Clone)]
pub struct PlayerListEntry {
    pub entity: PlayerEntity,
    pub game_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DojoPackMeta {
    pub id: u32,
    pub name: String,
    pub problem_count: u64,
    pub ai_judge_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredDojoProblem {
    pub dojo_id: u64,
    pub pack_id: u32,
    pub topic: u8,
    pub ai_judge_only: bool,
    pub canonical_hash: [u8; 32],
    pub problem: kata_core::DojoProblem,
}

#[derive(Debug, Clone, Default)]
pub struct ImportReport {
    pub scanned: usize,
    pub inserted: usize,
    pub dedup_raw: usize,
    pub dedup_meta_merged: usize,
    pub new_editions: usize,
    pub upgraded_partial: usize,
    pub skipped_junk: usize,
    pub skipped_broken: usize,
    pub errors: Vec<String>,
}

impl ImportReport {
    pub fn merge(&mut self, other: ImportReport) {
        self.scanned += other.scanned;
        self.inserted += other.inserted;
        self.dedup_raw += other.dedup_raw;
        self.dedup_meta_merged += other.dedup_meta_merged;
        self.new_editions += other.new_editions;
        self.upgraded_partial += other.upgraded_partial;
        self.skipped_junk += other.skipped_junk;
        self.skipped_broken += other.skipped_broken;
        if self.errors.len() < 32 {
            let take = 32 - self.errors.len();
            self.errors.extend(other.errors.into_iter().take(take));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GameResultFilter {
    #[default]
    All,
    BlackWin,
    WhiteWin,
    Jigo,
    Resign,
    Counted,
}

#[derive(Debug, Clone, Default)]
pub struct GameQuery {
    pub text: String,
    pub collection_id: Option<u32>,
    pub player_id: Option<u32>,
    pub opening_code: Option<u16>,
    pub include_trashed: bool,
    pub only_trashed: bool,
    pub only_commented: bool,
    pub only_ai: bool,
    pub only_variations: bool,
    pub only_coach: bool,
    pub only_i18n: bool,
    pub result_filter: GameResultFilter,
    pub date_min: Option<u32>,
    pub date_max: Option<u32>,
    pub board_size: Option<u8>,
    pub sort_asc: bool,
    pub offset: usize,
    pub limit: usize,
}

#[derive(Debug, Clone, Default)]
pub struct GamePage {
    pub items: Vec<GameListItem>,
    pub total_matching: usize,
    pub total_capped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlayerSort {
    #[default]
    GamesDesc,
    NameAsc,
}

#[derive(Debug, Clone, Default)]
pub struct PlayerQuery {
    pub text: String,
    pub region: String,
    pub min_games: u32,
    pub sort: PlayerSort,
    pub offset: usize,
    pub limit: usize,
}

#[derive(Debug, Clone, Default)]
pub struct PlayerPage {
    pub items: Vec<PlayerListEntry>,
    pub total_matching: usize,
}

#[derive(Debug, Clone)]
pub struct GameListItem {
    pub meta: GameMeta,
    /// When querying inside a collection, this is the exact edition bound to
    /// that book/collection; otherwise `meta.default_edition_id`.
    pub edition_id: u16,
}

#[derive(Debug, Clone, Default)]
pub struct DbStats {
    pub total_games: u64,
    pub trashed_games: u64,
    pub total_editions: u64,
    pub total_collections: u64,
    pub total_players: u64,
    pub total_dojo_problems: u64,
    pub disk_bytes: u64,
    pub in_memory_index_active: bool,
}

/// Convert `kata_core::Ruleset` to compact u8 code.
pub fn ruleset_to_code(r: &kata_core::Ruleset) -> u8 {
    match r {
        kata_core::Ruleset::Chinese => 0,
        kata_core::Ruleset::Japanese => 1,
        kata_core::Ruleset::Korean => 2,
        kata_core::Ruleset::Aga => 3,
        kata_core::Ruleset::NewZealand => 4,
        kata_core::Ruleset::TrompTaylor => 5,
        kata_core::Ruleset::AncientArea => 6,
        _ => 255,
    }
}

/// Parse common SGF date strings (`2025-06-12`, `1996-5-3`, `2025.1.9`,
/// `20250612`, `2025-06`, `2025`) to `YYYYMMDD`, validating ranges so malformed
/// dates return `0` rather than corrupting chronological sort keys.
pub fn parse_sgf_date(raw: &str) -> u32 {
    let parts: Vec<&str> = raw
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return 0;
    }
    if parts.len() >= 3 && parts[0].len() == 4 {
        if let (Ok(y), Ok(m), Ok(d)) = (
            parts[0].parse::<u32>(),
            parts[1].parse::<u32>(),
            parts[2].parse::<u32>(),
        ) && (1000..=2999).contains(&y)
            && (1..=12).contains(&m)
            && (1..=31).contains(&d)
        {
            return y * 10_000 + m * 100 + d;
        }
        return 0;
    }
    if parts.len() == 2 && parts[0].len() == 4 {
        if let (Ok(y), Ok(m)) = (parts[0].parse::<u32>(), parts[1].parse::<u32>())
            && (1000..=2999).contains(&y)
            && (1..=12).contains(&m)
        {
            return y * 10_000 + m * 100;
        }
        return 0;
    }
    let first = parts[0];
    if first.len() == 8
        && let Ok(v) = first.parse::<u32>()
    {
        let (y, m, d) = (v / 10_000, (v / 100) % 100, v % 100);
        if (1000..=2999).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d) {
            return v;
        }
    }
    if first.len() == 6
        && let Ok(v) = first.parse::<u32>()
    {
        let (y, m) = (v / 100, v % 100);
        if (1000..=2999).contains(&y) && (1..=12).contains(&m) {
            return v * 100;
        }
    }
    if first.len() == 4
        && let Ok(y) = first.parse::<u32>()
        && (1000..=2999).contains(&y)
    {
        return y * 10_000;
    }
    0
}

pub fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
