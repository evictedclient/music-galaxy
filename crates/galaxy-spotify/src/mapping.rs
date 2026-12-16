//! Pure mapping from Spotify JSON shapes into the `galaxy-core` music model.
//!
//! Spotify's 2026 development mode omits popularity/followers on new apps,
//! restricts audio features and recommendations, and renamed playlist
//! `tracks` fields to `items`. Nothing here depends on those removed fields:
//! vibe coordinates and popularity are inferred and clearly documented as
//! estimates.

use std::collections::{HashMap, HashSet};

use galaxy_core::genres::{canonical_genre_from_list, genre_def};
use galaxy_core::history::{capture_snapshot, month_key, upsert_snapshot};
use galaxy_core::model::{
    Album, Artist, Library, LibrarySource, PlayEvent, Playlist, PlaylistOrigin, Track,
};
use galaxy_core::rng::{hash01, str_seed};
use galaxy_core::vibe::Vibe;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteProfile {
    pub id: String,
    pub display_name: String,
    pub image_url: Option<String>,
}

/// Explainable vibe inference for Spotify metadata.
///
/// Spotify does not provide audio features to new applications, so this starts
/// from the canonical genre profile and adjusts it with:
/// - a stable per-track jitter (so tracks in one galaxy are not identical),
/// - release era (newer records lean slightly more synthetic and bright),
/// - duration (longer pieces lean calmer and more organic),
/// - popularity when the API still includes it (broader records lean brighter).
///
/// The result is deterministic for the same arguments and always in range.
pub fn infer_vibe(
    genre_id: &str,
    id: &str,
    year: i32,
    popularity: Option<u32>,
    duration_ms: u32,
) -> Vibe {
    let base = genre_def(genre_id).profile;
    let seed = str_seed(id);
    let mut vibe = base.shifted(seed, 0.085);

    // Era: 1960 → 0.0, 2026 → 1.0.
    let era = ((year as f32 - 1960.0) / 66.0).clamp(0.0, 1.0);
    let recent = (era - 0.55).clamp(-0.55, 0.45);
    vibe.energy += recent * 0.055;
    vibe.valence += recent * 0.065;
    vibe.organic -= recent * 0.075;
    vibe.density += recent * 0.045;

    // Duration: 90 s → 0.0, 420 s → 1.0.
    let dur_n = ((duration_ms.saturating_sub(90_000) as f32) / 330_000.0).clamp(0.0, 1.0);
    let long = dur_n - 0.45;
    vibe.energy -= long * 0.10;
    vibe.density -= long * 0.05;
    vibe.organic += long * 0.13;
    vibe.tempo += long * 14.0;

    if let Some(pop) = popularity {
        let p = (pop.min(100) as f32 / 100.0) - 0.5;
        vibe.energy += p * 0.07;
        vibe.valence += p * 0.10;
        vibe.density += p * 0.06;
        vibe.dance += p * 0.08;
    }

    vibe.energy = vibe.energy.clamp(0.0, 1.0);
    vibe.valence = vibe.valence.clamp(0.0, 1.0);
    vibe.organic = vibe.organic.clamp(0.0, 1.0);
    vibe.density = vibe.density.clamp(0.0, 1.0);
    vibe.tempo = vibe.tempo.clamp(45.0, 195.0);
    vibe.dance = vibe.dance.clamp(0.0, 1.0);
    vibe
}

// ---------------------------------------------------------------------------
// Raw JSON extraction
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub(crate) struct RawArtist {
    pub id: String,
    pub name: String,
    pub genres: Vec<String>,
    pub image_url: Option<String>,
    pub followers: Option<u32>,
    pub popularity: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct RawAlbum {
    pub id: String,
    pub name: String,
    pub artist_ids: Vec<String>,
    pub artist_names: Vec<String>,
    pub release_date: String,
    pub year: i32,
    pub cover_url: Option<String>,
    pub total_tracks: u32,
    pub popularity: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct RawTrack {
    pub id: String,
    pub name: String,
    pub uri: String,
    pub artist_ids: Vec<String>,
    pub artist_names: Vec<String>,
    pub album_id: String,
    pub album_name: String,
    pub album_cover: Option<String>,
    pub year: i32,
    pub duration_ms: u32,
    pub track_number: u32,
    pub explicit: bool,
    pub popularity: Option<u32>,
}

pub(crate) fn pick_image(images: Option<&Value>) -> Option<String> {
    let arr = images?.as_array()?;
    let mut best: Option<(u64, String)> = None;
    for img in arr {
        let Some(url) = img.get("url").and_then(|v| v.as_str()) else {
            continue;
        };
        if url.is_empty() {
            continue;
        }
        let width = img.get("width").and_then(|v| v.as_u64()).unwrap_or(0);
        let height = img.get("height").and_then(|v| v.as_u64()).unwrap_or(0);
        let area = width.saturating_mul(height).max(width).max(height);
        match &best {
            Some((best_area, _)) if *best_area >= area => {}
            _ => best = Some((area, url.to_string())),
        }
    }
    best.map(|(_, url)| url)
}

fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(|v| v.as_str())
}

fn parse_year(release_date: &str) -> i32 {
    release_date
        .get(0..4)
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(0)
}

fn parse_person_list(value: Option<&Value>) -> (Vec<String>, Vec<String>) {
    let mut ids = Vec::new();
    let mut names = Vec::new();
    if let Some(arr) = value.and_then(|v| v.as_array()) {
        for person in arr {
            if let Some(id) = person.get("id").and_then(|v| v.as_str()) {
                if !id.is_empty() {
                    ids.push(id.to_string());
                    names.push(
                        person
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Unknown artist")
                            .to_string(),
                    );
                }
            }
        }
    }
    (ids, names)
}

pub(crate) fn parse_artist(value: &Value) -> Option<RawArtist> {
    let id = str_field(value, "id")?.to_string();
    let name = str_field(value, "name")
        .filter(|s| !s.is_empty())
        .unwrap_or("Unknown artist")
        .to_string();
    let genres = value
        .get("genres")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .filter(|s| !s.trim().is_empty())
                .collect()
        })
        .unwrap_or_default();
    let image_url = pick_image(value.get("images"));
    let followers = value
        .pointer("/followers/total")
        .and_then(|v| v.as_u64())
        .and_then(|n| u32::try_from(n).ok());
    let popularity = value
        .get("popularity")
        .and_then(|v| v.as_u64())
        .map(|n| n.min(100) as u32);
    Some(RawArtist {
        id,
        name,
        genres,
        image_url,
        followers,
        popularity,
    })
}

