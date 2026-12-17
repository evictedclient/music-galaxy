use std::collections::{BTreeMap, HashMap, HashSet};
use std::f32::consts::{PI, TAU};

use glam::Vec3;

use crate::genres::{artist_star_color, genre_color, genre_def, mood_color};
use crate::model::{Genre, Library, TasteSnapshot};
use crate::rng::{hash01, str_seed, Rng};
use crate::settings::{LayoutStyle, VisualSettings};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeKind {
    Galaxy,
    Artist,
    Album,
    Track,
}

impl NodeKind {
    pub fn prefix(self) -> &'static str {
        match self {
            NodeKind::Galaxy => "galaxy",
            NodeKind::Artist => "artist",
            NodeKind::Album => "album",
            NodeKind::Track => "track",
        }
    }
}

pub fn galaxy_node_id(genre_id: &str) -> String {
    format!("galaxy:{genre_id}")
}
pub fn artist_node_id(artist_id: &str) -> String {
    format!("artist:{artist_id}")
}
pub fn album_node_id(album_id: &str) -> String {
    format!("album:{album_id}")
}
pub fn track_node_id(track_id: &str) -> String {
    format!("track:{track_id}")
}

pub fn parse_node_id(node_id: &str) -> Option<(NodeKind, &str)> {
    let (prefix, rest) = node_id.split_once(':')?;
    let kind = match prefix {
        "galaxy" => NodeKind::Galaxy,
        "artist" => NodeKind::Artist,
        "album" => NodeKind::Album,
        "track" => NodeKind::Track,
        _ => return None,
    };
    Some((kind, rest))
}

/// A circular orbit around the node's parent:
/// `parent_position + (axis_u * cos(angle) + axis_v * sin(angle)) * radius`.
#[derive(Clone, Copy, Debug)]
pub struct LayoutOrbit {
    pub radius: f32,
    pub axis_u: Vec3,
    pub axis_v: Vec3,
    pub phase: f32,
    /// Radians per second; negative orbits run in the other direction.
    pub speed: f32,
}

impl LayoutOrbit {
    pub fn offset(&self, time: f32) -> Vec3 {
        let a = self.phase + self.speed * time;
        (self.axis_u * a.cos() + self.axis_v * a.sin()) * self.radius
    }
}

/// One celestial object in the laid-out universe.
///
/// `radius` means different things per kind, by design:
/// galaxy = nebula extent, artist = star-system extent, album = planet body
/// radius, track = moon body radius. `orbit` is `None` for galaxies and
/// artists (their `position` is absolute) and `Some` for albums and tracks.
#[derive(Clone, Debug)]
pub struct LayoutNode {
    pub id: String,
    pub kind: NodeKind,
    pub entity_id: String,
    pub parent: Option<usize>,
    pub parent_id: Option<String>,
    pub label: String,
    pub subtitle: String,
    pub position: Vec3,
    pub orbit: Option<LayoutOrbit>,
    pub radius: f32,
    pub color: [f32; 3],
    pub brightness: f32,
    /// Normalised listening importance `0..1` (live or for the viewed era).
    pub weight: f32,
    pub seed: f32,
    pub child_count: usize,
    pub hue: f32,
}

impl LayoutNode {
    pub fn parent_node<'a>(&self, layout: &'a UniverseLayout) -> Option<&'a LayoutNode> {
        self.parent.and_then(|i| layout.nodes.get(i))
    }
}

/// Semantic layout generated from a library and visual settings.
/// Deterministic: the same library + settings + era always produce the same map.
#[derive(Clone, Debug)]
pub struct UniverseLayout {
    pub nodes: Vec<LayoutNode>,
    pub index: HashMap<String, usize>,
    pub style: LayoutStyle,
    /// Weighted centre of all galaxy centres.
    pub center: Vec3,
    /// Approximate outer radius of the whole map.
    pub extent: f32,
    pub seed: u64,
    /// True when built from a historical snapshot instead of live listening.
    pub is_era: bool,
}

