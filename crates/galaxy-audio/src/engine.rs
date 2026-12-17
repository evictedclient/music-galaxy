use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

use crate::{Analyzer, AudioFrame, DemoSynth};

/// Stack scratch used inside the real-time callback. 2048 samples covers 1024
/// stereo frames (about 21 ms at 48 kHz) per chunk without allocating.
const SCRATCH_LEN: usize = 2048;

/// A tiny lock-free bag for mood values shared with the audio callback.
struct MoodShared {
    energy: AtomicU32,
    valence: AtomicU32,
    bpm: AtomicU32,
}

impl MoodShared {
    fn new(energy: f32, valence: f32, bpm: f32) -> Self {
        let shared = Self {
            energy: AtomicU32::new(0),
            valence: AtomicU32::new(0),
            bpm: AtomicU32::new(0),
        };
        shared.set(energy, valence, bpm);
        shared
    }

    fn set(&self, energy: f32, valence: f32, bpm: f32) {
        let enc = |v: f32| (v.clamp(0.0, 255.0) * 1000.0).round() as u32;
        self.energy
            .store(enc(energy.clamp(0.0, 1.0)), Ordering::Relaxed);
        self.valence
            .store(enc(valence.clamp(0.0, 1.0)), Ordering::Relaxed);
        self.bpm
            .store(enc(bpm.clamp(0.0, 240.0)), Ordering::Relaxed);
    }

    fn get(&self) -> (f32, f32, f32) {
        (
            self.energy.load(Ordering::Relaxed) as f32 / 1000.0,
            self.valence.load(Ordering::Relaxed) as f32 / 1000.0,
            self.bpm.load(Ordering::Relaxed) as f32 / 1000.0,
        )
    }
}

/// Owns the demo observatory soundscape and its output stream.
///
/// `start` tries to open the system default output device through `cpal`. If
/// that fails for any reason (no device, unsupported format, driver error, or
/// even a backend panic) the engine stores a short error message and keeps
/// working on a virtual clock: `tick(dt)` renders the synth offline and runs it
/// through the same [`Analyzer`], so visuals stay reactive in headless and CI
/// environments too.
///
/// When a device is active, the audio callback owns the synth and analyser. It
/// renders the soundscape, publishes the latest [`AudioFrame`] into a shared
/// slot, and `tick` simply reads that snapshot. Disabling the engine feeds
/// silence through the callback and lets the frame decay naturally.
pub struct DemoAudioEngine {
    shared_frame: Arc<Mutex<AudioFrame>>,
    shared_mood: Arc<MoodShared>,
    shared_enabled: Arc<AtomicBool>,
    callback_count: Arc<AtomicU64>,
    stream_failed: Arc<AtomicBool>,
    stream_error: Arc<Mutex<Option<String>>>,

    stream: Option<cpal::Stream>,
    device_active: bool,
    device_name: Option<String>,
    error: Option<String>,
    enabled: bool,
    last_callback_count: u64,
    stale_time: f32,

    // Virtual fallback state (48 kHz).
    fallback_synth: DemoSynth,
    fallback_analyzer: Analyzer,
    scratch: Vec<f32>,
    mono_scratch: Vec<f32>,
    mood: (f32, f32, f32),
}

impl DemoAudioEngine {
    /// Try to open the default output device and start the generative
    /// soundscape. Never panics if audio hardware is missing.
    pub fn start(seed: u64) -> Self {
        let shared_frame = Arc::new(Mutex::new(AudioFrame::default()));
        let (mood_energy, mood_valence, mood_bpm) = (0.45f32, 0.55f32, 84.0f32);
        let shared_mood = Arc::new(MoodShared::new(mood_energy, mood_valence, mood_bpm));
        let shared_enabled = Arc::new(AtomicBool::new(true));
        let callback_count = Arc::new(AtomicU64::new(0));
        let stream_failed = Arc::new(AtomicBool::new(false));
        let stream_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

        let attempt = std::panic::catch_unwind(AssertUnwindSafe(|| {
            open_output_stream(
                seed,
                &shared_frame,
                &shared_mood,
                &shared_enabled,
                &callback_count,
                &stream_failed,
                &stream_error,
            )
        }));

        let (stream, device_active, device_name, error) = match attempt {
            Ok(Ok((stream, name))) => (Some(stream), true, Some(name), None),
            Ok(Err(message)) => (None, false, None, Some(message)),
            Err(_) => (
                None,
                false,
                None,
                Some("audio device initialisation panicked; using virtual synth".to_string()),
            ),
        };

        let mut fallback_synth = DemoSynth::new(48_000, seed);
        fallback_synth.set_mood(mood_energy, mood_valence, mood_bpm);

        Self {
            shared_frame,
            shared_mood,
            shared_enabled,
            callback_count,
            stream_failed,
            stream_error,
            stream,
            device_active,
            device_name,
            error,
            enabled: true,
            last_callback_count: 0,
            stale_time: 0.0,
            fallback_synth,
            fallback_analyzer: Analyzer::new(48_000),
            scratch: Vec::new(),
            mono_scratch: Vec::new(),
            mood: (mood_energy, mood_valence, mood_bpm),
        }
    }