pub(crate) fn parse_album(value: &Value) -> Option<RawAlbum> {
    let id = str_field(value, "id")?.to_string();
    let name = str_field(value, "name")
        .filter(|s| !s.is_empty())
        .unwrap_or("Unknown album")
        .to_string();
    let (artist_ids, artist_names) = parse_person_list(value.get("artists"));
    let release_date = str_field(value, "release_date").unwrap_or("").to_string();
    let year = parse_year(&release_date);
    let cover_url = pick_image(value.get("images"));
    let total_tracks = value
        .get("total_tracks")
        .and_then(|v| v.as_u64())
        .unwrap_or(0)
        .min(u32::MAX as u64) as u32;
    let popularity = value
        .get("popularity")
        .and_then(|v| v.as_u64())
        .map(|n| n.min(100) as u32);
    Some(RawAlbum {
        id,
        name,
        artist_ids,
        artist_names,
        release_date,
        year,
        cover_url,
        total_tracks,
        popularity,
    })
}

pub(crate) fn parse_track(value: &Value) -> Option<RawTrack> {
    let id = str_field(value, "id")?.to_string();
    if id.is_empty() {
        return None;
    }
    let name = str_field(value, "name")
        .filter(|s| !s.is_empty())
        .unwrap_or("Untitled")
        .to_string();
    let uri = str_field(value, "uri")
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("spotify:track:{id}"));
    let (mut artist_ids, mut artist_names) = parse_person_list(value.get("artists"));
    if artist_ids.is_empty() {
        artist_ids.push("unknown-artist".into());
        artist_names.push("Unknown artist".into());
    }
    let album = value.get("album").filter(|v| v.is_object());
    let album_id = album
        .and_then(|a| str_field(a, "id"))
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("unknown-album-{id}"));
    let album_name = album
        .and_then(|a| str_field(a, "name"))
        .filter(|s| !s.is_empty())
        .unwrap_or("Unknown album")
        .to_string();
    let album_cover = album.and_then(|a| pick_image(a.get("images")));
    let release_date = album
        .and_then(|a| str_field(a, "release_date"))
        .unwrap_or("");
    let year = parse_year(release_date);
    let duration_ms = value
        .get("duration_ms")
        .and_then(|v| v.as_u64())
        .unwrap_or(180_000)
        .min(u32::MAX as u64) as u32;
    let track_number = value
        .get("track_number")
        .and_then(|v| v.as_u64())
        .unwrap_or(1)
        .clamp(1, u32::MAX as u64) as u32;
    let explicit = value
        .get("explicit")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let popularity = value
        .get("popularity")
        .and_then(|v| v.as_u64())
        .map(|n| n.min(100) as u32);
    Some(RawTrack {
        id,
        name,
        uri,
        artist_ids,
        artist_names,
        album_id,
        album_name,
        album_cover,
        year,
        duration_ms,
        track_number,
        explicit,
        popularity,
    })
}

pub(crate) fn parse_profile(value: &Value) -> Option<RemoteProfile> {
    let id = str_field(value, "id")?.to_string();
    let display_name = str_field(value, "display_name")
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&id)
        .to_string();
    let image_url = pick_image(value.get("images"));
    Some(RemoteProfile {
        id,
        display_name,
        image_url,
    })
}

