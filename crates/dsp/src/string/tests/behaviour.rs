//! Decay, note events, robustness.

use super::*;

/// T60 of polarisation `k` in seconds, from the level of the fundamental in
/// two windows half a second apart.
fn t60_of(line: &[f32], rate: Rate, hz: Hz) -> f64 {
    let level = |from: f32| {
        let part = line.part(rate, Secs(from), Secs(from + 0.2));
        part.amplitude(rate, hz).db()
    };
    0.5 * 60.0 / (level(0.1) - level(0.6))
}

fn lines_of(mut string: StringVoice, note: Note, time: Secs) -> [Vec<f32>; 2] {
    let hz = note.hz();
    string.pluck(hz.0, note.0, 0.8);
    string.play_lines(hz, time).1
}

#[test]
fn the_fundamental_decays_in_the_asked_time() {
    for note in [40, 57, 76] {
        let hz = Note(note).hz();
        let string = string_with(SR, |s| s.beat_cents = 0.0);
        let lines = lines_of(string, Note(note), Secs(0.8));
        let want = 7.0 * f64::from(82.4 / hz.0).powf(0.55);
        for (line, scale) in lines.iter().zip([1.2, 0.6]) {
            let got = t60_of(line, SR, hz);
            assert!(
                (got / (scale * want) - 1.0).abs() < 0.05,
                "note {note}: {got} s, {} s wanted",
                scale * want
            );
        }
    }
}

#[test]
fn a_palm_mute_shortens_the_note() {
    let string = string_with(SR, |s| {
        s.mute = 1.0;
        s.beat_cents = 0.0;
    });
    let [line, _] = lines_of(string, Note(40), Secs(0.3));
    let level = |from: f32| {
        let part = line.part(SR, Secs(from), Secs(from + 0.05));
        part.amplitude(SR, Note(40).hz()).db()
    };
    // 1.2 times 0.04 * 7 s at E2
    let t60 = 0.15 * 60.0 / (level(0.05) - level(0.2));
    assert!((t60 - 0.336).abs() < 0.04, "{t60} s");
}

/// Level of the harmonics 1, 2, 4 and 8, in dB, lost between two windows.
fn harmonic_loss(rate: Rate, note: Note) -> [f64; 4] {
    let hz = note.hz();
    let [line, _] = note.plucked(rate).play_lines(hz, Secs(0.5)).1;
    let level = |from: f32, harmonic: f32| {
        let part = line.part(rate, Secs(from), Secs(from + 0.15));
        part.amplitude(rate, Hz(harmonic * hz.0)).db()
    };
    [1.0, 2.0, 4.0, 8.0].map(|h| level(0.05, h) - level(0.35, h))
}

#[test]
fn harmonics_decay_alike_at_48_and_192_khz() {
    for note in [40, 64, 76] {
        let want = harmonic_loss(SR, Note(note));
        let got = harmonic_loss(Rate(192_000.0), Note(note));
        for (got, want) in got.iter().zip(want) {
            let allowed = 0.3 + 0.1 * want;
            assert!(
                (got - want).abs() < allowed,
                "note {note}: {got} dB at 192 kHz, {want} dB at 48 kHz"
            );
        }
    }
}

#[test]
fn velocity_changes_the_tone_and_not_the_level() {
    let play = |vel| {
        let mut string = StringVoice::new(1, SR.0);
        string.pluck(Note(45).hz().0, 45, vel);
        string.play(Note(45).hz(), Secs(0.1))
    };
    let (soft, hard) = (play(0.3), play(1.0));
    assert!((hard.rms() / soft.rms()).db().abs() < 3.0);
    // the pick noise is brighter: it moves faster from sample to sample
    assert!(hard.max_step() / hard.peak() > 1.5 * soft.max_step() / soft.peak());
}

#[test]
fn unevenness_changes_the_level_of_each_pluck() {
    let spread = |unevenness| {
        let mut string = string_with(SR, |s| s.unevenness = unevenness);
        let levels: Vec<f64> = (0..8)
            .map(|_| {
                string.reset();
                string.pluck(Note(45).hz().0, 45, 0.8);
                string.play(Note(45).hz(), Secs(0.1)).rms()
            })
            .collect();
        let hi = levels.iter().fold(0.0f64, |m, &v| m.max(v));
        let lo = levels.iter().fold(f64::MAX, |m, &v| m.min(v));
        (hi / lo).db()
    };
    assert!(spread(1.0) > spread(0.0) + 0.3);
}

