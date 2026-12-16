//! Blocking Spotify Web API client for the 2026 development-mode surface.
//!
//! The client intentionally uses only endpoints that work for newly created
//! development-mode apps: profile, saved tracks/albums, owned playlists and
//! their items, top artists/tracks, recently played, search, generic library
//! save/remove, playlist creation and playback control.

use std::time::Duration;

use galaxy_core::Library;
use reqwest::blocking::Client;
use reqwest::Method;
use serde_json::{json, Value};

use crate::auth::{encode_query, sanitize_reqwest_error, unix_now, USER_AGENT};
use crate::error::SpotifyError;
use crate::mapping::{
    parse_album, parse_artist, parse_profile, parse_track, pick_image, playlist_from_json,
    playlist_item_tracks, playlist_owner_id, RawTrack, RemoteProfile, SyncBuilder,
};

pub const API_BASE_URL: &str = "https://api.spotify.com/v1";

type PageCallback<'a> = &'a mut dyn FnMut(&[Value], usize, Option<usize>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncStage {
    Profile,
    SavedTracks,
    SavedAlbums,
    Playlists,
    TopArtists,
    TopTracks,
    Recent,
    Finalizing,
}

impl SyncStage {
    pub fn label(&self) -> &'static str {
        match self {
            SyncStage::Profile => "Reading your profile",
            SyncStage::SavedTracks => "Saved tracks",
            SyncStage::SavedAlbums => "Saved albums",
            SyncStage::Playlists => "Your playlists",
            SyncStage::TopArtists => "Top artists",
            SyncStage::TopTracks => "Top tracks",
            SyncStage::Recent => "Recently played",
            SyncStage::Finalizing => "Charting the sky",
        }
    }
}

