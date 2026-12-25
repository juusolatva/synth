//! Structure, stability and smoothness. The exact responses are not pinned:
//! the voicing numbers are provisional.

use super::voicing::designs;
use super::*;

const SR: f32 = 48_000.0;
const RATES: [f32; 6] = [44_100.0, 48_000.0, 88_200.0, 96_000.0, 176_400.0, 192_000.0];

/// Every end of the filter knobs, and their defaults.
fn extremes() -> impl Iterator<Item = Knobs> {
    [0.0, 0.35, 1.0]
        .into_iter()
        .flat_map(|tone| [-6.0, 0.0, 6.0].map(|res_db| Knobs { tone, res_db }))
}

fn cabinet(ty: usize, knobs: Knobs, sr: f32) -> Cabinet {
    let mut cab = Cabinet::new(sr);
    cab.set_type(ty);
    cab.set_tone(knobs.tone);
    cab.set_low_res_db(knobs.res_db);
    cab
}

/// `input` through `cab` in calls of `size`; the left output. The right
/// channel gets the same input and must come out the same.
fn render(cab: &mut Cabinet, input: &[f32], size: usize) -> Vec<f32> {
    let (mut l, mut r) = (input.to_vec(), input.to_vec());
    for (l, r) in l.chunks_mut(size).zip(r.chunks_mut(size)) {
        cab.process(l, r);
    }
    assert_eq!(l, r);
    l
}

fn sine(hz: f32, sr: f32, n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| 0.5 * (std::f32::consts::TAU * hz * i as f32 / sr).sin())
        .collect()
}

fn impulse(n: usize) -> Vec<f32> {
    let mut x = vec![0.0; n];
    x[0] = 1.0;
    x
}

fn peak(v: &[f32]) -> f32 {
    v.iter().fold(0.0f32, |m, y| m.max(y.abs()))
}

/// Whether every filter of `ty` at `knobs` has its poles inside the unit
/// circle (the stability triangle).
fn assert_stable(ty: usize, knobs: Knobs, sr: f32) {
    for (i, c) in designs(&TYPES[ty], knobs, sr).iter().enumerate() {
        let ok = c.a2.abs() < 1.0 && c.a1.abs() < 1.0 + c.a2;
        assert!(ok, "{sr} type {ty} section {i} {knobs:?}: {c:?}");
    }
}

#[test]
fn every_filter_is_stable_at_every_rate_and_extreme() {
    for sr in RATES {
        for ty in 0..TYPES.len() {
            extremes().for_each(|knobs| assert_stable(ty, knobs, sr));
        }
    }
}

/// 0.1 s after an impulse the output is below -100 dB of its peak, at every
/// type, rate and extreme: the tail the effect reports.
#[test]
fn an_impulse_has_died_after_a_tenth_of_a_second() {
    for sr in RATES {
        for ty in 0..TYPES.len() {
            for knobs in extremes() {
                let got = render(
                    &mut cabinet(ty, knobs, sr),
                    &impulse((0.2 * sr) as usize),
                    64,
                );
                let late = &got[(0.1 * sr) as usize..];
                assert!(peak(late) < 1e-5 * peak(&got), "{sr} {ty} {knobs:?}");
            }
        }
    }
}

/// Level of a steady sine through `ty` at the default knobs.
fn level(ty: usize, hz: f32) -> f32 {
    let got = render(
        &mut cabinet(ty, Knobs::DEFAULT, SR),
        &sine(hz, SR, 24_000),
        64,
    );
    peak(&got[12_000..])
}

#[test]
fn every_type_cuts_the_bottom_and_the_top() {
    for ty in 0..TYPES.len() {
        let mid = level(ty, 1000.0);
        assert!(level(ty, 30.0) < 0.5 * mid, "{ty}");
        assert!(level(ty, 12_000.0) < 0.1 * mid, "{ty}");
    }
}

#[test]
fn the_types_and_the_knobs_change_the_sound() {
    let one = |ty, knobs| render(&mut cabinet(ty, knobs, SR), &impulse(2048), 64);
    let base = one(1, Knobs::DEFAULT);
    for ty in [0, 2, 3] {
        assert_ne!(one(ty, Knobs::DEFAULT), base, "{ty}");
    }
    let dark = Knobs {
        tone: 1.0,
        ..Knobs::DEFAULT
    };
    let boomy = Knobs {
        res_db: 6.0,
        ..Knobs::DEFAULT
    };
    assert_ne!(one(1, dark), base);
    assert_ne!(one(1, boomy), base);
    let mut quiet = cabinet(1, Knobs::DEFAULT, SR);
    quiet.set_output_db(-6.0);
    let got = render(&mut quiet, &impulse(2048), 64);
    assert!((peak(&got) / peak(&base) - db_to_gain(-6.0)).abs() < 1e-4);
}

#[test]
fn mix_zero_is_the_input_bit_for_bit() {
    let mut cab = cabinet(3, Knobs::DEFAULT, SR);
    cab.set_mix(0.0);
    cab.set_output_db(12.0);
    let x = sine(220.0, SR, 4096);
    assert_eq!(render(&mut cab, &x, 64), x);
}

