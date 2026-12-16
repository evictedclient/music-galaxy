//! Audio analysis and the built-in Music Galaxy soundscape.
//!
//! Three pieces work together:
//!
//! * [`Analyzer`] turns mono PCM into a smoothed [`AudioFrame`]: 32 log-spaced
//!   spectrum bands, RMS, bass/mid/treble energy, onset strength, beat pulses
//!   and an estimated BPM.
//! * [`DemoSynth`] is a small generative ambient instrument (pads, sub bass,
//!   plucked arpeggio with delay, soft kick and airy noise). [`DemoAudioEngine`]
//!   plays it through `cpal` with a virtual-clock fallback when no output
//!   device exists.
//! * [`reactive_frame_from_playback`] produces a stateless pulse/spectrum model
//!   locked to BPM and playback position for Spotify tracks played through
//!   Soloist, where the raw PCM is not available inside this process.
//!
//! Nothing in this crate logs or stores secrets, and the audio callback path
//! performs no heap allocation.

mod analyzer;
mod engine;
mod reactive;
mod synth;

pub use analyzer::Analyzer;
pub use engine::DemoAudioEngine;
pub use reactive::reactive_frame_from_playback;
pub use synth::DemoSynth;

/// Number of log-spaced spectrum bands in every [`AudioFrame`].
pub const SPECTRUM_BANDS: usize = 32;

/// One analysed audio snapshot. Every value is finite and clamped to `0..=1`
/// except `bpm`, which is in beats per minute.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioFrame {
    /// Log-spaced spectrum from low (index 0) to high (index 31).
    pub bands: [f32; SPECTRUM_BANDS],
    pub rms: f32,
    pub bass: f32,
    pub mid: f32,
    pub treble: f32,
    /// Decaying beat pulse, `1.0` on a detected beat.
    pub beat: f32,
    /// Positive spectral flux (onset strength).
    pub onset: f32,
    /// Estimated tempo. `0.0` only in an empty default frame.
    pub bpm: f32,
}

impl Default for AudioFrame {
    fn default() -> Self {
        Self {
            bands: [0.0; SPECTRUM_BANDS],
            rms: 0.0,
            bass: 0.0,
            mid: 0.0,
            treble: 0.0,
            beat: 0.0,
            onset: 0.0,
            bpm: 0.0,
        }
    }
}

impl AudioFrame {
    pub fn silence() -> Self {
        Self::default()
    }

    /// Move this frame toward `other`. `attack` and `release` are interpolation
    /// coefficients in `0..=1` used when `other` is respectively higher or lower.
    /// BPM follows `other` with the average of the two coefficients when it is
    /// present (`> 0`).
    pub fn smoothed_toward(&self, other: &AudioFrame, attack: f32, release: f32) -> AudioFrame {
        let attack = attack.clamp(0.0, 1.0);
        let release = release.clamp(0.0, 1.0);
        let mut out = *self;
        for i in 0..SPECTRUM_BANDS {
            let from = self.bands[i];
            let to = other.bands[i];
            let k = if to > from { attack } else { release };
            out.bands[i] = from + (to - from) * k;
        }
        let step = |from: f32, to: f32| -> f32 {
            let k = if to > from { attack } else { release };
            from + (to - from) * k
        };
        out.rms = step(self.rms, other.rms);
        out.bass = step(self.bass, other.bass);
        out.mid = step(self.mid, other.mid);
        out.treble = step(self.treble, other.treble);
        out.beat = step(self.beat, other.beat);
        out.onset = step(self.onset, other.onset);
        if other.bpm > 0.0 {
            let kb = ((attack + release) * 0.5).clamp(0.0, 1.0);
            out.bpm = if self.bpm > 0.0 {
                self.bpm + (other.bpm - self.bpm) * kb
            } else {
                other.bpm
            };
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_and_silence_frames_are_empty() {
        let f = AudioFrame::silence();
        assert_eq!(f, AudioFrame::default());
        assert_eq!(f.bands, [0.0; SPECTRUM_BANDS]);
        assert_eq!(f.bpm, 0.0);
    }

    #[test]
    fn smoothing_uses_attack_and_release_coefficients() {
        let a = AudioFrame::silence();
        let mut b = AudioFrame::default();
        b.bands[0] = 1.0;
        b.rms = 1.0;
        b.bpm = 90.0;
        let up = a.smoothed_toward(&b, 0.5, 0.1);
        assert!((up.bands[0] - 0.5).abs() < 1e-6);
        assert!((up.rms - 0.5).abs() < 1e-6);
        assert!((up.bpm - 90.0).abs() < 1e-6);
        let down = up.smoothed_toward(&a, 0.5, 0.25);
        assert!((down.bands[0] - 0.375).abs() < 1e-6);
        assert!((down.rms - 0.375).abs() < 1e-6);
        // A zero BPM target must not erase an established tempo.
        assert!((down.bpm - 90.0).abs() < 1e-6);
    }
}
