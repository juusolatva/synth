//! A string in the voices: its pitch, what a new pick does to a sounding
//! voice, release, sleep and the ringing strings.

use project::patch::{ModDest, ModSlot, ModSource, SoundModel};

use super::*;

mod events;
mod ringing;
mod sources;

/// A plain string: no beating, so that it has one pitch, the filter open and
/// no velocity sensitivity. Sustain 1, so only the string dies.
fn string_patch() -> SynthPatch {
    let mut patch = SynthPatch {
        model: SoundModel::String,
        ..SynthPatch::sine()
    };
    patch.string.voice.beat_cents = 0.0;
    patch
}

fn string_with(change: impl FnOnce(&mut SynthPatch)) -> SynthPatch {
    let mut patch = string_patch();
    change(&mut patch);
    patch
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

/// The left channel of `seconds`, with `events` in the first block.
fn play(s: &mut SynthInstrument, events: &[TimedEvent], seconds: f32) -> Vec<f32> {
    run(s, events, blocks(seconds)).0
}

/// How strong `x` is at `hz`, under a Hann window.
fn strength(x: &[f32], rate: f32, hz: f64) -> f64 {
    let step = std::f64::consts::TAU * hz / f64::from(rate);
    let around = std::f64::consts::TAU / x.len() as f64;
    let (mut re, mut im) = (0.0, 0.0);
    for (n, &v) in x.iter().enumerate() {
        let v = f64::from(v) * (0.5 - 0.5 * (around * n as f64).cos());
        let (sin, cos) = (step * n as f64).sin_cos();
        re += v * cos;
        im += v * sin;
    }
    re.hypot(im)
}

/// The pitch of `x` near the MIDI note `note`, in cents from it.
fn cents_off(x: &[f32], rate: f32, note: u8) -> f64 {
    let hz = 440.0 * ((f64::from(note) - 69.0) / 12.0).exp2();
    let at = |cents: f64| strength(x, rate, hz * (cents / 1200.0).exp2());
    let grid = (-8..=8).map(|k| f64::from(k) * 5.0);
    let mut best = grid
        .map(|c| (at(c), c))
        .fold((0.0, 0.0), |a, b| if b.0 > a.0 { b } else { a })
        .1;
    let mut half = 2.5;
    while half > 0.01 {
        let tried = [best - half, best, best + half].map(|c| (at(c), c));
        best = tried
            .into_iter()
            .fold((0.0, best), |a, b| if b.0 > a.0 { b } else { a })
            .1;
        half /= 2.0;
    }
    best
}

/// The settled pitch of `note` as `patch` plays it at `rate`.
fn pitch_of(rate: f32, patch: SynthPatch, note: u8) -> f64 {
    let mut s = SynthInstrument::new(rate, patch);
    let count = (1.3 * rate / BLOCK as f32) as usize;
    let out = run(&mut s, &[on(note, 100)], count).0;
    cents_off(&out[(0.8 * rate) as usize..], rate, note)
}

#[test]
fn the_string_is_in_tune_through_the_instrument() {
    // The oscillators' tuning and Osc 1's own pitch slot do not move a string.
    let patch = string_with(|p| {
        p.oscs[0].semis = 7.0;
        p.oscs[0].cents = 30.0;
        p.mods.0[0] = ModSlot {
            from: ModSource::Velocity,
            to: ModDest::Osc1Pitch,
            amount: 0.5,
            ..ModSlot::default()
        };
    });
    for rate in [44_100.0, 192_000.0] {
        for note in [40, 69, 88] {
            let off = pitch_of(rate, patch, note);
            assert!(off.abs() < 1.0, "{note} at {rate}: {off} cents");
        }
    }
}

#[test]
fn the_pitch_slot_and_the_pitch_envelope_move_it() {
    let up_two = string_with(|p| {
        p.mods.0[0] = ModSlot {
            from: ModSource::Velocity,
            to: ModDest::Pitch,
            amount: 2.0 / ModDest::Pitch.full_scale(),
            ..ModSlot::default()
        };
        p.pitch_env_semis = 3.0;
        p.pitch_env_decay_s = 0.05;
    });
    let mut s = synth(up_two);
    let out = play(&mut s, &[on(57, 127)], 1.3);
    let off = cents_off(&out[(0.8 * SR) as usize..], SR, 59);
    assert!(off.abs() < 1.0, "{off} cents from two semitones up");
}

#[test]
fn a_fresh_pluck_is_about_as_loud_as_a_saw() {
    let saw = string_with(|p| {
        p.model = SoundModel::Synth;
        p.oscs[0].wave = Waveform::Saw;
    });
    let level = |patch| peak(&play(&mut synth(patch), &[on(52, 127)], 0.1));
    let ratio = level(string_patch()) / level(saw);
    assert!((0.6..1.5).contains(&ratio), "{ratio}");
}

#[test]
fn the_noise_source_still_sounds_on_a_string() {
    // A decay too short to matter leaves mostly the noise after a second.
    let noisy = |level| {
        string_with(|p| {
            p.string.voice.decay_s = 0.3;
            p.noise_level = level;
        })
    };
    let late = |patch| rms(&play(&mut synth(patch), &[on(64, 127)], 2.0)[(1.5 * SR) as usize..]);
    assert!(late(noisy(0.5)) > 100.0 * late(noisy(0.0)));
}

#[test]
fn hostile_string_params_never_produce_nan_or_runaway_output() {
    let values = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        1e30,
        -1e30,
        -0.0,
    ];
    for v in values {
        for id in p::STRING_DECAY_S..=p::STRING_FEEDBACK {
            let mut s = synth(string_patch());
            let events = [on(60, 127), on(127, 127), on(0, 1), param(id, v)];
            let out = play(&mut s, &events, 0.2);
            assert!(out.iter().all(|x| x.is_finite()), "{id:#06x} = {v}");
            assert!(peak(&out) < 2.0, "{id:#06x} = {v}: {}", peak(&out));
        }
    }
}

#[test]
fn sixteen_strings_with_everything_up_stay_bounded() {
    let mut s = synth(string_with(|p| {
        p.string.ring = 1.0;
        p.string.voice.feedback = 1.0;
        p.string.voice.unevenness = 1.0;
        p.string.voice.decay_s = 20.0;
        p.noise_level = 0.2;
    }));
    let chord: Vec<TimedEvent> = (0..16).map(|k| on(40 + 3 * k, 127)).collect();
    let out = play(&mut s, &chord, 3.0);
    assert!(out.iter().all(|x| x.is_finite()));
    assert!(peak(&out) < 16.0 * VOICE_GAIN * 2.0, "{}", peak(&out));
}

#[test]
fn a_string_that_died_under_a_held_key_sleeps_until_the_next_pick() {
    let mut s = synth(string_with(|p| p.string.voice.decay_s = 0.3));
    play(&mut s, &[on(76, 100)], 3.0);
    assert_eq!(s.active_voices(), 1, "the key is held");
    assert!(s.voices[0].is_string_asleep());
    let asleep = peak(&play(&mut s, &[], 0.1));
    assert!(asleep < 1e-6, "{asleep}");
    let again = play(&mut s, &[on(76, 100)], 0.1);
    assert!(!s.voices[0].is_string_asleep());
    assert!(peak(&again) > 0.05);
}
