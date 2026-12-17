use crate::model::Genre;
use crate::settings::ColorMode;
use crate::vibe::Vibe;

/// Static definition of a genre family (a galaxy).
#[derive(Clone, Copy, Debug)]
pub struct GenreDef {
    pub id: &'static str,
    pub name: &'static str,
    pub tagline: &'static str,
    pub description: &'static str,
    pub profile: Vibe,
    /// Hue in `0..1` on the colour wheel. Used for galaxy identity.
    pub hue: f32,
    pub keywords: &'static [&'static str],
}

pub const GENRE_DEFS: &[GenreDef] = &[
    GenreDef {
        id: "electronic",
        name: "Electronic",
        tagline: "Currents in the dark",
        description: "Synth arcs, club pulses and machine-made euphoria. Dense, bright and forward-moving.",
        profile: Vibe::new(0.80, 0.62, 0.08, 0.78, 124.0, 0.82),
        hue: 0.515,
        keywords: &["electronic", "electronica", "edm", "electro", "house", "techno", "trance", "synth", "dubstep", "drum and bass", "dnb", "idm", "club", "bass", "garage", "dance", "hardstyle", "future bass", "vaporwave", "synthwave", "chillwave", "breakbeat", "jungle"],
    },
    GenreDef {
        id: "ambient",
        name: "Ambient",
        tagline: "The quiet between stars",
        description: "Slow tides of texture and tone. Music that leaves room to breathe and lets the sky stay open.",
        profile: Vibe::new(0.24, 0.48, 0.32, 0.36, 76.0, 0.26),
        hue: 0.635,
        keywords: &["ambient", "drone", "atmospheric", "new age", "meditation", "sleep", "chillout", "space", "sound bath", "minimal", "lowercase", "field recording"],
    },
    GenreDef {
        id: "indie",
        name: "Indie",
        tagline: "Small rooms, wide skies",
        description: "Guitar jangle, bedroom pop and dreamy alt songs. Warm and human, with a trace of wistfulness.",
        profile: Vibe::new(0.58, 0.57, 0.72, 0.50, 108.0, 0.50),
        hue: 0.095,
        keywords: &["indie", "bedroom", "shoegaze", "dream pop", "alternative", "alt", "jangle", "college rock", "chamber pop", "twee"],
    },
    GenreDef {
        id: "rock",
        name: "Rock",
        tagline: "Friction into flight",
        description: "Amps turned up, drums that push, and hooks built to be shouted back from the back row.",
        profile: Vibe::new(0.82, 0.49, 0.70, 0.72, 128.0, 0.48),
        hue: 0.018,
        keywords: &["rock", "punk", "grunge", "britpop", "emo", "post-rock", "garage rock", "blues rock", "psychedelic", "hard rock", "prog", "math rock", "new wave"],
    },
    GenreDef {
        id: "hiphop",
        name: "Hip-Hop",
        tagline: "Rhythm on the skyline",
        description: "Beat-driven storytelling and swagger. Sharper edges, heavy low end and words that land.",
        profile: Vibe::new(0.70, 0.56, 0.18, 0.68, 96.0, 0.76),
        hue: 0.135,
        keywords: &["hip hop", "hip-hop", "rap", "trap", "drill", "grime", "boom bap", "gangsta", "conscious", "southern", "east coast", "west coast", "hip pop"],
    },
    GenreDef {
        id: "rnb",
        name: "R&B & Soul",
        tagline: "Velvet in low light",
        description: "Slow-burning grooves, close vocals and arrangements that know exactly when to leave space.",
        profile: Vibe::new(0.48, 0.58, 0.55, 0.46, 92.0, 0.66),
        hue: 0.905,
        keywords: &["r&b", "rnb", "soul", "neo soul", "funk", "motown", "quiet storm", "contemporary r&b", "alternative r&b", "new jack swing", "boogie"],
    },
    GenreDef {
        id: "pop",
        name: "Pop",
        tagline: "Gravity, but brighter",
        description: "Big choruses, clean lines and instant colour. The brightest stars in the observable library.",
        profile: Vibe::new(0.74, 0.78, 0.25, 0.58, 116.0, 0.76),
        hue: 0.965,
        keywords: &["pop", "dance pop", "synth-pop", "synthpop", "k-pop", "j-pop", "power pop", "electropop", "teen pop", "latin pop", "hyperpop", "city pop"],
    },
    GenreDef {
        id: "jazz",
        name: "Jazz",
        tagline: "Conversations after midnight",
        description: "Brass, brushes and improvised detours. Grown-up harmony in a room with warm lamps.",
        profile: Vibe::new(0.42, 0.60, 0.86, 0.44, 104.0, 0.50),
        hue: 0.075,
        keywords: &["jazz", "bebop", "swing", "fusion", "big band", "cool jazz", "smooth jazz", "hard bop", "contemporary jazz", "vocal jazz", "bossa nova", "ragtime"],
    },
    GenreDef {
        id: "classical",
        name: "Classical",
        tagline: "Cathedrals of air",
        description: "Orchestras, piano and voices shaped by centuries. Vast architecture, patient and deliberate.",
        profile: Vibe::new(0.35, 0.50, 0.96, 0.36, 84.0, 0.22),
        hue: 0.71,
        keywords: &["classical", "orchestra", "orchestral", "opera", "baroque", "romantic", "chamber", "symphony", "choral", "piano", "violin", "cello", "compositional", "impressionism", "minimalism", "avant-garde"],
    },
    GenreDef {
        id: "folk",
        name: "Folk",
        tagline: "Firesides at the edge",
        description: "Acoustic instruments, open chords and stories told plainly. The most grounded corner of the sky.",
        profile: Vibe::new(0.36, 0.46, 0.90, 0.28, 88.0, 0.34),
        hue: 0.285,
        keywords: &["folk", "acoustic", "singer-songwriter", "country", "bluegrass", "americana", "fingerstyle", "celtic", "traditional", "roots", "indie folk", "contemporary folk"],
    },
    GenreDef {
        id: "lofi",
        name: "Lo-fi",
        tagline: "Soft static, slow rain",
        description: "Dusty drums, tape warmth and unhurried chords. A quiet moon for studying, working and winding down.",
        profile: Vibe::new(0.30, 0.50, 0.38, 0.36, 84.0, 0.50),
        hue: 0.435,
        keywords: &["lo-fi", "lofi", "chillhop", "downtempo", "trip hop", "trip-hop", "study beats", "chill beats", "jazztronica", "instrumental hip hop"],
    },
    GenreDef {
        id: "soundtrack",
        name: "Soundtrack",
        tagline: "Worlds made of sound",
        description: "Scores for imagined places. Sweeping themes, slow builds and the feeling of a story opening.",
        profile: Vibe::new(0.52, 0.43, 0.72, 0.64, 100.0, 0.35),
        hue: 0.59,
        keywords: &["soundtrack", "score", "film", "game", "video game", "cinematic", "epic", "trailer", "anime", "musical", "show tunes", "ot soundtrack", "library"],
    },
    GenreDef {
        id: "latin",
        name: "Latin",
        tagline: "Heat with a heartbeat",
        description: "Clave, nylon strings and percussion that pulls everyone toward the middle of the floor.",
        profile: Vibe::new(0.78, 0.82, 0.52, 0.62, 102.0, 0.82),
        hue: 0.045,
        keywords: &["latin", "reggaeton", "salsa", "cumbia", "bachata", "merengue", "flamenco", "afrobeat", "afrobeats", "samba", "mpb", "tropical", "corrido", "tejano", "música"],
    },
    GenreDef {
        id: "metal",
        name: "Metal",
        tagline: "Furnaces at the rim",
        description: "Distortion, precision and drama on the heaviest edge of the map. Best visited with the volume up.",
        profile: Vibe::new(0.95, 0.30, 0.46, 0.92, 150.0, 0.40),
        hue: 0.765,
        keywords: &["metal", "metalcore", "deathcore", "death metal", "black metal", "doom", "djent", "hardcore", "screamo", "post-hardcore", "sludge", "thrash", "heavy metal", "progressive metal"],
    },
    GenreDef {
        id: "eclectic",
        name: "Eclectic",
        tagline: "Between every orbit",
        description: "The crossing point for genres that do not fit one neighbourhood. A little of everything.",
        profile: Vibe::new(0.55, 0.55, 0.55, 0.55, 108.0, 0.55),
        hue: 0.17,
        keywords: &[],
    },
];

