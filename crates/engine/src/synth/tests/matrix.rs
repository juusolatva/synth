//! The mod slots, LFO 2, the mod envelope and the noise colour, as they sound.

use dsp::adsr::AdsrParams;
use dsp::lfo::LfoWave;
use dsp::pitch::midi_to_hz;
use project::patch::{LfoSync, ModDest, ModSlot, ModSource, NoiseKind};

use super::*;
use crate::synth::{DrumKit, PadConfig, compile_patch};

fn slot(from: ModSource, to: ModDest, amount: f32) -> ModSlot {
    ModSlot {
        from,
        to,
        amount,
        via: ModSource::Off,
    }
}

fn with_slots(mut patch: SynthPatch, slots: &[ModSlot]) -> SynthPatch {
    patch.mods.0[..slots.len()].copy_from_slice(slots);
    patch
}

/// Two oscillators, a quiet third and noise into a half-closed filter, so
/// that every destination has something to move.
fn rich() -> SynthPatch {
    let mut patch = SynthPatch::sine();
    patch.oscs[0] = OscSettings {
        wave: Waveform::Saw,
        level: 0.6,
        ..OscSettings::default()
    };
    patch.oscs[1] = OscSettings {
        wave: Waveform::Square,
        level: 0.3,
        semis: -12.0,
        ..OscSettings::default()
    };
    patch.oscs[2] = OscSettings {
        level: 0.2,
        semis: 7.0,
        ..OscSettings::default()
    };
    patch.noise_level = 0.1;
    patch.filter.cutoff_hz = 1000.0;
    patch.filter.resonance = 0.2;
    patch
}

/// A key press.
#[derive(Debug, Clone, Copy)]
struct Hit {
    note: u8,
    vel: u8,
}

/// The note that most patches are compared on.
const LOW_A: Hit = Hit { note: 57, vel: 127 };
const MIDDLE_C: Hit = Hit { note: 60, vel: 100 };

fn play(patch: SynthPatch, hit: Hit) -> Vec<f32> {
    let (mut l, r) = run(&mut synth(patch), &[on(hit.note, hit.vel)], blocks(0.2));
    l.extend(r);
    l
}

/// The largest difference, relative to the peak of `want`.
fn difference(got: &[f32], want: &[f32]) -> f32 {
    let worst = got
        .iter()
        .zip(want)
        .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
    worst / peak(want)
}

/// A slot fed by a full velocity, a constant 1, has to sound like the patch
/// with the destination set that much higher.
#[test]
fn each_destination_moves_by_its_full_scale_times_the_amount() {
    type Set = fn(&mut SynthPatch);
    let cases: [(ModDest, f32, Set); 13] = [
        (ModDest::Pitch, 0.25, |p| {
            p.oscs.iter_mut().for_each(|o| o.semis += 3.0);
        }),
        (ModDest::Osc1Pitch, 0.5, |p| p.oscs[0].semis += 6.0),
        (ModDest::Osc2Pitch, -0.25, |p| p.oscs[1].semis -= 3.0),
        (ModDest::Osc3Pitch, 1.0, |p| p.oscs[2].semis += 12.0),
        (ModDest::Cutoff, 0.2, |p| p.filter.cutoff_hz = 2000.0),
        (ModDest::Resonance, 0.5, |p| p.filter.resonance = 0.7),
        (ModDest::PulseWidth, -0.5, |p| p.oscs[1].pulse_width = 0.3),
        (ModDest::Osc1Level, 0.3, |p| p.oscs[0].level = 0.9),
        (ModDest::Osc2Level, -1.0, |p| p.oscs[1].level = 0.0),
        (ModDest::Osc3Level, 0.5, |p| p.oscs[2].level = 0.7),
        (ModDest::NoiseLevel, 0.4, |p| p.noise_level = 0.5),
        (ModDest::Volume, 1.0, |p| p.trim_db += 6.020_6),
        (ModDest::Pan, 0.5, |p| p.pan = 0.5),
    ];
    let plain = play(rich(), LOW_A);
    for (to, amount, set) in cases {
        let slots = [slot(ModSource::Velocity, to, amount)];
        let got = play(with_slots(rich(), &slots), LOW_A);
        let mut want = rich();
        set(&mut want);
        let want = play(want, LOW_A);
        let off = difference(&got, &want);
        assert!(off < 2e-3, "{to:?}: {off} from the static patch");
        assert!(difference(&plain, &want) > 0.02, "{to:?} is audible");
    }
}