/// A sine with a change of everything on the way, cut into calls of `size`.
/// The changes come at fixed samples, whatever the size.
fn scripted(size: usize) -> Vec<f32> {
    let mut cab = Cabinet::new(SR);
    let x = sine(110.0, SR, 9000);
    let mut out = render(&mut cab, &x[..1000], size);
    cab.set_type(3);
    cab.set_tone(1.0);
    out.extend(render(&mut cab, &x[1000..1400], size));
    cab.set_type(0);
    cab.set_low_res_db(6.0);
    cab.set_mix(0.5);
    cab.set_output_db(-9.0);
    out.extend(render(&mut cab, &x[1400..], size));
    out
}

#[test]
fn the_call_size_does_not_matter() {
    let whole = scripted(9000);
    for size in [1, 17, 64, 512, 1021] {
        assert_eq!(scripted(size), whole, "{size}");
    }
}

/// Largest second difference: how sharply the signal bends.
fn roughness(v: &[f32]) -> f32 {
    v.windows(3)
        .fold(0.0f32, |m, w| m.max((w[2] - 2.0 * w[1] + w[0]).abs()))
}

/// The roughness of a 110 Hz sine while `change` is applied every `every`
/// samples, against that of the roughest type standing still.
fn bend(every: usize, change: impl Fn(&mut Cabinet, usize)) -> (f32, f32) {
    let x = sine(110.0, SR, 48_000);
    let still = (0..TYPES.len())
        .map(|ty| {
            let got = render(&mut cabinet(ty, Knobs::DEFAULT, SR), &x, 64);
            roughness(&got[4800..])
        })
        .fold(0.0f32, f32::max);
    let mut cab = Cabinet::new(SR);
    let mut got = Vec::new();
    for (i, chunk) in x.chunks(every).enumerate() {
        change(&mut cab, i);
        got.extend(render(&mut cab, chunk, 64));
    }
    (roughness(&got[4800..]), still)
}

#[test]
fn a_change_of_type_does_not_click() {
    for every in [64, 997, 9600] {
        let (got, still) = bend(every, |cab, i| cab.set_type(i % 4));
        assert!(got < 20.0 * still, "every {every}: {got} vs {still}");
    }
}

#[test]
fn moving_knobs_do_not_click() {
    let knobs: [fn(&mut Cabinet, f32); 4] = [
        |c, t| c.set_tone(t),
        |c, t| c.set_low_res_db(12.0 * t - 6.0),
        |c, t| c.set_mix(t),
        |c, t| c.set_output_db(36.0 * t - 24.0),
    ];
    for (n, knob) in knobs.iter().enumerate() {
        let (got, still) = bend(4800, |cab, i| knob(cab, (i % 2) as f32));
        // The output knob raises the level itself by up to 12 dB.
        let level = if n == 3 { 4.0 } else { 1.0 };
        assert!(got < 10.0 * level * still, "knob {n}: {got} vs {still}");
    }
}

/// Only the last type asked for during a fade counts, and it is reached.
#[test]
fn a_type_asked_for_during_a_fade_is_taken_afterwards() {
    let x = sine(330.0, SR, 24_000);
    let mut cab = Cabinet::new(SR);
    render(&mut cab, &x[..1000], 64);
    cab.set_type(0);
    render(&mut cab, &x[1000..1100], 64);
    cab.set_type(3);
    render(&mut cab, &x[1100..1200], 64);
    cab.set_type(2);
    let got = render(&mut cab, &x[1200..], 64);
    let want = render(&mut cabinet(2, Knobs::DEFAULT, SR), &x, 64);
    for (a, b) in got[12_000..].iter().zip(&want[13_200..]) {
        assert!((a - b).abs() < 1e-5, "{a} {b}");
    }
}

#[test]
fn reset_is_a_fresh_cabinet_at_the_current_knobs() {
    let knobs = Knobs {
        tone: 0.8,
        res_db: -3.0,
    };
    let x = sine(440.0, SR, 3000);
    let mut used = Cabinet::new(SR);
    render(&mut used, &x, 64);
    used.set_type(2);
    used.set_tone(knobs.tone);
    used.set_low_res_db(knobs.res_db);
    // In the middle of the fade.
    render(&mut used, &x[..100], 64);
    used.reset();
    assert_eq!(
        render(&mut used, &x, 64),
        render(&mut cabinet(2, knobs, SR), &x, 64)
    );
    used.set_sample_rate(96_000.0);
    assert_eq!(
        render(&mut used, &x, 64),
        render(&mut cabinet(2, knobs, 96_000.0), &x, 64)
    );
}

#[test]
fn silence_and_bad_input() {
    let mut cab = Cabinet::new(SR);
    assert!(render(&mut cab, &[0.0; 512], 64).iter().all(|&y| y == 0.0));
    let bad = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        f32::MIN,
    ];
    assert!(render(&mut cab, &bad, 64).iter().all(|y| y.is_finite()));
    let after = render(&mut cab, &vec![0.0; 96_000], 64);
    assert!(after.iter().all(|y| y.is_finite()));
    assert!(after[48_000..].iter().all(|&y| y == 0.0));
}

#[test]
fn a_type_past_the_last_takes_the_last() {
    let x = impulse(256);
    let one = |ty| render(&mut cabinet(ty, Knobs::DEFAULT, SR), &x, 64);
    assert_eq!(one(99), one(TYPES.len() - 1));
}