#[derive(Clone, Debug)]
pub struct SyncProgress {
    pub stage: SyncStage,
    pub detail: String,
    pub done: usize,
    pub total: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteSearchItem {
    /// `track`, `artist` or `album`.
    pub kind: String,
    pub id: String,
    pub uri: String,
    pub title: String,
    pub subtitle: String,
    pub image_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteDevice {
    pub id: String,
    pub name: String,
    pub is_active: bool,
    pub is_restricted: bool,
    pub volume_percent: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemotePlaylist {
    pub id: String,
    pub name: String,
    pub uri: String,
    pub owner_id: Option<String>,
}

/// Spotify Web API client. `client_id` is kept for diagnostics and future
/// extensions; tokens are passed explicitly to each call so the caller can
/// refresh and retry without rebuilding the client.
pub struct SpotifyApi {
    client_id: String,
    base_url: String,
    agent: Client,
}

impl SpotifyApi {
    pub fn new(client_id: impl Into<String>) -> Self {
        Self::build(client_id.into(), API_BASE_URL.to_string())
    }

    /// Test/integration seam: point the client at a local mock server.
    #[doc(hidden)]
    pub fn with_base_url(client_id: impl Into<String>, base_url: impl Into<String>) -> Self {
        Self::build(client_id.into(), base_url.into())
    }

    fn build(client_id: String, base_url: String) -> Self {
        let agent = Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            client_id,
            base_url: base_url.trim_end_matches('/').to_string(),
            agent,
        }
    }

    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    fn endpoint(&self, path: &str) -> String {
        if path.starts_with("http://") || path.starts_with("https://") {
            path.to_string()
        } else {
            format!("{}{}", self.base_url, path)
        }
    }

    fn full_url(&self, path: &str, query: &[(&str, String)]) -> String {
        let mut url = self.endpoint(path);
        if query.is_empty() {
            return url;
        }
        url.push(if url.contains('?') { '&' } else { '?' });
        for (i, (key, value)) in query.iter().enumerate() {
            if i > 0 {
                url.push('&');
            }
            url.push_str(&encode_query(key));
            url.push('=');
            url.push_str(&encode_query(value));
        }
        url
    }

    fn send(
        &self,
        method: Method,
        path: &str,
        token: &str,
        query: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<String, SpotifyError> {
        if token.trim().is_empty() {
            return Err(SpotifyError::Auth(
                "No Spotify access token is available".into(),
            ));
        }
        let url = self.full_url(path, query);
        for attempt in 0..=1 {
            let mut request = self
                .agent
                .request(method.clone(), &url)
                .bearer_auth(token)
                .header("Accept", "application/json");
            if let Some(payload) = body {
                request = request.json(payload);
            }
            let response = request.send().map_err(|e| {
                if e.is_timeout() {
                    SpotifyError::Timeout
                } else {
                    SpotifyError::Http(sanitize_reqwest_error(&e))
                }
            })?;
            let status = response.status();
            let retry_after = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok());
            let text = response.text().map_err(|e| {
                if e.is_timeout() {
                    SpotifyError::Timeout
                } else {
                    SpotifyError::Http(sanitize_reqwest_error(&e))
                }
            })?;
            if status.is_success() {
                return Ok(text);
            }
            if status.as_u16() == 429 && attempt == 0 {
                let secs = retry_after.unwrap_or(1).min(5);
                if secs > 0 {
                    std::thread::sleep(Duration::from_secs(secs));
                }
                continue;
            }
            return Err(parse_api_error(status.as_u16(), retry_after, &text));
        }
        Err(SpotifyError::Api {
            status: 429,
            message: "Spotify rate limit was not cleared after a retry".into(),
            retry_after: None,
        })
    }

    fn request_json(
        &self,
        method: Method,
        path: &str,
        token: &str,
        query: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<Value, SpotifyError> {
        let text = self.send(method, path, token, query, body)?;
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text).map_err(|e| SpotifyError::Json(e.to_string()))
    }

    fn get_json(
        &self,
        token: &str,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Value, SpotifyError> {
        self.request_json(Method::GET, path, token, query, None)
    }

    pub fn profile(&self, access_token: &str) -> Result<RemoteProfile, SpotifyError> {
        let value = self.get_json(access_token, "/me", &[])?;
        parse_profile(&value).ok_or_else(|| {
            SpotifyError::Json("The Spotify profile response did not include a user id".into())
        })
    }

    fn fetch_paged(
        &self,
        token: &str,
        path: &str,
        limit: usize,
        max_pages: usize,
        on_page: PageCallback<'_>,
    ) -> Result<Vec<Value>, SpotifyError> {
        let mut out: Vec<Value> = Vec::new();
        let mut offset = 0usize;
        for _ in 0..max_pages {
            let value = self.get_json(
                token,
                path,
                &[("limit", limit.to_string()), ("offset", offset.to_string())],
            )?;
            let items = value
                .get("items")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let total = value
                .get("total")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize);
            let n = items.len();
            let next_is_null = matches!(value.get("next"), Some(Value::Null));
            on_page(&items, offset + n, total);
            out.extend(items);
            offset += n;
            if n == 0 || n < limit {
                break;
            }
            if let Some(total) = total {
                if offset >= total {
                    break;
                }
            }
            if next_is_null {
                break;
            }
        }
        Ok(out)
    }

    fn fetch_playlist_items(
        &self,
        token: &str,
        playlist_id: &str,
    ) -> Result<Vec<RawTrack>, SpotifyError> {
        let mut path = format!("/playlists/{}/items", encode_query(playlist_id));
        let mut fallback_used = false;
        let mut out: Vec<RawTrack> = Vec::new();
        let mut offset = 0usize;
        for _ in 0..30 {
            let value = match self.get_json(
                token,
                &path,
                &[("limit", "100".into()), ("offset", offset.to_string())],
            ) {
                Ok(v) => v,
                Err(SpotifyError::Api { status: 404, .. })
                    if !fallback_used && path.ends_with("/items") =>
                {
                    // Tolerate servers that still expose only the pre-2026 path.
                    fallback_used = true;
                    path = format!("/playlists/{}/tracks", encode_query(playlist_id));
                    out.clear();
                    offset = 0;
                    continue;
                }
                Err(e) => return Err(e),
            };
            let entries = value
                .get("items")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let n = entries.len();
            let mut parsed = playlist_item_tracks(&value);
            out.append(&mut parsed);
            let total = value
                .get("total")
                .and_then(|v| v.as_u64())
                .map(|t| t as usize);
            let next_is_null = matches!(value.get("next"), Some(Value::Null));
            offset += n;
            if n == 0 || n < 100 {
                break;
            }
            if let Some(total) = total {
                if offset >= total {
                    break;
                }
            }
            if next_is_null {
                break;
            }
        }
        Ok(out)
    }

    /// Sync the user's saved tracks, saved albums, owned playlists, top
    /// artists/tracks and recent plays into one `galaxy-core` library.
    ///
    /// Profile and saved-track failures abort the sync (an empty library is not
    /// useful). Other stages are optional: a 403/404 on one stage is skipped,
    /// while 401/429/timeouts are propagated so the caller can refresh tokens.
    pub fn sync_library(
        &self,
        access_token: &str,
        progress: &mut dyn FnMut(SyncProgress),
    ) -> Result<Library, SpotifyError> {
        let now = unix_now();

        // ---- Profile (required)
        progress(SyncProgress {
            stage: SyncStage::Profile,
            detail: "Connecting to Spotify".into(),
            done: 0,
            total: None,
        });
        let profile = self.profile(access_token)?;
        progress(SyncProgress {
            stage: SyncStage::Profile,
            detail: format!("Signed in as {}", profile.display_name),
            done: 1,
            total: Some(1),
        });
        let mut builder = SyncBuilder::default();

        // ---- Saved tracks (required; never swallow an expired token or rate limit)
        progress(SyncProgress {
            stage: SyncStage::SavedTracks,
            detail: "Reading saved tracks".into(),
            done: 0,
            total: None,
        });
        let saved_items = self.fetch_paged(
            access_token,
            "/me/tracks",
            50,
            60,
            &mut |_items, done, total| {
                progress(SyncProgress {
                    stage: SyncStage::SavedTracks,
                    detail: format!("Saved tracks · {done}"),
                    done,
                    total,
                });
            },
        )?;
        for entry in &saved_items {
            let track_value = entry.get("track").unwrap_or(entry);
            if track_value.is_null() {
                continue;
            }
            if let Some(raw) = parse_track(track_value) {
                builder.mark_saved_track(&raw.id);
                builder.add_track(raw);
            }
        }
        let saved_track_total = builder.len_tracks();
        progress(SyncProgress {
            stage: SyncStage::SavedTracks,
            detail: format!("{saved_track_total} saved tracks read"),
            done: saved_track_total,
            total: Some(saved_track_total),
        });

        // ---- Saved albums (optional)
        let saved_albums = self.fetch_paged(
            access_token,
            "/me/albums",
            50,
            20,
            &mut |_items, done, total| {
                progress(SyncProgress {
                    stage: SyncStage::SavedAlbums,
                    detail: format!("Saved albums · {done}"),
                    done,
                    total,
                });
            },
        );
        match saved_albums {
            Ok(items) => {
                for entry in &items {
                    let album_value = entry.get("album").unwrap_or(entry);
                    if album_value.is_null() {
                        continue;
                    }
                    if let Some(raw) = parse_album(album_value) {
                        builder.mark_saved_album(&raw.id);
                        builder.add_album(raw);
                    }
                }
            }
            Err(e) if e.is_unauthorized() => return Err(e),
            Err(e) => progress(SyncProgress {
                stage: SyncStage::SavedAlbums,
                detail: format!("Saved albums skipped: {e}"),
                done: 0,
                total: None,
            }),
        }

        // ---- Owned playlists (optional list; inaccessible playlists are skipped)
        progress(SyncProgress {
            stage: SyncStage::Playlists,
            detail: "Reading playlists".into(),
            done: 0,
            total: None,
        });
        let playlists_header: Option<Vec<Value>> = match self.fetch_paged(
            access_token,
            "/me/playlists",
            50,
            10,
            &mut |_items, _done, _total| {},
        ) {
            Ok(items) => Some(items),
            Err(e) if e.is_unauthorized() => return Err(e),
            Err(e) => {
                progress(SyncProgress {
                    stage: SyncStage::Playlists,
                    detail: format!("Playlists skipped: {e}"),
                    done: 0,
                    total: None,
                });
                None
            }
        };
        if let Some(summaries) = playlists_header {
            let total = summaries.len();
            for (index, summary) in summaries.iter().enumerate() {
                let Some(owner_id) = playlist_owner_id(summary) else {
                    continue;
                };
                if owner_id != profile.id {
                    // Followed playlists do not expose items to dev-mode apps.
                    continue;
                }
                let Some((pid, name, description, cover)) = playlist_from_json(summary) else {
                    continue;
                };
                let tracks = match self.fetch_playlist_items(access_token, &pid) {
                    Ok(t) => t,
                    Err(e) if e.is_unauthorized() => return Err(e),
                    Err(e) if matches!(e.status(), Some(403) | Some(404)) => {
                        progress(SyncProgress {
                            stage: SyncStage::Playlists,
                            detail: format!("Skipped inaccessible playlist · {name}"),
                            done: index + 1,
                            total: Some(total),
                        });
                        continue;
                    }
                    Err(e) => {
                        progress(SyncProgress {
                            stage: SyncStage::Playlists,
                            detail: format!("Skipped playlist · {name}: {e}"),
                            done: index + 1,
                            total: Some(total),
                        });
                        continue;
                    }
                };
                if tracks.is_empty() {
                    continue;
                }
                let mut track_ids = Vec::with_capacity(tracks.len());
                for raw in tracks {
                    builder.mark_playlist_hit(&raw.id);
                    let tid = raw.id.clone();
                    builder.add_track(raw);
                    track_ids.push(tid);
                }
                builder.add_playlist(&pid, &name, &description, cover, track_ids);
                progress(SyncProgress {
                    stage: SyncStage::Playlists,
                    detail: format!("{} · {name}", index + 1),
                    done: index + 1,
                    total: Some(total),
                });
            }
        }

        // ---- Top artists (optional)
        let top_artists = self.fetch_paged(
            access_token,
            "/me/top/artists",
            50,
            2,
            &mut |_items, done, total| {
                progress(SyncProgress {
                    stage: SyncStage::TopArtists,
                    detail: format!("Top artists · {done}"),
                    done,
                    total,
                });
            },
        );
        match top_artists {
            Ok(items) => {
                for (rank, item) in items.iter().enumerate() {
                    if let Some(raw) = parse_artist(item) {
                        builder.mark_top_artist(&raw.id, rank as u32);
                        builder.add_artist(raw);
                    }
                }
            }
            Err(e) if e.is_unauthorized() => return Err(e),
            Err(e) => progress(SyncProgress {
                stage: SyncStage::TopArtists,
                detail: format!("Top artists skipped: {e}"),
                done: 0,
                total: None,
            }),
        }

        // ---- Top tracks (optional)
        let top_tracks = self.fetch_paged(
            access_token,
            "/me/top/tracks",
            50,
            2,
            &mut |_items, done, total| {
                progress(SyncProgress {
                    stage: SyncStage::TopTracks,
                    detail: format!("Top tracks · {done}"),
                    done,
                    total,
                });
            },
        );
        match top_tracks {
            Ok(items) => {
                for (rank, item) in items.iter().enumerate() {
                    if let Some(raw) = parse_track(item) {
                        builder.mark_top_track(&raw.id, rank as u32);
                        builder.add_track(raw);
                    }
                }
            }
            Err(e) if e.is_unauthorized() => return Err(e),
            Err(e) => progress(SyncProgress {
                stage: SyncStage::TopTracks,
                detail: format!("Top tracks skipped: {e}"),
                done: 0,
                total: None,
            }),
        }

        // ---- Recently played (optional)
        let recent = self.fetch_paged(
            access_token,
            "/me/player/recently-played",
            50,
            1,
            &mut |_items, done, total| {
                progress(SyncProgress {
                    stage: SyncStage::Recent,
                    detail: format!("Recently played · {done}"),
                    done,
                    total,
                });
            },
        );
        match recent {
            Ok(items) => {
                for entry in &items {
                    let Some(track_value) = entry.get("track") else {
                        continue;
                    };
                    let Some(raw) = parse_track(track_value) else {
                        continue;
                    };
                    let played_at = entry
                        .get("played_at")
                        .and_then(|v| v.as_str())
                        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                        .map(|dt| dt.timestamp())
                        .unwrap_or(now);
                    let tid = raw.id.clone();
                    builder.add_track(raw);
                    builder.add_recent(&tid, played_at);
                }
            }
            Err(e) if e.is_unauthorized() => return Err(e),
            Err(e) => progress(SyncProgress {
                stage: SyncStage::Recent,
                detail: format!("Recently played skipped: {e}"),
                done: 0,
                total: None,
            }),
        }

        // ---- Finalize
        progress(SyncProgress {
            stage: SyncStage::Finalizing,
            detail: "Building your galaxies".into(),
            done: 0,
            total: None,
        });
        // Re-read the profile name from the builder's finalize step; the
        // builder owns deduplication, genre inference and snapshot capture.
        let library = builder.finalize(&profile, now);
        progress(SyncProgress {
            stage: SyncStage::Finalizing,
            detail: format!(
                "{} tracks · {} artists · {} albums in orbit",
                library.tracks.len(),
                library.artists.len(),
                library.albums.len()
            ),
            done: 1,
            total: Some(1),
        });
        Ok(library)
    }

    pub fn search(
        &self,
        access_token: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<RemoteSearchItem>, SpotifyError> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let limit = limit.clamp(1, 10);
        let value = self.get_json(
            access_token,
            "/search",
            &[
                ("q", q.to_string()),
                ("type", "track,artist,album".into()),
                ("limit", limit.to_string()),
            ],
        )?;
        let mut out: Vec<RemoteSearchItem> = Vec::new();
        if let Some(items) = value.pointer("/tracks/items").and_then(|v| v.as_array()) {
            for t in items {
                let Some(raw) = parse_track(t) else { continue };
                out.push(RemoteSearchItem {
                    kind: "track".into(),
                    title: raw.name.clone(),
                    subtitle: raw.artist_names.join(", "),
                    image_url: raw.album_cover.clone(),
                    id: raw.id,
                    uri: raw.uri,
                });
                if out.len() >= limit {
                    return Ok(out);
                }
            }
        }
        if let Some(items) = value.pointer("/artists/items").and_then(|v| v.as_array()) {
            for a in items {
                let Some(id) = a.get("id").and_then(|v| v.as_str()) else {
                    continue;
                };
                let name = a
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Unknown artist");
                let genres: Vec<&str> = a
                    .get("genres")
                    .and_then(|v| v.as_array())
                    .map(|arr| arr.iter().filter_map(|v| v.as_str()).take(2).collect())
                    .unwrap_or_default();
                let subtitle = if genres.is_empty() {
                    "Artist".to_string()
                } else {
                    genres.join(" · ").to_lowercase()
                };
                out.push(RemoteSearchItem {
                    kind: "artist".into(),
                    id: id.to_string(),
                    uri: a
                        .get("uri")
                        .and_then(|v| v.as_str())
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("spotify:artist:{id}")),
                    title: name.to_string(),
                    subtitle,
                    image_url: pick_image(a.get("images")),
                });
                if out.len() >= limit {
                    return Ok(out);
                }
            }
        }
        if let Some(items) = value.pointer("/albums/items").and_then(|v| v.as_array()) {
            for al in items {
                let Some(raw) = parse_album(al) else { continue };
                out.push(RemoteSearchItem {
                    kind: "album".into(),
                    title: raw.name.clone(),
                    subtitle: if raw.artist_names.is_empty() {
                        "Album".into()
                    } else {
                        raw.artist_names.join(", ")
                    },
                    image_url: raw.cover_url.clone(),
                    id: raw.id.clone(),
                    uri: al
                        .get("uri")
                        .and_then(|v| v.as_str())
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("spotify:album:{}", raw.id)),
                });
                if out.len() >= limit {
                    return Ok(out);
                }
            }
        }
        Ok(out)
    }