#[test]
fn levels_and_volume_are_clamped_and_pan_cannot_bring_back_a_side() {
    // Level past 1 stays 1, volume past 2 stays 2.
    let loud = |to, amount| {
        let slots = [slot(ModSource::Velocity, to, amount); 2];
        play(with_slots(rich(), &slots), LOW_A)
    };
    for to in [ModDest::Osc1Level, ModDest::Volume, ModDest::Resonance] {
        assert_eq!(loud(to, 1.0), loud(to, 0.9), "{to:?}");
    }
    let mut left = rich();
    left.pan = -1.0;
    let slots = [slot(ModSource::Velocity, ModDest::Pan, 1.0)];
    let out = play(with_slots(left, &slots), LOW_A);
    assert_eq!(peak(&out), 0.0);
}

#[test]
fn a_level_slot_does_not_bring_in_an_oscillator_the_sound_lacks() {
    let mut spec = project::patch::PatchSpec::default();
    spec.oscs.truncate(2);
    let plain = compile_patch(&spec);
    let quiet = play(plain, LOW_A);
    let raise = |to| {
        play(
            with_slots(plain, &[slot(ModSource::Velocity, to, 0.5)]),
            LOW_A,
        )
    };
    assert_eq!(raise(ModDest::Osc3Level), quiet);
    // The noise comes after the oscillators and is always there.
    for there in [ModDest::Osc2Level, ModDest::NoiseLevel] {
        assert!(difference(&raise(there), &quiet) > 0.02, "{there:?}");
    }
}

#[test]
fn a_change_of_the_number_of_oscillators_alone_reaches_the_slots() {
    let mut spec = project::patch::PatchSpec::default();
    spec.oscs.truncate(2);
    let raise = [slot(ModSource::Velocity, ModDest::Osc3Level, 0.8)];
    let two = with_slots(compile_patch(&spec), &raise);
    // A third one that sounds like the silent stand-in of a missing one.
    spec.oscs.push(project::patch::OscSpec {
        level: 0.0,
        ..Default::default()
    });
    let three = with_slots(compile_patch(&spec), &raise);
    assert_eq!(two.oscs, three.oscs);
    for (from, to) in [(two, three), (three, two)] {
        let mut swapped = synth(from);
        swapped.set_patch(&to);
        let note = [on(LOW_A.note, LOW_A.vel)];
        let got = run(&mut swapped, &note, 20);
        assert_eq!(got, run(&mut synth(to), &note, 20));
        assert_ne!(got, run(&mut synth(from), &note, 20));
    }
}

#[test]
fn a_fixed_frequency_oscillator_follows_the_pitch_slots() {
    let mut patch = SynthPatch::sine();
    patch.oscs[0].fixed_freq_hz = 500.0;
    let slots = [slot(ModSource::Velocity, ModDest::Pitch, 0.5)];
    let mut s = synth(with_slots(patch, &slots));
    run(&mut s, &[on(60, 127)], 2);
    let want = 500.0 * 2.0f32.powf(6.0 / 12.0);
    assert!((s.voices[0].osc_freq(0) - want).abs() < 0.01);
}

/// A sine whose pitch `slots` move, so that the sources can be read off it.
fn probe(slots: &[ModSlot]) -> SynthPatch {
    let mut patch = SynthPatch::sine();
    patch.amp_env.sustain = 0.6;
    patch.filter_env = AdsrParams {
        sustain: 0.3,
        decay_s: 0.05,
        ..patch.filter_env
    };
    patch.mod_env = AdsrParams {
        attack_s: 0.01,
        decay_s: 0.05,
        sustain: 0.8,
        release_s: 0.05,
    };
    patch.lfo.wave = LfoWave::Square;
    patch.lfo.rate_hz = 1.0;
    patch.lfo2.wave = LfoWave::Square;
    patch.lfo2.rate_hz = 3.0;
    with_slots(patch, slots)
}

/// How far the first voice's pitch is from its note, in semitones.
fn moved(s: &SynthInstrument) -> f32 {
    let voice = &s.voices[0];
    12.0 * (voice.osc_freq(0) / midi_to_hz(f32::from(voice.note()))).log2()
}

/// [`moved`] a quarter of a second into `hit`.
fn moved_by(patch: SynthPatch, hit: Hit) -> f32 {
    let mut s = synth(patch);
    run(&mut s, &[on(hit.note, hit.vel)], blocks(0.25));
    moved(&s)
}

