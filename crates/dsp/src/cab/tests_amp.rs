//! The cabinet with an amp before its speaker.

use super::*;
use crate::pedal::{Amp, AmpKind};

/// The values of the amp knob that put an amp in.
const AMPS: [usize; 3] = [1, 2, 3];
const RATES: [f32; 3] = [44_100.0, 96_000.0, 192_000.0];

fn with_amp(amp: usize, sr: f32) -> Cabinet {
    let mut cab = Cabinet::new(sr);
    cab.set_amp(amp);
    cab
}

/// `input` through `cab`, in calls of `size`; the left output.
fn run(cab: &mut Cabinet, input: &[f32], size: usize) -> Vec<f32> {
    let (mut l, mut r) = (input.to_vec(), input.to_vec());
    for (l, r) in l.chunks_mut(size).zip(r.chunks_mut(size)) {
        cab.process(l, r);
    }
    assert_eq!(l, r);
    l
}

/// A sine of `frames` at the sample rate `sr`.
fn tone(sr: f32, hz: f32, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| 0.07 * (std::f32::consts::TAU * hz * i as f32 / sr).sin())
        .collect()
}

#[test]
fn the_amp_is_the_amp_then_the_speaker() {
    let input = tone(48_000.0, 220.0, 4096);
    for (amp, kind) in AMPS.into_iter().zip(AmpKind::ALL) {
        let mut alone = Amp::new(kind, 48_000.0);
        let amped: Vec<f32> = input.iter().map(|&x| alone.process(x)).collect();
        let want = run(&mut with_amp(0, 48_000.0), &amped, 64);
        assert_eq!(
            run(&mut with_amp(amp, 48_000.0), &input, 64),
            want,
            "{kind:?}"
        );
    }
}

#[test]
fn every_amp_changes_the_sound_and_larger_values_take_the_last() {
    let input = tone(48_000.0, 220.0, 4096);
    let outputs = [0, 1, 2, 3].map(|amp| run(&mut with_amp(amp, 48_000.0), &input, 64));
    for (i, a) in outputs.iter().enumerate() {
        for b in &outputs[i + 1..] {
            assert_ne!(a, b);
        }
    }
    assert_eq!(run(&mut with_amp(9, 48_000.0), &input, 64), outputs[3]);
}

/// The RMS in dB of the second second of a saw at the app's nominal level.
fn saw_db(amp: usize, hz: f32) -> f32 {
    let peak = 10f32.powf(-28.0 / 20.0) * 3f32.sqrt();
    let saw: Vec<f32> = (0..96_000)
        .map(|i| peak * (2.0 * (hz * i as f32 / 48_000.0).fract() - 1.0))
        .collect();
    let out = run(&mut with_amp(amp, 48_000.0), &saw, 64);
    10.0 * (out[48_000..].iter().map(|y| y * y).sum::<f32>() / 48_000.0).log10()
}

/// On the default speaker each amp is about as loud as none, over two low
/// notes.
#[test]
fn every_amp_is_about_as_loud_as_none() {
    let mean = |amp| [110.0, 220.0].map(|hz| saw_db(amp, hz)).iter().sum::<f32>() / 2.0;
    for amp in AMPS {
        let off = mean(amp) - mean(0);
        assert!(off.abs() < 2.0, "{amp}: {off:.2}");
    }
}

#[test]
fn mix_at_nothing_is_the_input() {
    let input = tone(48_000.0, 220.0, 4096);
    for amp in AMPS {
        let mut cab = with_amp(amp, 48_000.0);
        cab.set_mix(0.0);
        assert_eq!(run(&mut cab, &input, 64), input, "{amp}");
    }
}

/// The greatest difference between two samples next to each other.
fn max_step(v: &[f32]) -> f32 {
    v.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()))
}

/// One change of the amp under a held note.
#[derive(Debug, Clone, Copy)]
struct Change {
    from: usize,
    to: usize,
}

