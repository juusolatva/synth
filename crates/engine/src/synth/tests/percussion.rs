//! The percussion voice features (PLAN.md 3.3, 3.4): the pitch envelope,
//! fixed frequencies and the one-shot level envelopes.

use dsp::pitch::midi_to_hz;

mod noise_attack;
mod pitch_noise;

use super::*;

/// A level decay time in seconds (0 = off).
#[derive(Clone, Copy)]
struct Decay(f32);

const HELD: Decay = Decay(0.0);
const HALF_S: Decay = Decay(0.5);

/// A note-on in the block's last frame: after that block the voice has had
/// exactly one control tick.
fn late_on(pitch: u8) -> TimedEvent {
    TimedEvent {
        frame: BLOCK as u16 - 1,
        event: NoteEvent::On { pitch, vel: 127 },
    }
}

/// The frequency of oscillator 0 of voice 0 after `events`' block.
fn freq_after(patch: SynthPatch, events: &[TimedEvent]) -> f32 {
    let mut s = synth(patch);
    run(&mut s, events, 1);
    s.voices[0].osc_freq(0)
}

/// The pitch envelope of a sine patch.
struct Sweep {
    semis: f32,
    decay: Decay,
}

fn swept(sweep: &Sweep) -> SynthPatch {
    SynthPatch {
        pitch_env_semis: sweep.semis,
        pitch_env_decay_s: sweep.decay.0,
        ..SynthPatch::sine()
    }
}

/// `(time_s, hz)` of each period between rising zero crossings.
fn periods(x: &[f32]) -> Vec<(f32, f32)> {
    let crossings: Vec<f32> = x
        .windows(2)
        .enumerate()
        .filter(|(_, w)| w[0] < 0.0 && w[1] >= 0.0)
        .map(|(i, w)| i as f32 + w[0] / (w[0] - w[1]))
        .collect();
    crossings
        .windows(2)
        .map(|c| ((c[0] + c[1]) / 2.0 / SR, SR / (c[1] - c[0])))
        .collect()
}

#[test]
fn the_pitch_envelope_follows_its_formula() {
    let sweep = Sweep {
        semis: 24.0,
        decay: Decay(0.4),
    };
    let mut s = synth(swept(&sweep));
    let (l, _) = run(&mut s, &[on(57, 127)], blocks(0.3));
    let measured = periods(&l);
    assert!(measured.len() > 40);
    for (t, hz) in measured {
        let semis = sweep.semis * (-6.908 * t / sweep.decay.0).exp();
        let want = midi_to_hz(57.0 + semis);
        let tolerance = if t < 0.08 { 0.05 } else { 0.01 };
        assert!(
            (hz / want - 1.0).abs() < tolerance,
            "{hz} Hz at {t} s, want {want}"
        );
    }
}

#[test]
fn the_first_tick_has_the_full_amount_and_a_retrigger_restarts() {
    let patch = swept(&Sweep {
        semis: 24.0,
        decay: Decay(0.1),
    });
    let full = midi_to_hz(81.0);
    assert!((freq_after(patch, &[late_on(57)]) - full).abs() < 0.01);

    let mut s = synth(patch);
    run(&mut s, &[on(57, 127)], blocks(0.3));
    assert!((s.voices[0].osc_freq(0) - midi_to_hz(57.0)).abs() < 0.1);
    run(&mut s, &[late_on(57)], 1);
    assert!((s.voices[0].osc_freq(0) - full).abs() < 0.01);
}

/// A sine patch with oscillator 0 fixed at 200 Hz.
fn fixed() -> SynthPatch {
    let mut patch = SynthPatch::sine();
    patch.oscs[0].fixed_freq_hz = 200.0;
    patch
}

#[test]
fn a_fixed_oscillator_ignores_the_note_and_detune() {
    let render = |patch, note| run(&mut synth(patch), &[on(note, 127)], 40).0;
    let low = render(fixed(), 36);
    assert!(peak(&low) > 0.1);
    assert_eq!(low, render(fixed(), 84));
    let mut detuned = fixed();
    detuned.oscs[0].semis = 12.0;
    detuned.oscs[0].cents = 50.0;
    assert_eq!(low, render(detuned, 36));
}