#[test]
fn each_source_has_its_own_value() {
    use ModSource::{AmpEnv, FilterEnv, Key, Lfo1, Lfo2, ModEnv, Velocity};
    // Half of 12 semitones, so a source at 1 moves the pitch by 6.
    let at = |from, hit| moved_by(probe(&[slot(from, ModDest::Pitch, 0.5)]), hit);
    for (from, note, vel, want) in [
        // At 0.25 s the 1 Hz square is still up, the 3 Hz one is down.
        (Lfo1, 60, 100, 1.0),
        (Lfo2, 60, 100, -1.0),
        (AmpEnv, 60, 100, 0.6),
        (FilterEnv, 60, 100, 0.3),
        (ModEnv, 60, 100, 0.8),
        (Velocity, 60, 64, 64.0 / 127.0),
        (Key, 72, 100, 0.2),
        (Key, 36, 100, -0.4),
        (Key, 127, 100, 1.0),
    ] {
        let got = at(from, Hit { note, vel }) / 6.0;
        assert!((got - want).abs() < 0.01, "{from:?} at {note}: {got}");
    }
}

#[test]
fn via_scales_a_slot_and_slots_on_one_destination_add_up() {
    let scaled = ModSlot {
        via: ModSource::ModEnv,
        ..slot(ModSource::Velocity, ModDest::Pitch, 0.5)
    };
    let got = moved_by(probe(&[scaled]), Hit { note: 60, vel: 127 });
    assert!((got - 6.0 * 0.8).abs() < 0.05, "{got}");
    let two = [
        slot(ModSource::Velocity, ModDest::Pitch, 0.25),
        slot(ModSource::ModEnv, ModDest::Pitch, -0.5),
    ];
    let got = moved_by(probe(&two), Hit { note: 60, vel: 127 });
    assert!((got - (3.0 - 4.8)).abs() < 0.05, "{got}");
}

/// Sign changes of the vibrato that a square LFO makes, over two seconds.
fn flips(patch: SynthPatch) -> usize {
    flips_under(patch, BeatClock::default())
}

/// [`flips`] with the song at `clock`.
fn flips_under(patch: SynthPatch, clock: BeatClock) -> usize {
    let mut s = synth(patch);
    s.set_clock(&clock);
    let mut up = Vec::new();
    for b in 0..blocks(2.0) {
        let events = [on(60, 127)];
        run(&mut s, if b == 0 { &events } else { &[] }, 1);
        up.push(moved(&s) > 0.0);
    }
    up.windows(2).filter(|w| w[0] != w[1]).count()
}

#[test]
fn a_slot_moves_the_rate_of_either_lfo_by_octaves() {
    let fed_by = |lfo, to, amount| {
        let mut patch = probe(&[
            slot(lfo, ModDest::Pitch, 0.25),
            slot(ModSource::Velocity, to, amount),
        ]);
        patch.lfo.rate_hz = 2.0;
        patch.lfo2.rate_hz = 2.0;
        flips(patch)
    };
    for (lfo, to) in [
        (ModSource::Lfo1, ModDest::Lfo1Rate),
        (ModSource::Lfo2, ModDest::Lfo2Rate),
    ] {
        // Two flips per cycle: 2 Hz, then one octave up and down.
        for (amount, want) in [(0.0, 7), (0.25, 15), (-0.25, 3)] {
            let got = fed_by(lfo, to, amount);
            assert!(got.abs_diff(want) <= 1, "{lfo:?} {amount}: {got}");
        }
    }
}

#[test]
fn lfo_2_fades_in_on_its_own_and_restarts_with_each_note() {
    let mut patch = probe(&[slot(ModSource::Lfo2, ModDest::Pitch, 0.5)]);
    patch.lfo2.fade_s = 1.0;
    patch.lfo2.rate_hz = 0.1;
    let mut s = synth(patch);
    run(&mut s, &[on(60, 100)], blocks(0.25));
    assert!((moved(&s) - 1.5).abs() < 0.1, "{}", moved(&s));
    run(&mut s, &[], blocks(1.0));
    assert!((moved(&s) - 6.0).abs() < 0.01);

    patch.lfo2.fade_s = 0.0;
    patch.lfo2.wave = LfoWave::Sine;
    patch.lfo2.rate_hz = 3.0;
    let two_notes = |retrigger| {
        let mut patch = patch;
        patch.lfo2.retrigger = retrigger;
        let mut s = synth(patch);
        let first = run(&mut s, &[on(69, 100)], 100).0;
        run(&mut s, &[off(69)], blocks(1.0));
        run(&mut s, &[], 37);
        (first, run(&mut s, &[on(69, 100)], 100).0)
    };
    let (a, b) = two_notes(true);
    assert_eq!(a, b);
    let (a, b) = two_notes(false);
    assert!(difference(&a, &b) > 0.05, "runs on from the last note");
}