    /// Save or remove a track from the user's Spotify library using the 2026
    /// `/me/library` endpoint, falling back to the legacy `/me/tracks` endpoint
    /// if the former is unavailable on an older/grandfathered app.
    pub fn set_track_saved(
        &self,
        access_token: &str,
        track_uri: &str,
        saved: bool,
    ) -> Result<(), SpotifyError> {
        let id = track_uri
            .strip_prefix("spotify:track:")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                SpotifyError::Config("Only Spotify track URIs can be saved here".into())
            })?;
        let method = if saved { Method::PUT } else { Method::DELETE };
        let payload = json!({ "uris": [track_uri] });
        match self.request_json(
            method.clone(),
            "/me/library",
            access_token,
            &[],
            Some(&payload),
        ) {
            Ok(_) => Ok(()),
            Err(e) if matches!(e.status(), Some(403) | Some(404)) => {
                // Legacy fallback for development-mode apps created before the
                // generic library endpoints became mandatory.
                let _ = self.request_json(
                    method,
                    "/me/tracks",
                    access_token,
                    &[("ids", id.to_string())],
                    None,
                )?;
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    pub fn add_playlist_items(
        &self,
        access_token: &str,
        playlist_id: &str,
        track_uris: &[String],
    ) -> Result<(), SpotifyError> {
        if track_uris.is_empty() {
            return Ok(());
        }
        let pid = encode_query(playlist_id);
        let mut first_error: Option<SpotifyError> = None;
        for chunk in track_uris.chunks(100) {
            let payload = json!({ "uris": chunk });
            let result = self.request_json(
                Method::POST,
                &format!("/playlists/{pid}/items"),
                access_token,
                &[],
                Some(&payload),
            );
            match result {
                Ok(_) => {}
                Err(SpotifyError::Api { status: 404, .. }) => {
                    // Pre-2026 path fallback.
                    self.request_json(
                        Method::POST,
                        &format!("/playlists/{pid}/tracks"),
                        access_token,
                        &[],
                        Some(&payload),
                    )?;
                }
                Err(e) => {
                    first_error = Some(e);
                    break;
                }
            }
        }
        match first_error {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    pub fn create_playlist(
        &self,
        access_token: &str,
        name: &str,
        description: &str,
        track_uris: &[String],
    ) -> Result<RemotePlaylist, SpotifyError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(SpotifyError::Config(
                "A playlist needs a name before it can be saved".into(),
            ));
        }
        let payload = json!({
            "name": name,
            "description": description.trim(),
            "public": false
        });
        let value = self.request_json(
            Method::POST,
            "/me/playlists",
            access_token,
            &[],
            Some(&payload),
        )?;
        let id = value
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| SpotifyError::Json("Spotify did not return the new playlist".into()))?
            .to_string();
        let created = RemotePlaylist {
            id: id.clone(),
            name: value
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(name)
                .to_string(),
            uri: value
                .get("uri")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| format!("spotify:playlist:{id}")),
            owner_id: value
                .pointer("/owner/id")
                .or_else(|| value.get("owner"))
                .and_then(|v| v.as_str())
                .map(str::to_string),
        };
        if !track_uris.is_empty() {
            self.add_playlist_items(access_token, &created.id, track_uris)?;
        }
        Ok(created)
    }

    pub fn devices(&self, access_token: &str) -> Result<Vec<RemoteDevice>, SpotifyError> {
        let value = self.get_json(access_token, "/me/player/devices", &[])?;
        let Some(arr) = value.get("devices").and_then(|v| v.as_array()) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for d in arr {
            let Some(id) = d
                .get("id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            out.push(RemoteDevice {
                id: id.to_string(),
                name: d
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Spotify device")
                    .to_string(),
                is_active: d
                    .get("is_active")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                is_restricted: d
                    .get("is_restricted")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                volume_percent: d
                    .get("volume_percent")
                    .and_then(|v| v.as_u64())
                    .map(|v| v.min(100) as u8),
            });
        }
        Ok(out)
    }

    pub fn transfer_playback(
        &self,
        access_token: &str,
        device_id: &str,
    ) -> Result<(), SpotifyError> {
        if device_id.trim().is_empty() {
            return Err(SpotifyError::Config(
                "A playback device id is required".into(),
            ));
        }
        let payload = json!({ "device_ids": [device_id], "play": true });
        self.request_json(Method::PUT, "/me/player", access_token, &[], Some(&payload))?;
        Ok(())
    }

    fn device_query(device_id: Option<&str>) -> Vec<(&'static str, String)> {
        match device_id.filter(|s| !s.trim().is_empty()) {
            Some(id) => vec![("device_id", id.to_string())],
            None => Vec::new(),
        }
    }

    /// Start or resume playback. A track URI plays just that track; album,
    /// playlist and artist URIs play as a context. `None` resumes.
    pub fn play(
        &self,
        access_token: &str,
        uri: Option<&str>,
        device_id: Option<&str>,
    ) -> Result<(), SpotifyError> {
        let payload = match uri.filter(|s| !s.trim().is_empty()) {
            None => json!({}),
            Some(u) if !u.starts_with("spotify:") => {
                return Err(SpotifyError::Config(
                    "Playback needs a Spotify URI such as spotify:track:…".into(),
                ))
            }
            Some(u) if u.starts_with("spotify:track:") => json!({ "uris": [u] }),
            Some(u) => json!({ "context_uri": u }),
        };
        let query = Self::device_query(device_id);
        self.request_json(
            Method::PUT,
            "/me/player/play",
            access_token,
            &query,
            Some(&payload),
        )?;
        Ok(())
    }

    pub fn pause(&self, access_token: &str, device_id: Option<&str>) -> Result<(), SpotifyError> {
        let query = Self::device_query(device_id);
        self.request_json(Method::PUT, "/me/player/pause", access_token, &query, None)?;
        Ok(())
    }

    pub fn next(&self, access_token: &str) -> Result<(), SpotifyError> {
        self.request_json(Method::POST, "/me/player/next", access_token, &[], None)?;
        Ok(())
    }

    pub fn previous(&self, access_token: &str) -> Result<(), SpotifyError> {
        self.request_json(Method::POST, "/me/player/previous", access_token, &[], None)?;
        Ok(())
    }

    pub fn seek(&self, access_token: &str, position_ms: u32) -> Result<(), SpotifyError> {
        self.request_json(
            Method::PUT,
            "/me/player/seek",
            access_token,
            &[("position_ms", position_ms.to_string())],
            None,
        )?;
        Ok(())
    }

    pub fn set_shuffle(&self, access_token: &str, shuffle: bool) -> Result<(), SpotifyError> {
        self.request_json(
            Method::PUT,
            "/me/player/shuffle",
            access_token,
            &[("state", shuffle.to_string())],
            None,
        )?;
        Ok(())
    }

    /// `state` must be `off`, `context` or `track`.
    pub fn set_repeat(&self, access_token: &str, state: &str) -> Result<(), SpotifyError> {
        if !matches!(state, "off" | "context" | "track") {
            return Err(SpotifyError::Config(
                "Repeat mode must be off, context or track".into(),
            ));
        }
        self.request_json(
            Method::PUT,
            "/me/player/repeat",
            access_token,
            &[("state", state.to_string())],
            None,
        )?;
        Ok(())
    }

    pub fn add_to_queue(&self, access_token: &str, uri: &str) -> Result<(), SpotifyError> {
        if !uri.starts_with("spotify:track:") {
            return Err(SpotifyError::Config(
                "Only Spotify track URIs can be added to the queue".into(),
            ));
        }
        self.request_json(
            Method::POST,
            "/me/player/queue",
            access_token,
            &[("uri", uri.to_string())],
            None,
        )?;
        Ok(())
    }
}