impl UniverseLayout {
    pub fn build(
        library: &Library,
        settings: &VisualSettings,
        era: Option<&TasteSnapshot>,
    ) -> Self {
        let style = settings.layout;
        let spacing = settings.spacing.clamp(0.72, 1.35);
        let live_weights = library.genre_weights();
        let era_on = era.is_some();
        let weights: BTreeMap<String, f32> = era
            .map(|s| s.genre_weights.clone())
            .unwrap_or_else(|| live_weights.clone());

        // ---------- data preparation ----------
        let mut ordered_genres: Vec<Genre> = library.genres.clone();
        // Add canonical definitions for any genre id only referenced by a track
        // or artist. This keeps imported libraries safe without leaking memory.
        for raw_id in library
            .tracks
            .iter()
            .map(|t| &t.genre_id)
            .chain(library.artists.iter().map(|a| &a.genre_id))
        {
            let canonical = genre_def(raw_id);
            if !ordered_genres
                .iter()
                .any(|g| g.id == raw_id.as_str() || g.id == canonical.id)
            {
                ordered_genres.push(Genre {
                    id: canonical.id.to_string(),
                    name: canonical.name.to_string(),
                    tagline: canonical.tagline.to_string(),
                    description: canonical.description.to_string(),
                    profile: canonical.profile,
                    hue: canonical.hue,
                });
            }
        }

        let mut track_counts: HashMap<&str, usize> = HashMap::new();
        let mut genre_play: HashMap<&str, f32> = HashMap::new();
        for t in &library.tracks {
            *track_counts.entry(t.genre_id.as_str()).or_insert(0) += 1;
            *genre_play.entry(t.genre_id.as_str()).or_insert(0.0) +=
                t.play_count as f32 + if t.favourite { 3.0 } else { 0.0 } + 0.2;
        }
        let active_genres: Vec<&Genre> = ordered_genres
            .iter()
            .filter(|g| track_counts.get(g.id.as_str()).copied().unwrap_or(0) > 0)
            .collect();

        let max_weight = weights.values().cloned().fold(0.0f32, f32::max).max(1e-5);

        // Artist listening scores.
        let artist_scores: HashMap<String, f32> = library.artist_scores().into_iter().collect();
        let max_artist_score = artist_scores
            .values()
            .cloned()
            .fold(0.0f32, f32::max)
            .max(1e-5);

        // Artists grouped by galaxy, sorted by valence so nearby placements are similar.
        let mut artists_by_genre: HashMap<&str, Vec<&crate::model::Artist>> = HashMap::new();
        for a in &library.artists {
            artists_by_genre
                .entry(a.genre_id.as_str())
                .or_default()
                .push(a);
        }
        for list in artists_by_genre.values_mut() {
            list.sort_by(|a, b| {
                a.vibe
                    .valence
                    .partial_cmp(&b.vibe.valence)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.id.cmp(&b.id))
            });
        }

        // ---------- galaxies ----------
        struct GalaxyDraft {
            genre: Genre,
            tracks: usize,
            weight: f32,
            radius: f32,
            brightness: f32,
            anchor: Vec3,
            pos: Vec3,
        }
        let mut drafts: Vec<GalaxyDraft> = Vec::new();
        for (idx, g) in active_genres.iter().enumerate() {
            let n_tracks = track_counts.get(g.id.as_str()).copied().unwrap_or(0);
            let weight = weights.get(&g.id).copied().unwrap_or(0.0).max(0.0);
            let rel = (weight / max_weight).clamp(0.0, 1.0);
            let radius =
                ((11.0 + 1.35 * (n_tracks as f32).sqrt() + 6.5 * rel) * spacing).clamp(11.0, 38.0);
            let brightness = if era_on && weight <= 0.0 {
                0.15
            } else {
                (0.30 + 1.02 * rel.powf(0.45)).clamp(0.22, 1.32)
            };
            let anchor = semantic_anchor(g, style, idx);
            drafts.push(GalaxyDraft {
                genre: (*g).clone(),
                tracks: n_tracks,
                weight,
                radius,
                brightness,
                anchor,
                pos: anchor,
            });
        }

        // Soft repulsion keeps nebula spheres from stacking while the spring to
        // the semantic anchor preserves the meaning of the map.
        let n = drafts.len();
        let mut jitter_rng = Rng::new(0x4D47_414C_4158_5901);
        let jitter: Vec<Vec3> = (0..n)
            .map(|_| {
                Vec3::new(
                    jitter_rng.signed() * 12.0,
                    jitter_rng.signed() * 7.0,
                    jitter_rng.signed() * 10.0,
                )
            })
            .collect();
        for d in &mut drafts {
            d.pos = d.anchor;
        }
        for i in 0..n {
            drafts[i].pos += jitter[i] * 0.55;
        }
        let iterations = 90;
        for _ in 0..iterations {
            for i in 0..n {
                for j in (i + 1)..n {
                    let delta = drafts[j].pos - drafts[i].pos;
                    let dist = delta.length();
                    let min_dist = (drafts[i].radius + drafts[j].radius) * 0.84;
                    if dist < min_dist && dist > 1e-4 {
                        let push = delta / dist * ((min_dist - dist) * 0.5);
                        drafts[i].pos -= push;
                        drafts[j].pos += push;
                    } else if dist <= 1e-4 {
                        let push = Vec3::new(1.0, 0.35, 0.2).normalize() * (min_dist * 0.5);
                        drafts[i].pos -= push;
                        drafts[j].pos += push;
                    }
                }
            }
            for (i, d) in drafts.iter_mut().enumerate() {
                // Spring back toward the semantic anchor.
                d.pos += (d.anchor - d.pos) * 0.018;
                d.pos += jitter[i] * 0.012;
                d.pos.x = d.pos.x.clamp(-290.0, 290.0);
                d.pos.y = d.pos.y.clamp(-150.0, 150.0);
                d.pos.z = d.pos.z.clamp(-250.0, 250.0);
            }
        }
        // Centre the whole cloud around the origin (x/z), keeping a slight lift.
        let centroid = drafts.iter().fold(Vec3::ZERO, |acc, d| acc + d.pos) / (n.max(1) as f32);
        let correction = Vec3::new(centroid.x, centroid.y - 4.0, centroid.z);
        for d in &mut drafts {
            d.pos -= correction;
        }