    /// True while the cpal output stream is alive and delivering frames.
    pub fn is_device_active(&self) -> bool {
        self.device_active
    }

    /// Last short error description if device startup failed or fell back.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Name of the opened output device, if any.
    pub fn device_name(&self) -> Option<&str> {
        self.device_name.as_deref()
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.shared_enabled.store(enabled, Ordering::Relaxed);
        if !enabled {
            // Clear the published frame promptly; the callback (or tick) will
            // keep feeding/decaying silence.
            if let Ok(mut slot) = self.shared_frame.lock() {
                *slot = AudioFrame::default();
            }
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Update the mood for both the real device callback and the virtual
    /// fallback. Values glide smoothly inside the synth.
    pub fn set_mood(&mut self, energy: f32, valence: f32, bpm: f32) {
        let energy = if energy.is_finite() {
            energy.clamp(0.0, 1.0)
        } else {
            0.45
        };
        let valence = if valence.is_finite() {
            valence.clamp(0.0, 1.0)
        } else {
            0.55
        };
        let bpm = if bpm.is_finite() && bpm > 0.0 {
            bpm.clamp(48.0, 120.0)
        } else {
            84.0
        };
        self.mood = (energy, valence, bpm);
        self.shared_mood.set(energy, valence, bpm);
        self.fallback_synth.set_mood(energy, valence, bpm);
    }

    /// Call once per UI frame. Returns the latest analysed frame.
    ///
    /// * Disabled: decays toward silence.
    /// * Active device: reads the frame published by the audio callback. If no
    ///   callback arrives for 0.30 s the engine drops the stalled stream and
    ///   switches to the virtual synth.
    /// * No device: advances the virtual synth by `dt` and analyses it.
    pub fn tick(&mut self, dt: f32) -> AudioFrame {
        let dt = if dt.is_finite() && dt > 0.0 {
            dt.clamp(0.001, 0.25)
        } else {
            1.0 / 60.0
        };

        if !self.enabled {
            self.fallback_analyzer.analyze(&[], dt);
            return *self.fallback_analyzer.frame();
        }

        if self.device_active {
            if self.stream_failed.load(Ordering::Relaxed) {
                let message = self
                    .stream_error
                    .lock()
                    .ok()
                    .and_then(|slot| slot.clone())
                    .unwrap_or_else(|| "audio stream error".to_string());
                self.fall_back(message);
            } else {
                let count = self.callback_count.load(Ordering::Relaxed);
                if count != self.last_callback_count {
                    self.last_callback_count = count;
                    self.stale_time = 0.0;
                    if let Ok(slot) = self.shared_frame.lock() {
                        return *slot;
                    }
                } else {
                    self.stale_time += dt;
                    if self.stale_time < 0.30 {
                        if let Ok(slot) = self.shared_frame.lock() {
                            return *slot;
                        }
                    } else {
                        self.fall_back(
                            "audio stream delivered no callbacks; using the virtual synth"
                                .to_string(),
                        );
                    }
                }
            }
        }

        // Virtual fallback clock at 48 kHz.
        let frames = ((dt * 48_000.0).round() as usize).clamp(64, 8192);
        self.scratch.resize(frames * 2, 0.0);
        self.fallback_synth.fill(&mut self.scratch, 2);
        self.mono_scratch.resize(frames, 0.0);
        for (i, pair) in self
            .scratch
            .as_chunks::<2>()
            .0
            .iter()
            .take(frames)
            .enumerate()
        {
            self.mono_scratch[i] = (pair[0] + pair[1]) * 0.5;
        }
        self.fallback_analyzer
            .analyze(&self.mono_scratch[..frames], frames as f32 / 48_000.0);
        *self.fallback_analyzer.frame()
    }

    fn fall_back(&mut self, message: String) {
        self.device_active = false;
        self.stream = None;
        self.error = Some(message);
        self.fallback_synth
            .set_mood(self.mood.0, self.mood.1, self.mood.2);
    }
}

/// Open the default output device. Returns the live stream and device name, or
/// a concise error string.
#[allow(clippy::too_many_arguments)]
fn open_output_stream(
    seed: u64,
    shared_frame: &Arc<Mutex<AudioFrame>>,
    shared_mood: &Arc<MoodShared>,
    shared_enabled: &Arc<AtomicBool>,
    callback_count: &Arc<AtomicU64>,
    stream_failed: &Arc<AtomicBool>,
    stream_error: &Arc<Mutex<Option<String>>>,
) -> Result<(cpal::Stream, String), String> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "no default output device".to_string())?;
    let name = device
        .name()
        .unwrap_or_else(|_| "Default output".to_string());
    let supported = device
        .default_output_config()
        .map_err(|e| format!("could not query default output config: {e}"))?;
    let sample_format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let channels = config.channels as usize;
    let sample_rate = config.sample_rate.0;
    if channels == 0 || sample_rate == 0 {
        return Err("output device reported an invalid config".to_string());
    }

