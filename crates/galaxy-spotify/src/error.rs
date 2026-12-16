use std::fmt;

/// Every failure mode of the Spotify and Soloist integrations.
///
/// Error strings never contain access tokens, refresh tokens, API keys or
/// authorization codes. HTTP errors are reduced to status codes and server
/// messages before they reach this type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpotifyError {
    Http(String),
    Api {
        status: u16,
        message: String,
        retry_after: Option<u64>,
    },
    Auth(String),
    Json(String),
    Config(String),
    Timeout,
    Cancelled,
    WebSocket(String),
    Process(String),
    Io(String),
}

impl SpotifyError {
    /// True when the caller should refresh the access token and retry.
    pub fn is_unauthorized(&self) -> bool {
        matches!(self, SpotifyError::Api { status: 401, .. })
    }

    pub fn status(&self) -> Option<u16> {
        match self {
            SpotifyError::Api { status, .. } => Some(*status),
            _ => None,
        }
    }
}

impl fmt::Display for SpotifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SpotifyError::Http(msg) => write!(f, "Spotify request failed: {msg}"),
            SpotifyError::Api {
                status,
                message,
                retry_after,
            } => {
                write!(f, "Spotify API error {status}: {message}")?;
                if let Some(secs) = retry_after {
                    write!(f, " (retry after {secs}s)")?;
                }
                Ok(())
            }
            SpotifyError::Auth(msg) => write!(f, "Spotify sign-in problem: {msg}"),
            SpotifyError::Json(msg) => write!(f, "Could not read a Spotify response: {msg}"),
            SpotifyError::Config(msg) => write!(f, "Spotify setup problem: {msg}"),
            SpotifyError::Timeout => write!(f, "The Spotify request timed out"),
            SpotifyError::Cancelled => write!(f, "Spotify sign-in was cancelled"),
            SpotifyError::WebSocket(msg) => write!(f, "Spotify Soloist connection problem: {msg}"),
            SpotifyError::Process(msg) => write!(f, "Spotify Soloist process problem: {msg}"),
            SpotifyError::Io(msg) => write!(f, "Network problem while talking to Spotify: {msg}"),
        }
    }
}

impl std::error::Error for SpotifyError {}

impl From<serde_json::Error> for SpotifyError {
    fn from(value: serde_json::Error) -> Self {
        SpotifyError::Json(value.to_string())
    }
}

impl From<std::io::Error> for SpotifyError {
    fn from(value: std::io::Error) -> Self {
        SpotifyError::Io(value.to_string())
    }
}

impl From<tungstenite::Error> for SpotifyError {
    fn from(value: tungstenite::Error) -> Self {
        match value {
            tungstenite::Error::Io(io) => SpotifyError::Io(io.to_string()),
            other => SpotifyError::WebSocket(other.to_string()),
        }
    }
}
