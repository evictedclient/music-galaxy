use std::f32::consts::TAU;
use std::time::Duration;

use galaxy_audio::{
    reactive_frame_from_playback, Analyzer, AudioFrame, DemoAudioEngine, DemoSynth, SPECTRUM_BANDS,
};

fn feed_chunks(analyzer: &mut Analyzer, samples: &[f32], chunk: usize) -> AudioFrame {
    let sr = analyzer.sample_rate() as f32;
    let mut last = *analyzer.frame();
    let mut pos = 0usize;
    while pos < samples.len() {
        let end = (pos + chunk).min(samples.len());
        last = analyzer.analyze(&samples[pos..end], (end - pos) as f32 / sr);
        pos = end;
    }
    last
}

fn sine_wave(hz: f32, amp: f32, seconds: f32, sr: u32) -> Vec<f32> {
    let n = (seconds * sr as f32) as usize;
    let mut phase = 0.0f32;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(phase.sin() * amp);
        phase += TAU * hz / sr as f32;
        if phase >= TAU {
            phase -= TAU;
        }
    }
    out
}

fn mean_square(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        0.0
    } else {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }
}

#[test]
fn low_sine_puts_energy_in_bass_and_low_bands() {
    let sr = 48_000;
    let mut analyzer = Analyzer::new(sr);
    let samples = sine_wave(80.0, 0.6, 0.65, sr);
    let frame = feed_chunks(&mut analyzer, &samples, 512);
    assert!(frame.bass > 0.35, "bass was {}", frame.bass);
    assert!(
        frame.bass > frame.mid + 0.25,
        "80 Hz should not fill mids: bass {}, mid {}, treble {}",
        frame.bass,
        frame.mid,
        frame.treble
    );
    assert!(frame.bass > frame.treble + 0.25);
    let peak = frame
        .bands
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
        .map(|(i, _)| i)
        .unwrap();
    assert!(
        (3..=10).contains(&peak),
        "80 Hz peaked in unexpected band {peak} (bands {:?})",
        frame.bands
    );
    assert!(frame.rms > 0.2, "rms was {}", frame.rms);
    assert!(frame
        .bands
        .iter()
        .all(|b| b.is_finite() && (0.0..=1.0).contains(b)));
}

#[test]
fn high_sine_puts_energy_in_treble_and_high_bands() {
    let sr = 48_000;
    let mut analyzer = Analyzer::new(sr);
    let samples = sine_wave(5_000.0, 0.5, 0.6, sr);
    let frame = feed_chunks(&mut analyzer, &samples, 512);
    assert!(frame.treble > 0.35, "treble was {}", frame.treble);
    assert!(
        frame.treble > frame.bass + 0.25,
        "treble {} bass {}",
        frame.treble,
        frame.bass
    );
    let peak = frame
        .bands
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
        .map(|(i, _)| i)
        .unwrap();
    assert!(peak >= 24, "5 kHz peaked in band {peak}");
}

#[test]
fn silence_collapses_to_near_zero() {
    let mut analyzer = Analyzer::new(44_100);
    let zeros = vec![0.0f32; 1024];
    let mut frame = *analyzer.frame();
    for _ in 0..60 {
        frame = analyzer.analyze(&zeros, 1024.0 / 44_100.0);
    }
    assert!(frame.rms < 1e-4, "rms {}", frame.rms);
    assert!(frame.onset < 1e-4, "onset {}", frame.onset);
    assert!(frame.beat < 1e-4, "beat {}", frame.beat);
    assert!(frame.bass < 1e-4 && frame.mid < 1e-4 && frame.treble < 1e-4);
    assert!(frame.bands.iter().all(|b| *b < 1e-3));
}

