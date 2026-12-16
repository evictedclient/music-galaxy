use serde::{Deserialize, Serialize};

use crate::rng::{hash01, str_seed};

/// A small, explainable "vibe" vector.
///
/// Spotify stopped serving audio features to new apps in November 2024. For
/// Spotify tracks these values are inferred from genre tags, release era,
/// popularity (when present) and the user's listening signals. For the demo
/// observatory they are authored per genre and jittered per track.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Vibe {
    /// Calm `0.0` to intense `1.0`.
    pub energy: f32,
    /// Melancholy `0.0` to euphoric `1.0`.
    pub valence: f32,
    /// Synthetic `0.0` to acoustic / organic `1.0`.
    pub organic: f32,
    /// Sparse `0.0` to dense / busy `1.0`.
    pub density: f32,
    /// Estimated tempo in beats per minute.
    pub tempo: f32,
    /// Gentle `0.0` to danceable `1.0`.
    pub dance: f32,
}

impl Default for Vibe {
    fn default() -> Self {
        Self::new(0.5, 0.5, 0.5, 0.5, 110.0, 0.5)
    }
}

impl Vibe {
    pub const fn new(
        energy: f32,
        valence: f32,
        organic: f32,
        density: f32,
        tempo: f32,
        dance: f32,
    ) -> Self {
        Self {
            energy,
            valence,
            organic,
            density,
            tempo,
            dance,
        }
    }

    pub fn normalized(&self) -> [f32; 6] {
        [
            self.energy.clamp(0.0, 1.0),
            self.valence.clamp(0.0, 1.0),
            self.organic.clamp(0.0, 1.0),
            self.density.clamp(0.0, 1.0),
            ((self.tempo.clamp(40.0, 200.0) - 40.0) / 160.0).clamp(0.0, 1.0),
            self.dance.clamp(0.0, 1.0),
        ]
    }

    pub fn clamped(&self) -> Self {
        Self {
            energy: self.energy.clamp(0.0, 1.0),
            valence: self.valence.clamp(0.0, 1.0),
            organic: self.organic.clamp(0.0, 1.0),
            density: self.density.clamp(0.0, 1.0),
            tempo: self.tempo.clamp(40.0, 200.0),
            dance: self.dance.clamp(0.0, 1.0),
        }
    }

    /// Weighted distance in roughly `[0, 1]`. Energy and valence matter most;
    /// tempo is normalised because BPM has a wider numeric range.
    pub fn weighted_distance(&self, other: &Vibe) -> f32 {
        const WEIGHTS: [f32; 6] = [1.25, 1.1, 0.9, 0.75, 0.6, 0.7];
        let a = self.normalized();
        let b = other.normalized();
        let mut sum = 0.0;
        let mut total = 0.0;
        for i in 0..6 {
            let d = a[i] - b[i];
            sum += d * d * WEIGHTS[i];
            total += WEIGHTS[i];
        }
        (sum / total).sqrt().clamp(0.0, 1.0)
    }

    pub fn similarity(&self, other: &Vibe) -> f32 {
        1.0 - self.weighted_distance(other)
    }

    pub fn lerp(&self, other: &Vibe, t: f32) -> Vibe {
        let t = t.clamp(0.0, 1.0);
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Vibe {
            energy: mix(self.energy, other.energy),
            valence: mix(self.valence, other.valence),
            organic: mix(self.organic, other.organic),
            density: mix(self.density, other.density),
            tempo: mix(self.tempo, other.tempo),
            dance: mix(self.dance, other.dance),
        }
    }

    /// Deterministic small shift around a base profile. `spread` controls how
    /// far a track can stray from its genre/album centre.
    pub fn shifted(&self, seed: u64, spread: f32) -> Vibe {
        let j = |salt: u64| (hash01(seed, salt) * 2.0 - 1.0) * spread;
        let energy = (self.energy + j(1)).clamp(0.0, 1.0);
        let valence = (self.valence + j(2)).clamp(0.0, 1.0);
        let organic = (self.organic + j(3)).clamp(0.0, 1.0);
        let density = (self.density + j(4)).clamp(0.0, 1.0);
        let tempo = (self.tempo * (1.0 + j(5) * 0.12) + (energy - self.energy) * 22.0)
            .clamp(45.0, 195.0);
        let dance = (self.dance + j(6) + (energy - self.energy) * 0.25).clamp(0.0, 1.0);
        Vibe {
            energy,
            valence,
            organic,
            density,
            tempo,
            dance,
        }
    }

    /// A readable two-word description used in dossiers and discovery reasons.
    pub fn mood_words(&self) -> (&'static str, &'static str) {
        let energy = match self.energy {
            e if e < 0.32 => "Hushed",
            e if e < 0.55 => "Easygoing",
            e if e < 0.78 => "Luminous",
            _ => "Electric",
        };
        let valence = match self.valence {
            v if v < 0.34 => "melancholy",
            v if v < 0.5 => "reflective",
            v if v < 0.68 => "warm",
            _ => "euphoric",
        };
        (energy, valence)
    }
}

/// Distance between two seed strings, for stable per-track jitter.
pub fn seeded_vibe(base: Vibe, id: &str, spread: f32) -> Vibe {
    base.shifted(str_seed(id), spread)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_vibes_are_identical() {
        let v = Vibe::new(0.7, 0.4, 0.2, 0.8, 120.0, 0.6);
        assert_eq!(v.similarity(&v), 1.0);
    }

    #[test]
    fn close_vibes_beat_far_vibes() {
        let base = Vibe::new(0.8, 0.7, 0.2, 0.7, 124.0, 0.8);
        let near = Vibe::new(0.78, 0.66, 0.25, 0.72, 120.0, 0.76);
        let far = Vibe::new(0.2, 0.25, 0.9, 0.3, 70.0, 0.2);
        assert!(base.similarity(&near) > base.similarity(&far));
        assert!(base.similarity(&far) < 0.6);
    }

    #[test]
    fn shifting_is_deterministic_and_clamped() {
        let base = Vibe::new(0.95, 0.05, 0.5, 0.5, 180.0, 0.9);
        let a = base.shifted(123, 0.15);
        let b = base.shifted(123, 0.15);
        assert_eq!(a, b);
        assert!((0.0..=1.0).contains(&a.energy));
        assert!((0.0..=1.0).contains(&a.valence));
        assert!((45.0..=195.0).contains(&a.tempo));
    }
}