#[test]
fn the_mod_envelope_releases_with_the_note_and_never_ends_a_voice() {
    let mut patch = probe(&[slot(ModSource::ModEnv, ModDest::Pitch, 0.5)]);
    patch.mod_env.release_s = 5.0;
    let mut s = synth(patch);
    run(&mut s, &[on(60, 100)], blocks(0.25));
    run(&mut s, &[off(60)], blocks(0.3));
    assert_eq!(s.active_voices(), 0, "the amp envelope ends the voice");

    patch.amp_env.release_s = 5.0;
    patch.mod_env.release_s = 0.05;
    let mut s = synth(patch);
    run(&mut s, &[on(60, 100)], blocks(0.25));
    run(&mut s, &[off(60)], blocks(0.2));
    assert!(s.voices[0].mod_env_level() < 0.01);
    assert!(moved(&s).abs() < 0.1);

    patch.mod_env.release_s = 5.0;
    let mut s = synth(patch);
    run(&mut s, &[on(60, 100)], blocks(0.25));
    s.all_notes_off();
    run(&mut s, &[], blocks(PANIC_RELEASE_S * 0.9));
    assert!(s.voices[0].mod_env_level() < 0.1, "panic releases it fast");
}

fn slot_events(index: u8, slot: ModSlot) -> [TimedEvent; 4] {
    use p::ModField;
    let id = |field| p::mod_slot(index, field);
    [
        param(id(ModField::From), slot.from as u8 as f32),
        param(id(ModField::To), slot.to as u8 as f32),
        param(id(ModField::Amount), slot.amount),
        param(id(ModField::Via), slot.via as u8 as f32),
    ]
}

#[test]
fn a_slot_switched_on_a_sounding_note_ramps_from_neutral() {
    let mut s = synth(SynthPatch::sine());
    let mut plain = synth(SynthPatch::sine());
    run(&mut s, &[on(93, 127)], 20);
    run(&mut plain, &[on(93, 127)], 20);
    let mute = slot(ModSource::Velocity, ModDest::Volume, -1.0);
    let (l, _) = run(&mut s, &slot_events(0, mute), 2);
    let (want, _) = run(&mut plain, &[], 2);
    // Full at the first frame, half way after 8, silent from the next tick.
    assert_eq!(l[0], want[0]);
    assert!((l[8] - 0.5 * want[8]).abs() < 1e-3);
    assert!(peak(&l[1..16]) > 0.05);
    assert_eq!(peak(&l[16..]), 0.0);
}

#[test]
fn a_cleared_slot_ramps_back_and_leaves_nothing_behind() {
    for to in [ModDest::Volume, ModDest::Pan, ModDest::Resonance] {
        let slots = [slot(ModSource::Velocity, to, -1.0)];
        let mut s = synth(with_slots(rich(), &slots));
        let mut plain = synth(rich());
        run(&mut s, &[on(57, 127)], 20);
        run(&mut plain, &[on(57, 127)], 20);
        let off = slot(ModSource::Off, to, -1.0);
        let (l, r) = run(&mut s, &slot_events(0, off), 200);
        let (want_l, want_r) = run(&mut plain, &[], 200);
        // The oscillators kept their phases; the filter forgets the rest.
        let tail = 100 * BLOCK..;
        assert!(difference(&l[tail.clone()], &want_l[tail.clone()]) < 1e-5);
        assert!(difference(&r[tail.clone()], &want_r[tail]) < 1e-5, "{to:?}");
    }
    let slots = [slot(ModSource::Velocity, ModDest::Pitch, 1.0)];
    let mut s = synth(with_slots(rich(), &slots));
    run(&mut s, &[on(57, 127)], 4);
    let off = slot(ModSource::Velocity, ModDest::Off, 1.0);
    run(&mut s, &slot_events(0, off), 4);
    let mut plain = synth(rich());
    run(&mut plain, &[on(57, 127)], 4);
    assert_eq!(s.voices[0].osc_freq(0), plain.voices[0].osc_freq(0));
}

