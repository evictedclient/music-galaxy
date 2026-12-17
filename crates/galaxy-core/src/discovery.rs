use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::genres::genre_def;
use crate::layout::{album_node_id, artist_node_id, galaxy_node_id, track_node_id};
use crate::model::{Library, Track};
use crate::vibe::Vibe;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryKind {
    SimilarTrack,
    NearbyArtist,
    UnexploredRegion,
}

impl DiscoveryKind {
    pub fn label(self) -> &'static str {
        match self {
            DiscoveryKind::SimilarTrack => "Nearby moons",
            DiscoveryKind::NearbyArtist => "Neighbouring stars",
            DiscoveryKind::UnexploredRegion => "Uncharted arms",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DiscoveryItem {
    pub kind: DiscoveryKind,
    pub entity_id: String,
    pub node_id: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub reason: String,
    pub score: f32,
    pub genre_id: String,
    pub cover_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
pub struct DiscoverySet {
    pub similar_tracks: Vec<DiscoveryItem>,
    pub nearby_artists: Vec<DiscoveryItem>,
    pub unexplored: Vec<DiscoveryItem>,
}

impl DiscoverySet {
    pub fn is_empty(&self) -> bool {
        self.similar_tracks.is_empty()
            && self.nearby_artists.is_empty()
            && self.unexplored.is_empty()
    }

    pub fn all(&self) -> impl Iterator<Item = &DiscoveryItem> {
        self.similar_tracks
            .iter()
            .chain(self.nearby_artists.iter())
            .chain(self.unexplored.iter())
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SearchKind {
    Track,
    Artist,
    Album,
    Playlist,
    Galaxy,
}

impl SearchKind {
    pub fn label(self) -> &'static str {
        match self {
            SearchKind::Track => "Track",
            SearchKind::Artist => "Artist",
            SearchKind::Album => "Album",
            SearchKind::Playlist => "Playlist",
            SearchKind::Galaxy => "Galaxy",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SearchHit {
    pub kind: SearchKind,
    pub entity_id: String,
    pub node_id: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub score: f32,
}

fn genre_similarity(a: &str, b: &str) -> f32 {
    if a == b {
        1.0
    } else {
        genre_def(a).profile.similarity(&genre_def(b).profile) * 0.82
    }
}

fn clean_play_norm(track: &Track, max_play: f32) -> f32 {
    if max_play <= 0.0 {
        0.0
    } else {
        (track.play_count as f32 / max_play).clamp(0.0, 1.0)
    }
}

fn shared_track_score(
    seed: &Track,
    seed_vibes: &[(Vibe, String)],
    candidate: &Track,
) -> (f32, usize) {
    let mut best_sim = -1.0f32;
    let mut best_i = 0usize;
    for (i, (v, g)) in seed_vibes.iter().enumerate() {
        let sim =
            candidate.vibe.similarity(v) * 0.72 + genre_similarity(&candidate.genre_id, g) * 0.28;
        if sim > best_sim {
            best_sim = sim;
            best_i = i;
        }
    }
    let _ = seed;
    (best_sim, best_i)
}

/// Personalised discovery computed entirely from metadata and listening
/// signals, so it works even when Spotify omits related artists and audio
/// features.
pub fn build_discovery(library: &Library) -> DiscoverySet {
    if library.tracks.is_empty() {
        return DiscoverySet::default();
    }
    let weights = library.genre_weights();
    let max_share = weights.values().cloned().fold(0.0f32, f32::max).max(1e-5);
    let centroid = library.taste_centroid();
    let max_play = library
        .tracks
        .iter()
        .map(|t| t.play_count as f32)
        .fold(0.0f32, f32::max)
        .max(1.0);

    // ---------- similar tracks ----------
    let top_tracks = library.top_tracks(6);
    let seeds: Vec<&Track> = top_tracks.iter().take(5).copied().collect();
    let seed_vibes: Vec<(Vibe, String)> =
        seeds.iter().map(|t| (t.vibe, t.genre_id.clone())).collect();
    let seed_ids: HashMap<&str, usize> = seeds
        .iter()
        .enumerate()
        .map(|(i, t)| (t.id.as_str(), i))
        .collect();
    let mut similar_scored: Vec<(f32, &Track, usize)> = Vec::new();
    for candidate in &library.tracks {
        if seed_ids.contains_key(candidate.id.as_str()) {
            continue;
        }
        let (sim, best_seed) = shared_track_score(seeds[0], &seed_vibes, candidate);
        if candidate.play_count > 25 {
            continue;
        }
        let mut score = sim * 0.80
            + centroid.similarity(&candidate.vibe) * 0.12
            + (1.0 - clean_play_norm(candidate, max_play)) * 0.13
            + candidate.popularity * 0.06;
        if seeds.iter().any(|s| {
            s.artist_ids
                .iter()
                .any(|a| candidate.artist_ids.contains(a))
        }) {
            score -= 0.07;
        }
        if seeds.iter().any(|s| s.album_id == candidate.album_id) {
            score -= 0.10;
        }
        similar_scored.push((score, candidate, best_seed));
    }
    similar_scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.id.cmp(&b.1.id))
    });
    let mut similar_tracks: Vec<DiscoveryItem> = Vec::new();
    for (score, track, best_seed) in similar_scored {
        if similar_tracks.len() >= 8 {
            break;
        }
        // Keep the list varied: at most two picks per genre.
        let genre_count = similar_tracks
            .iter()
            .filter(|d| d.genre_id == track.genre_id)
            .count();
        if genre_count >= 2 {
            continue;
        }
        let seed = seeds[best_seed];
        let reason = if seed.genre_id == track.genre_id {
            format!(
                "A close neighbour of “{}” in the {} arm",
                seed.name,
                library.genre_name(&track.genre_id)
            )
        } else {
            format!(
                "A softer turn from “{}” into {}",
                seed.name,
                library.genre_name(&track.genre_id)
            )
        };
        similar_tracks.push(DiscoveryItem {
            kind: DiscoveryKind::SimilarTrack,
            entity_id: track.id.clone(),
            node_id: Some(track_node_id(&track.id)),
            title: track.name.clone(),
            subtitle: format!("{} · {}", track.artist_name, track.album_name),
            reason,
            score: score.clamp(0.0, 1.0),
            genre_id: track.genre_id.clone(),
            cover_url: track.cover_url.clone(),
        });
    }

    // ---------- nearby artists ----------
    let top_artists = library.top_artists(4);
    let top_artist_ids: Vec<String> = top_artists.iter().map(|a| a.id.clone()).collect();
    let artist_centroids: HashMap<String, Vibe> = {
        let mut acc: HashMap<String, (Vibe, f32)> = HashMap::new();
        for t in &library.tracks {
            for aid in &t.artist_ids {
                let e = acc.entry(aid.clone()).or_insert((Vibe::default(), 0.0));
                // Accumulate weighted sums in Vibe fields; divide afterwards.
                let w = 1.0;
                e.0.energy += t.vibe.energy * w;
                e.0.valence += t.vibe.valence * w;
                e.0.organic += t.vibe.organic * w;
                e.0.density += t.vibe.density * w;
                e.0.tempo += t.vibe.tempo * w;
                e.0.dance += t.vibe.dance * w;
                e.1 += w;
            }
        }
        acc.into_iter()
            .map(|(id, (sum, n))| {
                let n = n.max(1.0);
                (
                    id,
                    Vibe {
                        energy: sum.energy / n,
                        valence: sum.valence / n,
                        organic: sum.organic / n,
                        density: sum.density / n,
                        tempo: sum.tempo / n,
                        dance: sum.dance / n,
                    },
                )
            })
            .collect()
    };
    let top_artist_centroids: Vec<(String, String, Vibe)> = top_artists
        .iter()
        .map(|a| {
            (
                a.id.clone(),
                a.name.clone(),
                artist_centroids.get(&a.id).copied().unwrap_or(a.vibe),
            )
        })
        .collect();
    let mut artist_scored: Vec<(f32, &crate::model::Artist, String)> = Vec::new();
    for artist in &library.artists {
        if top_artist_ids.iter().any(|id| id == &artist.id) {
            continue;
        }
        let own_tracks: Vec<&Track> = library
            .tracks
            .iter()
            .filter(|t| t.artist_ids.iter().any(|a| a == &artist.id))
            .collect();
        if own_tracks.is_empty() {
            continue;
        }
        let centroid_a = artist_centroids
            .get(&artist.id)
            .copied()
            .unwrap_or(artist.vibe);
        let (mut best_sim, mut best_name) = (-1.0f32, String::new());
        for (_, name, v) in &top_artist_centroids {
            let sim = centroid_a.similarity(v)
                + genre_similarity(&artist.genre_id, &genre_of_top(library, name)) * 0.12;
            if sim > best_sim {
                best_sim = sim;
                best_name = name.clone();
            }
        }
        if best_name.is_empty() {
            best_name = "your top artists".into();
        }
        let plays: f32 = own_tracks.iter().map(|t| t.play_count as f32).sum();
        let novelty = 1.0 - (plays / (max_play * 10.0).max(1.0)).clamp(0.0, 1.0);
        let score = (best_sim * 0.55
            + centroid.similarity(&centroid_a) * 0.22
            + novelty * 0.13
            + artist.popularity * 0.10)
            .clamp(0.0, 1.0);
        artist_scored.push((score, artist, best_name));
    }
    artist_scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.id.cmp(&b.1.id))
    });
    let mut nearby_artists: Vec<DiscoveryItem> = Vec::new();
    for (score, artist, near_name) in artist_scored {
        if nearby_artists.len() >= 6 {
            break;
        }
        if nearby_artists.iter().any(|i| i.genre_id == artist.genre_id) {
            continue;
        }
        nearby_artists.push(DiscoveryItem {
            kind: DiscoveryKind::NearbyArtist,
            entity_id: artist.id.clone(),
            node_id: Some(artist_node_id(&artist.id)),
            title: artist.name.clone(),
            subtitle: format!(
                "{} · {} tracks",
                library.genre_name(&artist.genre_id),
                library.tracks_for_artist(&artist.id).len()
            ),
            reason: format!("A natural companion to {near_name}"),
            score,
            genre_id: artist.genre_id.clone(),
            cover_url: artist.image_url.clone(),
        });
    }

    // ---------- unexplored regions ----------
    let mut genre_candidates: Vec<(f32, &str)> = Vec::new();
    for (genre_id, share) in &weights {
        if *share <= 0.0 {
            continue;
        }
        if library.tracks_for_genre(genre_id).is_empty() {
            continue;
        }
        let affinity = genre_def(genre_id).profile.similarity(&centroid);
        let share_norm = (share / max_share).clamp(0.0, 1.0);
        let score = (1.0 - share_norm) * 0.58 + affinity * 0.42;
        genre_candidates.push((score, genre_id.as_str()));
    }
    genre_candidates.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.cmp(b.1))
    });
    let mut unexplored: Vec<DiscoveryItem> = Vec::new();
    for (region_score, genre_id) in genre_candidates.into_iter().take(5) {
        let mut best: Option<&Track> = None;
        let mut best_score = f32::NEG_INFINITY;
        for track in library.tracks.iter().filter(|t| t.genre_id == genre_id) {
            let s = track.popularity * 0.55
                + (1.0 - clean_play_norm(track, max_play)) * 0.35
                + track.vibe.similarity(&centroid) * 0.10;
            if s > best_score {
                best_score = s;
                best = Some(track);
            }
        }
        let Some(track) = best else { continue };
        let share = weights.get(genre_id).copied().unwrap_or(0.0);
        let def = genre_def(genre_id);
        unexplored.push(DiscoveryItem {
            kind: DiscoveryKind::UnexploredRegion,
            entity_id: track.id.clone(),
            node_id: Some(track_node_id(&track.id)),
            title: track.name.clone(),
            subtitle: format!("{} · {}", track.artist_name, library.genre_name(genre_id)),
            reason: format!(
                "Only {:.0}% of your listening lives in {}. {}",
                share * 100.0,
                def.name,
                def.tagline
            ),
            score: region_score.clamp(0.0, 1.0),
            genre_id: genre_id.to_string(),
            cover_url: track.cover_url.clone(),
        });
    }
    unexplored.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    DiscoverySet {
        similar_tracks,
        nearby_artists,
        unexplored,
    }
}