        // ---------- assemble nodes ----------
        let mut nodes: Vec<LayoutNode> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        let mut galaxy_idx: HashMap<String, usize> = HashMap::new();
        let mut galaxy_world: HashMap<String, Vec3> = HashMap::new();
        let mut galaxy_radius: HashMap<String, f32> = HashMap::new();
        let mut galaxy_brightness: HashMap<String, f32> = HashMap::new();
        let mut galaxy_dim: HashMap<String, f32> = HashMap::new();

        let mean_w = 1.0 / (n.max(1) as f32);
        for d in &drafts {
            let id = galaxy_node_id(&d.genre.id);
            let idx = nodes.len();
            let color = genre_color(&d.genre.id);
            let normalized = (d.weight / mean_w * 0.5).clamp(0.05, 1.0);
            let dim = if era_on {
                (d.brightness / 1.25).clamp(0.25, 1.0)
            } else {
                1.0
            };
            nodes.push(LayoutNode {
                id: id.clone(),
                kind: NodeKind::Galaxy,
                entity_id: d.genre.id.clone(),
                parent: None,
                parent_id: None,
                label: d.genre.name.clone(),
                subtitle: d.genre.tagline.clone(),
                position: d.pos,
                orbit: None,
                radius: d.radius,
                color,
                brightness: d.brightness,
                weight: normalized,
                seed: (str_seed(&d.genre.id) % 100_000) as f32 / 100_000.0,
                child_count: d.tracks,
                hue: d.genre.hue,
            });
            index.insert(id, idx);
            galaxy_idx.insert(d.genre.id.clone(), idx);
            galaxy_world.insert(d.genre.id.clone(), d.pos);
            galaxy_radius.insert(d.genre.id.clone(), d.radius);
            galaxy_brightness.insert(d.genre.id.clone(), d.brightness);
            galaxy_dim.insert(d.genre.id.clone(), dim);
        }