#[test]
fn clearing_a_level_slot_ramps_down_a_source_of_level_zero() {
    let mut patch = SynthPatch::sine();
    patch.oscs[0].level = 0.0;
    let full = slot(ModSource::Velocity, ModDest::Osc1Level, 1.0);
    let mut s = synth(with_slots(patch, &[full]));
    let mut kept = synth(with_slots(patch, &[full]));
    run(&mut s, &[on(93, 127)], 20);
    run(&mut kept, &[on(93, 127)], 20);
    let off = slot(ModSource::Off, ModDest::Osc1Level, 1.0);
    let (l, _) = run(&mut s, &slot_events(0, off), 100);
    let (want, _) = run(&mut kept, &[], 1);
    // Half way down after 8 frames, not gone at the first one.
    assert!(want[8].abs() > 0.1);
    assert!((l[8] - 0.5 * want[8]).abs() < 0.02, "{} {}", l[8], want[8]);
    assert_eq!(peak(&l[50 * BLOCK..]), 0.0);
}

#[test]
fn a_note_from_silence_starts_at_the_slots_own_values() {
    let slots = [slot(ModSource::Velocity, ModDest::Volume, -1.0)];
    let out = play(with_slots(rich(), &slots), LOW_A);
    assert_eq!(peak(&out), 0.0, "not one frame through");
}

#[test]
fn a_retriggered_voice_keeps_the_ramps_of_its_slots() {
    let slots = [slot(ModSource::Velocity, ModDest::Volume, -1.0)];
    let mut s = synth(with_slots(rich(), &slots));
    run(&mut s, &[on(57, 127)], 20);
    let (l, r) = run(&mut s, &[on(57, 127)], 20);
    assert_eq!(peak(&l).max(peak(&r)), 0.0, "not one frame through");
}

#[test]
fn a_voice_used_again_plays_like_a_new_one() {
    // The second slot moves the rate that the first one is heard by, and the
    // mod envelope is still falling when the amp envelope ends the voice.
    let mut patch = probe(&[
        slot(ModSource::Lfo1, ModDest::Pitch, 0.25),
        slot(ModSource::Velocity, ModDest::Lfo1Rate, 0.5),
        slot(ModSource::ModEnv, ModDest::Pitch, 0.5),
    ]);
    patch.lfo.wave = LfoWave::Sine;
    patch.lfo.retrigger = true;
    patch.mod_env.attack_s = 0.5;
    patch.mod_env.release_s = 5.0;
    let mut s = synth(patch);
    let first = run(&mut s, &[on(69, 100)], 100).0;
    run(&mut s, &[off(69)], blocks(1.0));
    assert_eq!(s.active_voices(), 0);
    assert_eq!(run(&mut s, &[on(69, 100)], 100).0, first);
}

#[test]
fn a_rate_slot_leaves_a_synced_lfo_alone() {
    for (lfo, to) in [
        (ModSource::Lfo1, ModDest::Lfo1Rate),
        (ModSource::Lfo2, ModDest::Lfo2Rate),
    ] {
        let flips_at = |amount| {
            let mut patch = probe(&[
                slot(lfo, ModDest::Pitch, 0.25),
                slot(ModSource::Velocity, to, amount),
            ]);
            patch.lfo.sync = LfoSync::N1_4;
            patch.lfo2.sync = LfoSync::N1_4;
            flips(patch)
        };
        assert_eq!(flips_at(0.25), flips_at(0.0), "{lfo:?}");
    }
}

/// A slot from `from`, switched on 100 blocks into a note, finds it where a
/// voice that had the slot from the start has it.
fn assert_has_run_on(patch: SynthPatch, clock: BeatClock, from: ModSource) {
    let full = slot(from, ModDest::Pitch, 0.5);
    let mut late = synth(patch);
    let mut read = synth(with_slots(patch, &[slot(from, ModDest::Pitch, 0.0)]));
    late.set_clock(&clock);
    read.set_clock(&clock);
    run(&mut late, &[on(60, 100)], 100);
    run(&mut read, &[on(60, 100)], 100);
    let mut heard = 0.0f32;
    for block in 0..100 {
        let events = slot_events(0, full);
        let events: &[TimedEvent] = if block == 0 { &events } else { &[] };
        run(&mut late, events, 1);
        run(&mut read, events, 1);
        assert_eq!(moved(&late), moved(&read), "{from:?}, block {block}");
        heard = heard.max(moved(&read).abs());
    }
    assert!(heard > 0.1, "{from:?} is heard");
}