fn genre_of_top(library: &Library, name: &str) -> String {
    library
        .artists
        .iter()
        .find(|a| a.name == name)
        .map(|a| a.genre_id.clone())
        .unwrap_or_else(|| "eclectic".into())
}

/// Tracks that orbit closest to a given seed track.
pub fn similar_tracks_to(library: &Library, track_id: &str, limit: usize) -> Vec<DiscoveryItem> {
    let Some(seed) = library.track(track_id) else {
        return Vec::new();
    };
    let mut scored: Vec<(f32, &Track)> = library
        .tracks
        .iter()
        .filter(|t| t.id != seed.id)
        .map(|t| {
            let sim = t.vibe.similarity(&seed.vibe) * 0.68
                + genre_similarity(&t.genre_id, &seed.genre_id) * 0.30
                + t.popularity * 0.02;
            let mut score = sim;
            if seed.artist_ids.iter().any(|a| t.artist_ids.contains(a)) {
                score -= 0.05;
            }
            if t.album_id == seed.album_id {
                score -= 0.08;
            }
            (score, t)
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.id.cmp(&b.1.id))
    });
    scored
        .into_iter()
        .take(limit)
        .map(|(score, t)| DiscoveryItem {
            kind: DiscoveryKind::SimilarTrack,
            entity_id: t.id.clone(),
            node_id: Some(track_node_id(&t.id)),
            title: t.name.clone(),
            subtitle: format!("{} · {}", t.artist_name, t.album_name),
            reason: if t.genre_id == seed.genre_id {
                format!(
                    "Shares the {} arm with “{}”",
                    library.genre_name(&t.genre_id),
                    seed.name
                )
            } else {
                format!(
                    "Drifts in from {} toward “{}”",
                    library.genre_name(&t.genre_id),
                    seed.name
                )
            },
            score: score.clamp(0.0, 1.0),
            genre_id: t.genre_id.clone(),
            cover_url: t.cover_url.clone(),
        })
        .collect()
}