fn parse_api_error(status: u16, retry_after: Option<u64>, body: &str) -> SpotifyError {
    let parsed: Option<Value> = serde_json::from_str(body).ok();
    let message = parsed
        .as_ref()
        .and_then(|v| {
            v.pointer("/error/message")
                .or_else(|| v.get("error_description"))
                .or_else(|| v.get("message"))
                .or_else(|| v.get("error"))
                .and_then(|m| m.as_str())
        })
        .unwrap_or(match status {
            400 => "Bad request",
            401 => "The access token is missing, invalid or expired",
            403 => "This Spotify account or app is not allowed to use that feature",
            404 => "Not found on Spotify",
            429 => "Spotify is rate limiting requests",
            500..=599 => "Spotify had a server problem",
            _ => "Unexpected Spotify response",
        })
        .replace(['\r', '\n'], " ");
    let message: String = message.chars().take(300).collect();
    SpotifyError::Api {
        status,
        message,
        retry_after: if status == 429 { retry_after } else { None },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;

    #[derive(Clone, Debug)]
    struct RecordedRequest {
        method: String,
        target: String,
        body: String,
    }

    struct MockServer {
        base: String,
        stop: Arc<AtomicBool>,
        requests: Arc<Mutex<Vec<RecordedRequest>>>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl MockServer {
        fn start<F>(handler: F) -> Self
        where
            F: Fn(&str, &str, &str, usize) -> (u16, Vec<(String, String)>, String) + Send + 'static,
        {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
            let stop = Arc::new(AtomicBool::new(false));
            let requests = Arc::new(Mutex::new(Vec::new()));
            let stop_c = stop.clone();
            let requests_c = requests.clone();
            let handle = thread::spawn(move || {
                let mut count = 0usize;
                while !stop_c.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                            let mut raw: Vec<u8> = Vec::new();
                            let mut buf = [0u8; 2048];
                            loop {
                                match stream.read(&mut buf) {
                                    Ok(0) => break,
                                    Ok(n) => {
                                        raw.extend_from_slice(&buf[..n]);
                                        if let Some(pos) =
                                            raw.windows(4).position(|w| w == b"\r\n\r\n")
                                        {
                                            let head = String::from_utf8_lossy(&raw[..pos]);
                                            let content_length = head
                                                .lines()
                                                .find_map(|line| {
                                                    let (k, v) = line.split_once(':')?;
                                                    if k.eq_ignore_ascii_case("content-length") {
                                                        v.trim().parse::<usize>().ok()
                                                    } else {
                                                        None
                                                    }
                                                })
                                                .unwrap_or(0);
                                            if raw.len() >= pos + 4 + content_length {
                                                break;
                                            }
                                        }
                                    }
                                    Err(_) => break,
                                }
                            }
                            let text = String::from_utf8_lossy(&raw).into_owned();
                            let (head, body) = text
                                .split_once("\r\n\r\n")
                                .map(|(h, b)| (h.to_string(), b.to_string()))
                                .unwrap_or((text.clone(), String::new()));
                            let mut first = head.lines().next().unwrap_or("").split_whitespace();
                            let method = first.next().unwrap_or("GET").to_string();
                            let target = first.next().unwrap_or("/").to_string();
                            let (status, headers, resp_body) =
                                handler(&method, &target, &body, count);
                            count += 1;
                            requests_c.lock().unwrap().push(RecordedRequest {
                                method,
                                target,
                                body,
                            });
                            let reason = match status {
                                200 => "OK",
                                201 => "Created",
                                202 => "Accepted",
                                204 => "No Content",
                                400 => "Bad Request",
                                401 => "Unauthorized",
                                403 => "Forbidden",
                                404 => "Not Found",
                                429 => "Too Many Requests",
                                _ => "Error",
                            };
                            let mut resp = format!(
                                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                                resp_body.len()
                            );
                            for (k, v) in headers {
                                resp.push_str(&format!("{k}: {v}\r\n"));
                            }
                            resp.push_str("\r\n");
                            resp.push_str(&resp_body);
                            let _ = stream.write_all(resp.as_bytes());
                            let _ = stream.flush();
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                base,
                stop,
                requests,
                handle: Some(handle),
            }
        }

        fn requests(&self) -> Vec<RecordedRequest> {
            self.requests.lock().unwrap().clone()
        }
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    fn sync_routes() -> HashMap<&'static str, Value> {
        let mut routes = HashMap::new();
        routes.insert(
            "/me",
            json!({"id": "u1", "display_name": "Luna", "images": [{"url": "https://img/u1", "width": 300}]}),
        );
        routes.insert(
            "/me/tracks",
            json!({
                "items": [
                    {"added_at": "2026-01-02T00:00:00Z", "track": {
                        "id": "t1", "uri": "spotify:track:t1", "name": "Saved Song", "duration_ms": 200000,
                        "artists": [{"id": "a1", "name": "Artist One"}],
                        "album": {"id": "al1", "name": "Album One", "release_date": "2022-05-01",
                                  "images": [{"url": "https://img/al1", "width": 640, "height": 640}],
                                  "total_tracks": 2}
                    }}
                ],
                "total": 1, "next": null
            }),
        );
        routes.insert(
            "/me/albums",
            json!({
                "items": [
                    {"album": {"id": "al2", "name": "Saved Album", "release_date": "2020-01-01",
                               "artists": [{"id": "a2", "name": "Artist Two"}],
                               "images": [{"url": "https://img/al2", "width": 300, "height": 300}],
                               "total_tracks": 8}}
                ],
                "total": 1, "next": null
            }),
        );
        routes.insert(
            "/me/playlists",
            json!({
                "items": [
                    {"id": "p1", "name": "Owned Mix", "description": "mine", "owner": {"id": "u1"},
                     "images": [{"url": "https://img/p1", "width": 300, "height": 300}]},
                    {"id": "p2", "name": "Followed Mix", "description": "theirs", "owner": {"id": "other"}}
                ],
                "total": 2, "next": null
            }),
        );
        routes.insert(
            "/playlists/p1/items",
            json!({
                "items": [
                    {"item": {"id": "t2", "uri": "spotify:track:t2", "name": "Second Song", "duration_ms": 180000,
                              "artists": [{"id": "a1", "name": "Artist One"}],
                              "album": {"id": "al1", "name": "Album One", "release_date": "2022-05-01",
                                        "images": [{"url": "https://img/al1", "width": 640, "height": 640}],
                                        "total_tracks": 2}}},
                    {"item": {"id": "t1", "name": "Saved Song", "artists": [{"id": "a1", "name": "Artist One"}]}},
                    {"item": {"id": "t2", "name": "Second Song", "artists": [{"id": "a1", "name": "Artist One"}]}}
                ],
                "total": 3, "next": null
            }),
        );
        routes.insert(
            "/me/top/artists",
            json!({
                "items": [
                    {"id": "a1", "name": "Artist One", "genres": ["dream pop", "indie rock"],
                     "images": [{"url": "https://img/a1", "width": 500, "height": 500}],
                     "followers": {"total": 1234}}
                ],
                "total": 1, "next": null
            }),
        );
        routes.insert(
            "/me/top/tracks",
            json!({
                "items": [
                    {"id": "t2", "uri": "spotify:track:t2", "name": "Second Song", "duration_ms": 180000,
                     "artists": [{"id": "a1", "name": "Artist One"}],
                     "album": {"id": "al1", "name": "Album One", "release_date": "2022-05-01",
                               "images": [{"url": "https://img/al1", "width": 640, "height": 640}]}},
                    {"id": "t1", "uri": "spotify:track:t1", "name": "Saved Song", "duration_ms": 200000,
                     "artists": [{"id": "a1", "name": "Artist One"}],
                     "album": {"id": "al1", "name": "Album One", "release_date": "2022-05-01",
                               "images": [{"url": "https://img/al1", "width": 640, "height": 640}]}}
                ],
                "total": 2, "next": null
            }),
        );
        routes.insert(
            "/me/player/recently-played",
            json!({
                "items": [
                    {"track": {"id": "t3", "uri": "spotify:track:t3", "name": "Recent Song", "duration_ms": 150000,
                               "artists": [{"id": "a3", "name": "Guest Three"}],
                               "album": {"id": "al3", "name": "Recent Album", "release_date": "2024-03-03"}},
                     "played_at": "2026-12-15T10:00:00Z"},
                    {"track": {"id": "t1", "name": "Saved Song", "artists": [{"id": "a1", "name": "Artist One"}]},
                     "played_at": "2026-12-16T10:00:00Z"}
                ],
                "total": 2, "next": null
            }),
        );
        routes
    }

    #[test]
    fn full_sync_maps_library_playlist_and_weights() {
        let routes = sync_routes();
        let server = MockServer::start(move |_method, target, _body, _n| {
            let path = target.split('?').next().unwrap_or(target);
            let body = routes
                .get(path)
                .cloned()
                .unwrap_or_else(|| json!({"error": {"status": 404, "message": "missing"}}));
            let status = if body.get("error").is_some() {
                404
            } else {
                200
            };
            (status, vec![], body.to_string())
        });
        let api = SpotifyApi::with_base_url("cid", &server.base);
        let mut stages: Vec<SyncStage> = Vec::new();
        let mut progress_calls = 0usize;
        let lib = api
            .sync_library("token-abc", &mut |p| {
                progress_calls += 1;
                if stages.last() != Some(&p.stage) {
                    stages.push(p.stage);
                }
            })
            .expect("sync should succeed");

        assert!(progress_calls >= 8);
        assert_eq!(stages.first(), Some(&SyncStage::Profile));
        assert_eq!(stages.last(), Some(&SyncStage::Finalizing));
        assert_eq!(
            lib.source,
            galaxy_core::LibrarySource::Spotify {
                user_id: "u1".into()
            }
        );
        assert_eq!(lib.owner_name, "Luna");
        assert_eq!(
            lib.tracks.len(),
            3,
            "t1, t2 and t3 from saved/playlist/recent"
        );
        assert!(lib.artist("a1").is_some());
        assert!(lib.artist("a3").is_some(), "missing artist stub created");
        assert_eq!(lib.artist("a1").unwrap().genre_id, "indie");
        assert_eq!(
            lib.artist("a1").unwrap().image_url.as_deref(),
            Some("https://img/a1")
        );
        assert_eq!(
            lib.artist("a1").unwrap().genres,
            vec!["dream pop", "indie rock"]
        );
        assert_eq!(lib.artist("a3").unwrap().genre_id, "eclectic");
        assert!(lib.album("al1").is_some());
        assert!(
            lib.album("al2").is_some(),
            "saved album kept even without tracks"
        );
        assert!(lib.album("al3").is_some(), "album stub from recent track");
        assert_eq!(lib.albums.len(), 3);
        assert_eq!(
            lib.album("al1").unwrap().cover_url.as_deref(),
            Some("https://img/al1")
        );

        // Owned playlist only, deduped, order preserved.
        assert_eq!(lib.playlists.len(), 1);
        assert_eq!(lib.playlists[0].id, "p1");
        assert_eq!(lib.playlists[0].name, "Owned Mix");
        assert_eq!(lib.playlists[0].track_ids, vec!["t2", "t1"]);
        assert_eq!(
            lib.playlists[0].origin,
            galaxy_core::PlaylistOrigin::Spotify
        );

        // Weights: t1 saved (1) + top rank 1 (51) + recent 2 + playlist 1 = 55
        let t1 = lib.track("t1").unwrap();
        assert!(t1.saved);
        assert_eq!(t1.play_count, 55);
        assert_eq!(t1.cover_url.as_deref(), Some("https://img/al1"));
        assert!(t1.last_played.is_some());
        // t2 top rank 0 (52) + 2 playlist hits (same track twice in one page) = 54
        let t2 = lib.track("t2").unwrap();
        assert!(!t2.saved);
        assert_eq!(t2.play_count, 54);
        assert!(t2.popularity > 0.8);
        // t3 has no saved/top/playlist signals, only one recent play (+2).
        let t3 = lib.track("t3").unwrap();
        assert_eq!(t3.play_count, 2);
        assert!(t3.last_played.is_some());
        assert!(!lib.recent.is_empty());
        assert_eq!(lib.recent[0].played_at, 1_797_415_200); // 2026-12-16T10:00:00Z
                                                            // Snapshot current month exists and sums to 1.
        assert_eq!(lib.snapshots.len(), 1);
        assert_eq!(
            lib.snapshots[0].period,
            galaxy_core::month_key(chrono::Utc::now().timestamp())
        );
        let sum: f32 = lib.snapshots[0].genre_weights.values().sum();
        assert!((sum - 1.0).abs() < 1e-4);

        // Followed playlist items must never be requested. Player/library mutating
        // endpoints are not called during sync.
        let reqs = server.requests();
        assert!(reqs.iter().all(|r| !r.target.contains("p2")));
        assert!(reqs.iter().all(|r| r.target.starts_with("/me/tracks")
            || r.target.starts_with("/me/albums")
            || r.target.starts_with("/me/playlists")
            || r.target.starts_with("/playlists/p1/items")
            || r.target.starts_with("/me/top/")
            || r.target.starts_with("/me/player/recently-played")
            || r.target == "/me"));
        assert!(reqs
            .iter()
            .any(|r| r.target.starts_with("/playlists/p1/items?")));
        assert!(reqs
            .iter()
            .any(|r| r.target.starts_with("/me/tracks?limit=50&offset=0")));
        // Every request carried the bearer token header; capture does not store it,
        // so just prove all requests reached the mock.
        assert!(reqs.len() >= 8);
    }

    #[test]
    fn sync_survives_optional_stage_failure_but_not_auth_failure() {
        let mut routes = sync_routes();
        routes.insert(
            "/me/albums",
            json!({"error": {"status": 403, "message": "not allowed"}}),
        );
        routes.remove("/me/top/artists");
        let server = MockServer::start(move |_method, target, _body, _n| {
            let path = target.split('?').next().unwrap_or(target);
            match routes.get(path) {
                Some(body) if body.get("error").is_some() => (
                    body.pointer("/error/status")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(403) as u16,
                    vec![],
                    body.to_string(),
                ),
                Some(body) => (200, vec![], body.to_string()),
                None => (
                    404,
                    vec![],
                    json!({"error": {"status": 404, "message": "no"}}).to_string(),
                ),
            }
        });
        let api = SpotifyApi::with_base_url("cid", &server.base);
        let lib = api
            .sync_library("tok", &mut |_| {})
            .expect("optional failures are skipped");
        assert_eq!(lib.tracks.len(), 3);
        assert!(lib.album("al2").is_none(), "saved albums stage was skipped");

        // A 401 on any stage must propagate so the caller can refresh.
        let server2 = MockServer::start(|_m, _t, _b, _n| {
            (
                401,
                vec![],
                json!({"error": {"status": 401, "message": "The access token expired"}})
                    .to_string(),
            )
        });
        let api2 = SpotifyApi::with_base_url("cid", &server2.base);
        let err = api2.sync_library("tok", &mut |_| {}).unwrap_err();
        assert!(err.is_unauthorized());
    }

    #[test]
    fn sync_fails_when_saved_tracks_are_unavailable() {
        let server = MockServer::start(|_m, target, _b, _n| {
            let path = target.split('?').next().unwrap_or(target);
            if path == "/me" {
                (
                    200,
                    vec![],
                    json!({"id": "u1", "display_name": "Luna"}).to_string(),
                )
            } else {
                (403, vec![], json!({"error": {"status": 403, "message": "Your app cannot read saved tracks"}}).to_string())
            }
        });
        let api = SpotifyApi::with_base_url("cid", &server.base);
        let err = api.sync_library("tok", &mut |_| {}).unwrap_err();
        assert_eq!(err.status(), Some(403));
        assert!(err.to_string().contains("saved tracks"));
    }

    #[test]
    fn paging_follows_offsets_until_total() {
        let server = MockServer::start(|_m, target, _b, _n| {
            let page_items = if target.contains("offset=50") {
                json!([{"track": {"id": "t2", "name": "Two", "artists": [{"id": "a", "name": "A"}]}}])
            } else {
                // First page contains 50 entries so paging continues.
                let items: Vec<Value> = (0..50)
                    .map(|i| json!({"track": {"id": format!("t1-{i}"), "name": "One", "artists": [{"id": "a", "name": "A"}]}}))
                    .collect();
                Value::Array(items)
            };
            let body = json!({
                "items": page_items,
                "total": 51,
                "next": if target.contains("offset=50") { Value::Null } else { json!("https://api.spotify.com/v1/me/tracks?offset=50&limit=50") }
            });
            (200, vec![], body.to_string())
        });
        let api = SpotifyApi::with_base_url("cid", &server.base);
        let mut pages = 0;
        let items = api
            .fetch_paged("tok", "/me/tracks", 50, 5, &mut |_items, _done, _total| {
                pages += 1
            })
            .unwrap();
        assert_eq!(items.len(), 51);
        assert_eq!(pages, 2);
        let reqs = server.requests();
        assert!(reqs[0].target.contains("offset=0"));
        assert!(reqs[1].target.contains("offset=50"));
    }

    #[test]
    fn api_errors_are_readable_and_sanitized() {
        let err = parse_api_error(
            403,
            None,
            r#"{"error":{"status":403,"message":"Player command failed: Premium required"}}"#,
        );
        assert!(err.to_string().contains("Premium required"));
        assert_eq!(err.status(), Some(403));
        let err = parse_api_error(429, Some(7), "not json");
        assert!(err.to_string().contains("rate limit"));
        assert!(matches!(
            err,
            SpotifyError::Api {
                retry_after: Some(7),
                ..
            }
        ));
        let err = parse_api_error(500, None, "line1\nline2");
        assert!(!err.to_string().contains('\n'));
    }

    #[test]
    fn rate_limit_retries_once_honoring_retry_after() {
        let server = MockServer::start(|_m, _t, _b, n| {
            if n == 0 {
                (
                    429,
                    vec![("Retry-After".into(), "0".into())],
                    json!({"error": {"status": 429, "message": "Rate limit"}}).to_string(),
                )
            } else {
                (
                    200,
                    vec![],
                    json!({"id": "u9", "display_name": "Retry"}).to_string(),
                )
            }
        });
        let api = SpotifyApi::with_base_url("cid", &server.base);
        let profile = api.profile("tok").unwrap();
        assert_eq!(profile.id, "u9");
        assert_eq!(server.requests().len(), 2);

        // Persistent 429 returns the error after the single retry.
        let server2 = MockServer::start(|_m, _t, _b, _n| {
            (
                429,
                vec![("Retry-After".into(), "0".into())],
                json!({"error": {"status": 429, "message": "Slow down"}}).to_string(),
            )
        });
        let api2 = SpotifyApi::with_base_url("cid", &server2.base);
        let err = api2.profile("tok").unwrap_err();
        assert_eq!(err.status(), Some(429));
        assert_eq!(server2.requests().len(), 2);
    }

    #[test]
    fn search_parses_all_three_types_and_clamps_limit() {
        let server = MockServer::start(|_m, _target, _b, _n| {
            (
                200,
                vec![],
                json!({
                    "tracks": {"items": [
                        {"id": "t1", "uri": "spotify:track:t1", "name": "Dream", "duration_ms": 100000,
                         "artists": [{"id": "a1", "name": "A1"}],
                         "album": {"id": "al1", "name": "Al", "images": [{"url": "https://i/t", "width": 300}]}}
                    ]},
                    "artists": {"items": [
                        {"id": "a1", "name": "A1", "genres": ["Dream Pop", "Shoegaze"],
                         "images": [{"url": "https://i/a", "width": 300}]}
                    ]},
                    "albums": {"items": [
                        {"id": "al1", "name": "Al", "release_date": "2020", "artists": [{"id": "a1", "name": "A1"}],
                         "images": [{"url": "https://i/al", "width": 300}]}
                    ]}
                })
                .to_string(),
            )
        });
        let api = SpotifyApi::with_base_url("cid", &server.base);
        let res = api.search("tok", "dream pop", 99).unwrap();
        assert_eq!(res.len(), 3);
        assert_eq!(res[0].kind, "track");
        assert_eq!(res[0].uri, "spotify:track:t1");
        assert_eq!(res[0].subtitle, "A1");
        assert_eq!(res[1].kind, "artist");
        assert_eq!(res[1].uri, "spotify:artist:a1");
        assert_eq!(res[1].subtitle, "dream pop · shoegaze");
        assert_eq!(res[2].kind, "album");
        assert_eq!(res[2].image_url.as_deref(), Some("https://i/al"));
        let reqs = server.requests();
        assert!(
            reqs[0].target.contains("limit=10"),
            "limit must be clamped: {}",
            reqs[0].target
        );
        assert!(
            reqs[0].target.contains("q=dream%20pop"),
            "query must be encoded: {}",
            reqs[0].target
        );
        let res = api.search("tok", "x", 0).unwrap();
        let reqs = server.requests();
        assert!(reqs[1].target.contains("limit=1"));
        assert_eq!(res.len(), 1, "limit caps the combined result list");
        assert_eq!(res[0].kind, "track");
        assert!(api.search("tok", "   ", 5).unwrap().is_empty());
    }

    #[test]
    fn library_save_uses_new_endpoint_and_legacy_fallback() {
        // Success on PUT /me/library and DELETE /me/library.
        let server = MockServer::start(|_m, _t, _b, _n| (200, vec![], String::new()));
        let api = SpotifyApi::with_base_url("cid", &server.base);
        api.set_track_saved("tok", "spotify:track:t1", true)
            .unwrap();
        api.set_track_saved("tok", "spotify:track:t1", false)
            .unwrap();
        let reqs = server.requests();
        assert_eq!(reqs[0].method, "PUT");
        assert_eq!(reqs[0].target, "/me/library");
        assert_eq!(
            serde_json::from_str::<Value>(&reqs[0].body).unwrap(),
            json!({"uris": ["spotify:track:t1"]})
        );
        assert_eq!(reqs[1].method, "DELETE");
        assert_eq!(reqs[1].target, "/me/library");
        assert_eq!(
            serde_json::from_str::<Value>(&reqs[1].body).unwrap(),
            json!({"uris": ["spotify:track:t1"]})
        );
        assert!(api
            .set_track_saved("tok", "spotify:album:al1", true)
            .is_err());

        // 404 on /me/library falls back to /me/tracks?ids=...
        let server2 = MockServer::start(|m, target, _b, _n| {
            if target == "/me/library" {
                (
                    404,
                    vec![],
                    json!({"error": {"status": 404, "message": "Not found"}}).to_string(),
                )
            } else if target.starts_with("/me/tracks?ids=t1") && m == "PUT" {
                (200, vec![], String::new())
            } else {
                (500, vec![], "{}".into())
            }
        });
        let api2 = SpotifyApi::with_base_url("cid", &server2.base);
        api2.set_track_saved("tok", "spotify:track:t1", true)
            .unwrap();
        let reqs = server2.requests();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[1].target, "/me/tracks?ids=t1");
    }

    #[test]
    fn playlist_creation_and_chunked_items() {
        let server = MockServer::start(|m, target, _b, _n| {
            if m == "POST" && target == "/me/playlists" {
                (
                    201,
                    vec![],
                    json!({"id": "new1", "name": "Nebula Mix", "uri": "spotify:playlist:new1", "owner": {"id": "u1"}})
                        .to_string(),
                )
            } else if m == "POST" && target == "/playlists/new1/items" {
                (201, vec![], json!({"snapshot_id": "snap"}).to_string())
            } else {
                (404, vec![], "{}".into())
            }
        });
        let api = SpotifyApi::with_base_url("cid", &server.base);
        let uris: Vec<String> = (0..205).map(|i| format!("spotify:track:t{i}")).collect();
        let created = api
            .create_playlist("tok", "Nebula Mix", "from the stars", &uris)
            .unwrap();
        assert_eq!(created.id, "new1");
        assert_eq!(created.uri, "spotify:playlist:new1");
        assert_eq!(created.owner_id.as_deref(), Some("u1"));
        let reqs = server.requests();
        assert_eq!(reqs.len(), 4, "create + 3 chunks of <=100 items");
        assert_eq!(
            serde_json::from_str::<Value>(&reqs[0].body).unwrap()["public"],
            json!(false)
        );
        let chunk0: Value = serde_json::from_str(&reqs[1].body).unwrap();
        let chunk1: Value = serde_json::from_str(&reqs[2].body).unwrap();
        let chunk2: Value = serde_json::from_str(&reqs[3].body).unwrap();
        assert_eq!(chunk0["uris"].as_array().unwrap().len(), 100);
        assert_eq!(chunk1["uris"].as_array().unwrap().len(), 100);
        assert_eq!(chunk2["uris"].as_array().unwrap().len(), 5);
        assert!(api.create_playlist("tok", "   ", "", &[]).is_err());
    }

    #[test]
    fn playback_commands_build_correct_requests() {
        let server = MockServer::start(|_m, _t, _b, _n| (204, vec![], String::new()));
        let api = SpotifyApi::with_base_url("cid", &server.base);
        api.play("tok", Some("spotify:track:t1"), Some("dev1"))
            .unwrap();
        api.play("tok", Some("spotify:playlist:p1"), None).unwrap();
        api.play("tok", None, None).unwrap();
        api.pause("tok", Some("dev1")).unwrap();
        api.next("tok").unwrap();
        api.previous("tok").unwrap();
        api.seek("tok", 42_000).unwrap();
        api.set_shuffle("tok", true).unwrap();
        api.set_repeat("tok", "context").unwrap();
        api.add_to_queue("tok", "spotify:track:t9").unwrap();
        api.transfer_playback("tok", "dev2").unwrap();
        assert!(api.set_repeat("tok", "sometimes").is_err());
        assert!(api.add_to_queue("tok", "spotify:album:a").is_err());
        let reqs = server.requests();
        assert_eq!(reqs[0].method, "PUT");
        assert_eq!(reqs[0].target, "/me/player/play?device_id=dev1");
        assert_eq!(
            serde_json::from_str::<Value>(&reqs[0].body).unwrap(),
            json!({"uris": ["spotify:track:t1"]})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&reqs[1].body).unwrap(),
            json!({"context_uri": "spotify:playlist:p1"})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&reqs[2].body).unwrap(),
            json!({})
        );
        assert_eq!(reqs[3].target, "/me/player/pause?device_id=dev1");
        assert_eq!(reqs[4].method, "POST");
        assert_eq!(reqs[4].target, "/me/player/next");
        assert_eq!(reqs[5].target, "/me/player/previous");
        assert_eq!(reqs[6].target, "/me/player/seek?position_ms=42000");
        assert_eq!(reqs[7].target, "/me/player/shuffle?state=true");
        assert_eq!(reqs[8].target, "/me/player/repeat?state=context");
        assert_eq!(reqs[9].target, "/me/player/queue?uri=spotify%3Atrack%3At9");
        assert_eq!(reqs[10].target, "/me/player");
        assert_eq!(
            serde_json::from_str::<Value>(&reqs[10].body).unwrap(),
            json!({"device_ids": ["dev2"], "play": true})
        );
    }

    #[test]
    fn devices_parse_and_tolerate_missing_volume() {
        let server = MockServer::start(|_m, _t, _b, _n| {
            (
                200,
                vec![],
                json!({"devices": [
                    {"id": "d1", "name": "Music Galaxy", "is_active": true, "is_restricted": false, "volume_percent": 63},
                    {"id": "d2", "name": "Phone", "is_active": false, "is_restricted": true, "volume_percent": null},
                    {"name": "No id"}
                ]})
                .to_string(),
            )
        });
        let api = SpotifyApi::with_base_url("cid", &server.base);
        let devices = api.devices("tok").unwrap();
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].name, "Music Galaxy");
        assert_eq!(devices[0].volume_percent, Some(63));
        assert!(devices[1].is_restricted);
        assert_eq!(devices[1].volume_percent, None);
    }

    #[test]
    fn playlist_items_fall_back_to_legacy_tracks_path() {
        let server = MockServer::start(|_m, target, _b, _n| {
            if target.starts_with("/playlists/p9/items") {
                (
                    404,
                    vec![],
                    json!({"error": {"status": 404, "message": "Not found"}}).to_string(),
                )
            } else if target.starts_with("/playlists/p9/tracks") {
                (
                    200,
                    vec![],
                    json!({"items": [{"track": {"id": "t9", "name": "Old", "artists": [{"id": "a9", "name": "A9"}]}}], "total": 1, "next": null})
                        .to_string(),
                )
            } else {
                (500, vec![], "{}".into())
            }
        });
        let api = SpotifyApi::with_base_url("cid", &server.base);
        let tracks = api.fetch_playlist_items("tok", "p9").unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, "t9");
        let reqs = server.requests();
        assert_eq!(reqs.len(), 2);
        assert!(reqs[0].target.starts_with("/playlists/p9/items"));
        assert!(reqs[1].target.starts_with("/playlists/p9/tracks"));
    }

    #[test]
    fn missing_token_is_rejected_before_network() {
        let server = MockServer::start(|_m, _t, _b, _n| (200, vec![], "{}".into()));
        let api = SpotifyApi::with_base_url("cid", &server.base);
        let err = api.profile("").unwrap_err();
        assert!(matches!(err, SpotifyError::Auth(_)));
        assert!(server.requests().is_empty());
    }
}