#[test]
fn the_pitch_envelope_and_the_lfo_still_move_a_fixed_oscillator() {
    assert_eq!(freq_after(fixed(), &[late_on(36)]), 200.0);
    let env = SynthPatch {
        pitch_env_semis: 12.0,
        ..fixed()
    };
    assert!((freq_after(env, &[late_on(36)]) - 400.0).abs() < 0.01);
    // A square LFO starts at +1.
    let mut vibrato = fixed();
    vibrato.lfo.wave = dsp::lfo::LfoWave::Square;
    vibrato.routing.lfo_to_pitch_semis = 12.0;
    assert!((freq_after(vibrato, &[late_on(36)]) - 400.0).abs() < 0.01);
}

#[test]
fn a_fixed_frequency_can_be_turned_on_under_a_held_note() {
    let mut s = synth(SynthPatch::sine());
    run(&mut s, &[on(69, 127)], 4);
    run(&mut s, &[param(p::osc(0, p::OSC_FIXED_HZ), 200.0)], 4);
    assert_eq!(s.voices[0].osc_freq(0), 200.0);
    run(&mut s, &[param(p::osc(0, p::OSC_FIXED_HZ), 0.0)], 4);
    assert!((s.voices[0].osc_freq(0) - 440.0).abs() < 0.01);
}

/// A high sine (note 93) with the amp envelope held up.
fn tone(decay: Decay) -> SynthPatch {
    let mut patch = SynthPatch::sine();
    patch.oscs[0].env_decay_s = decay.0;
    patch
}

/// Noise only, held up by the amp envelope.
fn hiss(decay: Decay) -> SynthPatch {
    SynthPatch {
        noise_level: 1.0,
        noise_env_decay_s: decay.0,
        oscs: [OscSettings::default(); OSCS],
        ..SynthPatch::sine()
    }
}

/// A render with a level envelope and the same one without it.
struct Pair<'a> {
    out: &'a [f32],
    dry: &'a [f32],
}

impl Pair<'_> {
    /// Seconds until the level stays `db` under the dry one.
    fn time_to(&self, db: f64) -> f32 {
        const WINDOW: usize = 96;
        let limit = dsp::db::db_to_gain(db as f32);
        let at = self
            .out
            .chunks(WINDOW)
            .zip(self.dry.chunks(WINDOW))
            .position(|(a, b)| peak(a) < limit * peak(b))
            .expect("the level gets there");
        (at * WINDOW) as f32 / SR
    }

    /// Checks the -20 and -40 dB times against the decay time.
    fn assert_decays(&self, decay: Decay) {
        for (db, share) in [(-20.0, 0.34), (-40.0, 0.66)] {
            let got = self.time_to(db);
            let want = share * decay.0;
            assert!((got / want - 1.0).abs() < 0.1, "{db} dB: {got} not {want}");
        }
    }
}

fn assert_half_second_decay(out: &[f32], dry: &[f32]) {
    Pair { out, dry }.assert_decays(HALF_S);
}

/// One held note of `patch`, long enough for a 0.5 s decay.
fn held(patch: SynthPatch) -> Vec<f32> {
    run(&mut synth(patch), &[on(93, 127)], blocks(0.5)).0
}

#[test]
fn level_envelopes_decay_in_their_time() {
    assert_half_second_decay(&held(tone(HALF_S)), &held(tone(HELD)));
    assert_half_second_decay(&held(hiss(HALF_S)), &held(hiss(HELD)));
}

#[test]
fn each_level_envelope_shapes_only_its_source() {
    let mut both = tone(HELD);
    both.noise_env_decay_s = 0.01;
    assert_eq!(held(both), held(tone(HELD)), "a silent noise envelope");
    let mut noise = hiss(HELD);
    noise.oscs[1].env_decay_s = 0.01;
    assert_eq!(held(noise), held(hiss(HELD)));
}

