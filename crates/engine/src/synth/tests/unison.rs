//! Unison as a voice plays it: the copies, their two channels and what moves
//! them.

use dsp::osc::Osc;
use dsp::svf::Svf;
use dsp::unison::{Stack, Unison};
use project::patch::{ModDest, ModSlot, ModSource, NoiseKind};

use super::*;
use crate::synth::patch::MAX_CUTOFF_HZ;

/// A full-level sine patch turned into a saw of `voices` copies.
fn stacked(voices: u8, spread: f32) -> SynthPatch {
    let mut patch = SynthPatch::sine();
    patch.oscs[0] = OscSettings {
        wave: Waveform::Saw,
        level: 0.8,
        unison_voices: voices,
        uni_detune_cents: 25.0,
        ..OscSettings::default()
    };
    patch.unison_spread = spread;
    patch
}

/// [`stacked`] through a low, ringing filter, whose state shows.
fn ringing(voices: u8, spread: f32) -> SynthPatch {
    let mut patch = stacked(voices, spread);
    patch.filter.cutoff_hz = 300.0;
    patch.filter.resonance = 0.9;
    patch
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

/// The largest difference, relative to the peak of `want`.
fn difference(got: &[f32], want: &[f32]) -> f32 {
    let worst = got
        .iter()
        .zip(want)
        .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
    worst / peak(want)
}

#[test]
fn a_voice_with_an_open_filter_plays_what_the_bank_plays() {
    let (left, right) = run(&mut synth(stacked(7, 1.0)), &[on(69, 127)], 400);
    let mut osc = Osc::new(SR);
    osc.set_wave(Waveform::Saw);
    osc.set_freq(440.0);
    let mut bank = Unison::default();
    let stack = Stack {
        voices: 7,
        detune_cents: 25.0,
        spread: 1.0,
    };
    bank.follow(stack, &mut osc);
    let mut filters = [Svf::new(SR), Svf::new(SR)];
    filters.iter_mut().for_each(|f| f.set(MAX_CUTOFF_HZ, 0.0));
    let want: Vec<[f32; 2]> = (0..left.len())
        .map(|_| {
            let sample = bank.next_sample(&osc, None);
            std::array::from_fn(|k| filters[k].process(sample[k] * 0.8) * VOICE_GAIN)
        })
        .collect();
    // Past the attack the amp envelope is at 1.
    for i in 4800..left.len() {
        let got = [left[i], right[i]];
        for k in 0..2 {
            assert!(
                (got[k] - want[i][k]).abs() < 1e-4,
                "frame {i}: {got:?} against {:?}",
                want[i]
            );
        }
    }
    assert_ne!(left, right);
}

#[test]
fn every_note_from_silence_starts_alike() {
    let mut s = synth(stacked(7, 1.0));
    let first = run(&mut s, &[on(57, 127)], 50);
    run(&mut s, &[off(57)], 200);
    assert_eq!(s.active_voices(), 0);
    assert_eq!(run(&mut s, &[on(57, 127)], 50), first);
}

#[test]
fn a_voice_is_in_mono_until_copies_are_spread() {
    let narrow = run(&mut synth(stacked(7, 0.0)), &[on(57, 127)], 50);
    assert_eq!(narrow.0, narrow.1);
    let alone = run(&mut synth(stacked(1, 1.0)), &[on(57, 127)], 50);
    assert_eq!(alone.0, alone.1);
    // A second oscillator with copies does not count while it is silent.
    let mut patch = stacked(1, 1.0);
    patch.oscs[1].unison_voices = 7;
    let silent = run(&mut synth(patch), &[on(57, 127)], 50);
    assert_eq!(silent.0, silent.1);
}

#[test]
fn a_sounding_mono_voice_turns_stereo_without_a_step() {
    for (from, turn) in [
        (ringing(7, 0.0), param(p::UNISON_SPREAD, 1.0)),
        (ringing(1, 1.0), param(p::osc(0, p::OSC_UNISON), 7.0)),
    ] {
        let mut s = synth(from);
        let (before, _) = run(&mut s, &[on(45, 127)], 100);
        let (left, right) = run(&mut s, &[turn], 100);
        assert_ne!(left, right);
        // Both filters carry on from the state of the one before.
        for side in [left, right] {
            let step = (side[0] - before[before.len() - 1]).abs();
            assert!(step < 0.1 * peak(&before), "{step}");
        }
    }
}

/// The largest step between two samples.
fn largest_step(x: &[f32]) -> f32 {
    x.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
}

#[test]
fn a_jump_of_the_spread_does_not_click() {
    // Sines show a step that a saw's own edges would hide.
    let mut patch = stacked(7, 0.0);
    patch.oscs[0].wave = Waveform::Sine;
    for (from, to) in [(0.0, 1.0), (1.0, 0.0)] {
        patch.unison_spread = from;
        for wait in 100..130 {
            let mut s = synth(patch);
            let (before, _) = run(&mut s, &[on(48, 127)], wait);
            let turn = param(p::UNISON_SPREAD, to);
            let (moving, _) = run(&mut s, &[turn], 20);
            let (after, _) = run(&mut s, &[], 400);
            let steady = largest_step(&before).max(largest_step(&after));
            let join = [before[before.len() - 1], moving[0]];
            let step = largest_step(&moving).max(largest_step(&join));
            assert!(step < 1.5 * steady, "{from} to {to}: {step}, not {steady}");
        }
    }
}

#[test]
fn a_held_note_goes_back_to_one_oscillator() {
    let mut s = synth(stacked(7, 1.0));
    run(&mut s, &[on(57, 127)], 200);
    run(&mut s, &[param(p::osc(0, p::OSC_UNISON), 1.0)], 400);
    let (left, right) = run(&mut s, &[], 100);
    assert!(difference(&right, &left) < 1e-3);
}

#[test]
fn a_stereo_voice_stays_stereo_until_a_note_from_silence() {
    for turn in [
        param(p::UNISON_SPREAD, 0.0),
        param(p::osc(0, p::OSC_UNISON), 1.0),
    ] {
        let mut s = synth(ringing(7, 1.0));
        run(&mut s, &[on(45, 127)], 100);
        // The two filters ring on with what each had.
        let (left, right) = run(&mut s, &[turn], 4);
        assert_ne!(left, right);
        run(&mut s, &[off(45)], 400);
        assert_eq!(s.active_voices(), 0);
        let (left, right) = run(&mut s, &[on(45, 127)], 50);
        assert_eq!(left, right);
    }
}

#[test]
fn a_new_count_on_a_held_note_does_not_jump_in_level() {
    let mut s = synth(stacked(1, 0.0));
    let (before, _) = run(&mut s, &[on(45, 127)], 100);
    for voices in [7.0, 2.0, 8.0, 1.0, 7.0] {
        let turn = param(p::osc(0, p::OSC_UNISON), voices);
        let (after, _) = run(&mut s, &[turn], 100);
        // All copies in step would be the square root of their number.
        let ratio = peak(&after) / peak(&before);
        assert!(ratio < 1.9, "{voices}: {ratio}");
    }
}

/// What the matrix does to an oscillator it does to every copy: a slot fed by
/// a full velocity sounds like the patch set that much higher.
#[test]
fn the_mod_slots_move_every_copy_alike() {
    type Set = fn(&mut SynthPatch);
    let cases: [(ModDest, f32, Set); 4] = [
        (ModDest::Pitch, 0.25, |p| p.oscs[0].semis += 3.0),
        (ModDest::Osc1Pitch, -0.25, |p| p.oscs[0].semis -= 3.0),
        (ModDest::PulseWidth, -0.5, |p| p.oscs[0].pulse_width = 0.3),
        (ModDest::Osc1Level, -0.5, |p| p.oscs[0].level = 0.3),
    ];
    let mut base = stacked(5, 1.0);
    base.oscs[0].wave = Waveform::Square;
    let play = |patch| run(&mut synth(patch), &[on(57, 127)], 150);
    for (to, amount, set) in cases {
        let mut slotted = base;
        slotted.mods.0[0] = ModSlot {
            from: ModSource::Velocity,
            to,
            amount,
            via: ModSource::Off,
        };
        let mut set_so = base;
        set(&mut set_so);
        let (got, want) = (play(slotted), play(set_so));
        for (got, want) in [(&got.0, &want.0), (&got.1, &want.1)] {
            let off = difference(got, want);
            assert!(off < 2e-3, "{to:?}: {off}");
        }
        assert!(difference(&play(base).0, &want.0) > 0.02, "{to:?}");
    }
}

#[test]
fn pitch_noise_and_a_fixed_frequency_reach_the_copies() {
    let play = |patch| run(&mut synth(patch), &[on(57, 127)], 100).0;
    let plain = stacked(5, 0.0);
    let mut noisy = plain;
    noisy.noise_fm_depth = 0.2;
    assert!(difference(&play(noisy), &play(plain)) > 0.05);
    let mut fixed = plain;
    fixed.oscs[0].fixed_freq_hz = 220.0;
    // Note 57 is 220 Hz.
    assert!(difference(&play(fixed), &play(plain)) < 1e-4);
}

/// Everything that moves a voice at once: level envelopes, pink noise, a
/// moving filter, tremolo, and mod slots on a level, the volume and the pan.
fn busy() -> SynthPatch {
    let mut patch = ringing(1, 0.0);
    patch.oscs[0].env_decay_s = 0.2;
    patch.noise_level = 0.3;
    patch.noise_env_decay_s = 0.3;
    patch.noise_kind = NoiseKind::Pink;
    patch.filter_env.decay_s = 0.1;
    patch.routing.filter_env_oct = 3.0;
    patch.routing.lfo_to_cutoff_oct = 1.0;
    patch.routing.lfo_to_amp = 0.7;
    patch.lfo.rate_hz = 30.0;
    patch.lfo2.rate_hz = 23.0;
    let slots = [
        (ModSource::Lfo1, ModDest::Volume, 0.6),
        (ModSource::Lfo2, ModDest::Pan, 0.8),
        (ModSource::Lfo2, ModDest::Osc1Level, 0.3),
        // Turns nothing up, but makes the third oscillator sound at level 0.
        (ModSource::Velocity, ModDest::Osc3Level, 0.0),
    ];
    for (slot, (from, to, amount)) in patch.mods.0.iter_mut().zip(slots) {
        *slot = ModSlot {
            from,
            to,
            amount,
            via: ModSource::Off,
        };
    }
    patch
}

/// A held note with the filter's cutoff, mode and drive changed on the way,
/// the last two between control ticks.
fn played_and_turned(patch: SynthPatch) -> (Vec<f32>, Vec<f32>) {
    let mut s = synth(patch);
    let (mut left, mut right) = run(&mut s, &[on(57, 100)], 100);
    let turns = [
        (0, p::FILTER_CUTOFF_HZ, 2500.0),
        (7, p::FILTER_MODE, 1.0),
        (23, p::FILTER_DRIVE, 0.8),
    ];
    for (frame, id, value) in turns {
        let turn = TimedEvent {
            frame,
            ..param(id, value)
        };
        let (l, r) = run(&mut s, &[turn], 40);
        left.extend(l);
        right.extend(r);
    }
    (left, right)
}

/// Copies that add nothing take the voice down the unison path, in mono or
/// with two filters, and it has to play the same there.
#[test]
fn the_unison_path_plays_a_voice_as_the_plain_path_does() {
    let plain = busy();
    let want = played_and_turned(plain);
    assert_ne!(want.0, want.1);
    for spread in [0.0, 0.5] {
        let mut patch = plain;
        patch.oscs[2].unison_voices = 7;
        patch.unison_spread = spread;
        let got = played_and_turned(patch);
        for (side, (got, want)) in [(&got.0, &want.0), (&got.1, &want.1)]
            .into_iter()
            .enumerate()
        {
            let off = difference(got, want);
            assert!(off < 1e-5, "spread {spread}, side {side}: {off}");
        }
    }
}
