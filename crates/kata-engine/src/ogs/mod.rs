//! Optional OGS (online-go.com) integration: PKCE auth, read-only spectator
//! game/SGF fetch, and rate-limited correspondence REST helpers.

pub mod client;
pub mod pkce;

pub use client::{
    OGS_MAX_BODY_BYTES, OgsActiveGameState, OgsClient, OgsGameSummary, OgsTokenResponse,
};
pub use pkce::{
    OgsLoopbackCallback, PkceChallenge, build_authorize_url, generate_oauth_state, generate_pkce,
    pkce_from_verifier, sha256, url_encode, validate_ogs_base_url,
};
