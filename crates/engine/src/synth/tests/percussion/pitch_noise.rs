//! Pitch noise: noise modulating the oscillator pitches (PLAN.md 3.3).

use super::*;

/// The sine patch with pitch noise. It has no noise source.
fn noisy(depth: f32, rate_hz: f32) -> SynthPatch {
    SynthPatch {
        noise_fm_depth: depth,
        noise_fm_rate_hz: rate_hz,
        ..SynthPatch::sine()
    }
}

#[test]
fn depth_zero_takes_the_old_path_whatever_the_rate() {
    assert_eq!(held(noisy(0.0, 5000.0)), held(SynthPatch::sine()));
    let hiss_with_rate = SynthPatch {
        noise_fm_rate_hz: 5000.0,
        ..hiss(HALF_S)
    };
    assert_eq!(held(hiss_with_rate), held(hiss(HALF_S)));
}

/// The RMS of the period-by-period deviation from 1760 Hz.
fn rms_deviation(sample_rate: f32) -> f32 {
    let mut s = SynthInstrument::new(sample_rate, noisy(0.1, 50.0));
    let out = run(&mut s, &[on(93, 127)], blocks(6.0 * sample_rate / SR)).0;
    let devs: Vec<f32> = periods(&out)
        .into_iter()
        // `periods` counts at SR.
        .map(|(_, hz)| hz * sample_rate / SR / 1760.0 - 1.0)
        .collect();
    (devs.iter().map(|d| d * d).sum::<f32>() / devs.len() as f32).sqrt()
}

#[test]
fn the_pitch_moves_by_the_depth_without_a_noise_source() {
    for sample_rate in [44_100.0, 96_000.0] {
        let rms = rms_deviation(sample_rate);
        assert!((rms / 0.1 - 1.0).abs() < 0.12, "{rms} at {sample_rate}");
    }
}

#[test]
fn a_faster_rate_sounds_different() {
    assert_ne!(held(noisy(0.1, 100.0)), held(noisy(0.1, 1000.0)));
}

#[test]
fn a_live_change_reaches_sounding_and_idle_voices() {
    // Depth and rate together, then each alone: either must reach the voices.
    let changes: [(SynthPatch, Change, SynthPatch); 4] = [
        (
            SynthPatch::sine(),
            |s| {
                s.set_param(ParamId::synth(0, p::NOISE_FM_DEPTH), 0.2);
                s.set_param(ParamId::synth(0, p::NOISE_FM_RATE_HZ), 800.0);
            },
            noisy(0.2, 800.0),
        ),
        (
            SynthPatch::sine(),
            |s| s.set_patch(&noisy(0.2, 800.0)),
            noisy(0.2, 800.0),
        ),
        (
            SynthPatch::sine(),
            |s| s.set_param(ParamId::synth(0, p::NOISE_FM_DEPTH), 0.2),
            noisy(0.2, 300.0),
        ),
        (
            noisy(0.2, 300.0),
            |s| s.set_param(ParamId::synth(0, p::NOISE_FM_RATE_HZ), 800.0),
            noisy(0.2, 800.0),
        ),
    ];
    for (from, change, to) in changes {
        let want = held(to);
        // Idle voices, then a note.
        let mut s = synth(from);
        change(&mut s);
        assert_eq!(run(&mut s, &[on(93, 127)], blocks(0.5)).0, want);
        // A voice that sounds and has not rendered yet.
        let mut s = synth(from);
        s.handle(NoteEvent::On {
            pitch: 93,
            vel: 127,
        });
        change(&mut s);
        assert_eq!(run(&mut s, &[], blocks(0.5)).0, want);
    }
}

#[test]
fn a_fixed_second_oscillator_is_bent_too() {
    let patch = |depth| {
        let mut patch = noisy(depth, 300.0);
        patch.oscs[0].level = 0.0;
        patch.oscs[1] = OscSettings {
            level: 1.0,
            fixed_freq_hz: 1000.0,
            ..OscSettings::default()
        };
        patch
    };
    let straight = held(patch(0.0));
    assert!(peak(&straight) > 0.1);
    assert_ne!(held(patch(0.1)), straight);
}

#[test]
fn the_extremes_stay_finite_and_bounded() {
    for sample_rate in [8_000.0, 44_100.0, 192_000.0] {
        for rate_hz in [10.0, 5000.0] {
            let mut patch = noisy(0.5, rate_hz);
            patch.pitch_env_semis = 48.0;
            patch.oscs[1] = OscSettings {
                wave: Waveform::Square,
                level: 1.0,
                fixed_freq_hz: 20_000.0,
                ..OscSettings::default()
            };
            let mut s = SynthInstrument::new(sample_rate, patch);
            let out = run(&mut s, &[on(127, 127)], 400).0;
            assert!(out.iter().all(|x| x.is_finite()));
            assert!(peak(&out) < 4.0, "{}", peak(&out));
        }
    }
}

#[test]
fn pitch_noise_settings_are_sanitized() {
    let s = noisy(9.0, 1.0).sanitized();
    assert_eq!((s.noise_fm_depth, s.noise_fm_rate_hz), (0.5, 10.0));
    let s = noisy(f32::NAN, f32::NAN).sanitized();
    assert_eq!((s.noise_fm_depth, s.noise_fm_rate_hz), (0.0, 300.0));
}