pub fn genre_def(id: &str) -> &'static GenreDef {
    GENRE_DEFS
        .iter()
        .find(|g| g.id == id)
        .unwrap_or(&GENRE_DEFS[GENRE_DEFS.len() - 1])
}

pub fn genre_defs() -> Vec<Genre> {
    GENRE_DEFS
        .iter()
        .map(|d| Genre {
            id: d.id.to_string(),
            name: d.name.to_string(),
            tagline: d.tagline.to_string(),
            description: d.description.to_string(),
            profile: d.profile,
            hue: d.hue,
        })
        .collect()
}

/// Map a raw Spotify genre tag to one of our canonical galaxies.
///
/// Keywords are checked with word-ish containment; more specific keywords come
/// before broad ones inside each list, and Metal / Soundtrack / Classical are
/// checked before Rock because "metal" and "rock" often co-occur.
pub fn canonical_genre(raw: &str) -> &'static str {
    let raw = raw.to_lowercase();
    let order = [
        "metal",
        "classical",
        "soundtrack",
        "hiphop",
        "rnb",
        "jazz",
        "latin",
        "folk",
        "ambient",
        "lofi",
        "electronic",
        "indie",
        "rock",
        "pop",
        "eclectic",
    ];
    for id in order {
        let def = genre_def(id);
        for keyword in def.keywords {
            if raw.contains(keyword) {
                return def.id;
            }
        }
    }
    "eclectic"
}