/// The change crossfades: no step beyond the steps of the two sounds, the new
/// one started alone included, and once over it sounds as the new amp.
fn check_change(change: Change, sr: f32) {
    let at = (0.3 * sr) as usize;
    let input = tone(sr, 110.0, 2 * at);
    let mut cab = with_amp(change.from, sr);
    let mut got = run(&mut cab, &input[..at], 64);
    cab.set_amp(change.to);
    got.extend(run(&mut cab, &input[at..], 64));
    let old = run(&mut with_amp(change.from, sr), &input, 64);
    let new = run(&mut with_amp(change.to, sr), &input, 64);
    let entering = run(&mut with_amp(change.to, sr), &input[at..], 64);
    let allowed = max_step(&old).max(max_step(&new)).max(max_step(&entering));
    let step = max_step(&got[at - 1..]);
    assert!(
        step <= 1.2 * allowed,
        "{change:?} at {sr}: {step} over {allowed}"
    );
    let settled = at + (0.2 * sr) as usize;
    let off = got[settled..]
        .iter()
        .zip(&new[settled..])
        .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
    assert!(off < 1e-3, "{change:?} at {sr}: {off}");
}

#[test]
fn an_amp_change_under_a_held_note_does_not_step() {
    let changes = (0..4).flat_map(|from| (0..4).map(move |to| Change { from, to }));
    for change in changes.filter(|c| c.from != c.to) {
        RATES.iter().for_each(|&sr| check_change(change, sr));
    }
}

/// A change of type leaves the amp where it was: the fade has the same amp's
/// output into both speakers.
#[test]
fn a_type_change_keeps_the_amp_running() {
    let input = tone(48_000.0, 110.0, 9600);
    for (amp, kind) in AMPS.into_iter().zip(AmpKind::ALL) {
        let mut alone = Amp::new(kind, 48_000.0);
        let amped: Vec<f32> = input.iter().map(|&x| alone.process(x)).collect();
        let changed = |amp, input: &[f32]| {
            let mut cab = with_amp(amp, 48_000.0);
            let mut out = run(&mut cab, &input[..4800], 64);
            cab.set_type(3);
            out.extend(run(&mut cab, &input[4800..], 64));
            out
        };
        assert_eq!(changed(amp, &input), changed(0, &amped), "{kind:?}");
    }
}

/// Changes of amp and type, some while a fade runs, in calls of `size`.
fn changes_in_calls_of(size: usize, sr: f32) -> Vec<f32> {
    let input = tone(sr, 147.0, 700);
    let mut cab = Cabinet::new(sr);
    let script = [
        (1, 1),
        (2, 1),
        (3, 3),
        (0, 3),
        (3, 0),
        (1, 2),
        (1, 2),
        (0, 1),
    ];
    script
        .into_iter()
        .flat_map(|(amp, ty)| {
            cab.set_amp(amp);
            cab.set_type(ty);
            run(&mut cab, &input, size)
        })
        .collect()
}

#[test]
fn the_output_does_not_depend_on_the_call_size() {
    for sr in RATES {
        let whole = changes_in_calls_of(700, sr);
        for size in [1, 17, 64, 512] {
            assert_eq!(changes_in_calls_of(size, sr), whole, "{size} at {sr}");
        }
    }
}

#[test]
fn bad_input_leaves_an_amp_finite_and_it_comes_back() {
    let bad = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        -f32::MAX,
    ];
    for amp in AMPS {
        let mut cab = with_amp(amp, 48_000.0);
        let out = run_bad(&mut cab, &bad);
        assert!(out.iter().all(|y| y.is_finite()), "{amp}");
        let after = run(&mut cab, &tone(48_000.0, 220.0, 48_000), 64);
        assert!(after.iter().all(|y| y.is_finite()), "{amp}");
        assert!(after[47_000..].iter().any(|y| y.abs() > 0.001), "{amp}");
    }
}

fn run_bad(cab: &mut Cabinet, bad: &[f32]) -> Vec<f32> {
    let mut l = bad.to_vec();
    let mut r = bad.to_vec();
    cab.process(&mut l, &mut r);
    l.extend(r);
    l
}

/// 0.1 s after a burst an amp and speaker are below -90 dB of the peak: within
/// the tail the effect reports.
#[test]
fn the_tail_with_an_amp_has_died_after_a_tenth_of_a_second() {
    for sr in RATES {
        for amp in AMPS {
            let mut input = tone(sr, 110.0, (0.05 * sr) as usize);
            input.resize((0.25 * sr) as usize, 0.0);
            let out = run(&mut with_amp(amp, sr), &input, 64);
            let peak = out.iter().fold(0.0f32, |m, y| m.max(y.abs()));
            let late = &out[(0.15 * sr) as usize..];
            assert!(late.iter().all(|y| y.abs() < 3e-5 * peak), "{amp} at {sr}");
        }
    }
}
