use std::f32::consts::TAU;

use crate::{Analyzer, AudioFrame};

const PAD_NOTES: usize = 6;
/// Chord voicings as semitone offsets from the current root (A2 when the root
/// shift is zero). Together they form a slow Am9 – Fmaj9 – Cmaj9 – G6/9 colour.
const CHORDS: [[i32; PAD_NOTES]; 4] = [
    [0, 7, 12, 15, 19, 26],
    [-4, 3, 7, 12, 14, 19],
    [3, 10, 14, 17, 19, 24],
    [-2, 5, 12, 14, 19, 24],
];
const PROGRESSIONS: [[usize; 4]; 3] = [[0, 1, 2, 3], [0, 2, 1, 3], [0, 3, 1, 2]];
const ARP_PATTERNS: [[usize; 8]; 4] = [
    [0, 2, 4, 3, 1, 4, 2, 5],
    [0, 3, 2, 4, 1, 5, 3, 4],
    [0, 2, 3, 1, 4, 2, 5, 1],
    [0, 4, 2, 3, 5, 1, 4, 2],
];
const ROOT_SHIFTS: [i32; 7] = [0, 2, -2, 3, -4, 5, -1];

const BEATS_PER_CHORD: f32 = 8.0;
const PAD_ATTACK_SECS: f32 = 2.2;
const PAD_RELEASE_SECS: f32 = 2.8;
const PAD_GAIN: f32 = 0.048;
const ARP_GAIN: f32 = 0.125;
const MASTER_GAIN: f32 = 0.62;
/// Pad oscillators are detuned by about ±5.5 cents for a slow chorus.
const DETUNE_UP: f32 = 1.003_18;
const DETUNE_DOWN: f32 = 0.996_83;

fn midi_hz(midi: f32) -> f32 {
    440.0 * 2.0f32.powf((midi - 69.0) / 12.0)
}

#[derive(Clone)]
struct PadBank {
    phases: [[f32; 2]; PAD_NOTES],
    inc: [[f32; 2]; PAD_NOTES],
    gain: f32,
    rising: bool,
}

impl PadBank {
    fn new() -> Self {
        Self {
            phases: [[0.0; 2]; PAD_NOTES],
            inc: [[0.0; 2]; PAD_NOTES],
            gain: 0.0,
            rising: false,
        }
    }
}

fn xorshift_noise(state: &mut u32) -> f32 {
    let mut x = *state;
    if x == 0 {
        x = 0x9E37_79B9;
    }
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    (x as f32 / u32::MAX as f32) * 2.0 - 1.0
}

fn delay_read(buf: &[f32], write: usize, delay: f32) -> f32 {
    let len = buf.len();
    if len == 0 {
        return 0.0;
    }
    let delay = delay.clamp(1.0, len as f32 - 2.0);
    let len_f = len as f32;
    let rp = (write as f32 - delay).rem_euclid(len_f);
    let base = rp.floor();
    let i0 = (base as usize) % len;
    let i1 = (i0 + 1) % len;
    let frac = rp - base;
    buf[i0] * (1.0 - frac) + buf[i1] * frac
}

/// A generative ambient instrument for the offline observatory.
///
/// The sound is built from four layers:
///
/// * slowly cross-fading pad chords with detuned, gently chorused voices;
/// * a sub + fundamental bass following the chord root;
/// * a plucked arpeggio running through a stereo feedback delay;
/// * a soft sine kick on each beat and a filtered-noise "air" swell every
///   sixteen beats.
///
/// `seed` selects the key (within a small, comfortable range), the chord
/// progression variant and rotation, the arpeggio pattern and the impulse
/// noise states, so every demo observatory has its own night tone.
///
/// `fill` never allocates: all buffers and delay lines are created in `new`.
pub struct DemoSynth {
    sample_rate: u32,
    sr: f32,
    dt: f32,
    seed: u64,

    root_midi: i32,
    progression: [usize; 4],
    initial_slot: usize,
    arp_pattern: [usize; 8],

    energy: f32,
    target_energy: f32,
    valence: f32,
    target_valence: f32,
    bpm: f32,
    target_bpm: f32,

    beat_pos: f32,
    last_beat_number: u64,
    last_chord_abs: u64,
    last_arp_step: i64,
    arp_step_counter: u64,

    current_voicing: [i32; PAD_NOTES],
    banks: [PadBank; 2],
    active_bank: usize,

