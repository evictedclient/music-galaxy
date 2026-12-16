use std::collections::BTreeMap;

use chrono::{DateTime, Datelike, Utc};

use crate::model::{Library, TasteSnapshot};

/// `YYYY-MM` for a unix timestamp.
pub fn month_key(at: i64) -> String {
    let dt = DateTime::<Utc>::from_timestamp(at, 0).unwrap_or_else(Utc::now);
    format!("{:04}-{:02}", dt.year(), dt.month())
}

/// Capture the current state of the library as a monthly taste snapshot.
pub fn capture_snapshot(library: &Library, period: &str, now: i64) -> TasteSnapshot {
    let weights = library.genre_weights();
    let top_artists: Vec<String> = library
        .top_artists(6)
        .into_iter()
        .map(|a| a.id.clone())
        .collect();
    let top_tracks: Vec<String> = library
        .top_tracks(8)
        .into_iter()
        .map(|t| t.id.clone())
        .collect();
    let total_plays: u32 = library.tracks.iter().map(|t| t.play_count).sum();
    TasteSnapshot {
        period: period.to_string(),
        captured_at: now,
        genre_weights: weights.into_iter().collect::<BTreeMap<_, _>>(),
        top_artist_ids: top_artists,
        top_track_ids: top_tracks,
        total_plays,
        library_size: library.tracks.len(),
        favourite_count: library.tracks.iter().filter(|t| t.favourite).count(),
    }
}

/// Insert or replace the snapshot for its period; snapshots stay sorted by period.
pub fn upsert_snapshot(library: &mut Library, snapshot: TasteSnapshot) {
    library.snapshots.retain(|s| s.period != snapshot.period);
    library.snapshots.push(snapshot);
    library.snapshots.sort_by(|a, b| a.period.cmp(&b.period));
    if library.snapshots.len() > 120 {
        let excess = library.snapshots.len() - 120;
        library.snapshots.drain(0..excess);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::demo_library;

    #[test]
    fn snapshots_upsert_and_sort() {
        let lib = demo_library(1_800_000_000);
        let mut copy = lib.clone();
        copy.snapshots.clear();
        for period in ["2026-03", "2025-12", "2026-01"] {
            upsert_snapshot(&mut copy, capture_snapshot(&lib, period, 1_800_000_000));
        }
        let periods: Vec<_> = copy.snapshots.iter().map(|s| s.period.as_str()).collect();
        assert_eq!(periods, ["2025-12", "2026-01", "2026-03"]);
        upsert_snapshot(&mut copy, capture_snapshot(&lib, "2026-01", 1_800_000_100));
        assert_eq!(copy.snapshots.len(), 3);
    }
}