    let stream = match sample_format {
        SampleFormat::F32 => build_stream_with::<f32>(
            &device,
            &config,
            channels,
            sample_rate,
            seed,
            Arc::clone(shared_frame),
            Arc::clone(shared_mood),
            Arc::clone(shared_enabled),
            Arc::clone(callback_count),
            Arc::clone(stream_failed),
            Arc::clone(stream_error),
        ),
        SampleFormat::I16 => build_stream_with::<i16>(
            &device,
            &config,
            channels,
            sample_rate,
            seed,
            Arc::clone(shared_frame),
            Arc::clone(shared_mood),
            Arc::clone(shared_enabled),
            Arc::clone(callback_count),
            Arc::clone(stream_failed),
            Arc::clone(stream_error),
        ),
        SampleFormat::U16 => build_stream_with::<u16>(
            &device,
            &config,
            channels,
            sample_rate,
            seed,
            Arc::clone(shared_frame),
            Arc::clone(shared_mood),
            Arc::clone(shared_enabled),
            Arc::clone(callback_count),
            Arc::clone(stream_failed),
            Arc::clone(stream_error),
        ),
        other => Err(format!("unsupported output sample format: {other:?}")),
    }?;

    stream
        .play()
        .map_err(|e| format!("could not start output stream: {e}"))?;
    Ok((stream, name))
}

#[allow(clippy::too_many_arguments)]
fn build_stream_with<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: usize,
    sample_rate: u32,
    seed: u64,
    shared_frame: Arc<Mutex<AudioFrame>>,
    shared_mood: Arc<MoodShared>,
    shared_enabled: Arc<AtomicBool>,
    callback_count: Arc<AtomicU64>,
    stream_failed: Arc<AtomicBool>,
    stream_error: Arc<Mutex<Option<String>>>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let mut synth = DemoSynth::new(sample_rate, seed);
    let mut analyzer = Analyzer::new(sample_rate);
    device
        .build_output_stream::<T, _, _>(
            config,
            move |data: &mut [T], _info: &cpal::OutputCallbackInfo| {
                run_stream_callback::<T>(
                    data,
                    channels,
                    sample_rate,
                    &mut synth,
                    &mut analyzer,
                    &shared_frame,
                    &shared_mood,
                    &shared_enabled,
                );
                callback_count.fetch_add(1, Ordering::Relaxed);
            },
            move |err| {
                stream_failed.store(true, Ordering::Relaxed);
                if let Ok(mut slot) = stream_error.lock() {
                    *slot = Some(format!("audio stream error: {err}"));
                }
            },
            None,
        )
        .map_err(|e| format!("could not open output stream: {e}"))
}

/// Audio-callback body. Allocation-free: the only scratch space is a fixed
/// stack array and the synth owns all of its buffers.
#[allow(clippy::too_many_arguments)]
fn run_stream_callback<T>(
    data: &mut [T],
    channels: usize,
    sample_rate: u32,
    synth: &mut DemoSynth,
    analyzer: &mut Analyzer,
    shared_frame: &Arc<Mutex<AudioFrame>>,
    shared_mood: &Arc<MoodShared>,
    shared_enabled: &Arc<AtomicBool>,
) where
    T: SizedSample + FromSample<f32>,
{
    if data.is_empty() || channels == 0 {
        return;
    }
    if channels > SCRATCH_LEN {
        for s in data.iter_mut() {
            *s = T::from_sample(0.0f32);
        }
        return;
    }

    let enabled = shared_enabled.load(Ordering::Relaxed);
    let (energy, valence, bpm) = shared_mood.get();
    synth.set_mood(energy, valence, bpm);

    let chunk_frames = (SCRATCH_LEN / channels).max(1);
    let chunk_len = chunk_frames * channels;
    let mut scratch = [0.0f32; SCRATCH_LEN];

    for chunk in data.chunks_mut(chunk_len) {
        let frames = chunk.len() / channels;
        if frames == 0 {
            for s in chunk.iter_mut() {
                *s = T::from_sample(0.0f32);
            }
            continue;
        }
        let n = frames * channels;
        if enabled {
            synth.fill(&mut scratch[..n], channels);
        } else {
            for s in scratch[..n].iter_mut() {
                *s = 0.0;
            }
        }
        analyzer.analyze_interleaved(&scratch[..n], channels, frames as f32 / sample_rate as f32);
        for (dst, src) in chunk
            .chunks_mut(channels)
            .zip(scratch[..n].chunks_exact(channels))
        {
            for (d, s) in dst.iter_mut().zip(src.iter()) {
                *d = T::from_sample(*s);
            }
        }
    }

    if let Ok(mut slot) = shared_frame.lock() {
        *slot = *analyzer.frame();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mood_round_trips_through_shared_atomics() {
        let m = MoodShared::new(0.42, 0.77, 96.0);
        let (e, v, b) = m.get();
        assert!((e - 0.42).abs() < 1e-3);
        assert!((v - 0.77).abs() < 1e-3);
        assert!((b - 96.0).abs() < 1e-2);
        m.set(5.0, -1.0, 999.0);
        let (e, v, b) = m.get();
        assert_eq!(e, 1.0);
        assert_eq!(v, 0.0);
        assert_eq!(b, 240.0);
    }
}