    sub_phase: f32,
    bass_phase: f32,
    sub_inc: f32,
    bass_inc: f32,

    kick_env: f32,
    kick_age: f32,
    kick_phase: f32,
    kick_accent: f32,

    arp_env: f32,
    arp_phase: f32,
    arp_inc: f32,
    arp_pan: f32,

    delay_l: Vec<f32>,
    delay_r: Vec<f32>,
    delay_write: usize,
    delay_offset: f32,

    noise_l: u32,
    noise_r: u32,
    lp1_l: f32,
    lp1_r: f32,
    lp2_l: f32,
    lp2_r: f32,
    pad_h2: f32,
}

impl DemoSynth {
    pub fn new(sample_rate: u32, seed: u64) -> Self {
        let sample_rate = sample_rate.clamp(8_000, 192_000);
        let sr = sample_rate as f32;
        let root_midi = 45 + ROOT_SHIFTS[(seed as usize) % ROOT_SHIFTS.len()];
        let progression = PROGRESSIONS[((seed >> 3) as usize) % PROGRESSIONS.len()];
        let initial_slot = ((seed >> 5) as usize) % 4;
        let arp_pattern = ARP_PATTERNS[((seed >> 7) as usize) % ARP_PATTERNS.len()];
        let bpm0 = 78.0 + ((seed >> 9) % 9) as f32 * 2.0; // 78..94 BPM
        let delay_len = ((sr * 2.2) as usize).max(2048);
        let delay_offset = (sr * 0.75 * 60.0 / bpm0).clamp(1.0, delay_len as f32 - 4.0);

        let mut synth = Self {
            sample_rate,
            sr,
            dt: 1.0 / sr,
            seed,
            root_midi,
            progression,
            initial_slot,
            arp_pattern,
            energy: 0.45,
            target_energy: 0.45,
            valence: 0.55,
            target_valence: 0.55,
            bpm: bpm0,
            target_bpm: bpm0,
            beat_pos: 0.0,
            last_beat_number: u64::MAX,
            last_chord_abs: 0,
            last_arp_step: i64::MIN,
            arp_step_counter: 0,
            current_voicing: CHORDS[progression[initial_slot]],
            banks: [PadBank::new(), PadBank::new()],
            active_bank: 0,
            sub_phase: 0.0,
            bass_phase: 0.0,
            sub_inc: 0.0,
            bass_inc: 0.0,
            kick_env: 0.0,
            kick_age: 1.0,
            kick_phase: 0.0,
            kick_accent: 1.0,
            arp_env: 0.0,
            arp_phase: 0.0,
            arp_inc: 0.0,
            arp_pan: 0.0,
            delay_l: vec![0.0; delay_len],
            delay_r: vec![0.0; delay_len],
            delay_write: 0,
            delay_offset,
            noise_l: ((seed as u32) ^ 0x9E37_79B9) | 1,
            noise_r: (((seed >> 32) as u32) ^ 0x85EB_CA6B) | 1,
            lp1_l: 0.0,
            lp1_r: 0.0,
            lp2_l: 0.0,
            lp2_r: 0.0,
            pad_h2: 0.18 + 0.30 * 0.55,
        };
        let first = progression[initial_slot];
        synth.fill_bank(0, CHORDS[first]);
        synth.banks[0].gain = 0.0;
        synth.banks[0].rising = true;
        synth.active_bank = 0;
        synth.update_bass_incs();
        synth
    }

    /// Adjust the mood. Values are clamped; `bpm` is limited to `48..=120` for
    /// the ambient character of the soundscape. Changes glide in smoothly.
    pub fn set_mood(&mut self, energy: f32, valence: f32, bpm: f32) {
        self.target_energy = if energy.is_finite() {
            energy.clamp(0.0, 1.0)
        } else {
            0.45
        };
        self.target_valence = if valence.is_finite() {
            valence.clamp(0.0, 1.0)
        } else {
            0.55
        };
        self.target_bpm = if bpm.is_finite() && bpm > 0.0 {
            bpm.clamp(48.0, 120.0)
        } else {
            84.0
        };
    }