#[test]
fn beat_sequence_triggers_pulses_and_estimates_tempo() {
    let sr = 48_000u32;
    let bpm = 90.0f32;
    let beat_secs = 60.0 / bpm;
    let beats = 8usize;
    let total = (beat_secs * beats as f32 * sr as f32) as usize + (0.7 * sr as f32) as usize;
    let mut audio = vec![0.0f32; total];
    for b in 0..beats {
        let start = (b as f32 * beat_secs * sr as f32) as usize;
        let kick_len = (0.14 * sr as f32) as usize;
        for i in 0..kick_len {
            let t = i as f32 / sr as f32;
            let env = (-t * 20.0).exp();
            let s = (TAU * 58.0 * t).sin() * 0.85 * env;
            if start + i < total {
                audio[start + i] = s;
            }
        }
    }

    let mut analyzer = Analyzer::new(sr);
    let mut max_beat = 0.0f32;
    let mut beat_after_4 = 0.0f32;
    let mut frame = *analyzer.frame();
    let four_beats_samples = (4.2 * beat_secs * sr as f32) as usize;
    let mut pos = 0usize;
    let chunk = 512usize;
    while pos < audio.len() {
        let end = (pos + chunk).min(audio.len());
        frame = analyzer.analyze(&audio[pos..end], (end - pos) as f32 / sr as f32);
        max_beat = max_beat.max(frame.beat);
        if pos >= four_beats_samples && frame.beat > beat_after_4 {
            beat_after_4 = frame.beat;
        }
        pos = end;
    }
    assert!(max_beat > 0.8, "no strong beat pulse detected ({max_beat})");
    assert!(
        beat_after_4 > 0.6,
        "beats stopped triggering after the start ({beat_after_4})"
    );
    assert!(
        (80.0..=100.0).contains(&frame.bpm),
        "expected tempo near 90 BPM, got {}",
        frame.bpm
    );
    // The trailing silence lets the beat pulse decay.
    assert!(
        frame.beat < 0.25,
        "beat did not decay in silence ({})",
        frame.beat
    );
    assert!(frame.onset < 0.2);
}

#[test]
fn analyzer_accepts_small_64_sample_chunks() {
    let sr = 48_000u32;
    let mut analyzer = Analyzer::new(sr);
    let samples = sine_wave(110.0, 0.55, 0.8, sr);
    let mut frame = *analyzer.frame();
    let mut max_beat = 0.0f32;
    let mut pos = 0usize;
    while pos < samples.len() {
        let end = (pos + 64).min(samples.len());
        frame = analyzer.analyze(&samples[pos..end], (end - pos) as f32 / sr as f32);
        max_beat = max_beat.max(frame.beat);
        pos = end;
    }
    assert!(frame.rms > 0.12, "rms {}", frame.rms);
    assert!(frame.bass > 0.3, "bass {}", frame.bass);
    assert!(max_beat > 0.6, "no beat triggered from 64-sample chunks");
    assert!(frame.bpm >= 45.0 && frame.bpm <= 200.0);
    assert!(frame
        .bands
        .iter()
        .all(|b| b.is_finite() && (0.0..=1.0).contains(b)));
}

#[test]
fn synth_is_finite_bounded_and_audible_across_seeds_and_moods() {
    let sr = 48_000u32;
    for &seed in &[1u64, 42, 0xDEAD_BEEF_CAFE] {
        for &(energy, valence, bpm) in &[(0.2f32, 0.25f32, 70.0f32), (0.9, 0.85, 110.0)] {
            let mut synth = DemoSynth::new(sr, seed);
            synth.set_mood(energy, valence, bpm);
            let frames = (sr as usize) * 3;
            let mut buf = vec![0.0f32; frames * 2];
            // Generative fill in realistic callback-sized blocks.
            for block in buf.chunks_mut(480 * 2) {
                synth.fill(block, 2);
            }
            assert!(buf.iter().all(|s| s.is_finite()), "non-finite sample");
            let peak = buf.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            let rms = mean_square(&buf);
            assert!(peak < 0.8, "synth peak {peak} exceeded safe ceiling");
            assert!(peak > 0.03, "synth peak too quiet ({peak})");
            assert!(rms > 0.01, "synth rms too quiet ({rms})");
            assert!(rms < 0.5, "synth rms suspiciously loud ({rms})");
            // The stereo image must actually have width (pads, pan, delay, air).
            let mut width = 0.0f32;
            let mut count = 0usize;
            for pair in buf.as_chunks::<2>().0.iter().take(sr as usize * 2) {
                width += (pair[0] - pair[1]).abs();
                count += 1;
            }
            assert!(
                width / count as f32 > 0.001,
                "synth had no stereo width (seed {seed})"
            );
        }
    }
}

#[test]
fn synth_handles_mono_and_multichannel_output() {
    for channels in [1usize, 2, 4] {
        let mut synth = DemoSynth::new(44_100, 5);
        let mut buf = vec![0.0f32; 44_100 / 2 * channels];
        synth.fill(&mut buf, channels);
        assert!(buf.iter().all(|s| s.is_finite()));
        let peak = buf.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(
            peak > 0.02 && peak < 0.8,
            "channels {channels}: peak {peak}"
        );
        assert!(mean_square(&buf) > 0.005);
    }
}