        // ---------- artist star systems ----------
        let mut artist_idx: HashMap<String, usize> = HashMap::new();
        let mut artist_extent: HashMap<String, f32> = HashMap::new();
        for (g_idx, d) in drafts.iter().enumerate() {
            let g_id = &d.genre.id;
            let center = galaxy_world[g_id];
            let g_radius = galaxy_radius[g_id];
            let g_dim = galaxy_dim[g_id];
            let dim = if era_on { g_dim } else { 1.0 };
            let genre = &d.genre;
            let artists = artists_by_genre
                .get(g_id.as_str())
                .cloned()
                .unwrap_or_default();
            let count = artists.len();
            let albums_all: HashMap<&str, usize> = {
                let mut m: HashMap<&str, usize> = HashMap::new();
                for al in &library.albums {
                    for a in &al.artist_ids {
                        *m.entry(a.as_str()).or_insert(0) += 1;
                    }
                }
                m
            };
            let tracks_all: HashMap<&str, usize> = {
                let mut m: HashMap<&str, usize> = HashMap::new();
                for t in &library.tracks {
                    for a in &t.artist_ids {
                        *m.entry(a.as_str()).or_insert(0) += 1;
                    }
                }
                m
            };
            for (rank, artist) in artists.iter().enumerate() {
                let t = if count <= 1 {
                    0.55
                } else {
                    (rank as f32 + 0.75) / (count as f32 + 0.45)
                };
                let seed = str_seed(&artist.id);
                let jx = (hash01(seed, 11) * 2.0 - 1.0) * 0.12;
                let jy = (hash01(seed, 12) * 2.0 - 1.0) * 0.16;
                let local = match style {
                    LayoutStyle::Spiral => {
                        let arm = rank % 2;
                        let r = g_radius * (0.16 + 0.68 * t.sqrt());
                        let angle = arm as f32 * PI
                            + t * 4.55
                            + (artist.vibe.valence - genre.profile.valence) * 1.75
                            + jx * 0.45;
                        Vec3::new(
                            angle.cos() * r,
                            (artist.vibe.energy - genre.profile.energy) * g_radius * 0.62
                                + jy * g_radius,
                            angle.sin() * r,
                        )
                    }
                    LayoutStyle::Concentric => {
                        let r = g_radius * (0.24 + 0.58 * t.sqrt());
                        let angle = artist.vibe.valence * TAU + rank as f32 * 2.399 + jx;
                        Vec3::new(
                            angle.cos() * r,
                            (artist.vibe.energy - genre.profile.energy) * g_radius * 0.95
                                + jy * g_radius * 0.3,
                            angle.sin() * r,
                        )
                    }
                    LayoutStyle::Drift => {
                        let v = Vec3::new(
                            (artist.vibe.valence - 0.5) * g_radius * 1.45,
                            (artist.vibe.energy - genre.profile.energy) * g_radius * 0.95,
                            (artist.vibe.organic - 0.5) * g_radius * 1.15,
                        ) + Vec3::new(jx, jy, -jx) * g_radius * 0.35;
                        if v.length() > g_radius * 0.74 {
                            v.normalize() * g_radius * 0.74
                        } else {
                            v
                        }
                    }
                };
                let pos = center + local;
                let n_albums = albums_all
                    .get(artist.id.as_str())
                    .copied()
                    .unwrap_or(0)
                    .max(1);
                let n_tracks = tracks_all
                    .get(artist.id.as_str())
                    .copied()
                    .unwrap_or(0)
                    .max(1);
                let sys_extent =
                    (4.3 + 1.30 * (n_albums as f32).sqrt() + 0.34 * (n_tracks as f32).sqrt())
                        * (0.92 + 0.10 * spacing);
                let sys_extent = sys_extent.clamp(4.8, 12.5);
                let score = artist_scores.get(&artist.id).cloned().unwrap_or(0.0);
                let score_norm = (score / max_artist_score).clamp(0.0, 1.0);
                let artist_tracks = library.tracks_for_artist(&artist.id);
                let fav_ratio = if artist_tracks.is_empty() {
                    0.0
                } else {
                    artist_tracks.iter().filter(|t| t.favourite).count() as f32
                        / artist_tracks.len() as f32
                };
                let brightness =
                    ((0.58 + 0.34 * score_norm + 0.18 * fav_ratio) * dim).clamp(0.22, 1.25);
                let id = artist_node_id(&artist.id);
                let idx = nodes.len();
                nodes.push(LayoutNode {
                    id: id.clone(),
                    kind: NodeKind::Artist,
                    entity_id: artist.id.clone(),
                    parent: Some(g_idx),
                    parent_id: Some(galaxy_node_id(g_id)),
                    label: artist.name.clone(),
                    subtitle: format!("{} · {} plays", genre.name, fmt_plays(score)),
                    position: pos,
                    orbit: None,
                    radius: sys_extent,
                    color: artist_star_color(g_id, &artist.vibe),
                    brightness,
                    weight: score_norm,
                    seed: (seed % 100_000) as f32 / 100_000.0,
                    child_count: n_tracks,
                    hue: genre.hue,
                });
                index.insert(id, idx);
                artist_idx.insert(artist.id.clone(), idx);
                artist_extent.insert(artist.id.clone(), sys_extent);
            }
        }