#[test]
fn a_released_note_dies_and_the_string_sleeps() {
    let hz = Note(45).hz();
    let mut string = Note(45).plucked(SR);
    let held = string.play(hz, Secs(0.5));
    string.release();
    let after = string.play(hz, Secs(0.3));
    // T60 0.09 s: far more than 60 dB down after 0.3 s
    assert!((after[12_000..].rms() / held[20_000..].rms()).db() < -60.0);
    // no click into the damping
    assert!(after[..480].max_step() <= 1.2 * held[20_000..].max_step());
    string.play(hz, Secs(0.3));
    assert!(string.is_asleep());
}

#[test]
fn a_held_note_that_died_sleeps_and_can_be_picked_again() {
    let hz = Note(88).hz();
    let mut string = string_with(SR, |s| s.decay_s = 0.3);
    string.pluck(hz.0, 88, 0.8);
    string.play(hz, Secs(0.4));
    assert!(string.is_asleep());
    assert_eq!(string.play(hz, Secs(0.1)).peak(), 0.0);
    string.pluck(hz.0, 88, 0.8);
    assert!(string.play(hz, Secs(0.1)).peak() > 0.1);
}

#[test]
fn no_subnormals_after_a_long_decay() {
    let mut string = string_with(SR, |s| s.decay_s = 0.3);
    string.pluck(Note(76).hz().0, 76, 0.8);
    string.release();
    // without the guard or the ticks that put it to sleep
    for _ in 0..SR.frames(Secs(2.0)) {
        assert!(!string.next_sample().is_subnormal());
    }
    let state = &string.state;
    assert!(state.z.iter().all(|&v| v == 0.0), "{:?}", state.z);
}

#[test]
fn a_reset_string_equals_a_fresh_one() {
    let (hz, low) = (Note(52).hz(), Note(40).hz());
    let mut used = string_with(SR, |s| {
        s.feedback = 1.0;
        s.unevenness = 1.0;
    });
    let mut fresh = used.clone();
    // one pluck each keeps the random sequences level
    used.pluck(low.0, 40, 1.0);
    used.play(low, Secs(1.5));
    used.release();
    fresh.pluck(low.0, 40, 1.0);
    used.reset();
    fresh.reset();
    assert!(used.is_asleep());
    assert_eq!(used.play(hz, Secs(0.01)).peak(), 0.0);
    used.pluck(hz.0, 52, 0.8);
    fresh.pluck(hz.0, 52, 0.8);
    assert_eq!(used.play(hz, Secs(0.2)), fresh.play(hz, Secs(0.2)));
}

#[test]
fn the_same_calls_give_the_same_samples() {
    let play = || {
        let mut string = string_with(SR, |s| {
            s.unevenness = 1.0;
            s.feedback = 0.5;
        });
        let mut out = Vec::new();
        for (note, vel) in [(52, 0.9), (52, 0.5), (59, 0.7)] {
            string.pluck(Note(note).hz().0, note, vel);
            out.extend(string.play(Note(note).hz(), Secs(0.1)));
        }
        out
    };
    assert_eq!(play(), play());
}

#[test]
fn picking_again_keeps_what_rings_and_does_not_pile_up() {
    let hz = Note(40).hz();
    let single = Note(40).plucked(SR).play(hz, Secs(0.5)).peak();
    for every_s in [0.0005, 0.005, 0.013, 0.1] {
        let mut string = Note(40).plucked(SR);
        let mut most = 0.0f32;
        for _ in 0..(2.0 / every_s) as usize {
            string.pluck(hz.0, 40, 0.8);
            most = most.max(string.play(hz, Secs(every_s)).peak());
        }
        assert!(
            most < 2.5 * single,
            "every {every_s} s: {most}, one pluck {single}"
        );
    }
}

/// The largest step of a string's ordinary playing, the pick included.
fn usual_step() -> f32 {
    [40, 64, 76]
        .map(Note)
        .map(|note| note.plucked(SR).play(note.hz(), Secs(0.2)).max_step())
        .into_iter()
        .fold(f32::MAX, f32::min)
}