#[test]
fn render_frame_returns_energy_and_valid_tempo() {
    let mut synth = DemoSynth::new(48_000, 7);
    let first = synth.render_frame(4_800);
    assert!(first.rms > 0.005, "rms {}", first.rms);
    assert!(first
        .bands
        .iter()
        .all(|b| b.is_finite() && (0.0..=1.0).contains(b)));
    assert!(first.bands.iter().cloned().fold(0.0f32, f32::max) > 0.03);
    assert!(
        (40.0..=200.0).contains(&first.bpm),
        "unexpected bpm {}",
        first.bpm
    );
    synth.set_mood(0.85, 0.75, 108.0);
    let second = synth.render_frame(9_600);
    assert!(second.rms > 0.005);
    assert!(second.onset >= 0.0 && second.onset <= 1.0);
    assert!(second.beat >= 0.0 && second.beat <= 1.0);
    assert!(second.rms.is_finite() && second.bass.is_finite() && second.treble.is_finite());
}

#[test]
fn reactive_frame_responds_to_playback_energy_and_beats() {
    let paused = reactive_frame_from_playback(false, 2.0, 120.0, 0.9, 123, 1.0 / 60.0);
    assert_eq!(paused.bands, [0.0; SPECTRUM_BANDS]);
    assert_eq!(paused.rms, 0.0);
    assert_eq!(paused.beat, 0.0);

    let quiet = reactive_frame_from_playback(true, 0.02, 120.0, 0.15, 123, 1.0 / 60.0);
    let loud = reactive_frame_from_playback(true, 0.02, 120.0, 0.95, 123, 1.0 / 60.0);
    assert!(quiet.rms > 0.0);
    assert!(
        loud.rms > quiet.rms + 0.1,
        "loud {} quiet {}",
        loud.rms,
        quiet.rms
    );
    assert!(
        loud.beat > 0.6,
        "beat just after a 120 BPM beat was {}",
        loud.beat
    );

    // 120 BPM means a beat every 0.5 s. 0.27 s after a beat is off-beat.
    let on_beat = reactive_frame_from_playback(true, 2.02, 120.0, 0.7, 9, 1.0 / 60.0);
    let off_beat = reactive_frame_from_playback(true, 2.27, 120.0, 0.7, 9, 1.0 / 60.0);
    assert!(on_beat.beat > 0.7);
    assert!(off_beat.beat < 0.25);
    assert!(on_beat.bass > off_beat.bass);

    let same = reactive_frame_from_playback(true, 0.02, 120.0, 0.7, 9, 1.0 / 60.0);
    let repeat = reactive_frame_from_playback(true, 0.02, 120.0, 0.7, 9, 1.0 / 60.0);
    assert_eq!(same, repeat);
    let other_seed = reactive_frame_from_playback(true, 0.02, 120.0, 0.7, 10, 1.0 / 60.0);
    assert_ne!(same.bands, other_seed.bands);
    for f in [&quiet, &loud, &on_beat, &off_beat, &same, &other_seed] {
        assert!(f
            .bands
            .iter()
            .all(|b| b.is_finite() && (0.0..=1.0).contains(b)));
        assert!((0.0..=1.0).contains(&f.rms));
        assert!((0.0..=1.0).contains(&f.beat));
        assert!((0.0..=1.0).contains(&f.bass));
        assert!((0.0..=1.0).contains(&f.mid));
        assert!((0.0..=1.0).contains(&f.treble));
        assert!((0.0..=1.0).contains(&f.onset));
        assert_eq!(f.bpm, 120.0);
    }
}

#[test]
fn demo_audio_engine_starts_without_panicking_and_ticks() {
    let mut engine = DemoAudioEngine::start(77);
    assert!(engine.is_enabled());
    engine.set_mood(0.5, 0.6, 88.0);

    let mut saw_energy = false;
    let mut loudest = AudioFrame::silence();
    for _ in 0..120 {
        let f = engine.tick(1.0 / 60.0);
        if f.rms > loudest.rms {
            loudest = f;
        }
        if f.rms > 0.002 {
            saw_energy = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        saw_energy,
        "engine produced no energy (device_active={}, error={:?})",
        engine.is_device_active(),
        engine.error()
    );
    assert!(loudest.rms.is_finite());

    engine.set_enabled(false);
    assert!(!engine.is_enabled());
    let mut later = AudioFrame::silence();
    for _ in 0..90 {
        later = engine.tick(1.0 / 60.0);
    }
    assert!(
        later.rms < 0.02,
        "disabled engine should decay to silence, rms was {}",
        later.rms
    );

    // Re-enabling works and returns to sound on the virtual or real device.
    engine.set_enabled(true);
    let mut resumed = false;
    for _ in 0..40 {
        let f = engine.tick(1.0 / 60.0);
        if f.rms > 0.002 {
            resumed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(resumed, "engine did not resume after re-enabling");
}