#[test]
fn an_unread_lfo_2_and_mod_envelope_run_on_for_a_slot_switched_on_later() {
    let mut patch = probe(&[]);
    patch.lfo2.wave = LfoWave::Sine;
    patch.mod_env.attack_s = 1.0;
    for from in [ModSource::Lfo2, ModSource::ModEnv] {
        assert_has_run_on(patch, BeatClock::default(), from);
    }
    // Synced and not locked: the song stands still, or the note sets the phase.
    // At 999 bpm a 1/32T is far above the free LFO's fastest rate.
    for (sync, bpm) in [(LfoSync::N1_4, 120.0), (LfoSync::N1_32T, 999.0)] {
        for (retrigger, running) in [(false, false), (true, true)] {
            patch.lfo2.sync = sync;
            patch.lfo2.retrigger = retrigger;
            let clock = BeatClock {
                bpm,
                running,
                ..BeatClock::default()
            };
            assert_has_run_on(patch, clock, ModSource::Lfo2);
        }
    }
}

#[test]
fn a_synced_lfo_fades_in_as_a_free_one_does() {
    for from in [ModSource::Lfo1, ModSource::Lfo2] {
        // Retriggered with the song stopped, then locked to a song at its start.
        for retrigger in [true, false] {
            let mut patch = probe(&[slot(from, ModDest::Pitch, 0.5)]);
            for lfo in [&mut patch.lfo, &mut patch.lfo2] {
                // Up for the first four seconds.
                lfo.sync = LfoSync::N4_1;
                lfo.retrigger = retrigger;
                lfo.fade_s = 1.0;
            }
            let mut s = synth(patch);
            s.set_clock(&BeatClock {
                running: !retrigger,
                ..BeatClock::default()
            });
            run(&mut s, &[on(60, 100)], blocks(0.25));
            let early = moved(&s);
            assert!((early - 1.5).abs() < 0.1, "{from:?} {retrigger}: {early}");
            run(&mut s, &[], blocks(1.0));
            let full = moved(&s);
            assert!((full - 6.0).abs() < 0.01, "{from:?} {retrigger}: {full}");
        }
    }
}

#[test]
fn a_synced_lfo_may_run_faster_than_a_free_one() {
    let fast = BeatClock {
        bpm: 999.0,
        ..BeatClock::default()
    };
    for from in [ModSource::Lfo1, ModSource::Lfo2] {
        let mut patch = probe(&[slot(from, ModDest::Pitch, 0.25)]);
        patch.lfo.sync = LfoSync::N1_32T;
        patch.lfo2.sync = LfoSync::N1_32T;
        // 199.8 Hz and two flips a cycle, over two seconds.
        let got = flips_under(patch, fast);
        assert!(got.abs_diff(799) <= 3, "{from:?}: {got}");
    }
}

#[test]
fn a_source_that_a_slot_points_at_runs_while_its_level_is_zero() {
    let mut patch = SynthPatch::sine();
    patch.oscs[0].level = 0.0;
    let silent = [slot(ModSource::Velocity, ModDest::Osc1Level, 0.0)];
    let mut late = synth(with_slots(patch, &silent));
    let full = [slot(ModSource::Velocity, ModDest::Osc1Level, 1.0)];
    let mut always = synth(with_slots(patch, &full));
    assert_eq!(peak(&run(&mut late, &[on(69, 127)], 37).0), 0.0);
    run(&mut always, &[on(69, 127)], 37);
    let (a, _) = run(&mut late, &slot_events(0, full[0]), 100);
    let (b, _) = run(&mut always, &[], 100);
    // In phase with the one that was turned up all along.
    let tail = 50 * BLOCK..;
    assert!(peak(&b[tail.clone()]) > 0.1);
    assert!(difference(&a[tail.clone()], &b[tail]) < 1e-3);
}

#[test]
fn hostile_amounts_on_every_slot_stay_finite_and_bounded() {
    for amount in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30, -1e30] {
        let mut patch = rich();
        patch.lfo2.rate_hz = 40.0;
        let mut s = synth(patch);
        let mut events = vec![on(36, 127), on(60, 127), on(127, 127)];
        for (k, to) in ModDest::ALL[1..].chunks(2).enumerate().take(8) {
            let from = ModSource::ALL[1 + k % 7];
            events.extend(slot_events(k as u8, slot(from, to[0], 1.0)));
            events.push(param(p::mod_slot(k as u8, p::ModField::Amount), amount));
        }
        let (l, r) = run(&mut s, &events, 100);
        let mut events = Vec::new();
        for (k, to) in ModDest::ALL[1..].iter().skip(1).step_by(2).enumerate() {
            let hostile = slot(ModSource::Lfo2, *to, amount);
            events.extend(slot_events(k as u8, hostile));
        }
        let (l2, r2) = run(&mut s, &events, 100);
        for x in [l, r, l2, r2].concat() {
            assert!(x.is_finite() && x.abs() < 16.0, "{amount}: {x}");
        }
    }
}