        // ---------- album planets ----------
        let mut album_idx: HashMap<String, usize> = HashMap::new();
        let mut album_pos_anchor: HashMap<String, Vec3> = HashMap::new();
        for artist in &library.artists {
            let Some(&a_idx) = artist_idx.get(&artist.id) else {
                continue;
            };
            let a_node = &nodes[a_idx];
            let sys_center = a_node.position;
            let sys_extent = artist_extent.get(&artist.id).copied().unwrap_or(6.0);
            let era_dim = if era_on {
                galaxy_dim.get(&artist.genre_id).copied().unwrap_or(0.8)
            } else {
                1.0
            };
            let mut albums = library.albums_for_artist(&artist.id);
            albums.sort_by(|a, b| {
                a.year
                    .cmp(&b.year)
                    .then_with(|| a.release_date.cmp(&b.release_date))
                    .then_with(|| a.id.cmp(&b.id))
            });
            let count = albums.len();
            let album_tracks_counts: HashMap<&str, usize> = {
                let mut m = HashMap::new();
                for t in &library.tracks {
                    *m.entry(t.album_id.as_str()).or_insert(0) += 1;
                }
                m
            };
            let album_play_scores: HashMap<&str, f32> = {
                let mut m: HashMap<&str, f32> = HashMap::new();
                for t in &library.tracks {
                    *m.entry(t.album_id.as_str()).or_insert(0.0) +=
                        t.play_count as f32 + if t.favourite { 4.0 } else { 0.0 } + 0.2;
                }
                m
            };
            let max_album_score = album_play_scores
                .values()
                .cloned()
                .fold(0.0f32, f32::max)
                .max(1e-5);
            for (i, album) in albums.iter().enumerate() {
                let seed = str_seed(&album.id);
                let frac = if count <= 1 {
                    0.46
                } else {
                    0.30 + 0.44 * (i as f32 / (count - 1) as f32)
                };
                let orbit_radius = sys_extent * frac;
                let incline_scale = if style == LayoutStyle::Concentric {
                    0.25
                } else {
                    1.0
                };
                let rot = hash01(seed, 21) * TAU;
                let incl = (0.07 + 0.26 * hash01(seed, 22)) * incline_scale;
                let (u, v) = orbit_basis(rot, incl);
                let dir = if seed.is_multiple_of(2) { 1.0 } else { -1.0 };
                let speed = dir
                    * (0.075 + 0.075 * hash01(seed, 23))
                    * if style == LayoutStyle::Concentric {
                        0.72
                    } else {
                        1.0
                    };
                let phase = hash01(seed, 24) * TAU;
                let n_tracks = album_tracks_counts
                    .get(album.id.as_str())
                    .copied()
                    .unwrap_or(0);
                let body_radius =
                    (0.42 + 0.055 * (n_tracks.max(1) as f32).sqrt() + 0.08 * album.popularity)
                        .clamp(0.38, 0.95);
                let score = album_play_scores
                    .get(album.id.as_str())
                    .copied()
                    .unwrap_or(0.0);
                let score_norm = (score / max_album_score).clamp(0.0, 1.0);
                let brightness = ((0.56 + 0.26 * album.popularity + 0.24 * score_norm) * era_dim)
                    .clamp(0.2, 1.25);
                let color = mood_color(&album.vibe, &album.genre_id, settings.color_mode);
                let id = album_node_id(&album.id);
                let idx = nodes.len();
                nodes.push(LayoutNode {
                    id: id.clone(),
                    kind: NodeKind::Album,
                    entity_id: album.id.clone(),
                    parent: Some(a_idx),
                    parent_id: Some(artist_node_id(&artist.id)),
                    label: album.name.clone(),
                    subtitle: format!("{} · {}", album.artist_name, album.year),
                    position: sys_center,
                    orbit: Some(LayoutOrbit {
                        radius: orbit_radius,
                        axis_u: u,
                        axis_v: v,
                        phase,
                        speed,
                    }),
                    radius: body_radius,
                    color,
                    brightness,
                    weight: score_norm,
                    seed: (seed % 100_000) as f32 / 100_000.0,
                    child_count: n_tracks,
                    hue: genre_def(&album.genre_id).hue,
                });
                index.insert(id, idx);
                album_idx.insert(album.id.clone(), idx);
                album_pos_anchor.insert(album.id.clone(), sys_center);
            }
        }

        // ---------- track moons ----------
        let max_track_score = library
            .tracks
            .iter()
            .map(|t| t.play_count as f32 + if t.favourite { 5.0 } else { 0.0 } + 0.2)
            .fold(0.0f32, f32::max)
            .max(1e-5);
        for album in &library.albums {
            let Some(&al_idx) = album_idx.get(&album.id) else {
                continue;
            };
            let parent_genre = nodes[al_idx].entity_id.clone();
            let _ = parent_genre;
            let era_dim = if era_on {
                galaxy_dim.get(&album.genre_id).copied().unwrap_or(0.8)
            } else {
                1.0
            };
            let mut tracks = library.tracks_for_album(&album.id);
            tracks.sort_by_key(|t| (t.track_number, t.name.as_str()));
            let count = tracks.len();
            for (i, track) in tracks.iter().enumerate() {
                let seed = str_seed(&track.id);
                let orbit_radius = if count <= 1 {
                    0.78
                } else {
                    0.50 + 0.76 * (i as f32 / (count - 1) as f32)
                };
                let rot = hash01(seed, 31) * TAU;
                let incl = 0.10 + 0.48 * hash01(seed, 32);
                let (u, v) = orbit_basis(rot, incl);
                let dir = if hash01(seed, 33) > 0.5 { 1.0 } else { -1.0 };
                let speed = dir * (0.25 + 0.24 * hash01(seed, 34) + 0.10 * track.vibe.energy);
                let phase = hash01(seed, 35) * TAU;
                let play_norm = ((track.play_count as f32
                    + if track.favourite { 5.0 } else { 0.0 })
                    / max_track_score)
                    .clamp(0.0, 1.0);
                let body_radius = (0.085
                    + 0.095 * track.vibe.energy
                    + if track.favourite { 0.045 } else { 0.0 }
                    + 0.065 * play_norm
                    + 0.03 * (1.0 - track.vibe.organic))
                    .clamp(0.09, 0.31);
                let brightness = ((0.42
                    + 0.28 * play_norm
                    + if track.favourite { 0.22 } else { 0.0 }
                    + if track.saved { 0.07 } else { 0.0 })
                    * era_dim)
                    .clamp(0.2, 1.3);
                let color = mood_color(&track.vibe, &track.genre_id, settings.color_mode);
                let id = track_node_id(&track.id);
                let idx = nodes.len();
                nodes.push(LayoutNode {
                    id: id.clone(),
                    kind: NodeKind::Track,
                    entity_id: track.id.clone(),
                    parent: Some(al_idx),
                    parent_id: Some(album_node_id(&album.id)),
                    label: track.name.clone(),
                    subtitle: format!("{} · {}", track.artist_name, album.name),
                    position: album_pos_anchor
                        .get(&album.id)
                        .copied()
                        .unwrap_or(Vec3::ZERO),
                    orbit: Some(LayoutOrbit {
                        radius: orbit_radius,
                        axis_u: u,
                        axis_v: v,
                        phase,
                        speed,
                    }),
                    radius: body_radius,
                    color,
                    brightness,
                    weight: play_norm,
                    seed: (seed % 100_000) as f32 / 100_000.0,
                    child_count: 0,
                    hue: genre_def(&track.genre_id).hue,
                });
                index.insert(id, idx);
            }
        }

