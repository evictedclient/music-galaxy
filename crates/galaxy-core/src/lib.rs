//! Core of Music Galaxy: the music library model, taste and similarity math,
//! deterministic universe layout, constellations, discovery, camera and settings.
//!
//! This crate has no I/O and no UI. It is shared by the renderer, the Spotify
//! integration, persistence and the desktop app.

pub mod camera;
pub mod constellations;
pub mod demo;
pub mod discovery;
pub mod genres;
pub mod history;
pub mod layout;
pub mod model;
pub mod palette;
pub mod rng;
pub mod settings;
pub mod vibe;

pub use camera::{CameraFrame, OrbitCamera};
pub use constellations::{
    build_constellations, constellation_segments, Constellation, ConstellationKind,
};
pub use discovery::{
    build_discovery, search_library, similar_artists_to, similar_tracks_to, DiscoveryItem,
    DiscoveryKind, DiscoverySet, SearchHit, SearchKind,
};
pub use genres::{canonical_genre, genre_color, genre_def, genre_defs, mood_color, GENRE_DEFS};
pub use history::{capture_snapshot, month_key, upsert_snapshot};
pub use layout::{LayoutNode, LayoutOrbit, NodeKind, UniverseLayout};
pub use model::{
    Album, Artist, Genre, Library, LibrarySource, LibraryStats, PlayEvent, Playlist,
    PlaylistOrigin, TasteSnapshot, Track,
};
pub use palette::{palette, palette_ids, PaletteId, PaletteSpec};
pub use rng::{hash01, str_seed, Rng};
pub use settings::{AppSettings, ColorMode, LabelDensity, LayoutStyle, VisualSettings};
pub use vibe::Vibe;