/// A patch in which each of the new settings is heard.
fn deep() -> SynthPatch {
    let mut patch = rich();
    patch.noise_level = 0.3;
    patch.amp_env.release_s = 1.0;
    patch.routing.lfo_to_pitch_semis = 0.3;
    patch.lfo2.rate_hz = 5.0;
    patch.oscs[1].unison_voices = 3;
    patch.mod_env = AdsrParams {
        attack_s: 0.1,
        decay_s: 0.1,
        sustain: 0.5,
        release_s: 0.2,
    };
    let slots = [
        slot(ModSource::Lfo2, ModDest::Cutoff, 0.4),
        slot(ModSource::ModEnv, ModDest::Pitch, 0.5),
    ];
    with_slots(patch, &slots)
}

fn live_cases() -> Vec<(u16, f32)> {
    use p::ModField;
    let slot = |field, v| (p::mod_slot(0, field), v);
    vec![
        (p::MOD_ATTACK_S, 1.0),
        (p::MOD_DECAY_S, 2.0),
        (p::MOD_SUSTAIN, 1.0),
        (p::MOD_RELEASE_S, 3.0),
        (p::LFO2_WAVE, 3.0),
        (p::LFO2_RATE_HZ, 12.0),
        (p::LFO2_RETRIGGER, 1.0),
        (p::LFO2_FADE_S, 2.0),
        slot(ModField::From, ModSource::Velocity as u8 as f32),
        slot(ModField::To, ModDest::Osc2Level as u8 as f32),
        slot(ModField::Amount, -0.9),
        slot(ModField::Via, ModSource::ModEnv as u8 as f32),
        (p::NOISE_KIND, 1.0),
        (p::LFO_SYNC, LfoSync::N1_16 as u8 as f32),
        (p::LFO2_SYNC, LfoSync::N1_4 as u8 as f32),
        (p::osc(0, p::OSC_UNISON), 5.0),
        (p::osc(1, p::OSC_UNI_DETUNE), 60.0),
        (p::UNISON_SPREAD, 1.0),
    ]
}

/// What `inst` plays for a note, let go and played again, with `change`
/// applied while the first one sounds.
fn script(inst: &mut dyn Instrument, hit: Hit, change: impl Fn(&mut dyn Instrument)) -> Vec<f32> {
    let note = hit.note;
    let mut out = Vec::new();
    let mut part = |inst: &mut dyn Instrument, events: &[TimedEvent], n: usize| {
        for b in 0..n {
            let mut buf = StereoBuf::SILENT;
            inst.render(if b == 0 { events } else { &[] }, &mut buf);
            out.extend_from_slice(&buf.l);
        }
    };
    part(inst, &[on(note, hit.vel)], 10);
    change(inst);
    part(inst, &[], 200);
    // Long enough for the voice to end, so that the next note uses it again.
    part(inst, &[off(note)], 1000);
    part(inst, &[on(note, hit.vel)], 100);
    out
}

/// Each setting changed by knob and by lane on a sounding voice of the
/// instrument that `make` builds, whose parameters are addressed by `index`.
fn assert_reaches_a_sounding_voice<I: Instrument>(
    make: impl Fn() -> I,
    hit: Hit,
    index: impl Fn(u16) -> u16,
) {
    let still = script(&mut make(), hit, |_| {});
    for (id, v) in live_cases() {
        let knob = |inst: &mut dyn Instrument| inst.set_param(ParamId::synth(0, index(id)), v);
        let lane = |inst: &mut dyn Instrument| inst.set_lanes(&[(index(id), v)]);
        let turned = script(&mut make(), hit, knob);
        assert!(difference(&turned, &still) > 1e-3, "knob {id:#06x}");
        let driven = script(&mut make(), hit, lane);
        assert!(difference(&driven, &still) > 1e-3, "lane {id:#06x}");
    }
}

#[test]
fn every_new_setting_reaches_a_sounding_synth() {
    assert_reaches_a_sounding_voice(|| synth(deep()), LOW_A, |id| id);
}

#[test]
fn every_new_setting_reaches_a_sounding_pad() {
    let pad = PadConfig {
        note: 36,
        tune: 57,
        choke: 0,
        patch: deep(),
    };
    let kit = || DrumKit::new(SR, &[pad]);
    let hit = Hit { note: 36, ..LOW_A };
    assert_reaches_a_sounding_voice(kit, hit, |id| p::pad_param(0, id));
}