#[test]
fn a_level_envelope_ignores_the_note_off_and_leaves_the_voice_alive() {
    let released = |decay| {
        let mut patch = tone(decay);
        patch.amp_env.release_s = 2.0;
        let mut s = synth(patch);
        let mut out = run(&mut s, &[on(93, 127)], 40).0;
        out.extend(run(&mut s, &[off(93)], blocks(0.45)).0);
        out
    };
    assert_half_second_decay(&released(HALF_S), &released(HELD));

    let mut s = synth(tone(Decay(0.05)));
    run(&mut s, &[on(93, 127)], blocks(0.2));
    assert_eq!(s.active_voices(), 1, "the amp envelope decides");
}

#[test]
fn a_retrigger_does_not_click() {
    let mut patch = tone(Decay(0.3));
    patch.amp_env.attack_s = 0.001;
    let single = max_step(&held(patch));
    // Re-hit about half way down, at several phases of the sine.
    for wait in 18..28 {
        let mut s = synth(patch);
        run(&mut s, &[on(93, 127)], wait);
        let (mut out, _) = run(&mut s, &[], 1);
        out.extend(run(&mut s, &[on(93, 127)], 40).0);
        assert!(
            max_step(&out) <= single * 1.01,
            "{} after {wait} blocks, a single hit has {single}",
            max_step(&out)
        );
    }
}

/// A way to change the level decay of a running synth to 0.5 s.
type Change = fn(&mut SynthInstrument);

const CHANGES: [Change; 2] = [
    |s| s.set_param(ParamId::synth(0, p::osc(0, p::OSC_ENV_DECAY_S)), 0.5),
    |s| s.set_patch(&tone(HALF_S)),
];

#[test]
fn a_live_decay_change_reaches_sounding_and_idle_voices() {
    let dry = held(tone(HELD));
    for before in [HELD, Decay(0.05)] {
        for change in CHANGES {
            // Idle voices, then a note.
            let mut s = synth(tone(before));
            change(&mut s);
            let out = run(&mut s, &[on(93, 127)], blocks(0.5)).0;
            assert_half_second_decay(&out, &dry);
        }
    }
    // A voice that already sounds (changed before it has decayed at all).
    for change in CHANGES {
        let mut s = synth(tone(Decay(30.0)));
        s.handle(NoteEvent::On {
            pitch: 93,
            vel: 127,
        });
        change(&mut s);
        let out = run(&mut s, &[], blocks(0.5)).0;
        assert_half_second_decay(&out, &dry);
    }
}

/// The first block after `change`, on a synth that has played a note for 0.1 s.
fn block_after(patch: SynthPatch, change: impl Fn(&mut SynthInstrument)) -> Vec<f32> {
    let mut s = synth(patch);
    run(&mut s, &[on(93, 127)], blocks(0.1));
    change(&mut s);
    run(&mut s, &[], 1).0
}

#[test]
fn a_decay_turned_on_under_a_held_note_starts_from_the_sounding_level() {
    // Over one block a 0.5 s decay barely moves from full level, so the
    // output stays that of the untouched note.
    let assert_continuous = |patch: SynthPatch, change: Change| {
        let untouched = block_after(patch, |_| {});
        let changed = block_after(patch, change);
        for (i, (a, b)) in changed.iter().zip(&untouched).enumerate() {
            assert!(
                (a - b).abs() < 0.03 * peak(&untouched),
                "{a} not {b} at {i}"
            );
        }
    };
    for change in CHANGES {
        assert_continuous(tone(HELD), change);
    }
    assert_continuous(hiss(HELD), |s| {
        s.set_param(ParamId::synth(0, p::NOISE_ENV_DECAY_S), 0.5);
    });
    // From there it decays in its time.
    let mut s = synth(tone(HELD));
    run(&mut s, &[on(93, 127)], blocks(0.1));
    CHANGES[0](&mut s);
    assert_half_second_decay(&run(&mut s, &[], blocks(0.5)).0, &held(tone(HELD)));
}

