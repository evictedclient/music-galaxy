//! Spotify Authorization Code flow with PKCE for native apps.
//!
//! No client secret is involved. The browser is sent to Spotify's authorize
//! page and the loopback listener receives the redirect on
//! `http://127.0.0.1:{port}/callback`.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::distributions::Alphanumeric;
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::SpotifyError;

pub const DEFAULT_REDIRECT_PORT: u16 = 8888;
pub const AUTHORIZE_ENDPOINT: &str = "https://accounts.spotify.com/authorize";
pub const TOKEN_ENDPOINT: &str = "https://accounts.spotify.com/api/token";
pub const USER_AGENT: &str =
    "MusicGalaxy/0.1 (desktop; +https://github.com/evictedclient/music-galaxy)";

/// Scopes requested during sign-in. Playback scopes work on Spotify Premium;
/// library and playlist scopes work for development-mode allowlisted accounts.
pub const SCOPES: &str = "user-read-private user-read-email user-library-read user-library-modify user-read-recently-played user-top-read playlist-read-private playlist-read-collaborative playlist-modify-private playlist-modify-public user-read-playback-state user-modify-playback-state";

const PKCE_ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TokenSet {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// Unix seconds. Tokens are treated as expired 60 seconds early.
    pub expires_at: i64,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub token_type: Option<String>,
}

impl TokenSet {
    pub fn expires_soon(&self, now: i64) -> bool {
        now >= self.expires_at.saturating_sub(60)
    }
}

/// Secrets stay out of logs and debug output, even if a value is formatted by mistake.
impl std::fmt::Debug for TokenSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenSet")
            .field("access_token", &"<redacted>")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "<redacted>"),
            )
            .field("expires_at", &self.expires_at)
            .field("scope", &self.scope)
            .field("token_type", &self.token_type)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

impl std::fmt::Debug for Pkce {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pkce")
            .field("verifier", &"<redacted>")
            .field("challenge", &"<redacted>")
            .finish()
    }
}

/// RFC 7636 code verifier (64 characters, unreserved alphabet) and its
/// S256 challenge: `base64url(sha256(verifier))` without padding.
pub fn generate_pkce() -> Pkce {
    let mut rng = rand::thread_rng();
    let verifier: String = (0..64)
        .map(|_| {
            let idx = rng.gen_range(0..PKCE_ALPHABET.len());
            PKCE_ALPHABET[idx] as char
        })
        .collect();
    let challenge = pkce_challenge(&verifier);
    Pkce {
        verifier,
        challenge,
    }
}

fn pkce_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

/// Opaque anti-CSRF state value.
pub fn generate_state() -> String {
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(32)
        .map(char::from)
        .collect()
}

/// Percent-encode a query component (RFC 3986 unreserved characters stay).
pub fn encode_query(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 8);
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{:02X}", byte)),
        }
    }
    out
}

fn decode_query(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                if let (Some(hi), Some(lo)) = (hi, lo) {
                    out.push(((hi << 4) | lo) as u8);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parse a `key=value&...` query string into owned pairs with percent decoding.
pub fn parse_query(query: &str) -> Vec<(String, String)> {
    let query = query.split_once('?').map(|(_, q)| q).unwrap_or(query);
    query
        .split('&')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            (decode_query(k), decode_query(v))
        })
        .collect()
}

/// Build the Spotify authorization URL using Authorization Code + PKCE.
pub fn authorize_url(client_id: &str, redirect_uri: &str, state: &str, challenge: &str) -> String {
    format!(
        "{AUTHORIZE_ENDPOINT}?client_id={}&response_type=code&redirect_uri={}&state={}&scope={}&code_challenge_method=S256&code_challenge={}",
        encode_query(client_id),
        encode_query(redirect_uri),
        encode_query(state),
        encode_query(SCOPES),
        encode_query(challenge),
    )
}

#[derive(Clone, Debug)]
struct HttpRequestHead {
    method: String,
    target: String,
    #[allow(dead_code)]
    version: String,
}