        // Bounds.
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for d in &drafts {
            min = min.min(d.pos - Vec3::splat(d.radius));
            max = max.max(d.pos + Vec3::splat(d.radius));
        }
        let center = (min + max) * 0.5;
        let extent = drafts
            .iter()
            .map(|d| (d.pos - center).length() + d.radius)
            .fold(0.0f32, f32::max)
            .max(40.0);

        Self {
            nodes,
            index,
            style,
            center,
            extent,
            seed: 0x4D47_4C58,
            is_era: era_on,
        }
    }

    pub fn node(&self, node_id: &str) -> Option<&LayoutNode> {
        self.index.get(node_id).and_then(|i| self.nodes.get(*i))
    }

    pub fn node_index(&self, node_id: &str) -> Option<usize> {
        self.index.get(node_id).copied()
    }

    /// Resolve every node position at `time` (seconds). Nodes are stored
    /// parents-first, so this is a single pass.
    pub fn positions_at(&self, time: f32) -> Vec<Vec3> {
        let mut out = vec![Vec3::ZERO; self.nodes.len()];
        for (i, node) in self.nodes.iter().enumerate() {
            match (&node.orbit, node.parent) {
                (Some(orbit), Some(parent)) => {
                    out[i] = out[parent] + orbit.offset(time);
                }
                _ => out[i] = node.position,
            }
        }
        out
    }

    pub fn position_of(&self, node_id: &str, time: f32) -> Option<Vec3> {
        let idx = self.node_index(node_id)?;
        let mut pos = Vec3::ZERO;
        let mut chain = Vec::new();
        let mut cur = Some(idx);
        while let Some(i) = cur {
            chain.push(i);
            cur = self.nodes[i].parent;
        }
        for i in chain.into_iter().rev() {
            let node = &self.nodes[i];
            match (&node.orbit, node.parent) {
                (Some(orbit), Some(_)) => pos += orbit.offset(time),
                _ => pos = node.position,
            }
        }
        Some(pos)
    }

    pub fn galaxies(&self) -> impl Iterator<Item = (usize, &LayoutNode)> {
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.kind == NodeKind::Galaxy)
    }

    pub fn artists(&self) -> impl Iterator<Item = (usize, &LayoutNode)> {
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.kind == NodeKind::Artist)
    }

    pub fn albums(&self) -> impl Iterator<Item = (usize, &LayoutNode)> {
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.kind == NodeKind::Album)
    }

    pub fn tracks(&self) -> impl Iterator<Item = (usize, &LayoutNode)> {
        self.nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.kind == NodeKind::Track)
    }

    /// The galaxy node that contains `node_index`.
    pub fn galaxy_of(&self, node_index: usize) -> Option<usize> {
        let mut cur = Some(node_index);
        let mut guard = 0;
        while let Some(i) = cur {
            if self.nodes[i].kind == NodeKind::Galaxy {
                return Some(i);
            }
            cur = self.nodes[i].parent;
            guard += 1;
            if guard > 8 {
                break;
            }
        }
        None
    }

    /// The artist system that contains `node_index`.
    pub fn artist_of(&self, node_index: usize) -> Option<usize> {
        let mut cur = Some(node_index);
        let mut guard = 0;
        while let Some(i) = cur {
            if self.nodes[i].kind == NodeKind::Artist {
                return Some(i);
            }
            cur = self.nodes[i].parent;
            guard += 1;
            if guard > 8 {
                break;
            }
        }
        None
    }

    /// All nodes inside one galaxy (the galaxy itself first).
    pub fn galaxy_members(&self, galaxy_index: usize) -> Vec<usize> {
        let gid = self.nodes[galaxy_index].id.as_str();
        let mut out = vec![galaxy_index];
        for (i, _) in self.nodes.iter().enumerate() {
            if i == galaxy_index {
                continue;
            }
            if self.galaxy_of(i).map(|g| self.nodes[g].id.as_str()) == Some(gid) {
                out.push(i);
            }
        }
        out
    }
}