/// Artists that sit closest to a given artist in vibe and genre space.
pub fn similar_artists_to(library: &Library, artist_id: &str, limit: usize) -> Vec<DiscoveryItem> {
    let Some(seed) = library.artist(artist_id) else {
        return Vec::new();
    };
    let index = library.index();
    let mut scored: Vec<(f32, &crate::model::Artist)> = Vec::new();
    for artist in &library.artists {
        if artist.id == seed.id {
            continue;
        }
        let sim = artist.vibe.similarity(&seed.vibe) * 0.62
            + genre_similarity(&artist.genre_id, &seed.genre_id) * 0.36
            + artist.popularity * 0.02;
        let _ = &index;
        scored.push((sim, artist));
    }
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.id.cmp(&b.1.id))
    });
    scored
        .into_iter()
        .take(limit)
        .map(|(score, a)| DiscoveryItem {
            kind: DiscoveryKind::NearbyArtist,
            entity_id: a.id.clone(),
            node_id: Some(artist_node_id(&a.id)),
            title: a.name.clone(),
            subtitle: format!(
                "{} · {} tracks",
                library.genre_name(&a.genre_id),
                library.tracks_for_artist(&a.id).len()
            ),
            reason: if a.genre_id == seed.genre_id {
                format!("Another bright star in {}", library.genre_name(&a.genre_id))
            } else {
                format!(
                    "A nearby constellation from {}",
                    library.genre_name(&a.genre_id)
                )
            },
            score: score.clamp(0.0, 1.0),
            genre_id: a.genre_id.clone(),
            cover_url: a.image_url.clone(),
        })
        .collect()
}