#[test]
fn a_hushed_string_fades_within_2_ms() {
    let hz = Note(40).hz();
    let mut string = Note(40).plucked(SR);
    // 4803 frames: off the tick grid
    let before = string.play(hz, Secs(4803.0 / SR.0));
    string.hush();
    let fade = string.play(hz, Secs(0.005));
    let joined = [&before[4700..], &fade[..]].concat();
    assert!(joined.max_step() <= before.max_step());
    assert_eq!(fade[96..].peak(), 0.0);
    assert!(string.is_asleep());
}

#[test]
fn a_jump_to_another_note_does_not_click() {
    let usual = usual_step();
    let mut string = Note(40).plucked(SR);
    let before = string.play(Note(40).hz(), Secs(24_007.0 / SR.0));
    string.hush();
    string.pluck(Note(76).hz().0, 76, 0.8);
    let after = string.play(Note(76).hz(), Secs(0.1));
    let joined = [&before[24_000..], &after[..]].concat();
    assert!(joined.max_step() <= 1.2 * usual);
}

#[test]
fn a_legato_jump_does_not_click() {
    let usual = usual_step();
    for (from, to) in [(40, 76), (76, 40), (52, 53)] {
        let mut string = Note(from).plucked(SR);
        let before = string.play(Note(from).hz(), Secs(0.5));
        string.legato(to);
        let after = string.play(Note(to).hz(), Secs(0.1));
        let joined = [&before[23_900..], &after[..]].concat();
        let step = joined.max_step();
        assert!(step <= usual, "{from} to {to}: {step}, usual {usual}");
        // still sounding, if thinned out where the old wave meets the new comb
        assert!(after[2400..].rms() > 0.001);
    }
}

#[test]
fn stays_bounded_while_the_length_jumps_about() {
    let mut string = string_with(SR, |s| {
        s.decay_s = 20.0;
        s.brightness = 1.0;
        s.beat_cents = 10.0;
    });
    let mut chance = WhiteNoise::new(3);
    let mut unit = move || 0.5 * (chance.next_sample() + 1.0);
    let mut most = 0.0f32;
    let _ftz = FtzGuard::new();
    for i in 0..200_000 {
        if i % 9600 == 0 {
            string.pluck(100.0, 45, 1.0);
        }
        if i % TICK == 0 {
            string.tick(20.0 + 7000.0 * unit() * unit(), TICK);
        }
        let v = string.next_sample();
        assert!(v.is_finite());
        most = most.max(v.abs());
    }
    assert!(most < 6.0, "{most}");
}

#[test]
fn hostile_input_stays_finite_and_bounded() {
    let bad = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1e30, 0.0, 1e30];
    for sample_rate in [f32::NAN, 1.0, 44_100.0, 1e9] {
        let mut string = StringVoice::new(0, sample_rate);
        for v in bad {
            string.set(&StringSettings {
                decay_s: v,
                brightness: v,
                pick_pos: v,
                pickup_pos: v,
                hardness: v,
                mute: v,
                beat_cents: v,
                unevenness: v,
                feedback: v,
            });
            play_hostile(&mut string, v);
        }
    }
}

/// Plucks and ticks with `v` for every number.
fn play_hostile(string: &mut StringVoice, v: f32) {
    string.pluck(v, 255, v);
    string.tick(v, 0);
    for i in 0..500 {
        if i % 100 == 0 {
            string.tick(v, 100);
        }
        let out = string.next_sample();
        assert!(out.is_finite() && out.abs() < 10.0, "{v}: {out}");
    }
}

#[test]
fn the_pickup_follows_the_fret_of_the_note_and_not_the_pitch() {
    let share = |note| {
        let mut string = Note(note).plucked(SR);
        // a bent pitch leaves it where the note put it
        string.play(Hz(Note(note).hz().0 * 1.03), Secs(0.01));
        string.state.pickup.value
    };
    // open strings, then one fret up, then below the lowest string
    for note in [40, 45, 64, 28] {
        assert!((share(note) - 0.13).abs() < 1e-4, "{note}");
    }
    assert!((share(41) - 0.13 * (1.0f32 / 12.0).exp2()).abs() < 1e-4);
    assert!((share(100) - 0.45).abs() < 1e-4);
}

#[test]
fn a_ramp_left_running_does_not_leave_the_buffer() {
    let mut string = Note(40).plucked(SR);
    string.tick(Note(40).hz().0, TICK);
    string.tick(8000.0, 1);
    for _ in 0..10_000 {
        assert!(string.next_sample().abs() < 10.0);
    }
}