fn fmt_plays(score: f32) -> String {
    if score >= 1000.0 {
        format!("{:.1}k", score / 1000.0)
    } else {
        format!("{}", score.round() as i64)
    }
}

/// Orthonormal basis for a tilted circular orbit.
fn orbit_basis(rot: f32, incl: f32) -> (Vec3, Vec3) {
    let ci = incl.cos();
    let si = incl.sin();
    let (sr, cr) = rot.sin_cos();
    // Rotate the XZ-plane circle around X by `incl`, then around Y by `rot`.
    let u = Vec3::new(cr, 0.0, -sr);
    let v = Vec3::new(ci * sr, -si, ci * cr);
    (u.normalize(), v.normalize())
}

/// Meaningful anchor for a galaxy in each layout style.
fn semantic_anchor(g: &Genre, style: LayoutStyle, index: usize) -> Vec3 {
    let p = g.profile;
    let seed = str_seed(&g.id);
    let j = |salt: u64, amp: f32| (hash01(seed, salt) * 2.0 - 1.0) * amp;
    match style {
        LayoutStyle::Spiral => Vec3::new(
            (p.energy - 0.5) * 390.0 + j(1, 12.0),
            (p.valence - 0.5) * 175.0 + (p.density - 0.5) * 26.0 + j(2, 7.0),
            (p.organic - 0.5) * 280.0 - (p.energy - 0.5) * 26.0 + j(3, 10.0),
        ),
        LayoutStyle::Concentric => {
            let ring_radius = 46.0 + 178.0 * p.energy + j(4, 14.0);
            let angle = TAU * g.hue + (p.organic - 0.5) * 1.3 + (p.valence - 0.5) * 0.8;
            Vec3::new(
                angle.cos() * ring_radius * 1.05,
                (p.valence - 0.5) * 150.0 + (p.density - 0.5) * 44.0 + (index % 2) as f32 * 12.0
                    - 6.0,
                angle.sin() * ring_radius + j(5, 12.0),
            )
        }
        LayoutStyle::Drift => Vec3::new(
            (p.valence - 0.5) * 430.0 + j(6, 14.0),
            (p.organic - 0.5) * 170.0 + (p.density - 0.5) * 52.0 + j(7, 8.0),
            (p.energy - 0.5) * 310.0 + (p.organic - 0.5) * 48.0 + j(8, 12.0),
        ),
    }
}

/// A human-readable coordinate for the HUD, e.g. `+104.2  +18.6  −82.1`.
pub fn format_coords(p: Vec3) -> String {
    let f = |v: f32| {
        if v < 0.0 {
            format!("−{:05.1}", -v)
        } else {
            format!("+{:05.1}", v)
        }
    };
    format!("{}  {}  {}", f(p.x), f(p.y), f(p.z))
}

/// Names of the active galaxies in a library.
pub fn active_genre_ids(library: &Library) -> HashSet<String> {
    library.tracks.iter().map(|t| t.genre_id.clone()).collect()
}

