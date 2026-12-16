use serde::{Deserialize, Serialize};

use crate::palette::PaletteId;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum LayoutStyle {
    /// Galaxies form from mood coordinates; artist systems follow spiral arms.
    Spiral,
    /// Galaxies sit on energy rings; systems sit on concentric orbits.
    Concentric,
    /// A looser drift field that still respects mood distances.
    Drift,
}

impl Default for LayoutStyle {
    fn default() -> Self {
        Self::Spiral
    }
}

impl LayoutStyle {
    pub const ALL: [LayoutStyle; 3] = [LayoutStyle::Spiral, LayoutStyle::Concentric, LayoutStyle::Drift];

    pub fn label(self) -> &'static str {
        match self {
            LayoutStyle::Spiral => "Spiral arms",
            LayoutStyle::Concentric => "Concentric rings",
            LayoutStyle::Drift => "Mood drift",
        }
    }

    pub fn blurb(self) -> &'static str {
        match self {
            LayoutStyle::Spiral => "Similar moods gather on two luminous arms.",
            LayoutStyle::Concentric => "Genres orbit by intensity; systems ring their stars.",
            LayoutStyle::Drift => "A softer field where valence and energy pull the map.",
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ColorMode {
    /// Colour comes from energy and feeling, tinted by the galaxy.
    Mood,
    /// Colour comes from the genre family.
    Genre,
}

impl Default for ColorMode {
    fn default() -> Self {
        Self::Mood
    }
}

impl ColorMode {
    pub const ALL: [ColorMode; 2] = [ColorMode::Mood, ColorMode::Genre];

    pub fn label(self) -> &'static str {
        match self {
            ColorMode::Mood => "By feeling",
            ColorMode::Genre => "By genre",
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum LabelDensity {
    Minimal,
    Balanced,
    Dense,
}

impl Default for LabelDensity {
    fn default() -> Self {
        Self::Balanced
    }
}

impl LabelDensity {
    pub const ALL: [LabelDensity; 3] = [LabelDensity::Minimal, LabelDensity::Balanced, LabelDensity::Dense];

    pub fn label(self) -> &'static str {
        match self {
            LabelDensity::Minimal => "Minimal",
            LabelDensity::Balanced => "Balanced",
            LabelDensity::Dense => "Dense",
        }
    }
}

/// Everything that changes how the universe looks, sounds and moves.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct VisualSettings {
    pub layout: LayoutStyle,
    pub palette: PaletteId,
    pub color_mode: ColorMode,
    /// Multiplier for distances between galaxies and systems, `0.75..=1.35`.
    pub spacing: f32,
    /// Nebula opacity and puff count, `0.0..=1.5`.
    pub nebula: f32,
    /// Extra bloom, `0.3..=1.8`.
    pub glow: f32,
    /// Star field density, `0.25..=1.5`.
    pub star_density: f32,
    pub orbits: bool,
    pub constellations: bool,
    pub labels: LabelDensity,
    /// How strongly audio drives the scene, `0.0..=1.5`.
    pub reactivity: f32,
    pub bloom: f32,
    /// Internal 3D render scale, `0.6..=1.0`.
    pub render_scale: f32,
    /// Orbit and free-flight camera speed multiplier, `0.4..=2.0`.
    pub camera_sensitivity: f32,
    /// Cinematic tour speed, `0.5..=1.8`.
    pub cinematic_pace: f32,
    pub grain: bool,
    pub auto_tour: bool,
}

impl Default for VisualSettings {
    fn default() -> Self {
        Self {
            layout: LayoutStyle::Spiral,
            palette: PaletteId::Observatory,
            color_mode: ColorMode::Mood,
            spacing: 1.0,
            nebula: 0.88,
            glow: 1.0,
            star_density: 1.0,
            orbits: true,
            constellations: true,
            labels: LabelDensity::Balanced,
            reactivity: 0.9,
            bloom: 0.9,
            render_scale: 0.9,
            camera_sensitivity: 1.0,
            cinematic_pace: 1.0,
            grain: true,
            auto_tour: false,
        }
    }
}

/// Non-secret application preferences. OAuth tokens never live here.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppSettings {
    pub visual: VisualSettings,
    /// Spotify Developer Dashboard Client ID. Not a secret; PKCE has no client secret.
    pub spotify_client_id: String,
    /// Must match the redirect URI registered in the Spotify dashboard.
    pub spotify_redirect_port: u16,
    /// Local Soloist WebSocket endpoint, e.g. `ws://127.0.0.1:9090`.
    pub soloist_ws_url: String,
    /// Optional path to `soloist.exe` for one-click local playback.
    pub soloist_path: String,
    pub soloist_device_name: String,
    /// Play the built-in generative soundscape while in demo mode.
    pub ambient_audio: bool,
    pub cinematic_idle: bool,
    /// Show object labels before hover.
    pub seeing_hints: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            visual: VisualSettings::default(),
            spotify_client_id: String::new(),
            spotify_redirect_port: 8888,
            soloist_ws_url: "ws://127.0.0.1:9090".into(),
            soloist_path: String::new(),
            soloist_device_name: "Music Galaxy".into(),
            ambient_audio: true,
            cinematic_idle: true,
            seeing_hints: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_are_in_range() {
        let s = VisualSettings::default();
        assert!((0.0..=1.5).contains(&s.nebula));
        assert!((0.6..=1.0).contains(&s.render_scale));
        assert!(s.orbits);
    }

    #[test]
    fn missing_fields_take_defaults() {
        let parsed: AppSettings = serde_json::from_str(r#"{"ambient_audio":false}"#).unwrap();
        assert!(!parsed.ambient_audio);
        assert_eq!(parsed.visual.layout, LayoutStyle::Spiral);
        assert_eq!(parsed.spotify_redirect_port, 8888);
    }
}