/// Convert an artist's genre list into a primary galaxy.
pub fn canonical_genre_from_list(genres: &[String]) -> String {
    for raw in genres {
        let hit = canonical_genre(raw);
        if hit != "eclectic" {
            return hit.to_string();
        }
    }
    "eclectic".to_string()
}

#[inline]
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let i = h.floor() as i32;
    let f = h - h.floor();
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    match i.rem_euclid(6) {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

/// Galaxy identity colour, independent of the UI palette.
pub fn genre_color(genre_id: &str) -> [f32; 3] {
    let def = genre_def(genre_id);
    hsv_to_rgb(def.hue, 0.56, 1.0)
}

/// Colour for planets, moons and artist labels. In `Mood` mode hue follows
/// valence (blue → green → amber) and saturation/value follow energy and
/// organicness, with a small genre tint so every object still belongs to its
/// neighbourhood. In `Genre` mode the galaxy hue dominates.
pub fn mood_color(vibe: &Vibe, genre_id: &str, mode: ColorMode) -> [f32; 3] {
    let def = genre_def(genre_id);
    let e = vibe.energy.clamp(0.0, 1.0);
    let v = vibe.valence.clamp(0.0, 1.0);
    let o = vibe.organic.clamp(0.0, 1.0);
    match mode {
        ColorMode::Mood => {
            // Melancholy is deep blue-violet; bright is sun gold.
            let mood_hue = 0.68 - 0.62 * v.powf(0.9) + (e - 0.5) * 0.035;
            let mut mixed_hue = mood_hue * 0.82 + def.hue * 0.18;
            // Keep hue in a readable jewel-tone range rather than pure red/green.
            if mixed_hue > 1.0 {
                mixed_hue -= 1.0;
            }
            let sat = (0.34 + (1.0 - o) * 0.34 + e * 0.16).clamp(0.25, 0.86);
            let val = (0.58 + e * 0.42 + (v - 0.5) * 0.06).clamp(0.5, 1.0);
            hsv_to_rgb(mixed_hue, sat, val)
        }
        ColorMode::Genre => {
            let hue = def.hue + (v - 0.5) * 0.09 + (e - 0.5) * 0.015;
            let sat = (0.42 + e * 0.26 + (1.0 - o) * 0.10).clamp(0.3, 0.85);
            let val = (0.56 + e * 0.30 + v * 0.18).clamp(0.55, 1.0);
            hsv_to_rgb(hue.rem_euclid(1.0), sat, val)
        }
    }
}

/// A soft, readable colour for artist stars: warm starlight with a hint of the
/// galaxy hue. Hotter systems lean white-gold; calmer ones lean peach.
pub fn artist_star_color(genre_id: &str, vibe: &Vibe) -> [f32; 3] {
    let g = genre_color(genre_id);
    let warm = [1.0f32, 0.91, 0.78];
    let hot = [0.84f32, 0.93, 1.0];
    let base = [
        warm[0] + (hot[0] - warm[0]) * vibe.energy * 0.55,
        warm[1] + (hot[1] - warm[1]) * vibe.energy * 0.55,
        warm[2] + (hot[2] - warm[2]) * vibe.energy * 0.55,
    ];
    [
        (base[0] * 0.74 + g[0] * 0.26).clamp(0.0, 1.0) * 1.04,
        (base[1] * 0.74 + g[1] * 0.26).clamp(0.0, 1.0) * 1.04,
        (base[2] * 0.74 + g[2] * 0.26).clamp(0.0, 1.0) * 1.04,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_mapping_handles_common_tags() {
        assert_eq!(canonical_genre("deep house"), "electronic");
        assert_eq!(canonical_genre("neo soul"), "rnb");
        assert_eq!(canonical_genre("melodic death metal"), "metal");
        assert_eq!(canonical_genre("lo-fi jazzhop"), "jazz");
        assert_eq!(canonical_genre("study beats"), "lofi");
        assert_eq!(canonical_genre("reggaeton"), "latin");
        assert_eq!(canonical_genre("video game music"), "soundtrack");
        assert_eq!(canonical_genre("k-pop"), "pop");
        assert_eq!(canonical_genre("something unrecognised"), "eclectic");
    }

    #[test]
    fn all_genre_ids_are_unique() {
        let mut ids: Vec<_> = GENRE_DEFS.iter().map(|g| g.id).collect();
        let len = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), len);
        assert_eq!(len, 15);
    }

    #[test]
    fn colors_are_valid() {
        for def in GENRE_DEFS {
            let c = genre_color(def.id);
            assert!(c.iter().all(|v| (0.0..=1.05).contains(v)));
            let m = mood_color(&def.profile, def.id, ColorMode::Mood);
            assert!(m.iter().all(|v| (0.0..=1.0).contains(v)));
        }
    }
}