pub(crate) fn playlist_owner_id(value: &Value) -> Option<String> {
    if let Some(id) = value.pointer("/owner/id").and_then(|v| v.as_str()) {
        return Some(id.to_string());
    }
    value
        .get("owner")
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

pub(crate) fn playlist_from_json(
    value: &Value,
) -> Option<(String, String, String, Option<String>)> {
    let id = str_field(value, "id")?.to_string();
    let name = str_field(value, "name")
        .unwrap_or("Untitled playlist")
        .to_string();
    let description = str_field(value, "description").unwrap_or("").to_string();
    let cover = pick_image(value.get("images"));
    Some((id, name, description, cover))
}

/// Pull playlist track objects from both the 2026 (`items`/`item`) and legacy
/// (`tracks`/`track`) response shapes.
pub(crate) fn playlist_item_tracks(value: &Value) -> Vec<RawTrack> {
    let items = value
        .get("items")
        .and_then(|v| v.as_array())
        .or_else(|| value.pointer("/tracks/items").and_then(|v| v.as_array()));
    let Some(items) = items else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in items {
        if entry.is_null() {
            continue;
        }
        // 2026: { item: {...} }; legacy: { track: {...} }; tolerate bare track objects.
        let track_value = entry
            .get("item")
            .or_else(|| entry.get("track"))
            .unwrap_or(entry);
        if track_value.is_null()
            || track_value.get("type").and_then(|v| v.as_str()) == Some("episode")
        {
            continue;
        }
        if let Some(track) = parse_track(track_value) {
            out.push(track);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Sync builder
// ---------------------------------------------------------------------------

#[derive(Default)]
pub(crate) struct SyncBuilder {
    artists: HashMap<String, RawArtist>,
    albums: HashMap<String, RawAlbum>,
    tracks: HashMap<String, RawTrack>,
    saved_tracks: HashSet<String>,
    saved_albums: HashSet<String>,
    top_track_rank: HashMap<String, u32>,
    top_artist_rank: HashMap<String, u32>,
    playlist_hits: HashMap<String, u32>,
    recent_events: Vec<PlayEvent>,
    recent_counts: HashMap<String, u32>,
    recent_last: HashMap<String, i64>,
    playlists: Vec<RawPlaylistEntry>,
}

struct RawPlaylistEntry {
    id: String,
    name: String,
    description: String,
    cover: Option<String>,
    track_ids: Vec<String>,
}

impl SyncBuilder {
    pub fn ensure_artist(&mut self, id: &str, name: &str) {
        if id.is_empty() {
            return;
        }
        self.artists
            .entry(id.to_string())
            .or_insert_with(|| RawArtist {
                id: id.to_string(),
                name: name.to_string(),
                ..Default::default()
            });
    }

    pub fn ensure_album(
        &mut self,
        id: &str,
        name: &str,
        artist_ids: &[String],
        artist_names: &[String],
        cover: Option<String>,
        year: i32,
    ) {
        if id.is_empty() {
            return;
        }
        let entry = self
            .albums
            .entry(id.to_string())
            .or_insert_with(|| RawAlbum {
                id: id.to_string(),
                artist_ids: artist_ids.to_vec(),
                artist_names: artist_names.to_vec(),
                release_date: if year > 0 {
                    format!("{year:04}-01-01")
                } else {
                    String::new()
                },
                year,
                cover_url: cover.clone(),
                total_tracks: 0,
                popularity: None,
                ..Default::default()
            });
        if entry.name.is_empty() || entry.name == "Unknown album" {
            entry.name = name.to_string();
        }
        if entry.artist_ids.is_empty() && !artist_ids.is_empty() {
            entry.artist_ids = artist_ids.to_vec();
            entry.artist_names = artist_names.to_vec();
        }
        if entry.cover_url.is_none() {
            entry.cover_url = cover;
        }
        if entry.year == 0 && year > 0 {
            entry.year = year;
            if entry.release_date.is_empty() {
                entry.release_date = format!("{year:04}-01-01");
            }
        }
    }

    pub fn add_artist(&mut self, raw: RawArtist) {
        let entry = self
            .artists
            .entry(raw.id.clone())
            .or_insert_with(|| RawArtist {
                id: raw.id.clone(),
                ..Default::default()
            });
        if entry.name.is_empty() || entry.name == "Unknown artist" {
            entry.name = raw.name;
        }
        if !raw.genres.is_empty() {
            entry.genres = raw.genres;
        }
        if raw.image_url.is_some() {
            entry.image_url = raw.image_url;
        }
        if raw.followers.is_some() {
            entry.followers = raw.followers;
        }
        if raw.popularity.is_some() {
            entry.popularity = raw.popularity;
        }
    }

    pub fn add_album(&mut self, raw: RawAlbum) {
        let artist_ids = raw.artist_ids.clone();
        let artist_names = raw.artist_names.clone();
        let cover = raw.cover_url.clone();
        let entry = self
            .albums
            .entry(raw.id.clone())
            .or_insert_with(|| RawAlbum {
                id: raw.id.clone(),
                ..Default::default()
            });
        if entry.name.is_empty() || entry.name == "Unknown album" {
            entry.name = raw.name;
        }
        if entry.artist_ids.is_empty() && !artist_ids.is_empty() {
            entry.artist_ids = artist_ids.clone();
            entry.artist_names = artist_names.clone();
        }
        if raw.release_date.len() >= 4 && entry.release_date.is_empty() {
            entry.release_date = raw.release_date;
            entry.year = raw.year;
        } else if entry.year == 0 && raw.year > 0 {
            entry.year = raw.year;
        }
        if entry.cover_url.is_none() {
            entry.cover_url = cover;
        }
        if raw.total_tracks > 0 {
            entry.total_tracks = raw.total_tracks;
        }
        if raw.popularity.is_some() {
            entry.popularity = raw.popularity;
        }
        let ids = entry.artist_ids.clone();
        let names = entry.artist_names.clone();
        for (i, id) in ids.iter().enumerate() {
            let name = names
                .get(i)
                .cloned()
                .unwrap_or_else(|| "Unknown artist".into());
            self.ensure_artist(id, &name);
        }
    }

    pub fn add_track(&mut self, raw: RawTrack) {
        for (i, aid) in raw.artist_ids.iter().enumerate() {
            let name = raw
                .artist_names
                .get(i)
                .cloned()
                .unwrap_or_else(|| "Unknown artist".into());
            self.ensure_artist(aid, &name);
        }
        self.ensure_album(
            &raw.album_id,
            &raw.album_name,
            &raw.artist_ids,
            &raw.artist_names,
            raw.album_cover.clone(),
            raw.year,
        );
        let entry = self
            .tracks
            .entry(raw.id.clone())
            .or_insert_with(|| RawTrack {
                id: raw.id.clone(),
                ..Default::default()
            });
        if entry.name.is_empty() || entry.name == "Untitled" {
            entry.name = raw.name;
        }
        if entry.uri.is_empty() {
            entry.uri = raw.uri;
        }
        // Prefer the richer artist list (a stub from another endpoint may have
        // only the primary artist while a full track lists featured artists).
        if entry.artist_ids.is_empty()
            || entry.artist_ids == ["unknown-artist"]
            || raw.artist_ids.len() > entry.artist_ids.len()
        {
            entry.artist_ids = raw.artist_ids;
            entry.artist_names = raw.artist_names;
        }
        if entry.album_id.is_empty() || entry.album_id.starts_with("unknown-album-") {
            entry.album_id = raw.album_id;
            entry.album_name = raw.album_name;
        }
        if entry.album_cover.is_none() {
            entry.album_cover = raw.album_cover;
        }
        if entry.year == 0 {
            entry.year = raw.year;
        }
        if entry.duration_ms == 0 {
            entry.duration_ms = raw.duration_ms;
        }
        if raw.track_number > 0 && entry.track_number == 0 {
            entry.track_number = raw.track_number;
        }
        entry.explicit |= raw.explicit;
        if raw.popularity.is_some() {
            entry.popularity = raw.popularity;
        }
        // Ensure stubs exist for anything that was backfilled.
        let ids = entry.artist_ids.clone();
        let names = entry.artist_names.clone();
        let e_album_id = entry.album_id.clone();
        let e_album_name = entry.album_name.clone();
        let e_cover = entry.album_cover.clone();
        let e_year = entry.year;
        for (i, id) in ids.iter().enumerate() {
            let name = names
                .get(i)
                .cloned()
                .unwrap_or_else(|| "Unknown artist".into());
            self.ensure_artist(id, &name);
        }
        self.ensure_album(&e_album_id, &e_album_name, &ids, &names, e_cover, e_year);
    }

    pub fn mark_saved_track(&mut self, id: &str) {
        self.saved_tracks.insert(id.to_string());
    }

    pub fn mark_saved_album(&mut self, id: &str) {
        self.saved_albums.insert(id.to_string());
    }

    pub fn mark_top_track(&mut self, id: &str, rank: u32) {
        let slot = self.top_track_rank.entry(id.to_string()).or_insert(rank);
        if rank < *slot {
            *slot = rank;
        }
    }

    pub fn mark_top_artist(&mut self, id: &str, rank: u32) {
        let slot = self.top_artist_rank.entry(id.to_string()).or_insert(rank);
        if rank < *slot {
            *slot = rank;
        }
    }

    pub fn mark_playlist_hit(&mut self, id: &str) {
        *self.playlist_hits.entry(id.to_string()).or_insert(0) += 1;
    }

    pub fn add_recent(&mut self, track_id: &str, played_at: i64) {
        *self.recent_counts.entry(track_id.to_string()).or_insert(0) += 1;
        let last = self
            .recent_last
            .entry(track_id.to_string())
            .or_insert(played_at);
        if played_at > *last {
            *last = played_at;
        }
        self.recent_events.push(PlayEvent {
            track_id: track_id.to_string(),
            played_at,
            context: None,
        });
    }

    pub fn add_playlist(
        &mut self,
        id: &str,
        name: &str,
        description: &str,
        cover: Option<String>,
        track_ids: Vec<String>,
    ) {
        if self.playlists.iter().any(|p| p.id == id) {
            return;
        }
        self.playlists.push(RawPlaylistEntry {
            id: id.to_string(),
            name: name.to_string(),
            description: description.to_string(),
            cover,
            track_ids,
        });
    }

    pub fn len_tracks(&self) -> usize {
        self.tracks.len()
    }

    pub fn finalize(mut self, profile: &RemoteProfile, now: i64) -> Library {
        // Normalise empty names and ensure every album has at least one artist id.
        for album in self.albums.values_mut() {
            if album.name.is_empty() {
                album.name = "Unknown album".into();
            }
            if album.artist_ids.is_empty() {
                album.artist_ids.push("unknown-artist".into());
                album.artist_names.push("Unknown artist".into());
            }
        }
        for (id, name) in self
            .albums
            .values()
            .flat_map(|a| {
                a.artist_ids
                    .iter()
                    .cloned()
                    .zip(a.artist_names.iter().cloned())
            })
            .collect::<Vec<_>>()
        {
            self.ensure_artist(&id, &name);
        }
        for track in self.tracks.values_mut() {
            if track.artist_ids.is_empty() {
                track.artist_ids.push("unknown-artist".into());
                track.artist_names.push("Unknown artist".into());
            }
            if track.name.is_empty() {
                track.name = "Untitled".into();
            }
            if track.duration_ms == 0 {
                track.duration_ms = 180_000;
            }
            if track.track_number == 0 {
                track.track_number = 1;
            }
            if track.uri.is_empty() {
                track.uri = format!("spotify:track:{}", track.id);
            }
        }

        // Artists that actually appear on albums or tracks. Artists that only
        // showed up in the top-artists endpoint without any visible music would
        // be empty star systems, so they are left out.
        let mut used_artists: HashSet<String> = HashSet::new();
        for album in self.albums.values() {
            if self.saved_albums.contains(&album.id) {
                for a in &album.artist_ids {
                    used_artists.insert(a.clone());
                }
            }
        }
        for track in self.tracks.values() {
            for a in &track.artist_ids {
                used_artists.insert(a.clone());
            }
            used_artists.insert(album_first_artist(&self.albums, &track.album_id));
        }
        used_artists.remove("");
        if used_artists.is_empty() {
            for a in self.artists.keys() {
                used_artists.insert(a.clone());
            }
        }

        // ---- genres for artists (raw tags, else closest co-artist, else eclectic)
        let mut raw_genre_by_artist: HashMap<String, String> = HashMap::new();
        for (id, raw) in &self.artists {
            if raw.genres.iter().any(|g| !g.trim().is_empty()) {
                raw_genre_by_artist.insert(id.clone(), canonical_genre_from_list(&raw.genres));
            }
        }
        let mut co_artists: HashMap<String, Vec<String>> = HashMap::new();
        for track in self.tracks.values() {
            for a in &track.artist_ids {
                for b in &track.artist_ids {
                    if a != b {
                        co_artists.entry(a.clone()).or_default().push(b.clone());
                    }
                }
            }
        }
        // Propagate genres through the co-artist graph until stable, so a guest
        // with no tags of their own can inherit through another untagged guest.
        let mut propagated: HashMap<String, String> = raw_genre_by_artist.clone();
        loop {
            let mut changed = false;
            for id in &used_artists {
                if propagated.contains_key(id) {
                    continue;
                }
                if let Some(list) = co_artists.get(id) {
                    if let Some(g) = list.iter().find_map(|b| propagated.get(b).cloned()) {
                        propagated.insert(id.clone(), g);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        let mut genre_by_artist: HashMap<String, String> = HashMap::new();
        for id in &used_artists {
            let genre = propagated
                .get(id)
                .cloned()
                .unwrap_or_else(|| "eclectic".to_string());
            genre_by_artist.insert(id.clone(), genre);
        }

        // ---- artists
        let mut artist_ids: Vec<String> = used_artists.iter().cloned().collect();
        artist_ids.sort();
        let mut artists: Vec<Artist> = Vec::with_capacity(artist_ids.len());
        let mut artist_vibe: HashMap<String, Vibe> = HashMap::new();
        let mut artist_name: HashMap<String, String> = HashMap::new();
        let mut artist_popularity: HashMap<String, f32> = HashMap::new();
        for id in &artist_ids {
            let raw = self.artists.get(id).cloned().unwrap_or(RawArtist {
                id: id.clone(),
                ..Default::default()
            });
            let name = if raw.name.trim().is_empty() || raw.name == "Unknown artist" {
                format!("Unknown artist ({id})")
            } else {
                raw.name.clone()
            };
            let genre_id = genre_by_artist
                .get(id)
                .cloned()
                .unwrap_or_else(|| "eclectic".into());
            let vibe = genre_def(&genre_id).profile.shifted(str_seed(id), 0.07);
            let plays: u32 = self
                .tracks
                .values()
                .filter(|t| t.artist_ids.iter().any(|a| a == id))
                .map(|t| {
                    (if self.saved_tracks.contains(&t.id) {
                        1
                    } else {
                        0
                    }) + self
                        .top_track_rank
                        .get(&t.id)
                        .map(|r| 52u32.saturating_sub((*r).min(49)))
                        .unwrap_or(0)
                })
                .sum();
            let popularity = if let Some(p) = raw.popularity {
                (p as f32 / 100.0).clamp(0.0, 1.0)
            } else if let Some(rank) = self.top_artist_rank.get(id) {
                (0.90 - 0.014 * (*rank).min(49) as f32).clamp(0.35, 0.9)
            } else if raw.followers.is_some() {
                (0.35 + (plays as f32 / 120.0).min(0.4) + 0.1 * hash01(str_seed(id), 4))
                    .clamp(0.2, 0.9)
            } else {
                (0.30 + (plays as f32 / 140.0).min(0.45) + 0.10 * hash01(str_seed(id), 4))
                    .clamp(0.2, 0.9)
            };
            artist_vibe.insert(id.clone(), vibe);
            artist_name.insert(id.clone(), name.clone());
            artist_popularity.insert(id.clone(), popularity);
            artists.push(Artist {
                id: id.clone(),
                name,
                genres: raw.genres,
                genre_id,
                vibe,
                popularity,
                followers: raw.followers,
                image_url: raw.image_url,
            });
        }

        // ---- albums
        let mut album_ids: Vec<String> = self
            .albums
            .keys()
            .filter(|id| {
                self.saved_albums.contains(*id) || self.tracks.values().any(|t| &t.album_id == *id)
            })
            .cloned()
            .collect();
        album_ids.sort();
        let mut albums: Vec<Album> = Vec::with_capacity(album_ids.len());
        let mut album_genre: HashMap<String, String> = HashMap::new();
        let mut album_cover: HashMap<String, Option<String>> = HashMap::new();
        let mut album_year: HashMap<String, i32> = HashMap::new();
        for id in &album_ids {
            let Some(raw) = self.albums.get(id).cloned() else {
                continue;
            };
            let primary_artist = raw
                .artist_ids
                .first()
                .cloned()
                .unwrap_or_else(|| "unknown-artist".into());
            let genre_id = genre_by_artist
                .get(&primary_artist)
                .cloned()
                .unwrap_or_else(|| "eclectic".into());
            let names: Vec<String> = raw
                .artist_ids
                .iter()
                .enumerate()
                .map(|(i, aid)| {
                    artist_name
                        .get(aid)
                        .cloned()
                        .or_else(|| raw.artist_names.get(i).cloned())
                        .unwrap_or_else(|| "Unknown artist".into())
                })
                .collect();
            let display_artist = if names.is_empty() {
                "Unknown artist".to_string()
            } else {
                names.join(", ")
            };
            let vibe = genre_def(&genre_id).profile.shifted(str_seed(id), 0.09);
            let track_pop = self
                .tracks
                .values()
                .filter(|t| &t.album_id == id)
                .filter_map(|t| t.popularity)
                .max();
            let popularity = if let Some(p) = raw.popularity.or(track_pop) {
                p as f32 / 100.0
            } else {
                let ap = artist_popularity
                    .get(&primary_artist)
                    .copied()
                    .unwrap_or(0.4);
                (0.30
                    + ap * 0.35
                    + if self.saved_albums.contains(id) {
                        0.14
                    } else {
                        0.0
                    })
                .clamp(0.15, 0.92)
            };
            album_genre.insert(id.clone(), genre_id.clone());
            album_cover.insert(id.clone(), raw.cover_url.clone());
            album_year.insert(id.clone(), raw.year);
            albums.push(Album {
                id: id.clone(),
                name: raw.name.clone(),
                artist_ids: raw.artist_ids.clone(),
                artist_name: display_artist,
                genre_id,
                release_date: raw.release_date.clone(),
                year: raw.year,
                cover_url: raw.cover_url.clone(),
                total_tracks: raw.total_tracks,
                vibe,
                popularity,
            });
        }
        // Every track's album must be present (including synthetic unknown albums).
        for track in self.tracks.values() {
            if !album_ids.contains(&track.album_id) {
                album_ids.push(track.album_id.clone());
                let genre_id = genre_by_artist
                    .get(
                        track
                            .artist_ids
                            .first()
                            .unwrap_or(&"unknown-artist".to_string()),
                    )
                    .cloned()
                    .unwrap_or_else(|| "eclectic".into());
                album_genre.insert(track.album_id.clone(), genre_id.clone());
                album_cover.insert(track.album_id.clone(), track.album_cover.clone());
                album_year.insert(track.album_id.clone(), track.year);
                albums.push(Album {
                    id: track.album_id.clone(),
                    name: track.album_name.clone(),
                    artist_ids: track.artist_ids.clone(),
                    artist_name: track.artist_names.join(", "),
                    genre_id: genre_id.clone(),
                    release_date: if track.year > 0 {
                        format!("{:04}-01-01", track.year)
                    } else {
                        String::new()
                    },
                    year: track.year,
                    cover_url: track.album_cover.clone(),
                    total_tracks: 0,
                    vibe: genre_def(&genre_id)
                        .profile
                        .shifted(str_seed(&track.album_id), 0.09),
                    popularity: artist_popularity
                        .get(track.artist_ids.first().map(String::as_str).unwrap_or(""))
                        .copied()
                        .unwrap_or(0.4)
                        * 0.8,
                });
            }
        }

        // ---- tracks
        let mut track_ids: Vec<String> = self.tracks.keys().cloned().collect();
        track_ids.sort();
        let mut tracks: Vec<Track> = Vec::with_capacity(track_ids.len());
        for id in &track_ids {
            let Some(raw) = self.tracks.get(id).cloned() else {
                continue;
            };
            let primary = raw
                .artist_ids
                .first()
                .cloned()
                .unwrap_or_else(|| "unknown-artist".into());
            let genre_id = genre_by_artist
                .get(&primary)
                .cloned()
                .or_else(|| album_genre.get(&raw.album_id).cloned())
                .unwrap_or_else(|| "eclectic".into());
            let names: Vec<String> = raw
                .artist_ids
                .iter()
                .enumerate()
                .map(|(i, aid)| {
                    artist_name
                        .get(aid)
                        .cloned()
                        .or_else(|| raw.artist_names.get(i).cloned())
                        .unwrap_or_else(|| "Unknown artist".into())
                })
                .collect();
            let year = if raw.year > 0 {
                raw.year
            } else {
                album_year.get(&raw.album_id).copied().unwrap_or(0)
            };
            let saved = self.saved_tracks.contains(id);
            let top_rank = self.top_track_rank.get(id).copied();
            let recent_count = self.recent_counts.get(id).copied().unwrap_or(0);
            let playlist_hits = self.playlist_hits.get(id).copied().unwrap_or(0);
            let mut play_count: u32 = 0;
            if saved {
                play_count += 1;
            }
            if let Some(rank) = top_rank {
                play_count += 52u32.saturating_sub(rank.min(49));
            }
            play_count += recent_count.saturating_mul(2);
            play_count += playlist_hits.min(5);
            let play_count = play_count.min(120);

            let base_vibe = infer_vibe(&genre_id, id, year, raw.popularity, raw.duration_ms);
            let artist_v = artist_vibe.get(&primary).copied().unwrap_or(base_vibe);
            let vibe = base_vibe.lerp(&artist_v, 0.35);
            let inferred_pop = if let Some(rank) = top_rank {
                (0.88 - 0.012 * rank.min(49) as f32).clamp(0.3, 0.9)
            } else if recent_count > 0 {
                (0.64 - 0.025 * (recent_count as f32).min(6.0)).clamp(0.28, 0.65)
            } else if saved {
                0.48
            } else if album_cover.contains_key(&raw.album_id) {
                0.38
            } else {
                0.34
            };
            let popularity = if let Some(p) = raw.popularity {
                (p as f32 / 100.0).clamp(0.0, 1.0)
            } else {
                (inferred_pop + 0.05 * (play_count as f32 / 120.0)).clamp(0.15, 0.95)
            };
            let cover = raw
                .album_cover
                .clone()
                .or_else(|| album_cover.get(&raw.album_id).cloned().flatten());
            tracks.push(Track {
                id: id.clone(),
                uri: if raw.uri.is_empty() {
                    format!("spotify:track:{id}")
                } else {
                    raw.uri.clone()
                },
                name: raw.name.clone(),
                artist_ids: raw.artist_ids.clone(),
                artist_name: names.join(", "),
                album_id: raw.album_id.clone(),
                album_name: raw.album_name.clone(),
                genre_id,
                duration_ms: raw.duration_ms.max(1_000),
                track_number: raw.track_number.max(1),
                explicit: raw.explicit,
                vibe,
                popularity,
                saved,
                favourite: false,
                play_count,
                last_played: self.recent_last.get(id).copied(),
                cover_url: cover,
            });
        }

        // ---- playlists
        let track_id_set: HashSet<String> = tracks.iter().map(|t| t.id.clone()).collect();
        let mut playlists: Vec<Playlist> = Vec::new();
        for entry in &self.playlists {
            let mut seen = HashSet::new();
            let ids: Vec<String> = entry
                .track_ids
                .iter()
                .filter(|tid| track_id_set.contains(*tid) && seen.insert((*tid).clone()))
                .cloned()
                .collect();
            if ids.is_empty() {
                continue;
            }
            playlists.push(Playlist {
                id: entry.id.clone(),
                name: entry.name.clone(),
                description: entry.description.clone(),
                owner: profile.display_name.clone(),
                track_ids: ids,
                cover_url: entry.cover.clone(),
                origin: PlaylistOrigin::Spotify,
                created_at: now,
            });
        }

        // ---- recent history
        let mut recent: Vec<PlayEvent> = self
            .recent_events
            .iter()
            .filter(|e| track_id_set.contains(&e.track_id))
            .cloned()
            .collect();
        recent.sort_by_key(|e| std::cmp::Reverse(e.played_at));
        recent.truncate(600);

        let mut library = Library {
            source: LibrarySource::Spotify {
                user_id: profile.id.clone(),
            },
            owner_name: profile.display_name.clone(),
            genres: galaxy_core::genre_defs(),
            artists,
            albums,
            tracks,
            playlists,
            recent,
            snapshots: Vec::new(),
            fetched_at: now,
        };
        library.sanitize();
        let snapshot = capture_snapshot(&library, &month_key(now), now);
        upsert_snapshot(&mut library, snapshot);
        library
    }
}

fn album_first_artist(albums: &HashMap<String, RawAlbum>, album_id: &str) -> String {
    albums
        .get(album_id)
        .and_then(|a| a.artist_ids.first().cloned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> RemoteProfile {
        RemoteProfile {
            id: "u1".into(),
            display_name: "Luna".into(),
            image_url: None,
        }
    }

    #[test]
    fn infer_vibe_is_deterministic_and_clamped() {
        let a = infer_vibe("electronic", "track-1", 2024, Some(80), 210_000);
        let b = infer_vibe("electronic", "track-1", 2024, Some(80), 210_000);
        assert_eq!(a, b);
        for g in [
            "electronic",
            "ambient",
            "metal",
            "classical",
            "hiphop",
            "eclectic",
        ] {
            for year in [0, 1950, 1975, 2000, 2026, 2099] {
                for dur in [1_000u32, 90_000, 180_000, 420_000, 3_000_000] {
                    for pop in [None, Some(0), Some(100)] {
                        let v = infer_vibe(g, "x", year, pop, dur);
                        assert!((0.0..=1.0).contains(&v.energy));
                        assert!((0.0..=1.0).contains(&v.valence));
                        assert!((0.0..=1.0).contains(&v.organic));
                        assert!((0.0..=1.0).contains(&v.density));
                        assert!((0.0..=1.0).contains(&v.dance));
                        assert!((45.0..=195.0).contains(&v.tempo));
                    }
                }
            }
        }
    }

    #[test]
    fn infer_vibe_follows_genre_and_signals() {
        let metal = infer_vibe("metal", "m1", 2020, Some(90), 180_000);
        let ambient = infer_vibe("ambient", "a1", 2020, Some(90), 180_000);
        assert!(metal.energy > ambient.energy + 0.3);
        assert!(metal.tempo > ambient.tempo + 30.0);
        let long = infer_vibe("ambient", "same-seed", 2020, None, 700_000);
        let short = infer_vibe("ambient", "same-seed", 2020, None, 100_000);
        assert!(long.energy < short.energy);
        assert!(long.organic > short.organic);
        // Different ids decorrelate within the same genre.
        let a = infer_vibe("pop", "one", 2020, None, 200_000);
        let b = infer_vibe("pop", "two", 2020, None, 200_000);
        assert_ne!(a, b);
    }

    #[test]
    fn parses_track_without_popularity_or_album_cover() {
        let v = serde_json::json!({
            "id": "t1", "name": "Song", "duration_ms": 123000,
            "artists": [{"id": "a1", "name": "Artist"}],
            "album": {"id": "al1", "name": "Album", "release_date": "2019-04-01", "images": []},
            "track_number": 3, "explicit": true
        });
        let raw = parse_track(&v).unwrap();
        assert_eq!(raw.artist_ids, vec!["a1"]);
        assert_eq!(raw.album_id, "al1");
        assert_eq!(raw.year, 2019);
        assert_eq!(raw.duration_ms, 123_000);
        assert_eq!(raw.track_number, 3);
        assert!(raw.explicit);
        assert_eq!(raw.popularity, None);
        assert!(raw.album_cover.is_none());
    }

    #[test]
    fn parses_both_playlist_shapes_and_skips_episodes() {
        let new_shape = serde_json::json!({
            "items": [
                {"item": {"id": "t1", "name": "One", "artists": [{"id": "a", "name": "A"}]}},
                {"item": null},
                {"item": {"id": "e1", "type": "episode", "name": "Pod"}}
            ]
        });
        assert_eq!(playlist_item_tracks(&new_shape).len(), 1);
        assert_eq!(playlist_item_tracks(&new_shape)[0].id, "t1");

        let old_shape = serde_json::json!({
            "tracks": {"items": [
                {"track": {"id": "t2", "name": "Two", "artists": [{"id": "b", "name": "B"}]}}
            ]}
        });
        let tracks = playlist_item_tracks(&old_shape);
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, "t2");

        let summary_old_owner = serde_json::json!({"owner": "old-user"});
        assert_eq!(
            playlist_owner_id(&summary_old_owner).as_deref(),
            Some("old-user")
        );
        let summary_new_owner =
            serde_json::json!({"owner": {"id": "new-user", "display_name": "N"}});
        assert_eq!(
            playlist_owner_id(&summary_new_owner).as_deref(),
            Some("new-user")
        );
    }

    #[test]
    fn builder_dedupes_and_builds_missing_stubs() {
        let mut b = SyncBuilder::default();
        let raw = parse_track(&serde_json::json!({
            "id": "t1", "name": "Song", "uri": "spotify:track:t1", "duration_ms": 200000,
            "artists": [{"id": "a1", "name": "Main"}, {"id": "a2", "name": "Guest"}],
            "album": {"id": "al1", "name": "Record", "release_date": "2021-01-01",
                      "images": [{"url": "https://img/big", "width": 640, "height": 640},
                                 {"url": "https://img/small", "width": 64, "height": 64}]}
        }))
        .unwrap();
        // Add the same track again with a stub version; the rich fields must survive.
        b.add_track(RawTrack {
            id: "t1".into(),
            name: "Song".into(),
            artist_ids: vec!["a1".into()],
            artist_names: vec!["Main".into()],
            album_id: "al1".into(),
            album_name: "Record".into(),
            duration_ms: 200_000,
            track_number: 2,
            ..Default::default()
        });
        b.add_track(raw);
        b.add_artist(RawArtist {
            id: "a2".into(),
            name: "Guest".into(),
            genres: vec!["dream pop".into()],
            ..Default::default()
        });
        b.mark_saved_track("t1");
        b.mark_top_track("t1", 3);
        b.mark_playlist_hit("t1");
        b.add_playlist(
            "p1",
            "Mix",
            "desc",
            None,
            vec!["t1".into(), "t1".into(), "ghost".into()],
        );
        let lib = b.finalize(&profile(), 1_800_000_000);
        assert_eq!(lib.tracks.len(), 1);
        assert_eq!(lib.artists.len(), 2);
        assert_eq!(lib.albums.len(), 1);
        assert_eq!(lib.playlists.len(), 1);
        assert_eq!(lib.playlists[0].track_ids, vec!["t1"]);
        let t = &lib.tracks[0];
        assert!(t.saved);
        // 1 saved + (52 - 3) top rank + 1 playlist hit.
        assert_eq!(t.play_count, 51);
        assert_eq!(t.cover_url.as_deref(), Some("https://img/big"));
        assert_eq!(lib.albums[0].cover_url.as_deref(), Some("https://img/big"));
        // a2 has a raw genre; the untagged primary artist inherits it through
        // their shared track, so both sit in the Indie galaxy.
        let guest = lib.artist("a2").unwrap();
        assert_eq!(guest.genre_id, "indie");
        let main = lib.artist("a1").unwrap();
        assert_eq!(main.genre_id, "indie");
        assert_eq!(t.genre_id, "indie");
        assert_eq!(t.artist_name, "Main, Guest");
        assert_eq!(
            lib.source,
            LibrarySource::Spotify {
                user_id: "u1".into()
            }
        );
        assert_eq!(lib.owner_name, "Luna");
        assert_eq!(lib.snapshots.len(), 1);
        assert_eq!(lib.snapshots[0].total_plays, 51);
    }

    #[test]
    fn co_artist_genre_inheritance_works_for_unknown_primary() {
        let mut b = SyncBuilder::default();
        b.add_artist(RawArtist {
            id: "a1".into(),
            name: "Known".into(),
            genres: vec!["house".into()],
            ..Default::default()
        });
        for (tid, artists) in [
            ("t1", vec![("a1", "Known"), ("a2", "Mystery")]),
            ("t2", vec![("a2", "Mystery"), ("a3", "Other")]),
        ] {
            b.add_track(RawTrack {
                id: tid.into(),
                name: tid.into(),
                uri: format!("spotify:track:{tid}"),
                artist_ids: artists.iter().map(|(i, _)| i.to_string()).collect(),
                artist_names: artists.iter().map(|(_, n)| n.to_string()).collect(),
                album_id: format!("al-{tid}"),
                album_name: "Album".into(),
                duration_ms: 180_000,
                ..Default::default()
            });
        }
        let lib = b.finalize(&profile(), 1_800_000_000);
        assert_eq!(lib.artist("a1").unwrap().genre_id, "electronic");
        assert_eq!(lib.artist("a2").unwrap().genre_id, "electronic");
        assert_eq!(lib.artist("a3").unwrap().genre_id, "electronic");
        for t in &lib.tracks {
            assert_eq!(t.genre_id, "electronic");
        }
    }
}
