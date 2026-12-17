use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::genres::genre_def;
use crate::rng::str_seed;
use crate::vibe::Vibe;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LibrarySource {
    #[default]
    Demo,
    Spotify {
        user_id: String,
    },
}

impl LibrarySource {
    pub fn is_demo(&self) -> bool {
        matches!(self, LibrarySource::Demo)
    }

    pub fn label(&self) -> String {
        match self {
            LibrarySource::Demo => "Demo observatory".to_string(),
            LibrarySource::Spotify { user_id } => format!("Spotify · {user_id}"),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Genre {
    pub id: String,
    pub name: String,
    pub tagline: String,
    pub description: String,
    pub profile: Vibe,
    pub hue: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Artist {
    pub id: String,
    pub name: String,
    /// Raw genre tags (Spotify style) or demo tags.
    #[serde(default)]
    pub genres: Vec<String>,
    /// Canonical galaxy id.
    pub genre_id: String,
    #[serde(default)]
    pub vibe: Vibe,
    /// `0.0..=1.0`. Inferred for Spotify because popularity fields are absent in
    /// new development-mode apps.
    #[serde(default = "half")]
    pub popularity: f32,
    #[serde(default)]
    pub followers: Option<u32>,
    #[serde(default)]
    pub image_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Album {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub artist_ids: Vec<String>,
    pub artist_name: String,
    pub genre_id: String,
    pub release_date: String,
    pub year: i32,
    #[serde(default)]
    pub cover_url: Option<String>,
    pub total_tracks: u32,
    #[serde(default)]
    pub vibe: Vibe,
    #[serde(default = "half")]
    pub popularity: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Track {
    pub id: String,
    /// Full Spotify URI, or `demo:track:<id>` for the offline observatory.
    pub uri: String,
    pub name: String,
    #[serde(default)]
    pub artist_ids: Vec<String>,
    pub artist_name: String,
    pub album_id: String,
    pub album_name: String,
    pub genre_id: String,
    pub duration_ms: u32,
    #[serde(default = "one")]
    pub track_number: u32,
    #[serde(default)]
    pub explicit: bool,
    #[serde(default)]
    pub vibe: Vibe,
    /// `0.0..=1.0`; inferred when Spotify omits popularity.
    #[serde(default = "half")]
    pub popularity: f32,
    #[serde(default)]
    pub saved: bool,
    #[serde(default)]
    pub favourite: bool,
    #[serde(default)]
    pub play_count: u32,
    #[serde(default)]
    pub last_played: Option<i64>,
    #[serde(default)]
    pub cover_url: Option<String>,
}

impl Track {
    pub fn is_spotify(&self) -> bool {
        self.uri.starts_with("spotify:")
    }

    pub fn duration_label(&self) -> String {
        let total = self.duration_ms / 1000;
        format!("{}:{:02}", total / 60, total % 60)
    }

    /// Seed for deterministic visuals (cover fallback, shader params).
    pub fn seed(&self) -> u64 {
        str_seed(&self.id)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistOrigin {
    Local,
    Spotify,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub track_ids: Vec<String>,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default = "default_origin")]
    pub origin: PlaylistOrigin,
    #[serde(default)]
    pub created_at: i64,
}

fn default_origin() -> PlaylistOrigin {
    PlaylistOrigin::Local
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PlayEvent {
    pub track_id: String,
    /// Unix seconds.
    pub played_at: i64,
    #[serde(default)]
    pub context: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TasteSnapshot {
    /// `YYYY-MM`.
    pub period: String,
    pub captured_at: i64,
    /// Normalised shares (sum to 1.0).
    #[serde(default)]
    pub genre_weights: BTreeMap<String, f32>,
    #[serde(default)]
    pub top_artist_ids: Vec<String>,
    #[serde(default)]
    pub top_track_ids: Vec<String>,
    #[serde(default)]
    pub total_plays: u32,
    #[serde(default)]
    pub library_size: usize,
    #[serde(default)]
    pub favourite_count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct LibraryStats {
    pub track_count: usize,
    pub artist_count: usize,
    pub album_count: usize,
    pub playlist_count: usize,
    pub genre_count: usize,
    pub favourite_count: usize,
    pub saved_count: usize,
    pub total_plays: u64,
    pub listening_minutes: u64,
    pub top_genre_name: Option<String>,
    pub top_artist_name: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct Library {
    pub source: LibrarySource,
    pub owner_name: String,
    #[serde(default)]
    pub genres: Vec<Genre>,
    #[serde(default)]
    pub artists: Vec<Artist>,
    #[serde(default)]
    pub albums: Vec<Album>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub playlists: Vec<Playlist>,
    /// Newest first.
    #[serde(default)]
    pub recent: Vec<PlayEvent>,
    /// Oldest first by `period`.
    #[serde(default)]
    pub snapshots: Vec<TasteSnapshot>,
    #[serde(default)]
    pub fetched_at: i64,
}

fn half() -> f32 {
    0.5
}
fn one() -> u32 {
    1
}

/// A borrowed lookup table for hot paths (layout, rendering, searching).
pub struct LibraryIndex<'a> {
    pub tracks: HashMap<&'a str, &'a Track>,
    pub artists: HashMap<&'a str, &'a Artist>,
    pub albums: HashMap<&'a str, &'a Album>,
    pub genres: HashMap<&'a str, &'a Genre>,
    pub playlists: HashMap<&'a str, &'a Playlist>,
}

impl Library {
    pub fn index(&self) -> LibraryIndex<'_> {
        LibraryIndex {
            tracks: self.tracks.iter().map(|t| (t.id.as_str(), t)).collect(),
            artists: self.artists.iter().map(|a| (a.id.as_str(), a)).collect(),
            albums: self.albums.iter().map(|a| (a.id.as_str(), a)).collect(),
            genres: self.genres.iter().map(|g| (g.id.as_str(), g)).collect(),
            playlists: self.playlists.iter().map(|p| (p.id.as_str(), p)).collect(),
        }
    }

    pub fn track(&self, id: &str) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }

    pub fn track_mut(&mut self, id: &str) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.id == id)
    }

    pub fn artist(&self, id: &str) -> Option<&Artist> {
        self.artists.iter().find(|a| a.id == id)
    }

    pub fn album(&self, id: &str) -> Option<&Album> {
        self.albums.iter().find(|a| a.id == id)
    }

    pub fn genre(&self, id: &str) -> Option<&Genre> {
        self.genres.iter().find(|g| g.id == id)
    }

    pub fn playlist(&self, id: &str) -> Option<&Playlist> {
        self.playlists.iter().find(|p| p.id == id)
    }

    pub fn playlist_mut(&mut self, id: &str) -> Option<&mut Playlist> {
        self.playlists.iter_mut().find(|p| p.id == id)
    }

    pub fn genre_name(&self, id: &str) -> String {
        self.genre(id)
            .map(|g| g.name.clone())
            .unwrap_or_else(|| genre_def(id).name.to_string())
    }

    pub fn artist_name(&self, id: &str) -> String {
        self.artist(id)
            .map(|a| a.name.clone())
            .unwrap_or_else(|| "Unknown artist".to_string())
    }

    pub fn tracks_for_artist(&self, artist_id: &str) -> Vec<&Track> {
        self.tracks
            .iter()
            .filter(|t| t.artist_ids.iter().any(|a| a == artist_id))
            .collect()
    }

    pub fn albums_for_artist(&self, artist_id: &str) -> Vec<&Album> {
        self.albums
            .iter()
            .filter(|a| a.artist_ids.iter().any(|x| x == artist_id))
            .collect()
    }

    pub fn tracks_for_album(&self, album_id: &str) -> Vec<&Track> {
        let mut out: Vec<&Track> = self
            .tracks
            .iter()
            .filter(|t| t.album_id == album_id)
            .collect();
        out.sort_by_key(|t| (t.track_number, t.name.as_str()));
        out
    }

    pub fn tracks_for_genre(&self, genre_id: &str) -> Vec<&Track> {
        self.tracks
            .iter()
            .filter(|t| t.genre_id == genre_id)
            .collect()
    }

    pub fn playlist_tracks(&self, playlist_id: &str) -> Vec<&Track> {
        let Some(p) = self.playlist(playlist_id) else {
            return Vec::new();
        };
        let index = self.index();
        p.track_ids
            .iter()
            .filter_map(|id| index.tracks.get(id.as_str()).copied())
            .collect()
    }

    /// Weighted listening score per artist. Favourites and saves add a little
    /// beyond play count so a single beloved song still moves the needle.
    pub fn artist_scores(&self) -> Vec<(String, f32)> {
        let mut map: HashMap<&str, f32> = HashMap::new();
        for t in &self.tracks {
            let score = t.play_count as f32
                + if t.favourite { 4.0 } else { 0.0 }
                + if t.saved { 0.6 } else { 0.0 }
                + 0.2;
            for artist_id in &t.artist_ids {
                *map.entry(artist_id.as_str()).or_insert(0.0) += score;
            }
        }
        let mut out: Vec<(String, f32)> = map
            .into_iter()
            .map(|(id, score)| (id.to_string(), score))
            .collect();
        out.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        out
    }

    pub fn top_artists(&self, limit: usize) -> Vec<&Artist> {
        let index = self.index();
        self.artist_scores()
            .into_iter()
            .filter_map(|(id, _)| index.artists.get(id.as_str()).copied())
            .take(limit)
            .collect()
    }

    pub fn track_score(track: &Track) -> f32 {
        track.play_count as f32
            + if track.favourite { 7.0 } else { 0.0 }
            + if track.saved { 0.8 } else { 0.0 }
            + track.popularity * 1.5
    }

    pub fn top_tracks(&self, limit: usize) -> Vec<&Track> {
        let mut out: Vec<&Track> = self.tracks.iter().collect();
        out.sort_by(|a, b| {
            Self::track_score(b)
                .partial_cmp(&Self::track_score(a))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.id.cmp(&b.id))
        });
        out.truncate(limit);
        out
    }

    /// Normalised share of listening attention for each canonical genre.
    /// Empty genres are included with weight `0.0`.
    pub fn genre_weights(&self) -> BTreeMap<String, f32> {
        let mut raw: BTreeMap<String, f32> = BTreeMap::new();
        for g in &self.genres {
            raw.insert(g.id.clone(), 0.0);
        }
        for t in &self.tracks {
            let score = t.play_count as f32 + if t.favourite { 3.0 } else { 0.0 } + 0.35;
            *raw.entry(t.genre_id.clone()).or_insert(0.0) += score;
        }
        let total: f32 = raw.values().sum();
        if total <= 0.0 {
            return raw;
        }
        for (_, v) in raw.iter_mut() {
            *v /= total;
        }
        raw
    }

    pub fn toggle_favourite(&mut self, track_id: &str) -> Option<bool> {
        let track = self.track_mut(track_id)?;
        track.favourite = !track.favourite;
        Some(track.favourite)
    }

    pub fn add_play(&mut self, track_id: &str, at: i64, context: Option<String>) -> bool {
        let Some(track) = self.track_mut(track_id) else {
            return false;
        };
        track.play_count = track.play_count.saturating_add(1);
        track.last_played = Some(at);
        self.recent.insert(
            0,
            PlayEvent {
                track_id: track_id.to_string(),
                played_at: at,
                context,
            },
        );
        if self.recent.len() > 600 {
            self.recent.truncate(600);
        }
        true
    }

    /// Create a local playlist and return its id. Duplicate track ids are
    /// removed while keeping the first occurrence's order.
    pub fn create_playlist(
        &mut self,
        name: &str,
        description: &str,
        track_ids: &[String],
        now: i64,
    ) -> String {
        let mut seen = HashSet::new();
        let clean: Vec<String> = track_ids
            .iter()
            .filter(|id| self.track(id).is_some() && seen.insert((*id).clone()))
            .cloned()
            .collect();
        let id = format!(
            "local-{now}-{:08x}",
            (str_seed(name) ^ (clean.len() as u64).wrapping_mul(2654435761)) as u32
        );
        self.playlists.push(Playlist {
            id: id.clone(),
            name: name.trim().to_string(),
            description: description.trim().to_string(),
            owner: self.owner_name.clone(),
            track_ids: clean,
            cover_url: None,
            origin: PlaylistOrigin::Local,
            created_at: now,
        });
        id
    }

    pub fn add_to_playlist(&mut self, playlist_id: &str, track_ids: &[String]) -> usize {
        let valid: Vec<String> = track_ids
            .iter()
            .filter(|id| self.track(id).is_some())
            .cloned()
            .collect();
        let Some(playlist) = self.playlist_mut(playlist_id) else {
            return 0;
        };
        let mut added = 0;
        for id in valid {
            if !playlist.track_ids.contains(&id) {
                playlist.track_ids.push(id);
                added += 1;
            }
        }
        added
    }

    pub fn remove_from_playlist(&mut self, playlist_id: &str, track_id: &str) -> bool {
        let Some(playlist) = self.playlist_mut(playlist_id) else {
            return false;
        };
        let before = playlist.track_ids.len();
        playlist.track_ids.retain(|id| id != track_id);
        playlist.track_ids.len() != before
    }

    pub fn listening_seconds(&self) -> u64 {
        self.tracks
            .iter()
            .map(|t| (t.duration_ms as u64 / 1000) * t.play_count as u64)
            .sum()
    }

    pub fn stats(&self) -> LibraryStats {
        let weights = self.genre_weights();
        let top_genre = weights
            .iter()
            .filter(|(_, w)| **w > 0.0)
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(id, _)| self.genre_name(id));
        let top_artist = self.top_artists(1).first().map(|a| a.name.clone());
        LibraryStats {
            track_count: self.tracks.len(),
            artist_count: self.artists.len(),
            album_count: self.albums.len(),
            playlist_count: self.playlists.len(),
            genre_count: weights.values().filter(|w| **w > 0.0).count(),
            favourite_count: self.tracks.iter().filter(|t| t.favourite).count(),
            saved_count: self.tracks.iter().filter(|t| t.saved).count(),
            total_plays: self.tracks.iter().map(|t| t.play_count as u64).sum(),
            listening_minutes: self.listening_seconds() / 60,
            top_genre_name: top_genre,
            top_artist_name: top_artist,
        }
    }

    /// Weighted centroid of the listener's taste in vibe space.
    pub fn taste_centroid(&self) -> Vibe {
        let mut acc = Vibe::default();
        let mut total = 0.0f32;
        for t in &self.tracks {
            let w = t.play_count as f32 + if t.favourite { 3.0 } else { 0.0 } + 0.15;
            acc.energy += t.vibe.energy * w;
            acc.valence += t.vibe.valence * w;
            acc.organic += t.vibe.organic * w;
            acc.density += t.vibe.density * w;
            acc.tempo += t.vibe.tempo * w;
            acc.dance += t.vibe.dance * w;
            total += w;
        }
        if total <= 0.0 {
            return acc;
        }
        Vibe {
            energy: acc.energy / total,
            valence: acc.valence / total,
            organic: acc.organic / total,
            density: acc.density / total,
            tempo: acc.tempo / total,
            dance: acc.dance / total,
        }
    }

    /// Recompute derived favourite flags after loading or importing.
    pub fn sanitize(&mut self) {
        let track_ids: HashSet<String> = self.tracks.iter().map(|t| t.id.clone()).collect();
        for p in &mut self.playlists {
            let mut seen = HashSet::new();
            p.track_ids
                .retain(|id| track_ids.contains(id) && seen.insert(id.clone()));
        }
        self.recent.retain(|e| track_ids.contains(&e.track_id));
        self.recent.sort_by_key(|e| std::cmp::Reverse(e.played_at));
        self.snapshots.sort_by(|a, b| a.period.cmp(&b.period));
        for t in &mut self.tracks {
            if t.cover_url.is_none() {
                t.cover_url = self
                    .albums
                    .iter()
                    .find(|a| a.id == t.album_id)
                    .and_then(|a| a.cover_url.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_library() -> Library {
        let mut lib = Library {
            source: LibrarySource::Demo,
            owner_name: "Test".into(),
            genres: crate::genres::genre_defs(),
            ..Default::default()
        };
        lib.artists.push(Artist {
            id: "a1".into(),
            name: "Artist One".into(),
            genres: vec![],
            genre_id: "electronic".into(),
            vibe: Vibe::new(0.8, 0.6, 0.1, 0.7, 124.0, 0.8),
            popularity: 0.8,
            followers: None,
            image_url: None,
        });
        lib.albums.push(Album {
            id: "al1".into(),
            name: "Album One".into(),
            artist_ids: vec!["a1".into()],
            artist_name: "Artist One".into(),
            genre_id: "electronic".into(),
            release_date: "2024-01-01".into(),
            year: 2024,
            cover_url: None,
            total_tracks: 1,
            vibe: Vibe::default(),
            popularity: 0.8,
        });
        lib.tracks.push(Track {
            id: "t1".into(),
            uri: "demo:track:t1".into(),
            name: "Track One".into(),
            artist_ids: vec!["a1".into()],
            artist_name: "Artist One".into(),
            album_id: "al1".into(),
            album_name: "Album One".into(),
            genre_id: "electronic".into(),
            duration_ms: 180_000,
            track_number: 1,
            explicit: false,
            vibe: Vibe::new(0.8, 0.6, 0.1, 0.7, 124.0, 0.8),
            popularity: 0.8,
            saved: true,
            favourite: false,
            play_count: 3,
            last_played: None,
            cover_url: None,
        });
        lib
    }

    #[test]
    fn favourites_and_plays_update_state() {
        let mut lib = tiny_library();
        assert_eq!(lib.toggle_favourite("t1"), Some(true));
        assert!(lib.add_play("t1", 1000, Some("test".into())));
        assert_eq!(lib.track("t1").unwrap().play_count, 4);
        assert_eq!(lib.recent[0].track_id, "t1");
        let stats = lib.stats();
        assert_eq!(stats.favourite_count, 1);
        assert_eq!(stats.total_plays, 4);
        assert_eq!(stats.listening_minutes, 12);
    }

    #[test]
    fn playlists_deduplicate_missing_and_repeated_ids() {
        let mut lib = tiny_library();
        let id = lib.create_playlist(
            "Night drive",
            "",
            &["t1".into(), "missing".into(), "t1".into()],
            123,
        );
        assert_eq!(lib.playlist(&id).unwrap().track_ids, vec!["t1"]);
        assert_eq!(lib.add_to_playlist(&id, &["t1".into()]), 0);
        assert!(lib.remove_from_playlist(&id, "t1"));
    }

    #[test]
    fn genre_weights_sum_to_one() {
        let lib = tiny_library();
        let weights = lib.genre_weights();
        let sum: f32 = weights.values().sum();
        assert!((sum - 1.0).abs() < 1e-5);
        assert!(weights["electronic"] > 0.0);
        assert_eq!(weights["metal"], 0.0);
    }
}
