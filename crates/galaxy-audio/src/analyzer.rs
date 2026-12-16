use std::f32::consts::TAU;
use std::sync::Arc;

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};

use crate::{AudioFrame, SPECTRUM_BANDS};

const FFT_SIZE: usize = 2048;
const MIN_HZ: f32 = 35.0;
const MAX_HZ: f32 = 14_000.0;

const BASS_LO_HZ: f32 = 20.0;
const BASS_HI_HZ: f32 = 160.0;
const MID_LO_HZ: f32 = 160.0;
const MID_HI_HZ: f32 = 2_000.0;
const TREBLE_LO_HZ: f32 = 2_000.0;
const TREBLE_HI_HZ: f32 = 14_000.0;

/// Sliding-window spectrum and beat analyser.
///
/// `analyze` accepts mono samples of any length (chunks as small as 64 samples
/// work because a ring buffer keeps the most recent 2048 samples). The output
/// frame is smoothed with a fast attack and a slower release, while onsets and
/// beats are detected from the unsmoothed spectrum.
pub struct Analyzer {
    sample_rate: u32,
    sr: f32,
    ring: Vec<f32>,
    write_pos: usize,
    filled: usize,
    window: Vec<f32>,

    fft: Arc<dyn Fft<f32>>,
    fft_buf: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,

    max_bin: usize,
    band_bins: [(usize, usize); SPECTRUM_BANDS],
    bass_bins: (usize, usize),
    mid_bins: (usize, usize),
    treble_bins: (usize, usize),

    curr_amps: Vec<f32>,
    prev_amps: Vec<f32>,
    frame: AudioFrame,

    rms_smooth: f32,
    bass_smooth: f32,
    mid_smooth: f32,
    treble_smooth: f32,
    onset_smooth: f32,

    low_avg: f32,
    prev_low: f32,
    beat_refractory: f32,
    elapsed: f32,
    last_beat_time: Option<f32>,
    bpm_estimate: f32,
    bpm_locked: bool,
}

fn hz_to_bin(hz: f32, sr: f32) -> f32 {
    hz * FFT_SIZE as f32 / sr
}

/// Inclusive FFT bin range for a frequency interval. If the interval is
/// narrower than one bin, the nearest bin to its centre is used instead.
fn range_bins(lo_hz: f32, hi_hz: f32, sr: f32, max_bin: usize) -> (usize, usize) {
    let max_bin = max_bin.max(1);
    let lo = (hz_to_bin(lo_hz, sr).ceil() as usize).max(1);
    let hi = (hz_to_bin(hi_hz, sr).floor() as usize).min(max_bin);
    if hi < lo {
        let centre = hz_to_bin((lo_hz + hi_hz) * 0.5, sr).round() as usize;
        let k = centre.clamp(1, max_bin);
        (k, k)
    } else {
        (lo, hi)
    }
}

fn band_level(raw_amplitude: f32) -> f32 {
    // Gentle compression: 0 stays 0, full-scale tone lands near 0.88.
    (1.0 - (-raw_amplitude * 2.1).exp()).clamp(0.0, 1.0)
}

fn smooth(current: f32, target: f32, coeff: f32) -> f32 {
    current + (target - current) * coeff
}

