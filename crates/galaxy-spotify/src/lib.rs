//! Spotify integration for Music Galaxy.
//!
//! * [`auth`] — Authorization Code + PKCE with a loopback callback.
//! * [`api`] — blocking Spotify Web API client for the 2026 development-mode
//!   surface, including full library sync into `galaxy-core::Library`.
//! * [`soloist`] — Spotify Soloist WebSocket control and optional process launcher.
//!
//! Secrets (access tokens, refresh tokens, Soloist API keys) are never logged or
//! embedded in error messages. The caller owns token storage and refresh.

mod api;
mod auth;
mod error;
mod mapping;
mod soloist;

pub use api::{
    RemoteDevice, RemotePlaylist, RemoteSearchItem, SpotifyApi, SyncProgress, SyncStage,
    API_BASE_URL,
};
pub use auth::{
    authorize_url, bind_callback_listener, encode_query, exchange_code, generate_pkce,
    generate_state, login_interactive, parse_query, refresh_access_token, wait_for_callback, Pkce,
    TokenSet, AUTHORIZE_ENDPOINT, DEFAULT_REDIRECT_PORT, SCOPES, TOKEN_ENDPOINT, USER_AGENT,
};
pub use error::SpotifyError;
pub use mapping::{infer_vibe, RemoteProfile};
pub use soloist::{
    discover_soloist_ws, parse_soloist_event, start_soloist_process, PlaybackState, PlaybackStatus,
    QueueEntry, RepeatMode, SoloistClient, SoloistCommand, SoloistEvent, SoloistProcess,
    SoloistState,
};

/// Official Spotify Soloist downloads/update instructions. Music Galaxy links
/// here instead of redistributing Soloist binaries (Soloist builds expire after
/// 90 days and each user generates their own API key).
pub const SOLOIST_DOWNLOAD_URL: &str =
    "https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates";
pub const SOLOIST_KEY_URL: &str = "https://developer.spotify.com/dashboard/soloist";
