//! Pure-Rust Go game-record & dojo database engine (`fjall` 3.1.13 + LZ4 + KV separation).

pub mod aggregator;
pub mod analytics;
pub mod dedup;
pub mod dojo_store;
pub mod error;
pub mod export;
pub mod importer;
pub mod l2_eval;
pub mod players;
pub mod schema;
pub mod seed_players;
pub mod store;
pub mod style;
pub mod translation;

pub use aggregator::{
    MetricNorm, PlayerStyleProfile, StyleBaseline, StyleQueryConfig, StyleTag,
    aggregate_player_style, calibrate_baseline_from_keyspace, combine_z, z_to_percentile,
};
pub use analytics::{
    CareerBucket, HeadToHeadReport, OpeningStat, PlayerAnalyticsBundle, PlayerGameProfileStats,
    PlayerL2DeepStats, estimate_rank_band_from_acpl,
};
pub use dedup::{GameFingerprints, canonical_dojo_hash, compute_fingerprints, detect_lang_hint};
pub use error::{DbError, DbResult};
pub use export::{
    export_collection_zip, export_collections_dir, export_collections_zip,
    export_dojo_problems_dir, export_dojo_problems_zip, export_game_sgf, export_games_dir,
    export_games_zip, export_sgf_bundle_dir, export_sgf_bundle_zip,
};
pub use importer::{
    MAX_ZIP_ENTRY_BYTES, MAX_ZIP_NESTED_BYTES, MAX_ZIP_TOTAL_BYTES, decode_zip_entry_name,
    import_dojo_pack, import_path, is_junk_archive_path, migrate_legacy_records,
    migrate_legacy_records_into,
};
pub use l2_eval::{
    CandidateCompact, GameAiEval, L2EvalConfig, L2StylePatch, TurnAiCompact,
    collect_mainline_nodes, extract_l2_from_analyzed_tree, hydrate_tree_from_ai_eval,
};
pub use players::{
    MatchContext, PlayerRegistry, RankHint, canonical_dynamic_key, damerau_levenshtein_bounded,
    fold_cjk_variant, jaro_winkler_ascii, normalize_alias_key, parse_rank_hint,
    phonetic_skeleton, year_from_date,
};
pub use schema::{
    CollectionKind, CollectionMeta, DB_SCHEMA_VERSION, DbStats, DojoPackMeta, EditionSummary,
    EXT_AI_EVAL, EXT_COACH, EXT_TRANSLATION, FLAG_AI_ANALYZED, FLAG_HAS_COACH, FLAG_HAS_COMMENTS,
    FLAG_HAS_I18N, FLAG_HAS_VARIATIONS, FLAG_IS_HANDICAP, FLAG_TRASHED, FLAG_USER_EDITED,
    GameEdition, GameListItem,
    GameMeta, GamePage, GameQuery, GameResultCode, GameResultFilter, GameSource, GameTranslation,
    ImportReport, OPENING_CHINESE, OPENING_CROSS_FUSEKI, OPENING_DOUBLE_STAR, OPENING_KOBAYASHI,
    OPENING_MINI_CHINESE, OPENING_MIRROR_GO, OPENING_SAN_SAN, OPENING_SANRENSEI, OPENING_SHUSAKU,
    OPENING_STAR_KOMOKU, OPENING_TAKAMOKU_MOKUHAZUSHI, OPENING_UNKNOWN, PerGameStyleVec,
    PlayerEntity, PlayerListEntry, PlayerPage, PlayerQuery, PlayerSort, STYLE_FLAG_DRAW,
    STYLE_FLAG_HANDICAP, STYLE_FLAG_LOSS, STYLE_FLAG_STD19, STYLE_FLAG_TRASHED, STYLE_FLAG_WIN,
    StoredDojoProblem, TranslationViewMode, VALID_CONTACT, VALID_CORNER_PREF, VALID_GAME_SAMPLE,
    VALID_OPENING_LOW, VALID_TENUKI, lang_to_id, opening_i18n_key, phrase_cache_key,
};
pub use store::{
    GoDatabase, IngestOutcome, MergeBundledReport, PreparedGame, extract_db_zip_to_dir,
    import_external_db_to_default, is_db_zip_archive, is_valid_db_dir, merge_user_db_onto_bundled,
    read_bundled_seed_rev, seed_db_from_bundle_if_empty,
};
pub use style::{classify_opening, extract_l1_style_and_opening};
pub use translation::{
    TranslatableUnit, TranslationStats, UnitSlot, apply_translation_to_tree,
    collect_translatable_units, export_translated_sgf, export_tree_with_translation,
    extract_gtp_coords, lang_prompt_label, node_path_for, translate_tree_with,
    tree_translation_content_hash, validate_coord_integrity,
};