fn score_text(haystack: &str, query: &str) -> f32 {
    let h = haystack.to_lowercase();
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return 0.0;
    }
    if h == q {
        return 1.0;
    }
    if h.starts_with(&q) {
        return 0.92;
    }
    if h.split_whitespace().any(|w| w.starts_with(&q)) {
        return 0.82;
    }
    if h.contains(&q) {
        return 0.68;
    }
    let tokens: Vec<&str> = q.split_whitespace().collect();
    if tokens.len() > 1 && tokens.iter().all(|t| h.contains(t)) {
        return 0.58;
    }
    0.0
}

/// Instant local search over every object in the observatory.
pub fn search_library(library: &Library, query: &str, limit: usize) -> Vec<SearchHit> {
    let q = query.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<SearchHit> = Vec::new();
    for g in &library.genres {
        if library.tracks_for_genre(&g.id).is_empty() {
            continue;
        }
        let s = score_text(&g.name, q).max(score_text(&g.tagline, q) * 0.5);
        if s > 0.0 {
            hits.push(SearchHit {
                kind: SearchKind::Galaxy,
                entity_id: g.id.clone(),
                node_id: Some(galaxy_node_id(&g.id)),
                title: g.name.clone(),
                subtitle: g.tagline.clone(),
                score: s * 0.95,
            });
        }
    }
    for a in &library.artists {
        let s = score_text(&a.name, q);
        if s > 0.0 {
            hits.push(SearchHit {
                kind: SearchKind::Artist,
                entity_id: a.id.clone(),
                node_id: Some(artist_node_id(&a.id)),
                title: a.name.clone(),
                subtitle: format!("Artist · {}", library.genre_name(&a.genre_id)),
                score: s,
            });
        }
    }
    for al in &library.albums {
        let s = score_text(&al.name, q).max(score_text(&al.artist_name, q) * 0.45);
        if s > 0.0 {
            hits.push(SearchHit {
                kind: SearchKind::Album,
                entity_id: al.id.clone(),
                node_id: Some(album_node_id(&al.id)),
                title: al.name.clone(),
                subtitle: format!("Album · {} · {}", al.artist_name, al.year),
                score: s * 0.9,
            });
        }
    }
    for t in &library.tracks {
        let title_s = score_text(&t.name, q);
        let artist_s = score_text(&t.artist_name, q) * 0.42;
        let album_s = score_text(&t.album_name, q) * 0.28;
        // A combined haystack lets "artist + album" or "artist + title" queries match.
        let combined = format!(
            "{} {} {} {}",
            t.name, t.artist_name, t.album_name, t.genre_id
        );
        let combined_s = if title_s > 0.0 || artist_s > 0.0 || album_s > 0.0 {
            0.0
        } else {
            score_text(&combined, q) * 0.55
        };
        let s = title_s.max(artist_s).max(album_s).max(combined_s);
        if s > 0.0 {
            hits.push(SearchHit {
                kind: SearchKind::Track,
                entity_id: t.id.clone(),
                node_id: Some(track_node_id(&t.id)),
                title: t.name.clone(),
                subtitle: format!("Track · {} · {}", t.artist_name, t.album_name),
                score: s + title_s * 0.25,
            });
        }
    }
    for p in &library.playlists {
        let s = score_text(&p.name, q).max(score_text(&p.description, q) * 0.35);
        if s > 0.0 {
            hits.push(SearchHit {
                kind: SearchKind::Playlist,
                entity_id: p.id.clone(),
                node_id: None,
                title: p.name.clone(),
                subtitle: format!("Playlist · {} tracks", p.track_ids.len()),
                score: s * 0.88,
            });
        }
    }
    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.title.cmp(&b.title))
    });
    hits.truncate(limit);
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::demo_library;

    fn demo() -> Library {
        demo_library(1_797_000_000)
    }

    #[test]
    fn discovery_is_populated_and_explainable() {
        let lib = demo();
        let set = build_discovery(&lib);
        assert!(set.similar_tracks.len() >= 5);
        assert!(set.nearby_artists.len() >= 4);
        assert!(set.unexplored.len() >= 3);
        for item in set.all() {
            assert!(!item.reason.is_empty());
            assert!(item.score >= 0.0 && item.score <= 1.0);
            if let Some(nid) = &item.node_id {
                assert!(nid.contains(':'));
            }
        }
        // Unexplored regions should start with low-share genres.
        let weights = lib.genre_weights();
        let top_genre = weights
            .iter()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .map(|(id, _)| id.clone())
            .unwrap();
        assert_ne!(set.unexplored[0].genre_id, top_genre);
    }

    #[test]
    fn similar_tracks_exclude_seed() {
        let lib = demo();
        let seed = &lib.tracks[0];
        let similar = similar_tracks_to(&lib, &seed.id, 6);
        assert_eq!(similar.len(), 6);
        assert!(similar.iter().all(|i| i.entity_id != seed.id));
        assert!(similar.windows(2).all(|w| w[0].score >= w[1].score));
    }

    #[test]
    fn search_handles_prefix_artist_and_multiword() {
        let lib = demo();
        let hits = search_library(&lib, "neon", 20);
        assert!(hits
            .iter()
            .any(|h| h.kind == SearchKind::Artist && h.title == "Neon Meridian"));
        let galaxy = search_library(&lib, "ambient", 10);
        assert!(galaxy.iter().any(|h| h.kind == SearchKind::Galaxy));
        let none = search_library(&lib, "zzzzzzzz", 10);
        assert!(none.is_empty());
        let multi = search_library(&lib, "neon vector", 10);
        assert!(!multi.is_empty());
    }
}