    /// Append interleaved samples for `channels` channels. Real-time safe: no
    /// allocation, no locking and no panics on unusual channel counts.
    pub fn fill(&mut self, out: &mut [f32], channels: usize) {
        if channels == 0 || out.is_empty() {
            return;
        }
        for frame in out.chunks_mut(channels) {
            let (l, r) = self.next_stereo();
            if frame.len() == 1 {
                frame[0] = (l + r) * 0.5;
            } else {
                frame[0] = l;
                frame[1] = r;
                let centre = (l + r) * 0.5;
                for s in &mut frame[2..] {
                    *s = centre;
                }
            }
        }
    }

    /// Offline helper: render `frames` stereo frames, analyse them in chunks and
    /// return the resulting audio frame.
    pub fn render_frame(&mut self, frames: usize) -> AudioFrame {
        let frames = frames.max(1);
        let mut interleaved = vec![0.0f32; frames * 2];
        self.fill(&mut interleaved, 2);
        let mut mono = Vec::with_capacity(frames);
        for ch in interleaved.as_chunks::<2>().0 {
            mono.push((ch[0] + ch[1]) * 0.5);
        }
        let mut analyzer = Analyzer::new(self.sample_rate);
        let sr = self.sample_rate as f32;
        let chunk = 1024usize;
        let mut pos = 0usize;
        while pos < mono.len() {
            let end = (pos + chunk).min(mono.len());
            analyzer.analyze(&mono[pos..end], (end - pos) as f32 / sr);
            pos = end;
        }
        *analyzer.frame()
    }

    fn fill_bank(&mut self, bank_idx: usize, voicing: [i32; PAD_NOTES]) {
        let sr = self.sr;
        let root = self.root_midi;
        let bank = &mut self.banks[bank_idx];
        bank.phases = [[0.0; 2]; PAD_NOTES];
        bank.gain = 0.0;
        bank.rising = true;
        for (n, &offset) in voicing.iter().enumerate() {
            let f = midi_hz((root + offset) as f32);
            bank.inc[n][0] = TAU * f * DETUNE_UP / sr;
            bank.inc[n][1] = TAU * f * DETUNE_DOWN / sr;
        }
    }

    fn update_bass_incs(&mut self) {
        let low = self.root_midi + self.current_voicing[0];
        self.bass_inc = TAU * midi_hz(low as f32) / self.sr;
        self.sub_inc = TAU * midi_hz((low - 12) as f32) / self.sr;
    }

    fn start_next_chord(&mut self, chord_id: usize) {
        let voicing = CHORDS[chord_id];
        let new_bank = 1 - self.active_bank;
        self.fill_bank(new_bank, voicing);
        self.banks[self.active_bank].rising = false;
        self.active_bank = new_bank;
        self.current_voicing = voicing;
        self.update_bass_incs();
    }

