//! The built-in demo observatory: 14 galaxies, 42 artists, 84 albums and 420
//! tracks with a believable listening history and twelve months of taste
//! snapshots. Every name is original and every value is deterministic.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Datelike, Utc};

use crate::genres::{genre_def, genre_defs};
use crate::model::{
    Album, Artist, Library, LibrarySource, PlayEvent, Playlist, PlaylistOrigin, TasteSnapshot,
    Track,
};
use crate::rng::{hash01, str_seed, Rng};
use crate::vibe::Vibe;

struct DemoGenre {
    id: &'static str,
    artists: [(&'static str, [&'static str; 2]); 3],
    adjectives: [&'static str; 12],
    nouns: [&'static str; 12],
}

static DEMO_GENRES: &[DemoGenre] = &[
    DemoGenre {
        id: "electronic",
        artists: [
            ("Neon Meridian", ["Vector Bloom", "Afterglow Protocol"]),
            ("Kaito Drift", ["Pulse Cartography", "Night Transit"]),
            ("Lumen Arcade", ["Halogen Dreams", "Softwired"]),
        ],
        adjectives: [
            "Neon",
            "Chromatic",
            "Velvet",
            "Liquid",
            "Electric",
            "Silver",
            "Endless",
            "Glass",
            "Midnight",
            "Hyper",
            "Lucid",
            "Radiant",
        ],
        nouns: [
            "Circuit",
            "Horizon",
            "Signal",
            "Motion",
            "Bloom",
            "Frequency",
            "Skyline",
            "Echo",
            "Pulse",
            "Drive",
            "Halo",
            "Static",
        ],
    },
    DemoGenre {
        id: "ambient",
        artists: [
            ("Serein Field", ["Slow Light", "Atlas of Quiet"]),
            ("Ilse Nord", ["Tidal Glass", "Blue Rooms"]),
            ("Hollow Cosmos", ["Suspended Orbit", "Winter Signals"]),
        ],
        adjectives: [
            "Slow",
            "Pale",
            "Quiet",
            "Distant",
            "Weightless",
            "Soft",
            "Blue",
            "Endless",
            "Still",
            "Fading",
            "Silver",
            "Hollow",
        ],
        nouns: [
            "Light", "Tide", "Horizon", "Orbit", "Glass", "Snow", "Air", "Room", "Field", "Moon",
            "Prayer", "Weather",
        ],
    },
    DemoGenre {
        id: "indie",
        artists: [
            ("Paper Satellites", ["Small Hours", "Polaroid Summer"]),
            ("Marlow & The Tides", ["Coastline Static", "Lantern Season"]),
            ("Juniper Youth", ["Backyard Astronomy", "Cardigan Weather"]),
        ],
        adjectives: [
            "Polaroid", "Paper", "Golden", "Summer", "Little", "Coastal", "Amber", "Quiet", "Open",
            "Electric", "Winter", "Daisy",
        ],
        nouns: [
            "Backyard",
            "Lanterns",
            "Weather",
            "Coastline",
            "Hours",
            "Cinema",
            "Garden",
            "Avenue",
            "Postcards",
            "Fireworks",
            "Satellites",
            "Static",
        ],
    },
    DemoGenre {
        id: "rock",
        artists: [
            (
                "Redline Saints",
                ["Asphalt Hymns", "Thunder on the Overpass"],
            ),
            ("The Vulpine", ["Teeth in the Garden", "Static Cathedral"]),
            ("Copper Highway", ["Dust & Chrome", "Long Way to Morning"]),
        ],
        adjectives: [
            "Blacktop", "Electric", "Broken", "Wild", "Midnight", "Heavy", "Copper", "Restless",
            "Burning", "Loud", "Last", "Neon",
        ],
        nouns: [
            "Highway",
            "Thunder",
            "Cathedral",
            "Engine",
            "Saints",
            "Fire",
            "Radio",
            "Rooftops",
            "Heart",
            "Static",
            "Wheels",
            "Anthem",
        ],
    },
    DemoGenre {
        id: "hiphop",
        artists: [
            ("Kairo Verne", ["Midnight Ledger", "Gold on the Pavement"]),
            (
                "Nova Dialect",
                ["Concrete Astronomy", "Corner Store Holograms"],
            ),
            ("Marlowe Jinx", ["Low Orbit", "Fresh Static"]),
        ],
        adjectives: [
            "Concrete", "Midnight", "Golden", "Low", "Fresh", "Heavy", "Crooked", "City", "Paper",
            "Luxury", "Cold", "Neon",
        ],
        nouns: [
            "Ledger",
            "Pavement",
            "Holograms",
            "Skyline",
            "Corner Store",
            "Orbit",
            "Static",
            "Crown",
            "Blueprint",
            "Gravity",
            "Diamonds",
            "Alibi",
        ],
    },
    DemoGenre {
        id: "rnb",
        artists: [
            ("Sable Monroe", ["Velvet Weather", "Slow Bloom"]),
            ("Elias Vane", ["Honeyed Static", "Satin Hours"]),
            ("Amara Sol", ["Golden Hour Theory", "Soft Power"]),
        ],
        adjectives: [
            "Velvet", "Slow", "Golden", "Honey", "Satin", "Midnight", "Soft", "Warm", "Silk",
            "Tender", "After", "Liquid",
        ],
        nouns: [
            "Weather",
            "Bloom",
            "Hours",
            "Touch",
            "Moonlight",
            "Whisper",
            "Motion",
            "Honey",
            "Silk",
            "Afterglow",
            "Lullaby",
            "Skin",
        ],
    },
    DemoGenre {
        id: "pop",
        artists: [
            ("Stella Nova", ["Paper Crown", "Electric Daydream"]),
            ("Mila Solace", ["Supernova Girl", "Polaroid Heart"]),
            (
                "The Sundial Club",
                ["Weekend Cinema", "Bright Side of Midnight"],
            ),
        ],
        adjectives: [
            "Electric",
            "Paper",
            "Supernova",
            "Polaroid",
            "Bright",
            "Weekend",
            "Golden",
            "Candy",
            "Midnight",
            "Technicolor",
            "Lucky",
            "Shiny",
        ],
        nouns: [
            "Daydream",
            "Heart",
            "Cinema",
            "Fireworks",
            "Crown",
            "Summer",
            "Satellite",
            "Confetti",
            "Headlights",
            "Romance",
            "Melody",
            "Saturday",
        ],
    },
    DemoGenre {
        id: "jazz",
        artists: [
            ("The Blue Meridian Quartet", ["Late Table", "Rain on 52nd"]),
            ("Odette March", ["Brass & Smoke", "Nightcap Standards"]),
            (
                "Harbor Street Trio",
                ["After Midnight Blue", "Corner Booth"],
            ),
        ],
        adjectives: [
            "Blue", "Late", "Smoky", "Rainy", "Velvet", "Quiet", "After", "Midnight", "Brass",
            "Silver", "Slow", "Dim",
        ],
        nouns: [
            "Table",
            "Standards",
            "Smoke",
            "Avenue",
            "Nightcap",
            "Corner Booth",
            "Moonlight",
            "Swing",
            "Rooftop",
            "Blue",
            "Whisper",
            "Coffee",
        ],
    },
    DemoGenre {
        id: "classical",
        artists: [
            (
                "Aurelia Chamber",
                ["Nocturnes for Glass", "Letters in Winter"],
            ),
            (
                "Viktor Albescu",
                ["Preludes, Op. 12", "The Quiet Cathedral"],
            ),
            (
                "Elowen Strings",
                ["Aurora Suite", "Songs for Distant Rooms"],
            ),
        ],
        adjectives: [
            "Nocturne", "Winter", "Quiet", "Glass", "Distant", "Pale", "Golden", "Slow", "Silver",
            "Moonlit", "Gentle", "Last",
        ],
        nouns: [
            "Letters",
            "Prelude",
            "Cathedral",
            "Aurora",
            "Suite",
            "Snow",
            "Lantern",
            "Adagio",
            "Garden",
            "Elegy",
            "Bells",
            "Nocturne",
        ],
    },
    DemoGenre {
        id: "folk",
        artists: [
            ("Wren Hollow", ["Pine & Paper", "Riverbed Letters"]),
            ("Callum Grey", ["Salt in the Morning", "The Long Harvest"]),
            ("Meadowlark & Stone", ["Kindling", "Old Radio Moon"]),
        ],
        adjectives: [
            "Pine", "Paper", "Riverbed", "Old", "Golden", "Distant", "Wild", "Quiet", "Amber",
            "Winter", "Open", "Wooden",
        ],
        nouns: [
            "Letters", "Harvest", "Moon", "Morning", "Kindling", "Radio", "River", "Orchard",
            "Home", "Harbor", "Meadow", "Embers",
        ],
    },
    DemoGenre {
        id: "lofi",
        artists: [
            ("Moss & Cassette", ["Rainy Window Tapes", "Slow Sunday"]),
            ("Studio Fern", ["Homework Hours", "Warm Static"]),
            ("Kuma Beats", ["Tea Steam", "Sleepy Transit"]),
        ],
        adjectives: [
            "Rainy", "Slow", "Warm", "Sleepy", "Soft", "Sunday", "Paper", "Tea", "Dusty", "Faded",
            "Quiet", "Cozy",
        ],
        nouns: [
            "Window",
            "Sunday",
            "Hours",
            "Static",
            "Transit",
            "Steam",
            "Cassette",
            "Rain",
            "Homework",
            "Afternoon",
            "Lantern",
            "Pillow",
        ],
    },
    DemoGenre {
        id: "soundtrack",
        artists: [
            (
                "Atlas Score Collective",
                ["Map of the Stars", "The Long Ascent"],
            ),
            ("Mira Voss", ["Tides of Ganymede", "Glass Observatory"]),
            ("Northlight Ensemble", ["Winterlight", "Kingdom of Hours"]),
        ],
        adjectives: [
            "Distant",
            "Celestial",
            "Final",
            "Silver",
            "Frozen",
            "Great",
            "Quiet",
            "Endless",
            "Northern",
            "Hidden",
            "Golden",
            "Last",
        ],
        nouns: [
            "Ascent",
            "Observatory",
            "Horizon",
            "Kingdom",
            "Stars",
            "Voyage",
            "Winterlight",
            "Tides",
            "Map",
            "Gate",
            "Requiem",
            "Frontier",
        ],
    },
    DemoGenre {
        id: "latin",
        artists: [
            ("Sol Caliente", ["Fuego Lento", "Calles de Oro"]),
            ("Luna Cardenal", ["Mar Abierto", "Ritual de Flores"]),
            ("Río Canela", ["Noches de Cobre", "Bailamos Hasta el Sol"]),
        ],
        adjectives: [
            "Lento", "Dorado", "Abierto", "Rojo", "Suave", "Tropical", "Nocturno", "Cálido",
            "Libre", "Dulce", "Salvaje", "Eterno",
        ],
        nouns: [
            "Fuego", "Mar", "Flores", "Cobre", "Sol", "Calles", "Ritmo", "Corazón", "Luna",
            "Baile", "Verano", "Marea",
        ],
    },
    DemoGenre {
        id: "metal",
        artists: [
            ("Obsidian Choir", ["Crown of Cinders", "Cathedral of Teeth"]),
            ("Valkyrie Engine", ["Iron Horizon", "Ash & Anthem"]),
            ("Thornwake", ["Black Tide Rising", "The Hollow Crown"]),
        ],
        adjectives: [
            "Iron", "Black", "Hollow", "Burning", "Crown", "Ash", "Storm", "Dying", "Obsidian",
            "Last", "Serpent", "Frozen",
        ],
        nouns: [
            "Horizon",
            "Crown",
            "Catacombs",
            "Anthem",
            "Cinders",
            "Throne",
            "Abyss",
            "Titan",
            "Flame",
            "Ruin",
            "Tempest",
            "Oath",
        ],
    },
];

/// Baseline popularity multipliers, one per demo genre in `DEMO_GENRES` order.
/// The quieter numbers (metal, folk, classical) leave room for discovery.
const GENRE_REACH: [f32; 14] = [
    1.05, 0.84, 1.18, 1.02, 0.96, 0.94, 1.12, 0.72, 0.58, 0.56, 0.88, 0.68, 0.80, 0.46,
];

const GENRE_DURATION: [u32; 14] = [
    218, 302, 226, 238, 198, 244, 196, 278, 312, 234, 176, 286, 204, 148,
];

const EARLY_WEIGHTS: [f32; 14] = [
    0.55, 0.35, 1.55, 1.45, 0.85, 0.75, 1.05, 0.70, 0.55, 1.25, 0.40, 0.50, 0.75, 0.55,
];
const LATE_WEIGHTS: [f32; 14] = [
    1.65, 1.45, 1.05, 0.80, 0.80, 1.35, 0.95, 0.80, 0.60, 0.55, 1.30, 0.90, 0.90, 0.35,
];

fn month_keys(now: i64, count: usize) -> Vec<String> {
    let dt = DateTime::<Utc>::from_timestamp(now, 0).unwrap_or_else(Utc::now);
    let mut year = dt.year();
    let mut month = dt.month() as i32;
    let mut keys = Vec::with_capacity(count);
    for _ in 0..count {
        keys.push(format!("{year:04}-{month:02}"));
        month -= 1;
        if month == 0 {
            month = 12;
            year -= 1;
        }
    }
    keys.reverse();
    keys
}

/// Build the complete deterministic demo library.
///
/// `now` is unix seconds; the last twelve monthly snapshots, recent listening
/// history and "last played" stamps are anchored to it.
pub fn demo_library(now: i64) -> Library {
    let mut library = Library {
        source: LibrarySource::Demo,
        owner_name: "Demo Observatory".to_string(),
        genres: genre_defs(),
        fetched_at: now,
        ..Default::default()
    };

    // ---------- artists, albums, tracks ----------
    for (g_idx, demo) in DEMO_GENRES.iter().enumerate() {
        let def = genre_def(demo.id);
        let reach = GENRE_REACH[g_idx];
        // Ensure all genre definitions exist even if the demo list changes.
        if library.genre(demo.id).is_none() {
            library.genres.push(crate::model::Genre {
                id: def.id.to_string(),
                name: def.name.to_string(),
                tagline: def.tagline.to_string(),
                description: def.description.to_string(),
                profile: def.profile,
                hue: def.hue,
            });
        }
        for (a_idx, (artist_name, album_names)) in demo.artists.iter().enumerate() {
            let artist_id = format!("demo-artist-{}-{}", demo.id, a_idx + 1);
            let a_seed = str_seed(&artist_id);
            let artist_factor = 0.62 + 0.75 * hash01(a_seed, 7);
            let artist_vibe = def.profile.shifted(a_seed, 0.07);
            let artist_pop =
                (0.28 + 0.42 * hash01(a_seed, 8) + 0.22 * reach.min(1.2) / 1.2).clamp(0.15, 0.96);
            library.artists.push(Artist {
                id: artist_id.clone(),
                name: artist_name.to_string(),
                genres: vec![def.id.to_string()],
                genre_id: def.id.to_string(),
                vibe: artist_vibe,
                popularity: artist_pop,
                followers: Some((artist_pop * 820_000.0 * (0.4 + hash01(a_seed, 9))) as u32),
                image_url: None,
            });

            let mut used_titles: std::collections::HashSet<(usize, usize)> =
                std::collections::HashSet::new();

            for (al_idx, album_name) in album_names.iter().enumerate() {
                let album_id = format!("demo-album-{}-{}-{}", demo.id, a_idx + 1, al_idx + 1);
                let al_seed = str_seed(&album_id);
                // First albums are usually a little older than second albums.
                let year = (2016 + (hash01(al_seed, 14) * 5.0) as i32 + al_idx as i32).min(2025);
                let month = 1 + (hash01(al_seed, 15) * 12.0) as u32;
                let day = 1 + (hash01(al_seed, 16) * 27.0) as u32;
                let album_vibe: Vibe = def
                    .profile
                    .shifted(a_seed ^ 0xA11B_0000, 0.06)
                    .lerp(&def.profile.shifted(al_seed, 0.10), 0.45);
                let album_pop =
                    (0.30 + 0.42 * hash01(al_seed, 17) + 0.18 * artist_pop).clamp(0.2, 0.95);
                library.albums.push(Album {
                    id: album_id.clone(),
                    name: album_name.to_string(),
                    artist_ids: vec![artist_id.clone()],
                    artist_name: artist_name.to_string(),
                    genre_id: def.id.to_string(),
                    release_date: format!("{year:04}-{month:02}-{day:02}"),
                    year,
                    cover_url: None,
                    total_tracks: 5,
                    vibe: album_vibe,
                    popularity: album_pop,
                });

                for t_idx in 0..5usize {
                    let track_id = format!(
                        "demo-track-{}-{}-{}-{}",
                        demo.id,
                        a_idx + 1,
                        al_idx + 1,
                        t_idx + 1
                    );
                    let t_seed = str_seed(&track_id);
                    // Pick a unique adjective/noun pair per genre so no two demo
                    // tracks share a title.
                    let linear = a_idx * 10 + al_idx * 5 + t_idx;
                    let mut adj_i = (linear * 7 + g_idx * 5) % 12;
                    let mut noun_i = (linear / 12 + linear * 5 + g_idx * 3) % 12;
                    let mut guard = 0;
                    while used_titles.contains(&(adj_i, noun_i)) && guard < 144 {
                        noun_i = (noun_i + 1) % 12;
                        if noun_i == 0 {
                            adj_i = (adj_i + 1) % 12;
                        }
                        guard += 1;
                    }
                    used_titles.insert((adj_i, noun_i));
                    let title = format!("{} {}", demo.adjectives[adj_i], demo.nouns[noun_i]);
                    let vibe = album_vibe.shifted(t_seed, 0.11);
                    let play_draw = 0.025 + 1.40 * hash01(t_seed, 3).powf(2.0);
                    let play_count = (42.0 * play_draw * artist_factor * reach).round() as u32;
                    let fav_prob = 0.035 + 0.22 * (play_count as f32 / 68.0).clamp(0.0, 1.0);
                    let favourite = hash01(t_seed, 9) < fav_prob;
                    let saved = play_count >= 4 || hash01(t_seed, 10) < 0.15;
                    let last_played = if play_count > 0 {
                        let days = hash01(t_seed, 11).powf(1.45) * 42.0;
                        Some(now - (days * 86_400.0 + hash01(t_seed, 12) * 86_400.0) as i64)
                    } else {
                        None
                    };
                    let base_dur = GENRE_DURATION[g_idx] as f32;
                    let duration_s =
                        (base_dur + (hash01(t_seed, 13) * 2.0 - 1.0) * 26.0).clamp(86.0, 480.0);
                    let explicit = matches!(demo.id, "hiphop" | "metal" | "rnb" | "pop")
                        && hash01(t_seed, 18) < 0.22;
                    let popularity = (0.20
                        + 0.42 * hash01(t_seed, 4)
                        + 0.24 * album_pop
                        + 0.10 * (play_count as f32 / 70.0).min(1.0))
                    .clamp(0.12, 0.98);
                    library.tracks.push(Track {
                        id: track_id.clone(),
                        uri: format!("demo:track:{track_id}"),
                        name: title,
                        artist_ids: vec![artist_id.clone()],
                        artist_name: artist_name.to_string(),
                        album_id: album_id.clone(),
                        album_name: album_name.to_string(),
                        genre_id: def.id.to_string(),
                        duration_ms: (duration_s * 1000.0).round() as u32,
                        track_number: t_idx as u32 + 1,
                        explicit,
                        vibe,
                        popularity,
                        saved,
                        favourite,
                        play_count,
                        last_played,
                        cover_url: None,
                    });
                }
            }
        }
    }

    // ---------- curated playlists built from the most-loved tracks ----------
    let playlist_specs: [(&str, &str, &[&str], usize, u64); 7] = [
        (
            "Midnight Arcade",
            "Neon-lit instrumentals for the long way home.",
            &["electronic", "soundtrack", "lofi"],
            12,
            11,
        ),
        (
            "Blue Hour",
            "The soft minutes between daylight and dark.",
            &["ambient", "rnb", "lofi"],
            12,
            23,
        ),
        (
            "Sunrise Static",
            "Windows down, morning ahead.",
            &["indie", "pop", "latin"],
            12,
            37,
        ),
        (
            "Deep Focus",
            "Long, patient pieces for work that needs the whole sky.",
            &["ambient", "classical", "lofi", "soundtrack"],
            14,
            41,
        ),
        (
            "Analogue Warmth",
            "Brass, wood and a room with good lamps.",
            &["jazz", "folk", "rnb", "classical"],
            12,
            53,
        ),
        (
            "Afterhours",
            "Low light, slow traffic, heavy bass.",
            &["hiphop", "rnb", "electronic"],
            12,
            67,
        ),
        (
            "Open Road",
            "Guitars and wide horizons.",
            &["rock", "indie", "folk", "latin"],
            12,
            79,
        ),
    ];
    for (p_idx, (name, description, genre_ids, count, salt)) in playlist_specs.iter().enumerate() {
        let mut pool: Vec<&Track> = library
            .tracks
            .iter()
            .filter(|t| genre_ids.contains(&t.genre_id.as_str()) && t.play_count > 0)
            .collect();
        pool.sort_by(|a, b| {
            let sa = Track::score_for_demo(a, *salt);
            let sb = Track::score_for_demo(b, *salt);
            sb.partial_cmp(&sa)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.id.cmp(&b.id))
        });
        let mut track_ids: Vec<String> = Vec::new();
        let mut per_genre: HashMap<&str, usize> = HashMap::new();
        for limit in 2..=count.saturating_div(2).max(2) {
            for t in &pool {
                if track_ids.len() >= *count {
                    break;
                }
                if genre_ids.len() > 1
                    && per_genre.get(t.genre_id.as_str()).copied().unwrap_or(0) >= limit
                {
                    continue;
                }
                if !track_ids.contains(&t.id) {
                    track_ids.push(t.id.clone());
                    *per_genre.entry(t.genre_id.as_str()).or_insert(0) += 1;
                }
            }
        }
        // Preserve some of the pool's flow by lightly shuffling with a fixed seed.
        let mut rng = Rng::new(0xD3A0 + *salt);
        for i in (1..track_ids.len()).rev() {
            let j = rng.below(i + 1);
            track_ids.swap(i, j);
        }
        library.playlists.push(Playlist {
            id: format!("demo-playlist-{}", p_idx + 1),
            name: name.to_string(),
            description: description.to_string(),
            owner: "Demo Observatory".to_string(),
            track_ids,
            cover_url: None,
            origin: PlaylistOrigin::Local,
            created_at: now - ((7 - p_idx) as i64) * 86_400 * 34,
        });
    }

    // ---------- recent listening events ----------
    let mut weighted: Vec<(usize, f32)> = library
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.play_count > 0)
        .map(|(i, t)| (i, t.play_count as f32 + 0.5))
        .collect();
    let total_weight: f32 = weighted.iter().map(|(_, w)| *w).sum();
    let mut rng = Rng::new(0x5151_2026_D310);
    let mut at = now - 1_500;
    let playlist_names: Vec<String> = library.playlists.iter().map(|p| p.name.clone()).collect();
    for n in 0..46 {
        let mut pick = rng.unit() * total_weight;
        let mut chosen = weighted[0].0;
        for (i, w) in &weighted {
            if pick <= *w {
                chosen = *i;
                break;
            }
            pick -= *w;
        }
        let track = &library.tracks[chosen];
        let context = if n % 3 == 0 {
            Some(
                playlist_names[(hash01(track.seed(), 41) * playlist_names.len() as f32) as usize
                    % playlist_names.len()]
                .clone(),
            )
        } else {
            None
        };
        library.recent.push(PlayEvent {
            track_id: track.id.clone(),
            played_at: at,
            context,
        });
        at -= (2.2 + rng.unit() * 9.5) as i64 * 3600 + rng.below(3600) as i64;
        weighted.retain(|(_, w)| *w > 0.0);
        if weighted.is_empty() {
            break;
        }
        // Do not shrink weights; the loop keeps picks stable and deterministic.
        let _ = &total_weight;
    }

    // ---------- twelve months of taste evolution ----------
    let months = month_keys(now, 12);
    let active_ids: Vec<&str> = DEMO_GENRES.iter().map(|g| g.id).collect();
    for (k, period) in months.iter().enumerate() {
        let t = k as f32 / 11.0;
        let smooth = t * t * (3.0 - 2.0 * t);
        if k == 11 {
            let mut snap = crate::history::capture_snapshot(&library, period, now);
            snap.total_plays = library.tracks.iter().map(|t| t.play_count).sum();
            snap.library_size = library.tracks.len();
            library.snapshots.push(snap);
            continue;
        }
        let mut weights: BTreeMap<String, f32> = BTreeMap::new();
        let mut raw: Vec<f32> = Vec::new();
        for (g_idx, _id) in active_ids.iter().enumerate() {
            let base = EARLY_WEIGHTS[g_idx] + (LATE_WEIGHTS[g_idx] - EARLY_WEIGHTS[g_idx]) * smooth;
            let wave = 1.0
                + 0.16 * (t * std::f32::consts::TAU * 1.35 + g_idx as f32 * 0.88 + 0.4).sin()
                + 0.07 * (t * std::f32::consts::TAU * 2.7 + g_idx as f32 * 1.7).cos();
            raw.push(base * wave);
        }
        let raw_sum: f32 = raw.iter().sum();
        for (g_idx, id) in active_ids.iter().enumerate() {
            weights.insert((*id).to_string(), raw[g_idx] / raw_sum);
        }

        // Top artists for the month: weighted mix of galaxy share and stable artist appeal.
        let mut artist_rank: Vec<(f32, &str)> = library
            .artists
            .iter()
            .map(|a| {
                let w = weights.get(&a.genre_id).copied().unwrap_or(0.0);
                let appeal = 0.55 + 0.8 * hash01(str_seed(&a.id), 21);
                (w * appeal, a.id.as_str())
            })
            .collect();
        artist_rank.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.cmp(b.1))
        });
        let top_artists: Vec<String> = artist_rank
            .iter()
            .take(5)
            .map(|(_, id)| (*id).to_string())
            .collect();

        // Top tracks come from those artists, favouring songs that exist in the library.
        let mut top_tracks: Vec<String> = Vec::new();
        for (_, aid) in artist_rank.iter().take(5) {
            let mut songs: Vec<&Track> = library
                .tracks
                .iter()
                .filter(|tr| tr.artist_ids.iter().any(|x| x == aid))
                .collect();
            songs.sort_by(|a, b| {
                let sa = a.play_count as f32
                    + hash01(str_seed(&a.id), 31 + k as u64) * 28.0
                    + a.popularity * 10.0;
                let sb = b.play_count as f32
                    + hash01(str_seed(&b.id), 31 + k as u64) * 28.0
                    + b.popularity * 10.0;
                sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
            });
            for s in songs.into_iter().take(2) {
                if top_tracks.len() < 8 && !top_tracks.contains(&s.id) {
                    top_tracks.push(s.id.clone());
                }
            }
        }

        let current_total: u32 = library.tracks.iter().map(|t| t.play_count).sum();
        let month_start = now - ((11 - k) as i64) * 2_629_800;
        library.snapshots.push(TasteSnapshot {
            period: period.clone(),
            captured_at: month_start,
            genre_weights: weights,
            top_artist_ids: top_artists,
            top_track_ids: top_tracks,
            total_plays: (current_total as f32 * (0.34 + 0.66 * t)).round() as u32,
            library_size: (library.tracks.len() as f32 * (0.66 + 0.34 * t)).round() as usize,
            favourite_count: (library.tracks.iter().filter(|tr| tr.favourite).count() as f32
                * (0.45 + 0.55 * t))
                .round() as usize,
        });
    }
    library.sanitize();
    library
}

