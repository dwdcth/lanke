//! Pure-Rust Go game-record & dojo database engine (`fjall` 3.1.13 + LZ4 + KV separation).

pub mod dedup;
pub mod dojo_store;
pub mod error;
pub mod export;
pub mod importer;
pub mod schema;
pub mod store;

pub use dedup::{GameFingerprints, canonical_dojo_hash, compute_fingerprints, detect_lang_hint};
pub use error::{DbError, DbResult};
pub use export::{export_collection_zip, export_game_sgf};
pub use importer::{
    MAX_ZIP_ENTRY_BYTES, MAX_ZIP_NESTED_BYTES, MAX_ZIP_TOTAL_BYTES, decode_zip_entry_name,
    import_dojo_pack, import_path, is_junk_archive_path, migrate_legacy_records,
    migrate_legacy_records_into,
};
pub use schema::{
    CollectionKind, CollectionMeta, DB_SCHEMA_VERSION, DbStats, DojoPackMeta, EditionSummary,
    EXT_AI_EVAL, EXT_COACH, EXT_TRANSLATION, FLAG_AI_ANALYZED, FLAG_HAS_COACH, FLAG_HAS_COMMENTS,
    FLAG_HAS_I18N, FLAG_HAS_VARIATIONS, FLAG_IS_HANDICAP, FLAG_TRASHED, GameEdition, GameListItem,
    GameMeta, GameQuery, GameResultCode, GameSource, ImportReport, PerGameStyleVec, PlayerEntity,
    StoredDojoProblem,
};
pub use store::{GoDatabase, IngestOutcome, PreparedGame};