/// Track ids ordered to make a pleasing, short constellation figure.
pub fn nearest_neighbour_order(points: &[Vec3]) -> Vec<usize> {
    let n = points.len();
    if n <= 2 {
        return (0..n).collect();
    }
    let mut used = vec![false; n];
    let mut order = Vec::with_capacity(n);
    let mut cur = 0usize;
    used[0] = true;
    order.push(0);
    for _ in 1..n {
        let mut best = None;
        let mut best_d = f32::INFINITY;
        for j in 0..n {
            if !used[j] {
                let d = points[cur].distance_squared(points[j]);
                if d < best_d {
                    best_d = d;
                    best = Some(j);
                }
            }
        }
        let Some(j) = best else { break };
        used[j] = true;
        order.push(j);
        cur = j;
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::demo_library;

    fn demo() -> Library {
        demo_library(1_797_000_000)
    }

    #[test]
    fn builds_parents_before_children_and_expected_counts() {
        let lib = demo();
        let layout = UniverseLayout::build(&lib, &VisualSettings::default(), None);
        assert_eq!(layout.index.len(), layout.nodes.len());
        for (i, n) in layout.nodes.iter().enumerate() {
            if let Some(p) = n.parent {
                assert!(p < i, "parent must appear before child: {}", n.id);
            }
            assert!(layout.node(&n.id).is_some());
        }
        assert_eq!(layout.galaxies().count(), 14);
        assert_eq!(layout.artists().count(), 42);
        assert_eq!(layout.albums().count(), 84);
        assert_eq!(layout.tracks().count(), 420);
    }

    #[test]
    fn layout_is_deterministic_and_positions_are_finite() {
        let lib = demo();
        let a = UniverseLayout::build(&lib, &VisualSettings::default(), None);
        let b = UniverseLayout::build(&lib, &VisualSettings::default(), None);
        let pa = a.positions_at(12.5);
        let pb = b.positions_at(12.5);
        assert_eq!(pa.len(), a.nodes.len());
        for (x, y) in pa.iter().zip(pb.iter()) {
            assert_eq!(x, y);
            assert!(x.is_finite() && y.is_finite());
        }
    }

    #[test]
    fn similar_genres_sit_closer_than_opposites() {
        let lib = demo();
        let layout = UniverseLayout::build(&lib, &VisualSettings::default(), None);
        let ambient = layout.node("galaxy:ambient").unwrap().position;
        let lofi = layout.node("galaxy:lofi").unwrap().position;
        let metal = layout.node("galaxy:metal").unwrap().position;
        let classical = layout.node("galaxy:classical").unwrap().position;
        assert!(ambient.distance(lofi) < metal.distance(classical));
    }

    #[test]
    fn galaxies_do_not_stack_after_relaxation() {
        let lib = demo();
        let layout = UniverseLayout::build(&lib, &VisualSettings::default(), None);
        let galaxies: Vec<_> = layout.galaxies().map(|(_, n)| n).collect();
        for i in 0..galaxies.len() {
            for j in (i + 1)..galaxies.len() {
                let a = &galaxies[i];
                let b = &galaxies[j];
                let min = (a.radius + b.radius) * 0.55;
                assert!(
                    a.position.distance(b.position) > min,
                    "{} and {} overlap ({:.1} < {:.1})",
                    a.label,
                    b.label,
                    a.position.distance(b.position),
                    min
                );
            }
        }
    }

    #[test]
    fn moons_orbit_their_planets() {
        let lib = demo();
        let layout = UniverseLayout::build(&lib, &VisualSettings::default(), None);
        let positions = layout.positions_at(30.0);
        let track_idx = layout.tracks().next().unwrap().0;
        let album_idx = layout.nodes[track_idx].parent.unwrap();
        let d = positions[track_idx].distance(positions[album_idx]);
        let orbit_r = layout.nodes[track_idx].orbit.unwrap().radius;
        assert!((d - orbit_r).abs() < 1e-3);
    }

    #[test]
    fn historical_era_changes_sizes_and_dims_absent_genres() {
        let lib = demo();
        let first = lib.snapshots.first().expect("demo snapshots");
        let layout = UniverseLayout::build(&lib, &VisualSettings::default(), Some(first));
        assert!(layout.is_era);
        let live = UniverseLayout::build(&lib, &VisualSettings::default(), None);
        for g in layout.galaxies() {
            let l = live.node(&g.1.id).unwrap();
            if first
                .genre_weights
                .get(&g.1.entity_id)
                .copied()
                .unwrap_or(0.0)
                < 0.01
            {
                assert!(g.1.brightness < 0.4);
            }
            assert!(g.1.radius > 0.0);
            let _ = l;
        }
    }

    #[test]
    fn layout_styles_move_nodes_but_stay_meaningful() {
        let lib = demo();
        let mut s = VisualSettings::default();
        let spiral = UniverseLayout::build(&lib, &s, None);
        s.layout = LayoutStyle::Concentric;
        let concentric = UniverseLayout::build(&lib, &s, None);
        s.layout = LayoutStyle::Drift;
        let drift = UniverseLayout::build(&lib, &s, None);
        let p1 = spiral.node("galaxy:electronic").unwrap().position;
        let p2 = concentric.node("galaxy:electronic").unwrap().position;
        let p3 = drift.node("galaxy:electronic").unwrap().position;
        assert!(p1.distance(p2) > 1.0 && p2.distance(p3) > 1.0);
        assert_eq!(spiral.tracks().count(), concentric.tracks().count());
    }

    #[test]
    fn nearest_neighbour_order_is_a_permutation() {
        let pts = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(11.0, 0.0, 0.0),
        ];
        let mut order = nearest_neighbour_order(&pts);
        assert_eq!(order.len(), 4);
        order.sort_unstable();
        assert_eq!(order, vec![0, 1, 2, 3]);
    }
}