impl Track {
    fn score_for_demo(track: &Track, salt: u64) -> f32 {
        track.play_count as f32
            + if track.favourite { 8.0 } else { 0.0 }
            + track.popularity * 6.0
            + hash01(str_seed(&track.id) ^ salt, 3) * 14.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_797_000_000; // 2026-12-10-ish, fixed for deterministic tests

    #[test]
    fn demo_universe_has_expected_shape() {
        let lib = demo_library(NOW);
        assert!(lib.source.is_demo());
        assert_eq!(lib.genres.len(), 15);
        assert_eq!(lib.artists.len(), 42);
        assert_eq!(lib.albums.len(), 84);
        assert_eq!(lib.tracks.len(), 420);
        assert_eq!(lib.playlists.len(), 7);
        assert_eq!(lib.snapshots.len(), 12);
        assert!(!lib.recent.is_empty());
        assert!(lib.tracks.iter().any(|t| t.favourite));
        assert!(lib.tracks.iter().any(|t| t.play_count == 0));
        assert!(lib.artists.iter().any(|a| a.genre_id == "metal"));
    }

    #[test]
    fn every_track_links_to_existing_objects() {
        let lib = demo_library(NOW);
        let index = lib.index();
        for t in &lib.tracks {
            assert!(
                index.albums.contains_key(t.album_id.as_str()),
                "album missing for {}",
                t.id
            );
            assert!(index.artists.contains_key(t.artist_ids[0].as_str()));
            assert!(index.genres.contains_key(t.genre_id.as_str()));
            assert!(t.uri.starts_with("demo:track:"));
            assert!((86_000..=480_000).contains(&t.duration_ms));
            assert!(!t.name.is_empty());
            assert!(!t.artist_name.is_empty());
        }
        for p in &lib.playlists {
            assert!(p.track_ids.len() >= 10, "{} too short", p.name);
            assert!(p
                .track_ids
                .iter()
                .all(|id| index.tracks.contains_key(id.as_str())));
        }
    }

    #[test]
    fn demo_titles_are_unique_per_genre() {
        let lib = demo_library(NOW);
        for g in DEMO_GENRES {
            let mut names: Vec<&str> = lib
                .tracks
                .iter()
                .filter(|t| t.genre_id == g.id)
                .map(|t| t.name.as_str())
                .collect();
            let len = names.len();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), len, "duplicate title in {}", g.id);
        }
    }

    #[test]
    fn demo_is_deterministic() {
        let a = demo_library(NOW);
        let b = demo_library(NOW);
        assert_eq!(a, b);
    }

    #[test]
    fn taste_evolves_over_the_year() {
        let lib = demo_library(NOW);
        let first = lib.snapshots.first().unwrap();
        let last = lib.snapshots.last().unwrap();
        assert_eq!(lib.snapshots.len(), 12);
        assert!(first.period < last.period);
        let sum_first: f32 = first.genre_weights.values().sum();
        let sum_last: f32 = last.genre_weights.values().sum();
        assert!((sum_first - 1.0).abs() < 1e-4);
        assert!((sum_last - 1.0).abs() < 1e-4);
        assert!(last.genre_weights["electronic"] > first.genre_weights["electronic"]);
        assert!(first.genre_weights["rock"] > last.genre_weights["rock"]);
        assert!(last.total_plays > first.total_plays);
        // Top artists actually differ between the first and last snapshot.
        assert_ne!(first.top_artist_ids, last.top_artist_ids);
    }

    #[test]
    fn stats_and_weights_are_sane() {
        let lib = demo_library(NOW);
        let stats = lib.stats();
        assert_eq!(stats.track_count, 420);
        assert!(stats.genre_count >= 12);
        assert!(stats.favourite_count >= 10);
        assert!(stats.total_plays > 1_000);
        assert!(stats.listening_minutes > 1_000);
        let weights = lib.genre_weights();
        let sum: f32 = weights.values().sum();
        assert!((sum - 1.0).abs() < 1e-4);
    }
}