#[test]
fn a_decay_turned_on_with_the_note_keeps_its_attack() {
    let mut patch = hiss(HELD);
    patch.noise_env_attack_s = 0.1;
    let mut with = patch;
    with.noise_env_decay_s = 0.5;
    let mut s = synth(patch);
    s.handle(NoteEvent::On {
        pitch: 93,
        vel: 127,
    });
    s.set_patch(&with);
    assert_eq!(
        run(&mut s, &[], blocks(0.2)).0,
        held(with)[..blocks(0.2) * BLOCK]
    );
}

#[test]
fn a_live_noise_decay_change_reaches_the_voices() {
    let mut s = synth(hiss(Decay(0.05)));
    s.set_param(ParamId::synth(0, p::NOISE_ENV_DECAY_S), 0.5);
    let out = run(&mut s, &[on(93, 127)], blocks(0.5)).0;
    assert_half_second_decay(&out, &held(hiss(HELD)));
}

#[test]
fn percussion_settings_are_sanitized() {
    let mut patch = SynthPatch::sine();
    patch.pitch_env_semis = -99.0;
    patch.pitch_env_decay_s = f32::NAN;
    patch.noise_env_decay_s = -1.0;
    patch.noise_env_hold_s = 99.0;
    patch.noise_env_attack_s = 99.0;
    patch.oscs[0].fixed_freq_hz = 1.0;
    patch.oscs[0].env_decay_s = 99.0;
    patch.oscs[1].fixed_freq_hz = f32::NAN;
    patch.oscs[1].env_decay_s = 0.000_1;
    let s = patch.sanitized();
    assert_eq!((s.pitch_env_semis, s.pitch_env_decay_s), (-48.0, 0.05));
    assert_eq!((s.noise_env_decay_s, s.noise_env_hold_s), (0.0, 4.0));
    assert_eq!(s.noise_env_attack_s, 1.0);
    assert_eq!(
        (s.oscs[0].fixed_freq_hz, s.oscs[0].env_decay_s),
        (10.0, 30.0)
    );
    assert_eq!(
        (s.oscs[1].fixed_freq_hz, s.oscs[1].env_decay_s),
        (0.0, 0.001)
    );
}

/// A live change of one pitch envelope knob: the patch before and after, and
/// the parameter that makes the difference.
struct Knob {
    before: SynthPatch,
    after: SynthPatch,
    param: (u16, f32),
}

fn pitch_knobs() -> [Knob; 2] {
    let sweep = |decay| {
        swept(&Sweep {
            semis: 12.0,
            decay: Decay(decay),
        })
    };
    let off = SynthPatch::sine();
    [
        Knob {
            before: off,
            after: SynthPatch {
                pitch_env_semis: 12.0,
                ..off
            },
            param: (p::PITCH_ENV_SEMIS, 12.0),
        },
        Knob {
            before: sweep(0.1),
            after: sweep(4.0),
            param: (p::PITCH_ENV_DECAY_S, 4.0),
        },
    ]
}

#[test]
fn a_live_pitch_envelope_change_reaches_the_next_note() {
    let note = [on(57, 127)];
    let freq = |s: &mut SynthInstrument| {
        run(s, &note, blocks(0.05));
        s.voices[0].osc_freq(0)
    };
    for knob in pitch_knobs() {
        let want = freq(&mut synth(knob.after));
        assert_ne!(want, freq(&mut synth(knob.before)));
        let mut by_param = synth(knob.before);
        let (id, value) = knob.param;
        run(&mut by_param, &[param(id, value)], 1);
        assert_eq!(freq(&mut by_param), want, "param {id:#x}");
        let mut by_patch = synth(knob.before);
        by_patch.set_patch(&knob.after);
        assert_eq!(freq(&mut by_patch), want, "patch {id:#x}");
    }
}