fn read_request_head(stream: &mut TcpStream) -> Option<HttpRequestHead> {
    let mut buf: Vec<u8> = Vec::with_capacity(2048);
    let mut chunk = [0u8; 1024];
    for _ in 0..8 {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 24_000 {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    if buf.is_empty() {
        return None;
    }
    let text = String::from_utf8_lossy(&buf);
    let line = text.lines().next()?.trim();
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let version = parts.next().unwrap_or("HTTP/1.1").to_string();
    Some(HttpRequestHead {
        method,
        target,
        version,
    })
}

fn respond(stream: &mut TcpStream, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn callback_page(title: &str, heading: &str, message: &str, ok: bool) -> String {
    let accent = if ok { "#64E4D6" } else { "#FF7FA6" };
    format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<style>
  :root {{ color-scheme: dark; }}
  * {{ box-sizing: border-box; }}
  body {{ margin: 0; min-height: 100vh; display: grid; place-items: center; background: radial-gradient(1200px 600px at 70% -10%, #18244a 0%, #070b17 55%, #04060d 100%); color: #f4f0e7; font-family: "Segoe UI", system-ui, sans-serif; }}
  main {{ width: min(520px, calc(100vw - 40px)); padding: 42px 40px 38px; border: 1px solid rgba(255,255,255,.1); border-radius: 18px; background: rgba(12,17,33,.82); box-shadow: 0 30px 80px rgba(0,0,0,.45); }}
  .mark {{ width: 46px; height: 46px; border-radius: 50%; border: 1px solid {accent}; display: grid; place-items: center; color: {accent}; font-size: 22px; margin-bottom: 26px; }}
  .kicker {{ font-size: 12px; letter-spacing: .16em; text-transform: uppercase; color: #8f9ab5; margin-bottom: 10px; }}
  h1 {{ font-family: Georgia, "Times New Roman", serif; font-weight: 400; font-size: 36px; line-height: 1.08; margin: 0 0 14px; }}
  p {{ color: #c8cedf; font-size: 15px; line-height: 1.6; margin: 0; }}
  .foot {{ margin-top: 28px; padding-top: 18px; border-top: 1px solid rgba(255,255,255,.08); color: #8f9ab5; font-size: 13px; }}
</style></head>
<body><main>
  <div class="mark">✦</div>
  <div class="kicker">Music Galaxy</div>
  <h1>{heading}</h1>
  <p>{message}</p>
  <div class="foot">You can close this tab and return to the observatory.</div>
</main></body></html>"#
    )
}

/// Bind the loopback callback listener. Spotify only accepts the exact redirect
/// URIs registered in the dashboard, so a busy port is a clear error instead of
/// a silent switch to a random port.
pub fn bind_callback_listener(port: u16) -> Result<(TcpListener, u16, String), SpotifyError> {
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|err| {
        if port != 0 && err.kind() == std::io::ErrorKind::AddrInUse {
            SpotifyError::Io(format!(
                "Loopback port {port} is already in use. Close the app that uses it, or pick another redirect port and add http://127.0.0.1:<port>/callback to the Spotify app's Redirect URIs."
            ))
        } else {
            SpotifyError::Io(err.to_string())
        }
    })?;
    let actual = listener
        .local_addr()
        .map_err(|e| SpotifyError::Io(e.to_string()))?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{actual}/callback");
    Ok((listener, actual, redirect_uri))
}

/// Wait for Spotify's redirect, validate `state`, reply with a small HTML page
/// and return the authorization `code`.
pub fn wait_for_callback(
    listener: &TcpListener,
    expected_state: &str,
    timeout: Duration,
) -> Result<String, SpotifyError> {
    listener
        .set_nonblocking(true)
        .map_err(|e| SpotifyError::Io(e.to_string()))?;
    let deadline = Instant::now() + timeout;
    loop {
        if Instant::now() >= deadline {
            return Err(SpotifyError::Timeout);
        }
        match listener.accept() {
            Ok((mut stream, _addr)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let Some(head) = read_request_head(&mut stream) else {
                    continue;
                };
                if head.method != "GET" {
                    respond(&mut stream, "405 Method Not Allowed", "Method not allowed");
                    continue;
                }
                let (path, query) = match head.target.split_once('?') {
                    Some((p, q)) => (p, q),
                    None => (head.target.as_str(), ""),
                };
                let pairs = parse_query(query);
                let param = |name: &str| {
                    pairs
                        .iter()
                        .find(|(k, _)| k == name)
                        .map(|(_, v)| v.as_str())
                };
                // Browsers may ask for /favicon.ico or other paths; ignore them.
                if path != "/callback" {
                    respond(&mut stream, "404 Not Found", "Not found");
                    continue;
                }
                if let Some(error) = param("error") {
                    let body = callback_page(
                        "Sign-in not completed",
                        "The sky stayed dark.",
                        "Spotify did not finish the sign-in. Return to Music Galaxy and try again.",
                        false,
                    );
                    respond(&mut stream, "200 OK", &body);
                    return Err(if error == "access_denied" {
                        SpotifyError::Cancelled
                    } else {
                        SpotifyError::Auth(format!("Spotify returned: {error}"))
                    });
                }
                if param("state") != Some(expected_state) {
                    let body = callback_page(
                        "Sign-in check failed",
                        "That reply did not match.",
                        "The sign-in state did not match this request. Return to Music Galaxy and start again.",
                        false,
                    );
                    respond(&mut stream, "400 Bad Request", &body);
                    return Err(SpotifyError::Auth(
                        "The sign-in reply did not match the expected state".into(),
                    ));
                }
                let Some(code) = param("code").filter(|c| !c.is_empty()) else {
                    respond(&mut stream, "400 Bad Request", "Missing authorization code");
                    return Err(SpotifyError::Auth(
                        "Spotify did not return an authorization code".into(),
                    ));
                };
                let body = callback_page(
                    "Signed in",
                    "The observatory is open.",
                    "Spotify is connected. Your galaxies are ready to be charted.",
                    true,
                );
                respond(&mut stream, "200 OK", &body);
                return Ok(code.to_string());
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(err) => return Err(SpotifyError::Io(err.to_string())),
        }
    }
}

fn token_http_client() -> Result<reqwest::blocking::Client, SpotifyError> {
    reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| SpotifyError::Http(e.to_string()))
}

fn parse_token_response(
    body: &serde_json::Value,
    now: i64,
    previous_refresh: Option<&str>,
) -> Result<TokenSet, SpotifyError> {
    if let Some(err) = body.get("error").and_then(|v| v.as_str()) {
        let desc = body
            .get("error_description")
            .and_then(|v| v.as_str())
            .unwrap_or(err);
        return Err(SpotifyError::Auth(format!("Token request failed: {desc}")));
    }
    let access_token = body
        .get("access_token")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| SpotifyError::Auth("Spotify did not return an access token".into()))?
        .to_string();
    let expires_in = body
        .get("expires_in")
        .and_then(|v| v.as_i64())
        .unwrap_or(3600)
        .max(60);
    let refresh_token = body
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| previous_refresh.map(str::to_string));
    Ok(TokenSet {
        access_token,
        refresh_token,
        expires_at: now + expires_in - 60,
        scope: body
            .get("scope")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        token_type: body
            .get("token_type")
            .and_then(|v| v.as_str())
            .map(str::to_string),
    })
}

fn post_token_form(
    form: &[(&str, &str)],
    now: i64,
    previous_refresh: Option<&str>,
) -> Result<TokenSet, SpotifyError> {
    let client = token_http_client()?;
    let response = client.post(TOKEN_ENDPOINT).form(form).send().map_err(|e| {
        if e.is_timeout() {
            SpotifyError::Timeout
        } else {
            SpotifyError::Http(sanitize_reqwest_error(&e))
        }
    })?;
    let status = response.status();
    let text = response.text().unwrap_or_default();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
    if !status.is_success() {
        if let Some(desc) = value
            .get("error_description")
            .and_then(|v| v.as_str())
            .or_else(|| value.get("error").and_then(|v| v.as_str()))
        {
            return Err(SpotifyError::Auth(format!(
                "Token endpoint refused the request: {desc}"
            )));
        }
        return Err(SpotifyError::Auth(format!(
            "Token endpoint refused the request (HTTP {})",
            status.as_u16()
        )));
    }
    parse_token_response(&value, now, previous_refresh)
}

pub(crate) fn sanitize_reqwest_error(err: &reqwest::Error) -> String {
    // `reqwest::Error` display strings do not include request headers, but we
    // still strip URL query strings defensively.
    let mut msg = err.to_string();
    if let Some(pos) = msg.find("http://") {
        if let Some(q) = msg[pos..].find('?') {
            let end = msg[pos + q..]
                .find(|c: char| c.is_whitespace())
                .map(|i| pos + q + i)
                .unwrap_or(msg.len());
            msg.replace_range(pos + q..end, "");
        }
    }
    msg
}

/// Exchange an authorization code for tokens.
pub fn exchange_code(
    client_id: &str,
    code: &str,
    redirect_uri: &str,
    verifier: &str,
    now: i64,
) -> Result<TokenSet, SpotifyError> {
    if client_id.trim().is_empty() {
        return Err(SpotifyError::Config(
            "A Spotify Client ID is needed before signing in".into(),
        ));
    }
    if code.trim().is_empty() {
        return Err(SpotifyError::Auth(
            "The authorization code was empty".into(),
        ));
    }
    post_token_form(
        &[
            ("client_id", client_id),
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("code_verifier", verifier),
        ],
        now,
        None,
    )
}

/// Refresh an expired access token. PKCE refresh requests send only the client
/// id (no secret). The previous refresh token is kept when Spotify omits a new one.
pub fn refresh_access_token(
    client_id: &str,
    refresh_token: &str,
    now: i64,
) -> Result<TokenSet, SpotifyError> {
    if client_id.trim().is_empty() {
        return Err(SpotifyError::Config(
            "A Spotify Client ID is needed to refresh the session".into(),
        ));
    }
    if refresh_token.trim().is_empty() {
        return Err(SpotifyError::Auth(
            "No refresh token is stored for this session".into(),
        ));
    }
    post_token_form(
        &[
            ("client_id", client_id),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ],
        now,
        Some(refresh_token),
    )
}

/// Full blocking browser sign-in: bind listener, open the authorize page, wait
/// for the callback, then exchange the code for tokens.
pub fn login_interactive(
    client_id: &str,
    port: u16,
    timeout_secs: u64,
) -> Result<TokenSet, SpotifyError> {
    if client_id.trim().is_empty() {
        return Err(SpotifyError::Config(
            "Enter your Spotify Client ID before connecting".into(),
        ));
    }
    let (listener, _actual_port, redirect_uri) = bind_callback_listener(port)?;
    let pkce = generate_pkce();
    let state = generate_state();
    let url = authorize_url(client_id, &redirect_uri, &state, &pkce.challenge);
    webbrowser::open(&url)
        .map_err(|e| SpotifyError::Auth(format!("Could not open the browser for sign-in: {e}")))?;
    let code = wait_for_callback(&listener, &state, Duration::from_secs(timeout_secs.max(1)))?;
    let now = unix_now();
    exchange_code(client_id, &code, &redirect_uri, &pkce.verifier, now)
}

pub(crate) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpStream;
    use std::thread;

    #[test]
    fn rfc7636_test_vector() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            pkce_challenge(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!(pkce_challenge(verifier), pkce_challenge(verifier));
    }

    #[test]
    fn generated_pkce_uses_allowed_alphabet_and_length() {
        for _ in 0..20 {
            let p = generate_pkce();
            assert_eq!(p.verifier.len(), 64);
            assert!(p.verifier.bytes().all(|b| PKCE_ALPHABET.contains(&b)));
            assert_eq!(p.challenge, pkce_challenge(&p.verifier));
            assert!(!p.challenge.contains('='));
            assert!(p.challenge.len() == 43);
        }
        let mut pks: Vec<_> = (0..10).map(|_| generate_pkce().verifier).collect();
        pks.sort();
        pks.dedup();
        assert_eq!(pks.len(), 10);
    }

    #[test]
    fn authorize_url_has_all_pkce_parameters() {
        let url = authorize_url(
            "client id",
            "http://127.0.0.1:8888/callback",
            "state-123",
            "challenge_abc",
        );
        assert!(url.starts_with("https://accounts.spotify.com/authorize?"));
        let query = url.split_once('?').unwrap().1;
        let pairs = parse_query(query);
        let get = |k: &str| {
            pairs
                .iter()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("client_id"), Some("client id"));
        assert_eq!(get("response_type"), Some("code"));
        assert_eq!(get("redirect_uri"), Some("http://127.0.0.1:8888/callback"));
        assert_eq!(get("state"), Some("state-123"));
        assert_eq!(get("code_challenge"), Some("challenge_abc"));
        assert_eq!(get("code_challenge_method"), Some("S256"));
        let scope = get("scope").unwrap();
        for needed in [
            "user-library-read",
            "user-library-modify",
            "user-read-recently-played",
            "user-top-read",
            "playlist-modify-private",
            "playlist-modify-public",
            "user-read-playback-state",
            "user-modify-playback-state",
        ] {
            assert!(scope.split(' ').any(|s| s == needed), "missing {needed}");
        }
        assert!(!url.contains(' '));
        assert!(!url.contains("client_secret"));
    }

    #[test]
    fn query_encoding_round_trips_reserved_characters() {
        let raw = "a b+c/d?e&f=g%h";
        let encoded = encode_query(raw);
        assert!(!encoded.contains(' '));
        assert!(!encoded.contains('+'));
        assert_eq!(decode_query(&encoded), raw);
        let pairs = parse_query("error=access_denied&state=a%20b+c&empty=");
        assert_eq!(pairs[0], ("error".into(), "access_denied".into()));
        assert_eq!(pairs[1], ("state".into(), "a b c".into()));
        assert_eq!(pairs[2], ("empty".into(), "".into()));
    }

    #[test]
    fn token_response_is_parsed_and_refresh_is_preserved() {
        let body = serde_json::json!({
            "access_token": "acc",
            "token_type": "Bearer",
            "expires_in": 3600,
            "refresh_token": "ref-new",
            "scope": "user-library-read"
        });
        let t = parse_token_response(&body, 1_000, Some("ref-old")).unwrap();
        assert_eq!(t.access_token, "acc");
        assert_eq!(t.refresh_token.as_deref(), Some("ref-new"));
        assert_eq!(t.expires_at, 1_000 + 3540);
        assert_eq!(t.scope.as_deref(), Some("user-library-read"));
        assert!(!t.expires_soon(1_000));
        assert!(!t.expires_soon(t.expires_at - 61));
        assert!(t.expires_soon(t.expires_at - 60));

        let without_refresh = serde_json::json!({"access_token": "acc2", "expires_in": 120});
        let t2 = parse_token_response(&without_refresh, 500, Some("ref-old")).unwrap();
        assert_eq!(t2.refresh_token.as_deref(), Some("ref-old"));
        assert_eq!(t2.expires_at, 500 + 60);

        let error = serde_json::json!({"error": "invalid_grant", "error_description": "Refresh token revoked"});
        let err = parse_token_response(&error, 500, None).unwrap_err();
        assert!(err.to_string().contains("Refresh token revoked"));
        assert!(!err.to_string().contains("acc"));
    }

    #[test]
    fn callback_success_and_browser_ignores_favicon() {
        let (listener, port, redirect) = bind_callback_listener(0).unwrap();
        assert!(port > 0);
        assert_eq!(redirect, format!("http://127.0.0.1:{port}/callback"));
        let state = "expected-state".to_string();
        let handle =
            thread::spawn(move || wait_for_callback(&listener, &state, Duration::from_secs(5)));
        // Browser noise first: favicon should be ignored, not consume the callback.
        {
            let mut noise = TcpStream::connect(("127.0.0.1", port)).unwrap();
            noise
                .write_all(b"GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
                .unwrap();
            let mut response = String::new();
            noise.read_to_string(&mut response).unwrap();
            assert!(response.starts_with("HTTP/1.1 404"));
        }
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .write_all(
                b"GET /callback?code=the-code-123&state=expected-state HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            )
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 200"));
        assert!(response.contains("Music Galaxy"));
        assert!(response.contains("The observatory is open."));
        let code = handle.join().unwrap().unwrap();
        assert_eq!(code, "the-code-123");
    }

    #[test]
    fn callback_rejects_wrong_state() {
        let (listener, port, _) = bind_callback_listener(0).unwrap();
        let handle =
            thread::spawn(move || wait_for_callback(&listener, "right", Duration::from_secs(3)));
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .write_all(b"GET /callback?code=abc&state=wrong HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 400"));
        let err = handle.join().unwrap().unwrap_err();
        assert!(matches!(err, SpotifyError::Auth(_)));
    }

    #[test]
    fn callback_handles_access_denied() {
        let (listener, port, _) = bind_callback_listener(0).unwrap();
        let handle =
            thread::spawn(move || wait_for_callback(&listener, "st", Duration::from_secs(3)));
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .write_all(b"GET /callback?error=access_denied&state=st HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 200"));
        let err = handle.join().unwrap().unwrap_err();
        assert_eq!(err, SpotifyError::Cancelled);
    }

    #[test]
    fn callback_times_out() {
        let (listener, _port, _) = bind_callback_listener(0).unwrap();
        let err = wait_for_callback(&listener, "st", Duration::from_millis(80)).unwrap_err();
        assert_eq!(err, SpotifyError::Timeout);
    }

    #[test]
    fn empty_client_id_is_rejected_without_network() {
        let err = exchange_code("", "code", "http://127.0.0.1:8888/callback", "v", 0).unwrap_err();
        assert!(matches!(err, SpotifyError::Config(_)));
        let err = refresh_access_token("  ", "ref", 0).unwrap_err();
        assert!(matches!(err, SpotifyError::Config(_)));
        let err = login_interactive("", 9999, 1).unwrap_err();
        assert!(matches!(err, SpotifyError::Config(_)));
    }

    #[test]
    fn busy_callback_port_is_a_clear_error() {
        let busy = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = busy.local_addr().unwrap().port();
        let err = bind_callback_listener(port).unwrap_err();
        match err {
            SpotifyError::Io(msg) => {
                assert!(msg.contains("already in use"), "unexpected message: {msg}")
            }
            other => panic!("expected Io error, got {other:?}"),
        }
        drop(busy);
    }

    #[test]
    fn token_debug_output_is_redacted() {
        let tokens = TokenSet {
            access_token: "secret-access".into(),
            refresh_token: Some("secret-refresh".into()),
            expires_at: 42,
            scope: None,
            token_type: Some("Bearer".into()),
        };
        let shown = format!("{tokens:?}");
        assert!(!shown.contains("secret-access"));
        assert!(!shown.contains("secret-refresh"));
        assert!(shown.contains("<redacted>"));
        let pkce = generate_pkce();
        let shown = format!("{pkce:?}");
        assert!(!shown.contains(&pkce.verifier));
        assert!(!shown.contains(&pkce.challenge));
    }
}
