use std::f32::consts::TAU;

use crate::{AudioFrame, SPECTRUM_BANDS};

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn hash01(seed: u64, salt: u64) -> f32 {
    let h = splitmix64(seed ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    ((h >> 40) as f32) / ((1u32 << 24) as f32)
}

fn frac(x: f32) -> f32 {
    x - x.floor()
}

/// Deterministic, stateless "pulse sync" frame for Spotify playback when the
/// raw audio cannot be tapped (Soloist plays through its own engine).
///
/// The kick decays from every beat, snares land on alternating beats, hi-hats
/// land on eighth notes, and a slowly moving pad + eighth-note arpeggio fill the
/// spectrum. All phases derive from `position_s`, so repeated calls with the
/// same position and seed give the same frame; callers advance `position_s`
/// from their playback clock. A paused frame is silent (all bands and meters
/// zero) while keeping the tempo estimate.
///
/// `position_s` is clamped to `>= 0`; invalid values fall back safely. `dt` is
/// accepted for interface symmetry with an analyser-driven loop; because this
/// model is stateless, it does not integrate over `dt`.
pub fn reactive_frame_from_playback(
    playing: bool,
    position_s: f32,
    bpm: f32,
    energy: f32,
    seed: u64,
    dt: f32,
) -> AudioFrame {
    let _ = dt;
    let bpm_eff = if bpm.is_finite() && (40.0..=220.0).contains(&bpm) {
        bpm
    } else {
        96.0
    };
    let energy = if energy.is_finite() {
        energy.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let pos = if position_s.is_finite() {
        position_s.max(0.0)
    } else {
        0.0
    };

    if !playing {
        return AudioFrame {
            bpm: bpm_eff,
            ..AudioFrame::default()
        };
    }

    let beat = pos * bpm_eff / 60.0;
    let beat_floor = beat.floor();
    let beat_idx = beat_floor as i64;
    let beat_frac = beat - beat_floor;
    let eighth_frac = frac(beat * 2.0);
    let step_idx = (beat * 2.0).floor() as i64;
    let bar_idx = beat_idx.div_euclid(4);

    // Percussion envelopes.
    let kick_env = (-beat_frac * 7.0).exp();
    let kick_accent = if beat_idx.rem_euclid(4) == 0 {
        1.0
    } else if beat_idx.rem_euclid(2) == 0 {
        0.88
    } else {
        0.78
    };
    let kick = (kick_env * kick_accent * (0.76 + 0.24 * energy)).clamp(0.0, 1.0);
    let snare_env = if beat_idx.rem_euclid(2) == 1 {
        (-beat_frac * 12.0).exp()
    } else {
        0.0
    };
    let hat_env = (-eighth_frac * 17.0).exp();
    let arp_env = (-eighth_frac * 5.2).exp();

    // Arpeggio note centre for this eighth-note step.
    let arp_step_seed = seed
        .wrapping_add((step_idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15))
        .wrapping_add((bar_idx as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9));
    let arp_centre = 0.34 + 0.44 * hash01(arp_step_seed, 17);

    let pad_speed = 0.33 + 0.24 * energy;
    let base_floor = 0.05 + 0.03 * energy;

    let mut bands = [0.0f32; SPECTRUM_BANDS];
    for (i, slot) in bands.iter_mut().enumerate() {
        let x = i as f32 / (SPECTRUM_BANDS - 1) as f32; // 0 = low, 1 = high
        let h1 = hash01(seed, i as u64 + 1);
        let h2 = hash01(seed, i as u64 + 101);
        let h3 = hash01(seed, i as u64 + 201);

        // Sub/bass: strongest in the lowest bands and driven by the kick.
        let low_w = (-x * 8.5).exp();
        let bass_part = low_w * (0.24 + 0.22 * energy + 0.72 * kick);

        // Warm pad: a slow bell curve around the lower mids.
        let pad_lfo =
            0.5 + 0.5 * (pos * (pad_speed + 0.21 * h1) + TAU * h2 + bar_idx as f32 * 0.35).sin();
        let pad_curve = (-((x - 0.40) / 0.20).powi(2)).exp();
        let pad_part = pad_curve * pad_lfo * (0.16 + 0.30 * energy);

        // Plucked arp: a narrow moving peak on each eighth note.
        let arp_curve = (-((x - arp_centre) / 0.065).powi(2)).exp();
        let arp_part = arp_curve * arp_env * (0.20 + 0.36 * energy) * (0.65 + 0.35 * h3);

        // Snare body and noise around the upper mids.
        let snare_curve = (-((x - 0.62) / 0.23).powi(2)).exp();
        let snare_part = snare_curve * snare_env * (0.10 + 0.20 * energy);

        // Hats: brighter toward the top bands.
        let hat_weight = x.powf(1.8);
        let hat_part = hat_weight * hat_env * (0.10 + 0.20 * energy) * (0.55 + 0.45 * h2);

        // Quiet airy shimmer so high bands always breathe a little.
        let air_part = 0.035
            * x.powf(1.4)
            * (0.5 + 0.5 * (pos * (0.9 + 0.8 * h1) + TAU * h3).sin())
            * (0.6 + 0.4 * energy);

        let value = base_floor + bass_part + pad_part + arp_part + snare_part + hat_part + air_part;
        *slot = value.clamp(0.0, 1.0);
    }

    let mean = bands.iter().sum::<f32>() / SPECTRUM_BANDS as f32;
    let rms = (mean * (0.78 + 0.22 * kick)).clamp(0.0, 1.0);
    let bass = (bands[0] + bands[1] + bands[2]) / 3.0;
    let mid = bands[9..20].iter().sum::<f32>() / 11.0;
    let treble = bands[23..32].iter().sum::<f32>() / 9.0;
    let onset = (0.55 * hat_env + 0.35 * arp_env + 0.35 * kick_env)
        * (0.35 + 0.65 * energy)
        * (0.7 + 0.3 * hash01(seed, 999));

    AudioFrame {
        bands,
        rms,
        bass: bass.clamp(0.0, 1.0),
        mid: mid.clamp(0.0, 1.0),
        treble: treble.clamp(0.0, 1.0),
        beat: kick,
        onset: onset.clamp(0.0, 1.0),
        bpm: bpm_eff,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_frames_are_silent_but_keep_tempo() {
        let f = reactive_frame_from_playback(false, 12.0, 120.0, 0.8, 42, 1.0 / 60.0);
        assert_eq!(f.bands, [0.0; SPECTRUM_BANDS]);
        assert_eq!(f.rms, 0.0);
        assert_eq!(f.beat, 0.0);
        assert_eq!(f.bpm, 120.0);
    }

    #[test]
    fn bad_parameters_are_sanitised() {
        let f = reactive_frame_from_playback(true, f32::NAN, 0.0, 9.0, 1, f32::NAN);
        assert!(f
            .bands
            .iter()
            .all(|v| v.is_finite() && (0.0..=1.0).contains(v)));
        assert!(f.rms.is_finite() && f.rms > 0.0);
        assert_eq!(f.bpm, 96.0);
    }

    #[test]
    fn deterministic_for_same_inputs_and_distinct_for_seeds() {
        let args = (true, 7.31, 104.0, 0.6, 99u64, 1.0 / 60.0);
        let a = reactive_frame_from_playback(args.0, args.1, args.2, args.3, args.4, args.5);
        let b = reactive_frame_from_playback(args.0, args.1, args.2, args.3, args.4, args.5);
        assert_eq!(a, b);
        let c = reactive_frame_from_playback(true, 7.31, 104.0, 0.6, 100, 1.0 / 60.0);
        assert_ne!(a.bands, c.bands);
    }

    #[test]
    fn kick_phase_drives_the_beat_pulse() {
        // 120 BPM: beats fall every 0.5 s. Sample just after beat 2 and off-beat.
        let bpm = 120.0f32;
        let on_beat = reactive_frame_from_playback(true, 2.0 * 0.5 + 0.02, bpm, 0.7, 7, 1.0 / 60.0);
        let off_beat =
            reactive_frame_from_playback(true, 2.0 * 0.5 + 0.27, bpm, 0.7, 7, 1.0 / 60.0);
        assert!(on_beat.beat > 0.55, "on-beat pulse {}", on_beat.beat);
        assert!(off_beat.beat < 0.25, "off-beat pulse {}", off_beat.beat);
        assert!(on_beat.beat - off_beat.beat > 0.4);
        // Low bands carry the kick.
        assert!(on_beat.bands[0] > off_beat.bands[0]);
        assert_eq!(on_beat.bpm, bpm);
    }
}