#[test]
fn a_re_hit_restarts_the_level_envelope_of_a_sounding_voice() {
    let mut patch = tone(Decay(0.2));
    // A short attack, so the first hit peaks before its level falls.
    patch.amp_env.attack_s = 0.001;
    let mut s = synth(patch);
    let first = peak(&run(&mut s, &[on(93, 127)], 10).0);
    run(&mut s, &[], blocks(0.3));
    assert!(peak(&run(&mut s, &[], 10).0) < 0.01 * first, "decayed");
    assert_eq!(s.active_voices(), 1);
    let again = peak(&run(&mut s, &[on(93, 127)], 10).0);
    assert!((again / first - 1.0).abs() < 0.05, "{again} after {first}");
}

#[test]
fn a_reused_idle_voice_starts_its_level_envelope_from_zero() {
    // The amp envelope ends long before the level envelope does.
    let mut patch = tone(Decay(30.0));
    patch.amp_env.release_s = 0.001;
    let want = run(&mut synth(patch), &[on(93, 127)], 10).0;
    let mut s = synth(patch);
    run(&mut s, &[on(93, 127)], 10);
    run(&mut s, &[off(93)], blocks(0.1));
    assert_eq!(s.active_voices(), 0);
    assert_eq!(run(&mut s, &[on(93, 127)], 10).0, want);
}

#[test]
fn a_level_envelope_keeps_time_while_its_source_is_turned_down() {
    let level = p::osc(0, p::OSC_LEVEL);
    let turned_up = |decay| {
        let mut patch = tone(decay);
        patch.oscs[0].level = 0.0;
        let mut s = synth(patch);
        run(&mut s, &[on(93, 127)], blocks(0.3));
        peak(&run(&mut s, &[param(level, 1.0)], blocks(0.1)).0)
    };
    assert!(turned_up(HELD) > 0.1);
    assert!(turned_up(Decay(0.05)) < 0.001);
}

/// A noise hold time in seconds (0 = none).
#[derive(Clone, Copy)]
struct Hold(f32);

const NO_HOLD: Hold = Hold(0.0);
const LONG_HOLD: Hold = Hold(0.2);

/// [`hiss`] with a 0.5 s decay after `hold`.
fn held_hiss(hold: Hold) -> SynthPatch {
    SynthPatch {
        noise_env_hold_s: hold.0,
        ..hiss(HALF_S)
    }
}

/// By now the attack is over and the filter has forgotten it.
const SETTLED_S: f32 = 0.01;

/// A stretch of a render: up to `end`, at a sample rate.
struct Span {
    end: Hold,
    rate: f32,
}

impl Pair<'_> {
    /// Whether the two renders agree from [`SETTLED_S`] to the end of `span`.
    fn flat_over(&self, span: &Span) -> bool {
        let range = (SETTLED_S * span.rate) as usize..(span.end.0 * span.rate) as usize;
        self.out[range.clone()]
            .iter()
            .zip(&self.dry[range])
            .all(|(x, y)| (x - y).abs() < 1e-6)
    }
}

#[test]
fn the_noise_is_flat_during_its_hold_and_then_decays() {
    let dry = held(hiss(HELD));
    let out = run(
        &mut synth(held_hiss(LONG_HOLD)),
        &[on(93, 127)],
        blocks(0.8),
    )
    .0;
    let long_dry = run(&mut synth(hiss(HELD)), &[on(93, 127)], blocks(0.8)).0;
    let span = |end| Span {
        end: Hold(end),
        rate: SR,
    };
    let held_part = Pair {
        out: &out,
        dry: &dry,
    };
    assert!(held_part.flat_over(&span(0.2)), "full level while held");
    let whole = Pair {
        out: &out,
        dry: &long_dry,
    };
    assert!(!whole.flat_over(&span(0.21)), "then it falls");
    let from = (LONG_HOLD.0 * SR) as usize;
    assert_half_second_decay(&out[from..], &long_dry[from..]);
}

#[test]
fn a_hold_of_zero_or_without_a_decay_changes_nothing() {
    assert_eq!(held(held_hiss(NO_HOLD)), held(hiss(HALF_S)));
    let no_decay = SynthPatch {
        noise_env_hold_s: 0.2,
        ..hiss(HELD)
    };
    assert_eq!(held(no_decay), held(hiss(HELD)));
}

