pub mod client;
pub mod coach_client;
pub mod contribute;
pub mod debug_log;
pub mod diagnostics;
pub mod download;
pub mod error;
pub mod events;
pub mod fox;
pub mod local;
pub mod mock;
#[cfg(feature = "ogs")]
pub mod ogs;
pub mod protocol;
pub mod remote;
pub mod traits;
pub mod transport;
pub mod updater;

pub use client::AnalysisClient;
pub use coach_client::{
    CoachChunk, CoachRequest, CoachTransport, LocalLlamaProcess, OpenAiCompatClient,
    is_valid_env_var_name, redact_secrets,
};
pub use contribute::{
    CONTRIBUTE_CREDENTIALS_FILENAME, CONTRIBUTE_DEFAULT_MAX_GAMES, CONTRIBUTE_GIVE_UP_AFTER,
    CONTRIBUTE_SHOW_RESULT_TIME, ContributeEvent, ContributeEventSink, ContributeGameInfo,
    EMBEDDED_CONTRIBUTE_CONFIG, KataGoContributeEngine, build_contribute_argv,
    classify_contribute_stderr, contribute_credentials_path, parse_contribute_game,
    sanitize_contribute_command, write_contribute_credentials,
};
pub use diagnostics::{
    GpuDevice, GpuUpgradeRecommendation, GpuVendor, WeightVersionError,
    classify_weight_version_error, detect_system_gpus, is_opencl_failure, probe_katago_backend,
    probe_llama_devices, recommend_gpu_upgrade, recommend_gpu_upgrade_for,
};
pub use download::{
    COACH_MODEL_CATALOG, CoachModelEntry, MAX_RESOURCE_PACK_BYTES, RESOURCE_PACK_CATALOG,
    RemoteModelInfo, ResourcePackEntry, coach_model_by_id, coach_model_candidate_urls,
    download_resource_pack, download_resource_pack_from_urls, fetch_katagotraining_models,
    parse_katagotraining_response, resource_pack_by_id, verify_attribution_header,
};
pub use error::EngineError;
pub use events::{EngineEvent, EngineEventSink, EngineStatus, ProtocolCapabilities};
pub use fox::{
    FOX_MAX_BODY_BYTES, FoxClient, FoxGameEntry, FoxUser, format_fox_rank, format_fox_result,
    fox_polite_delay, is_fox_rate_limited_error, normalize_fox_sgf, safe_fox_filename,
    sleep_interruptible, validate_fox_chessid, validate_fox_uid,
};
pub use local::{
    DiscoveredAsset, LocalProcessTransport, apply_linux_appimage_env, bundled_engine_dirs,
    bundled_katago_exe_names, discover_local_binaries, discover_local_models,
    find_bundled_config, find_bundled_config_in, find_bundled_eigen_katago,
    find_bundled_eigen_katago_in, find_bundled_human_model, find_bundled_human_model_in,
    find_bundled_model, find_bundled_model_in, find_eigen_fallback_for_config,
    linux_has_opencl_icd_in, linux_needs_appimage_extract_and_run, resolve_default_config,
    resolve_default_human_model, resolve_default_model, suppress_windows_error_dialogs,
    system_has_opencl, windows_has_opencl_dll,
};
pub use mock::MockEngine;
#[cfg(feature = "ogs")]
pub use ogs::{
    OGS_MAX_BODY_BYTES, OgsActiveGameState, OgsClient, OgsGameSummary, OgsLoopbackCallback,
    OgsTokenResponse, PkceChallenge, build_authorize_url, generate_oauth_state, generate_pkce,
    pkce_from_verifier, sha256, url_encode, validate_ogs_base_url,
};
pub use protocol::{AnalysisQuery, AvoidMoves, QueryId, QueryOptions, build_analysis_query};
pub use remote::WebSocketTransport;
pub use traits::AnalysisEngine;
pub use transport::{EngineTransport, TransportEvent};
pub use updater::{ReleaseCheckResult, check_latest_release, parse_release_json, version_is_newer};

use kata_core::{EngineBackend, EngineConfig};
use std::sync::Arc;

/// Factory creating the configured `AnalysisEngine` implementation from `EngineConfig`.
pub fn create_engine(
    config: &EngineConfig,
    on_event: EngineEventSink,
) -> Result<Arc<dyn AnalysisEngine>, EngineError> {
    match config.resolve_backend() {
        EngineBackend::Local | EngineBackend::Custom => {
            let transport = LocalProcessTransport::from_config(config)?;
            let client = AnalysisClient::start(config.clone(), Box::new(transport), on_event)?;
            Ok(Arc::new(client))
        }
        EngineBackend::Remote => {
            let transport = WebSocketTransport::from_config(config)?;
            let client = AnalysisClient::start(config.clone(), Box::new(transport), on_event)?;
            Ok(Arc::new(client))
        }
    }
}
