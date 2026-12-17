use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use glam::Vec3;

use crate::genres::genre_color;
use crate::layout::{artist_node_id, nearest_neighbour_order, track_node_id, UniverseLayout};
use crate::model::Library;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConstellationKind {
    Playlist,
    FavouriteArtists,
    ListeningPeriod,
}

impl ConstellationKind {
    pub fn label(self) -> &'static str {
        match self {
            ConstellationKind::Playlist => "Playlist",
            ConstellationKind::FavouriteArtists => "North stars",
            ConstellationKind::ListeningPeriod => "Listening period",
        }
    }
}

/// A figure drawn between celestial objects. Playlists keep their track order;
/// artist constellations use a short nearest-neighbour route.
#[derive(Clone, Debug)]
pub struct Constellation {
    pub id: String,
    pub name: String,
    pub description: String,
    pub kind: ConstellationKind,
    pub color: [u8; 3],
    pub node_ids: Vec<String>,
    pub playlist_id: Option<String>,
    pub period: Option<String>,
}

fn f32_rgb_to_u8(c: [f32; 3]) -> [u8; 3] {
    [
        (c[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[2].clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn month_name(period: &str) -> (String, String) {
    let parsed = NaiveDate::parse_from_str(&format!("{period}-01"), "%Y-%m-%d");
    match parsed {
        Ok(date) => {
            use chrono::Datelike;
            let month = match date.month() {
                1 => "January",
                2 => "February",
                3 => "March",
                4 => "April",
                5 => "May",
                6 => "June",
                7 => "July",
                8 => "August",
                9 => "September",
                10 => "October",
                11 => "November",
                _ => "December",
            };
            (month.to_string(), date.year().to_string())
        }
        Err(_) => (period.to_string(), String::new()),
    }
}

/// Build every constellation available for a library.
pub fn build_constellations(library: &Library, layout: &UniverseLayout) -> Vec<Constellation> {
    let index = library.index();
    let mut out: Vec<Constellation> = Vec::new();

    // 1. Playlists (the user's own and synced Spotify playlists).
    for p in &library.playlists {
        let node_ids: Vec<String> = p
            .track_ids
            .iter()
            .filter(|id| index.tracks.contains_key(id.as_str()))
            .map(|id| track_node_id(id))
            .filter(|nid| layout.node(nid).is_some())
            .collect();
        if node_ids.len() < 2 {
            continue;
        }
        let first_genre = p
            .track_ids
            .iter()
            .find_map(|id| index.tracks.get(id.as_str()).map(|t| t.genre_id.clone()))
            .unwrap_or_else(|| "eclectic".into());
        let color = f32_rgb_to_u8(genre_color(&first_genre));
        let description = if p.description.trim().is_empty() {
            format!("A constellation traced by {} tracks.", node_ids.len())
        } else {
            p.description.clone()
        };
        out.push(Constellation {
            id: format!("constellation:playlist:{}", p.id),
            name: p.name.clone(),
            description,
            kind: ConstellationKind::Playlist,
            color,
            node_ids,
            playlist_id: Some(p.id.clone()),
            period: None,
        });
    }

    // 2. Favourite artists ("north stars"): artists with the most beloved tracks.
    let mut artist_love: HashMap<String, f32> = HashMap::new();
    for t in &library.tracks {
        let love = if t.favourite { 6.0 } else { 0.0 }
            + t.play_count as f32 * 0.35
            + if t.saved { 0.4 } else { 0.0 };
        for a in &t.artist_ids {
            *artist_love.entry(a.clone()).or_insert(0.0) += love;
        }
    }
    let mut loved: Vec<(String, f32)> = artist_love
        .into_iter()
        .filter(|(id, _)| layout.node(&artist_node_id(id)).is_some())
        .collect();
    loved.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    let loved_ids: Vec<String> = loved
        .into_iter()
        .take(7)
        .map(|(id, _)| artist_node_id(&id))
        .collect();
    if loved_ids.len() >= 2 {
        out.push(Constellation {
            id: "constellation:north-stars".into(),
            name: "North Stars".into(),
            description: "The artists you return to most, joined across the sky.".into(),
            kind: ConstellationKind::FavouriteArtists,
            color: [104, 228, 214],
            node_ids: loved_ids,
            playlist_id: None,
            period: None,
        });
    }

    // 3. Listening periods: the last few monthly skies with distinct line-ups.
    let mut seen: HashSet<Vec<String>> = HashSet::new();
    let mut period_count = 0;
    for snap in library.snapshots.iter().rev() {
        if period_count >= 4 {
            break;
        }
        let ids: Vec<String> = snap
            .top_artist_ids
            .iter()
            .filter(|id| layout.node(&artist_node_id(id)).is_some())
            .take(5)
            .map(|id| artist_node_id(id))
            .collect();
        if ids.len() < 3 {
            continue;
        }
        let mut key = ids.clone();
        key.sort();
        if !seen.insert(key) {
            continue;
        }
        let (month, year) = month_name(&snap.period);
        let color = if period_count == 0 {
            [244, 198, 108]
        } else if period_count == 1 {
            [255, 146, 166]
        } else if period_count == 2 {
            [177, 140, 255]
        } else {
            [140, 200, 255]
        };
        out.push(Constellation {
            id: format!("constellation:period:{}", snap.period),
            name: format!("The {month} sky"),
            description: format!(
                "Where your listening gathered in {month} {year}: {} plays across {} tracks.",
                snap.total_plays, snap.library_size
            ),
            kind: ConstellationKind::ListeningPeriod,
            color,
            node_ids: ids,
            playlist_id: None,
            period: Some(snap.period.clone()),
        });
        period_count += 1;
    }

    out
}

/// Line segments for one constellation at a given position snapshot.
/// Playlists keep their order; artist figures use a nearest-neighbour path and
/// close the loop when the figure is short enough to read as a polygon.
pub fn constellation_segments(
    layout: &UniverseLayout,
    constellation: &Constellation,
    positions: &[Vec3],
) -> Vec<(Vec3, Vec3)> {
    let mut idxs: Vec<usize> = constellation
        .node_ids
        .iter()
        .filter_map(|id| layout.node_index(id))
        .filter(|i| *i < positions.len())
        .collect();
    if idxs.len() < 2 {
        return Vec::new();
    }
    match constellation.kind {
        ConstellationKind::Playlist => {}
        ConstellationKind::FavouriteArtists | ConstellationKind::ListeningPeriod => {
            // Start from the brightest node for a stable, recognisable figure.
            let start_pos = idxs
                .iter()
                .copied()
                .max_by(|a, b| {
                    layout.nodes[*a]
                        .brightness
                        .partial_cmp(&layout.nodes[*b].brightness)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .unwrap_or(idxs[0]);
            let start_slot = idxs.iter().position(|i| *i == start_pos).unwrap_or(0);
            idxs.rotate_left(start_slot);
            let pts: Vec<Vec3> = idxs.iter().map(|i| positions[*i]).collect();
            let order = nearest_neighbour_order(&pts);
            idxs = order.into_iter().map(|k| idxs[k]).collect();
        }
    }
    let mut segments = Vec::with_capacity(idxs.len());
    for pair in idxs.windows(2) {
        segments.push((positions[pair[0]], positions[pair[1]]));
    }
    if matches!(
        constellation.kind,
        ConstellationKind::FavouriteArtists | ConstellationKind::ListeningPeriod
    ) && idxs.len() >= 4
        && idxs.len() <= 7
    {
        let first = positions[idxs[0]];
        let last = positions[*idxs.last().unwrap()];
        let close_dist = first.distance(last);
        let chain_dist: f32 = segments.iter().map(|(a, b)| a.distance(*b)).sum();
        if close_dist < chain_dist * 0.42 {
            segments.push((last, first));
        }
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::demo_library;
    use crate::settings::VisualSettings;

    #[test]
    fn demo_has_all_three_constellation_families() {
        let lib = demo_library(1_797_000_000);
        let layout = UniverseLayout::build(&lib, &VisualSettings::default(), None);
        let c = build_constellations(&lib, &layout);
        assert!(c.iter().any(|x| x.kind == ConstellationKind::Playlist));
        assert!(c
            .iter()
            .any(|x| x.kind == ConstellationKind::FavouriteArtists));
        assert!(c
            .iter()
            .any(|x| x.kind == ConstellationKind::ListeningPeriod));
        assert!(c.len() >= 10);
    }

    #[test]
    fn segments_follow_nodes_and_are_valid() {
        let lib = demo_library(1_797_000_000);
        let layout = UniverseLayout::build(&lib, &VisualSettings::default(), None);
        let positions = layout.positions_at(4.0);
        let constellations = build_constellations(&lib, &layout);
        for c in &constellations {
            let segs = constellation_segments(&layout, c, &positions);
            assert!(!segs.is_empty(), "{} has no segments", c.name);
            for (a, b) in segs {
                assert!(a.is_finite() && b.is_finite());
                assert!(a.distance(b) > 1e-4);
            }
        }
    }

    #[test]
    fn playlist_segment_count_is_tracks_minus_one() {
        let lib = demo_library(1_797_000_000);
        let layout = UniverseLayout::build(&lib, &VisualSettings::default(), None);
        let positions = layout.positions_at(0.0);
        let constellations = build_constellations(&lib, &layout);
        let c = constellations
            .iter()
            .find(|c| c.kind == ConstellationKind::Playlist)
            .unwrap();
        let segs = constellation_segments(&layout, c, &positions);
        assert_eq!(segs.len(), c.node_ids.len() - 1);
    }
}