#[test]
fn the_hold_leaves_the_oscillators_alone() {
    let mut patch = tone(HALF_S);
    patch.noise_env_hold_s = 0.2;
    assert_eq!(held(patch), held(tone(HALF_S)));
}

/// A way to give a running synth a 0.2 s noise hold.
const HOLD_CHANGES: [Change; 2] = [
    |s| s.set_param(ParamId::synth(0, p::NOISE_ENV_HOLD_S), 0.2),
    |s| s.set_patch(&held_hiss(LONG_HOLD)),
];

#[test]
fn a_live_hold_change_reaches_sounding_and_idle_voices() {
    let want = held(held_hiss(LONG_HOLD));
    for change in HOLD_CHANGES {
        // Idle voices, then a note.
        let mut s = synth(held_hiss(NO_HOLD));
        change(&mut s);
        assert_eq!(run(&mut s, &[on(93, 127)], blocks(0.5)).0, want);
        // A voice that sounds and has not started to decay.
        let mut s = synth(held_hiss(Hold(0.01)));
        s.handle(NoteEvent::On {
            pitch: 93,
            vel: 127,
        });
        change(&mut s);
        assert_eq!(run(&mut s, &[], blocks(0.5)).0, want);
    }
}

#[test]
fn a_live_hold_change_applies_to_a_running_hold() {
    let want = held(held_hiss(LONG_HOLD));
    let head = blocks(0.03);
    // Both lengthened and shortened by the change to 0.2 s.
    for before in [Hold(0.05), Hold(0.4)] {
        for change in HOLD_CHANGES {
            let mut s = synth(held_hiss(before));
            let mut out = run(&mut s, &[on(93, 127)], head).0;
            change(&mut s);
            out.extend(run(&mut s, &[], blocks(0.5) - head).0);
            assert_eq!(out, want, "from {} s", before.0);
        }
    }
}

#[test]
fn a_hold_set_during_the_decay_waits_for_the_next_hit() {
    let mut s = synth(held_hiss(NO_HOLD));
    let mut plain = synth(held_hiss(NO_HOLD));
    run(&mut s, &[on(93, 127)], blocks(0.1));
    run(&mut plain, &[on(93, 127)], blocks(0.1));
    let longer = [param(p::NOISE_ENV_HOLD_S, 0.2)];
    assert_eq!(
        run(&mut s, &longer, blocks(0.1)),
        run(&mut plain, &[], blocks(0.1))
    );
}

#[test]
fn a_re_hit_holds_the_noise_again() {
    let mut patch = held_hiss(Hold(0.1));
    patch.amp_env.attack_s = 0.001;
    let mut s = synth(patch);
    let first = peak(&run(&mut s, &[on(93, 127)], blocks(0.05)).0);
    run(&mut s, &[], blocks(0.6));
    assert!(peak(&run(&mut s, &[], 10).0) < 0.01 * first, "decayed");
    run(&mut s, &[on(93, 127)], blocks(0.05));
    // Still in the second hit's hold: the decay alone would be at -10 dB.
    let late = peak(&run(&mut s, &[], blocks(0.04)).0);
    assert!(late > 0.8 * first, "{late} after {first}");
}

#[test]
fn the_hold_lasts_as_long_at_any_sample_rate() {
    const RATE: f32 = 96_000.0;
    let render = |patch| {
        let mut s = SynthInstrument::new(RATE, patch);
        run(&mut s, &[on(93, 127)], blocks(1.6)).0
    };
    let out = render(held_hiss(LONG_HOLD));
    let dry = render(hiss(HELD));
    let pair = Pair {
        out: &out,
        dry: &dry,
    };
    let span = |end| Span {
        end: Hold(end),
        rate: RATE,
    };
    assert!(pair.flat_over(&span(0.2)));
    assert!(!pair.flat_over(&span(0.21)));
}