#[test]
fn pink_noise_is_duller_and_leaves_the_pitch_noise_white() {
    let mut patch = noise_patch(20_000.0);
    let white = play(patch, MIDDLE_C);
    patch.noise_kind = NoiseKind::Pink;
    let pink = play(patch, MIDDLE_C);
    let n = white.len() / 2;
    assert!(brightness(&pink[..n]) < 0.5 * brightness(&white[..n]));
    let mut patch = SynthPatch {
        noise_fm_depth: 0.3,
        ..SynthPatch::sine()
    };
    let white = play(patch, MIDDLE_C);
    patch.noise_kind = NoiseKind::Pink;
    assert_eq!(play(patch, MIDDLE_C), white);
}

/// A running song standing at `tick`.
fn standing_at(tick: f64) -> BeatClock {
    BeatClock {
        running: true,
        tick,
        ..BeatClock::default()
    }
}

/// Both LFOs sample and hold, locked to sixteenths, `from` moving the pitch.
fn locked_steps(from: ModSource) -> SynthPatch {
    let mut patch = probe(&[slot(from, ModDest::Pitch, 0.5)]);
    for lfo in [&mut patch.lfo, &mut patch.lfo2] {
        lfo.wave = LfoWave::SampleAndHold;
        lfo.sync = LfoSync::N1_16;
    }
    patch
}

/// The pitch steps of the first two voices, the second started later, over
/// eight sixteenths.
fn locked_chord(from: ModSource) -> Vec<[f32; 2]> {
    let mut s = synth(locked_steps(from));
    s.set_clock(&standing_at(0.0));
    run(&mut s, &[on(60, 127)], 5);
    run(&mut s, &[on(67, 127)], 1);
    (0..8)
        .map(|step| {
            s.set_clock(&standing_at(f64::from(step) * 240.0));
            run(&mut s, &[], 1);
            let of = |k: usize| {
                let voice = &s.voices[k];
                12.0 * (voice.osc_freq(0) / midi_to_hz(f32::from(voice.note()))).log2()
            };
            [of(0), of(1)]
        })
        .collect()
}

#[test]
fn a_locked_sample_and_hold_steps_a_chord_together_and_each_lfo_on_its_own() {
    let [one, two] = [ModSource::Lfo1, ModSource::Lfo2].map(locked_chord);
    for steps in [&one, &two] {
        assert!(steps.iter().all(|[a, b]| (a - b).abs() < 0.01), "{steps:?}");
        assert!(steps.windows(2).all(|w| w[0] != w[1]), "{steps:?}");
    }
    assert_ne!(one, two);
}

#[test]
fn a_locked_lfo_2_that_no_slot_reads_still_follows_the_song() {
    let mut patch = probe(&[]);
    patch.lfo2.wave = LfoWave::Saw;
    patch.lfo2.sync = LfoSync::N1_4;
    let mut s = synth(patch);
    // A quarter into its cycle, where the saw is half way up.
    s.set_clock(&standing_at(240.0));
    run(&mut s, &[on(60, 127)], 3);
    s.set_clock(&BeatClock::default());
    for (field, value) in [
        (p::ModField::From, ModSource::Lfo2 as u8 as f32),
        (p::ModField::To, ModDest::Pitch as u8 as f32),
        (p::ModField::Amount, 0.5),
    ] {
        s.set_param(ParamId::synth(0, p::mod_slot(0, field)), value);
    }
    run(&mut s, &[], 1);
    assert!((moved(&s) - 3.0).abs() < 0.1, "{}", moved(&s));
}

#[test]
fn a_kit_gives_its_clock_to_every_pad() {
    let pads = [36, 38].map(|note| PadConfig {
        note,
        tune: 57,
        choke: 0,
        patch: locked_steps(ModSource::Lfo2),
    });
    let play = |note, tick| {
        let mut kit = DrumKit::new(SR, &pads);
        kit.set_clock(&standing_at(tick));
        let mut buf = StereoBuf::SILENT;
        let mut out = Vec::new();
        for b in 0..20 {
            let events = [on(note, 127)];
            kit.render(if b == 0 { &events } else { &[] }, &mut buf);
            out.extend_from_slice(&buf.l);
            buf = StereoBuf::SILENT;
        }
        out
    };
    for note in [36, 38] {
        assert!(
            difference(&play(note, 240.0), &play(note, 0.0)) > 0.05,
            "{note}"
        );
    }
}