impl Analyzer {
    pub fn new(sample_rate: u32) -> Self {
        let sample_rate = sample_rate.clamp(8_000, 192_000);
        let sr = sample_rate as f32;

        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let scratch_len = fft.get_inplace_scratch_len();

        let window: Vec<f32> = (0..FFT_SIZE)
            .map(|i| {
                let x = i as f32 / (FFT_SIZE - 1) as f32;
                0.5 - 0.5 * (TAU * x).cos()
            })
            .collect();

        let nyquist_limit = (sr * 0.45).min(MAX_HZ);
        let max_bin = (hz_to_bin(nyquist_limit, sr).floor() as usize).clamp(8, FFT_SIZE / 2);

        let ratio = MAX_HZ / MIN_HZ;
        let mut band_bins = [(1usize, 1usize); SPECTRUM_BANDS];
        for (i, slot) in band_bins.iter_mut().enumerate() {
            let lo = MIN_HZ * ratio.powf(i as f32 / SPECTRUM_BANDS as f32);
            let hi = MIN_HZ * ratio.powf((i + 1) as f32 / SPECTRUM_BANDS as f32);
            *slot = range_bins(lo, hi, sr, max_bin);
        }

        Self {
            sample_rate,
            sr,
            ring: vec![0.0; FFT_SIZE],
            write_pos: 0,
            filled: 0,
            window,
            fft,
            fft_buf: vec![Complex::new(0.0, 0.0); FFT_SIZE],
            scratch: vec![Complex::new(0.0, 0.0); scratch_len.max(1)],
            max_bin,
            band_bins,
            bass_bins: range_bins(BASS_LO_HZ, BASS_HI_HZ, sr, max_bin),
            mid_bins: range_bins(MID_LO_HZ, MID_HI_HZ, sr, max_bin),
            treble_bins: range_bins(TREBLE_LO_HZ, TREBLE_HI_HZ, sr, max_bin),
            curr_amps: vec![0.0; FFT_SIZE / 2 + 1],
            prev_amps: vec![0.0; FFT_SIZE / 2 + 1],
            frame: AudioFrame {
                bpm: 90.0,
                ..AudioFrame::default()
            },
            rms_smooth: 0.0,
            bass_smooth: 0.0,
            mid_smooth: 0.0,
            treble_smooth: 0.0,
            onset_smooth: 0.0,
            low_avg: 0.0,
            prev_low: 0.0,
            beat_refractory: 0.0,
            elapsed: 0.0,
            last_beat_time: None,
            bpm_estimate: 90.0,
            bpm_locked: false,
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn frame(&self) -> &AudioFrame {
        &self.frame
    }

    fn push_sample(&mut self, sample: f32) {
        let s = if sample.is_finite() {
            sample.clamp(-4.0, 4.0)
        } else {
            0.0
        };
        self.ring[self.write_pos] = s;
        self.write_pos = (self.write_pos + 1) % FFT_SIZE;
        self.filled = (self.filled + 1).min(FFT_SIZE);
    }

    /// Feed mono samples (any length, including zero) and elapsed wall time.
    /// Zero samples means "no new audio": the frame decays naturally.
    pub fn analyze(&mut self, samples: &[f32], dt_seconds: f32) -> AudioFrame {
        if samples.is_empty() {
            return self.decay(dt_seconds);
        }
        for &s in samples {
            self.push_sample(s);
        }
        let audio_dt = samples.len() as f32 / self.sr;
        self.process(dt_seconds, audio_dt)
    }

    /// Interleaved variant that avoids any temporary allocation in an audio
    /// callback. Used by [`crate::DemoAudioEngine`].
    pub fn analyze_interleaved(
        &mut self,
        samples: &[f32],
        channels: usize,
        dt_seconds: f32,
    ) -> AudioFrame {
        if channels == 0 || samples.len() < channels {
            return self.decay(dt_seconds);
        }
        let inv = 1.0 / channels as f32;
        let mut frames = 0usize;
        for frame in samples.chunks_exact(channels) {
            let mut sum = 0.0f32;
            for &s in frame {
                sum += s;
            }
            self.push_sample(sum * inv);
            frames += 1;
        }
        if frames == 0 {
            return self.decay(dt_seconds);
        }
        let audio_dt = frames as f32 / self.sr;
        self.process(dt_seconds, audio_dt)
    }

    fn decay(&mut self, dt_seconds: f32) -> AudioFrame {
        let dt = dt_seconds.clamp(1.0 / 240.0, 0.25);
        let b = (-dt * 6.0).exp();
        for v in self.frame.bands.iter_mut() {
            *v = (*v * b).clamp(0.0, 1.0);
        }
        self.rms_smooth = (self.rms_smooth * (-dt * 4.0).exp()).clamp(0.0, 1.0);
        self.bass_smooth = (self.bass_smooth * (-dt * 5.0).exp()).clamp(0.0, 1.0);
        self.mid_smooth = (self.mid_smooth * (-dt * 5.0).exp()).clamp(0.0, 1.0);
        self.treble_smooth = (self.treble_smooth * (-dt * 6.0).exp()).clamp(0.0, 1.0);
        self.onset_smooth = (self.onset_smooth * (-dt * 9.0).exp()).clamp(0.0, 1.0);
        self.frame.beat = (self.frame.beat * (-dt * 5.2).exp()).clamp(0.0, 1.0);
        self.frame.rms = self.rms_smooth;
        self.frame.bass = self.bass_smooth;
        self.frame.mid = self.mid_smooth;
        self.frame.treble = self.treble_smooth;
        self.frame.onset = self.onset_smooth;
        self.frame.bpm = self.bpm_estimate;
        self.frame
    }

    fn process(&mut self, dt_seconds: f32, audio_dt: f32) -> AudioFrame {
        let dt = if dt_seconds.is_finite() && dt_seconds > 0.0 {
            dt_seconds.clamp(1.0 / 240.0, 0.25)
        } else {
            audio_dt.clamp(1.0 / 240.0, 0.25)
        };
        let audio_dt = audio_dt.max(1.0 / 192_000.0);
        self.elapsed += dt;

        // ---------- windowed FFT ----------
        // `write_pos` points at the oldest sample once the ring is full.
        for i in 0..FFT_SIZE {
            // `write_pos` points at the oldest slot; unfilled slots are zero,
            // so the same window works while the ring is warming up.
            let s = self.ring[(self.write_pos + i) % FFT_SIZE];
            self.fft_buf[i] = Complex::new(s * self.window[i], 0.0);
        }
        self.fft
            .process_with_scratch(&mut self.fft_buf, &mut self.scratch);

        // Single-sided amplitude: 2 * |X| / sum(window), with sum(hann) = N/2.
        let norm = 4.0 / FFT_SIZE as f32;
        self.curr_amps[0] = 0.0;
        for k in 1..=self.max_bin {
            let c = self.fft_buf[k];
            self.curr_amps[k] = ((c.re * c.re + c.im * c.im).sqrt() * norm).min(8.0);
        }

        // ---------- bands ----------
        let mut targets = [0.0f32; SPECTRUM_BANDS];
        for (slot, &(lo, hi)) in targets.iter_mut().zip(self.band_bins.iter()) {
            let mut energy = 0.0f32;
            for &a in &self.curr_amps[lo..=hi.min(self.max_bin)] {
                energy += a * a;
            }
            *slot = band_level(energy.sqrt());
        }

        let range_amp = |amps: &[f32], (lo, hi): (usize, usize)| -> f32 {
            let mut e = 0.0f32;
            let top = hi.min(amps.len().saturating_sub(1));
            for &a in &amps[lo..=top] {
                e += a * a;
            }
            e.sqrt()
        };
        let bass_raw = range_amp(&self.curr_amps, self.bass_bins);
        let mid_raw = range_amp(&self.curr_amps, self.mid_bins);
        let treble_raw = range_amp(&self.curr_amps, self.treble_bins);

        // ---------- onset: positive spectral flux ----------
        let mut flux = 0.0f32;
        for k in 1..=self.max_bin {
            let d = self.curr_amps[k] - self.prev_amps[k];
            if d > 0.0 {
                flux += d;
            }
        }
        std::mem::swap(&mut self.curr_amps, &mut self.prev_amps);
        let flux_target = (1.0 - (-flux * 1.35).exp()).clamp(0.0, 1.0);

        // ---------- RMS from the latest mono samples ----------
        let count = self.filled.min(FFT_SIZE);
        let mut sum_sq = 0.0f32;
        for j in 0..count {
            let idx = (self.write_pos + FFT_SIZE - 1 - j) % FFT_SIZE;
            let s = self.ring[idx];
            sum_sq += s * s;
        }
        let rms_raw = if count > 0 {
            (sum_sq / count as f32).sqrt().clamp(0.0, 1.5)
        } else {
            0.0
        };
        let rms_raw = rms_raw.min(1.0);

        // ---------- beat detection from low-band energy ----------
        self.beat_refractory = (self.beat_refractory - dt).max(0.0);
        let threshold = self.low_avg * 1.22 + 0.018;
        let rise_rate = (bass_raw - self.prev_low) / audio_dt;
        let rising = rise_rate > 0.75;
        let mut triggered = false;
        if self.beat_refractory <= 0.0 && rising && bass_raw > threshold && bass_raw > 0.06 {
            triggered = true;
            self.beat_refractory = 0.22;
            let now = self.elapsed;
            if let Some(prev_t) = self.last_beat_time {
                let interval = now - prev_t;
                if (0.28..=1.35).contains(&interval) {
                    let candidate = 60.0 / interval;
                    if !self.bpm_locked {
                        self.bpm_estimate = candidate.clamp(45.0, 200.0);
                        self.bpm_locked = true;
                    } else {
                        let ratio = candidate / self.bpm_estimate;
                        if (0.78..=1.28).contains(&ratio) {
                            self.bpm_estimate =
                                (self.bpm_estimate * 0.72 + candidate * 0.28).clamp(45.0, 200.0);
                        }
                    }
                }
            }
            self.last_beat_time = Some(now);
        }
        // Track the low-band baseline slowly so a burst of kick drums still
        // clears the adaptive threshold on every beat.
        let avg_coeff = 1.0 - (-dt / 0.85).exp();
        self.low_avg += (bass_raw - self.low_avg) * avg_coeff;
        self.prev_low = bass_raw;

        // ---------- smoothing ----------
        let band_attack = 1.0 - (-26.0 * dt).exp();
        let band_release = 1.0 - (-6.0 * dt).exp();
        for (slot, &target) in self.frame.bands.iter_mut().zip(targets.iter()) {
            let cur = *slot;
            let k = if target > cur {
                band_attack
            } else {
                band_release
            };
            *slot = smooth(cur, target, k).clamp(0.0, 1.0);
        }
        self.rms_smooth = smooth(
            self.rms_smooth,
            rms_raw,
            if rms_raw > self.rms_smooth {
                1.0 - (-18.0 * dt).exp()
            } else {
                1.0 - (-4.0 * dt).exp()
            },
        );
        let bass_target = band_level(bass_raw);
        let mid_target = band_level(mid_raw);
        let treble_target = band_level(treble_raw);
        self.bass_smooth = smooth(
            self.bass_smooth,
            bass_target,
            if bass_target > self.bass_smooth {
                band_attack
            } else {
                band_release
            },
        );
        self.mid_smooth = smooth(
            self.mid_smooth,
            mid_target,
            if mid_target > self.mid_smooth {
                band_attack
            } else {
                band_release
            },
        );
        self.treble_smooth = smooth(
            self.treble_smooth,
            treble_target,
            if treble_target > self.treble_smooth {
                band_attack
            } else {
                band_release
            },
        );
        self.onset_smooth = smooth(
            self.onset_smooth,
            flux_target,
            if flux_target > self.onset_smooth {
                1.0 - (-30.0 * dt).exp()
            } else {
                1.0 - (-9.0 * dt).exp()
            },
        );

        let decayed_beat = (self.frame.beat * (-dt * 5.2).exp()).clamp(0.0, 1.0);
        self.frame.beat = if triggered { 1.0 } else { decayed_beat };
        self.frame
            .bands
            .iter_mut()
            .for_each(|v| *v = v.clamp(0.0, 1.0));
        self.rms_smooth = self.rms_smooth.clamp(0.0, 1.0);
        self.bass_smooth = self.bass_smooth.clamp(0.0, 1.0);
        self.mid_smooth = self.mid_smooth.clamp(0.0, 1.0);
        self.treble_smooth = self.treble_smooth.clamp(0.0, 1.0);
        self.onset_smooth = self.onset_smooth.clamp(0.0, 1.0);

        self.frame.rms = self.rms_smooth;
        self.frame.bass = self.bass_smooth;
        self.frame.mid = self.mid_smooth;
        self.frame.treble = self.treble_smooth;
        self.frame.onset = self.onset_smooth;
        self.frame.bpm = self.bpm_estimate.clamp(45.0, 200.0);
        self.frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_sine(
        analyzer: &mut Analyzer,
        hz: f32,
        amp: f32,
        seconds: f32,
        chunk: usize,
    ) -> AudioFrame {
        let sr = analyzer.sample_rate() as f32;
        let total = (seconds * sr) as usize;
        let mut phase = 0.0f32;
        let mut done = 0usize;
        let mut last = analyzer.frame().to_owned();
        while done < total {
            let n = chunk.min(total - done);
            let mut buf = Vec::with_capacity(n);
            for _ in 0..n {
                buf.push(phase.sin() * amp);
                phase += TAU * hz / sr;
                if phase >= TAU {
                    phase -= TAU;
                }
            }
            last = analyzer.analyze(&buf, n as f32 / sr);
            done += n;
        }
        last
    }

    #[test]
    fn band_bins_are_ordered_and_inside_the_spectrum() {
        let a = Analyzer::new(48_000);
        for i in 0..SPECTRUM_BANDS {
            let (lo, hi) = a.band_bins[i];
            assert!(
                lo >= 1 && lo <= hi && hi <= a.max_bin,
                "bad band {i}: {lo}..{hi}"
            );
        }
        assert!(a.band_bins[0].0 <= a.band_bins[31].0);
        assert!(a.bass_bins.1 < a.mid_bins.1);
        assert!(a.mid_bins.1 < a.treble_bins.1);
    }

    #[test]
    fn low_frequency_sine_energises_bass_region() {
        let mut a = Analyzer::new(48_000);
        let f = feed_sine(&mut a, 80.0, 0.6, 0.6, 512);
        assert!(f.bass > 0.4, "bass was {}", f.bass);
        assert!(
            f.bass > f.treble + 0.3,
            "bass {} treble {}",
            f.bass,
            f.treble
        );
        let peak = f
            .bands
            .iter()
            .enumerate()
            .max_by(|x, y| x.1.partial_cmp(y.1).unwrap())
            .unwrap()
            .0;
        assert!(
            (3..=10).contains(&peak),
            "80 Hz peaked in unexpected band {peak}"
        );
    }

    #[test]
    fn high_frequency_sine_energises_treble_region() {
        let mut a = Analyzer::new(48_000);
        let f = feed_sine(&mut a, 5_000.0, 0.5, 0.5, 512);
        assert!(f.treble > 0.4, "treble was {}", f.treble);
        assert!(f.treble > f.bass + 0.3);
        let peak = f
            .bands
            .iter()
            .enumerate()
            .max_by(|x, y| x.1.partial_cmp(y.1).unwrap())
            .unwrap()
            .0;
        assert!(peak >= 24, "5 kHz peaked in unexpected band {peak}");
    }

    #[test]
    fn silence_stays_near_zero() {
        let mut a = Analyzer::new(44_100);
        let zeros = vec![0.0f32; 1024];
        let mut f = a.frame().to_owned();
        for _ in 0..40 {
            f = a.analyze(&zeros, 1024.0 / 44_100.0);
        }
        assert!(f.rms < 1e-4, "rms {}", f.rms);
        assert!(f.onset < 1e-4, "onset {}", f.onset);
        assert!(f.beat < 1e-4, "beat {}", f.beat);
        assert!(f.bands.iter().all(|b| *b < 1e-3));
        assert!(f.bass < 1e-3 && f.mid < 1e-3 && f.treble < 1e-3);
    }

    #[test]
    fn accepts_64_sample_chunks() {
        let mut a = Analyzer::new(48_000);
        let f = feed_sine(&mut a, 110.0, 0.5, 0.7, 64);
        assert!(f.rms > 0.1, "rms {}", f.rms);
        assert!(f.bass > 0.35, "bass {}", f.bass);
        assert!(f.bands.iter().all(|b| b.is_finite()));
    }

    #[test]
    fn interleaved_input_matches_mono_energy() {
        let sr = 48_000usize;
        let frames = 4096usize;
        let mut inter = Vec::with_capacity(frames * 2);
        let mut phase = 0.0f32;
        for _ in 0..frames {
            let s = (TAU * 220.0 * phase).sin() * 0.5;
            inter.push(s);
            inter.push(s);
            phase += 1.0 / sr as f32;
        }
        let mut a = Analyzer::new(sr as u32);
        let f = a.analyze_interleaved(&inter, 2, frames as f32 / sr as f32);
        assert!(f.rms > 0.15, "rms {}", f.rms);
        assert!(f.mid > 0.3, "mid {}", f.mid);
        assert!(f
            .bands
            .iter()
            .all(|b| b.is_finite() && *b >= 0.0 && *b <= 1.0));
    }
}