    #[inline]
    fn next_stereo(&mut self) -> (f32, f32) {
        let dt = self.dt;
        let sr = self.sr;

        // ---- glide mood parameters ----
        let mood_k = 1.0 - (-dt * 1.3).exp();
        self.energy += (self.target_energy - self.energy) * mood_k;
        self.valence += (self.target_valence - self.valence) * mood_k;
        self.bpm += (self.target_bpm - self.bpm) * mood_k;
        self.energy = self.energy.clamp(0.0, 1.0);
        self.valence = self.valence.clamp(0.0, 1.0);
        self.bpm = self.bpm.clamp(48.0, 120.0);
        let energy = self.energy;
        let valence = self.valence;
        let bpm = self.bpm;
        self.pad_h2 = 0.18 + 0.30 * valence;

        // ---- musical clock ----
        self.beat_pos += bpm / 60.0 * dt;
        let beat_pos = self.beat_pos;

        // ---- chord changes every two bars ----
        let chord_abs = (beat_pos / BEATS_PER_CHORD) as u64;
        if chord_abs != self.last_chord_abs {
            self.last_chord_abs = chord_abs;
            let slot = (self.initial_slot + chord_abs as usize) % 4;
            let chord_id = self.progression[slot];
            self.start_next_chord(chord_id);
        }

        // ---- kick trigger on each beat ----
        let beat_num = beat_pos.floor() as u64;
        if beat_num != self.last_beat_number {
            self.last_beat_number = beat_num;
            self.kick_env = 1.0;
            self.kick_phase = 0.0;
            self.kick_age = 0.0;
            self.kick_accent = if (beat_num & 3) == 0 {
                1.0
            } else if (beat_num & 1) == 0 {
                0.88
            } else {
                0.68
            };
        }

        // ---- arpeggio trigger ----
        let arp_beats = if energy > 0.68 {
            0.5
        } else if energy > 0.36 {
            1.0
        } else {
            2.0
        };
        let arp_step = (beat_pos / arp_beats).floor() as i64;
        if arp_step != self.last_arp_step {
            self.last_arp_step = arp_step;
            let breathe = energy < 0.45 && (self.arp_step_counter + self.seed) % 5 == 3;
            self.arp_step_counter = self.arp_step_counter.wrapping_add(1);
            if !breathe {
                let pat_idx = arp_step.rem_euclid(8) as usize;
                let note_idx = self.arp_pattern[pat_idx].min(PAD_NOTES - 1);
                let midi = self.root_midi + self.current_voicing[note_idx] + 12;
                self.arp_inc = TAU * midi_hz(midi as f32) / sr;
                self.arp_phase = 0.0;
                self.arp_env = 1.0;
                self.arp_pan = if (pat_idx & 1) == 0 { -0.36 } else { 0.36 };
            }
        }

        // ---- kick voice (pitch-swept low sine) ----
        self.kick_age += dt;
        let kick_f = 43.0 + 60.0 * (-self.kick_age * 30.0).exp();
        self.kick_phase += TAU * kick_f * dt;
        if self.kick_phase >= TAU {
            self.kick_phase -= TAU;
        }
        let kick_amp = self.kick_env.powf(1.35) * self.kick_accent * (0.11 + 0.08 * energy);
        let kick = if self.kick_env > 0.0 {
            self.kick_phase.sin() * kick_amp
        } else {
            0.0
        };
        self.kick_env *= (-dt * 7.2).exp();
        if self.kick_env < 1e-5 {
            self.kick_env = 0.0;
        }

        // ---- plucked arpeggio voice ----
        self.arp_env *= (-dt * 3.0).exp();
        if self.arp_env < 1e-4 {
            self.arp_env = 0.0;
        }
        let mut arp_sample = 0.0f32;
        if self.arp_env > 0.0 {
            self.arp_phase += self.arp_inc;
            if self.arp_phase >= TAU {
                self.arp_phase -= TAU;
            }
            let p = self.arp_phase;
            let e = self.arp_env;
            arp_sample =
                (p.sin() + 0.30 * (2.0 * p).sin() * e + 0.10 * (3.0 * p).sin() * e) * e * e.sqrt();
        }
        let arp_gain = ARP_GAIN * (0.65 + 0.30 * energy + 0.15 * valence);
        let arp_l = arp_sample * arp_gain * (1.0 - self.arp_pan);
        let arp_r = arp_sample * arp_gain * (1.0 + self.arp_pan);

        // ---- stereo feedback delay ----
        let delay_target = (sr * 0.75 * 60.0 / bpm).clamp(1.0, self.delay_l.len() as f32 - 4.0);
        let delay_k = 1.0 - (-dt * 2.5).exp();
        self.delay_offset += (delay_target - self.delay_offset) * delay_k;
        let dl = delay_read(&self.delay_l, self.delay_write, self.delay_offset);
        let dr = delay_read(&self.delay_r, self.delay_write, self.delay_offset);
        let feedback = 0.38;
        self.delay_l[self.delay_write] = arp_l + dl * feedback;
        self.delay_r[self.delay_write] = arp_r + dr * feedback;
        self.delay_write += 1;
        if self.delay_write >= self.delay_l.len() {
            self.delay_write = 0;
        }
        let wet_l = dl * 0.55;
        let wet_r = dr * 0.55;

        // ---- pad banks (old chord fades out, new chord fades in) ----
        let pad_attack_step = dt / PAD_ATTACK_SECS;
        let pad_release_step = dt / PAD_RELEASE_SECS;
        let h2 = self.pad_h2;
        let mut pad_l = 0.0f32;
        let mut pad_r = 0.0f32;
        for bank in &mut self.banks {
            if bank.rising {
                bank.gain = (bank.gain + pad_attack_step).min(1.0);
            } else {
                bank.gain = (bank.gain - pad_release_step).max(0.0);
            }
            if bank.gain <= 0.0 {
                continue;
            }
            let g = bank.gain * PAD_GAIN;
            for n in 0..PAD_NOTES {
                bank.phases[n][0] += bank.inc[n][0];
                if bank.phases[n][0] >= TAU {
                    bank.phases[n][0] -= TAU;
                }
                bank.phases[n][1] += bank.inc[n][1];
                if bank.phases[n][1] >= TAU {
                    bank.phases[n][1] -= TAU;
                }
                let a = bank.phases[n][0];
                let b = bank.phases[n][1];
                let wave = (a.sin() + h2 * (2.0 * a).sin()) * 0.62 + b.sin() * 0.48;
                let pan = if n % 2 == 0 { -0.16 } else { 0.16 };
                pad_l += wave * g * (1.0 - pan);
                pad_r += wave * g * (1.0 + pan);
            }
        }

        // ---- sub + fundamental bass ----
        self.sub_phase += self.sub_inc;
        if self.sub_phase >= TAU {
            self.sub_phase -= TAU;
        }
        self.bass_phase += self.bass_inc;
        if self.bass_phase >= TAU {
            self.bass_phase -= TAU;
        }
        let bass =
            (self.sub_phase.sin() * 0.085 + self.bass_phase.sin() * 0.065) * (0.74 + 0.26 * energy);

        // ---- airy noise shimmer, swelling over four bars ----
        let n_l = xorshift_noise(&mut self.noise_l);
        let n_r = xorshift_noise(&mut self.noise_r);
        let a1 = 0.38;
        let a2 = 0.075;
        self.lp1_l += (n_l - self.lp1_l) * a1;
        self.lp2_l += (self.lp1_l - self.lp2_l) * a2;
        self.lp1_r += (n_r - self.lp1_r) * a1;
        self.lp2_r += (self.lp1_r - self.lp2_r) * a2;
        let band_l = self.lp1_l - self.lp2_l;
        let band_r = self.lp1_r - self.lp2_r;
        let swell_raw = 0.5 - 0.5 * (beat_pos * TAU / 16.0).cos();
        let swell = swell_raw * swell_raw;
        let air = (0.004 + 0.032 * swell) * (0.55 + 0.45 * energy) * (0.70 + 0.30 * valence);
        let shimmer_l = band_l * air * 2.2;
        let shimmer_r = band_r * air * 2.2;

        // ---- mix, soft limit, master level ----
        let left = pad_l + arp_l + wet_l + bass + kick + shimmer_l;
        let right = pad_r + arp_r + wet_r + bass + kick + shimmer_r;
        let out_l = (left * 1.1).tanh() * MASTER_GAIN;
        let out_r = (right * 1.1).tanh() * MASTER_GAIN;
        (out_l, out_r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_read_returns_zero_for_silent_buffer() {
        let buf = vec![0.0f32; 128];
        assert_eq!(delay_read(&buf, 10, 20.0), 0.0);
    }

    #[test]
    fn midi_reference_pitch_is_correct() {
        assert!((midi_hz(69.0) - 440.0).abs() < 1e-3);
        assert!((midi_hz(57.0) - 220.0).abs() < 1e-3);
        assert!((midi_hz(45.0) - 110.0).abs() < 1e-3);
    }

    #[test]
    fn different_seeds_pick_valid_chords_and_patterns() {
        for seed in 0..64u64 {
            let s = DemoSynth::new(48_000, seed);
            let v = s.current_voicing;
            assert!(CHORDS.contains(&v));
            assert!(s.arp_pattern.iter().all(|i| *i < PAD_NOTES));
            assert!(s.bpm >= 78.0 && s.bpm <= 94.0);
            assert_eq!(s.delay_l.len(), s.delay_r.len());
        }
    }

    #[test]
    fn output_is_finite_and_soft_limited_for_all_channel_counts() {
        for channels in [1usize, 2, 4] {
            let mut synth = DemoSynth::new(44_100, 9);
            let mut buf = vec![0.0f32; channels * 2000];
            synth.fill(&mut buf, channels);
            assert!(buf.iter().all(|s| s.is_finite()));
            let peak = buf.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!(
                peak > 0.01 && peak < 0.8,
                "peak {peak} for {channels} channels"
            );
        }
    }

    #[test]
    fn set_mood_clamps_values() {
        let mut synth = DemoSynth::new(48_000, 1);
        synth.set_mood(9.0, -2.0, 500.0);
        assert_eq!(synth.target_energy, 1.0);
        assert_eq!(synth.target_valence, 0.0);
        assert_eq!(synth.target_bpm, 120.0);
        synth.set_mood(f32::NAN, 0.5, f32::NAN);
        assert!(synth.target_energy.is_finite());
        assert_eq!(synth.target_bpm, 84.0);
    }
}
