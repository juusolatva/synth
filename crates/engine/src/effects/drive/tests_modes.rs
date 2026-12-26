//! The pedal modes, and the changes to and from them.

use dsp::pedal::{Pedal, PedalKind};

use super::tests::{SR, ctx, drive_with, max_step, render, rms, sine};
use super::{DRIVE, Drive, Effect, FADE_S, MIX, MODE, OUTPUT, StereoBuf, TONE};

const PEDAL_MODES: [f32; 4] = [2.0, 3.0, 4.0, 5.0];
const MODES: [f32; 6] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
const RATES: [f32; 6] = [44_100.0, 48_000.0, 88_200.0, 96_000.0, 176_400.0, 192_000.0];

fn drive_at(sr: f32, mode: f32) -> Drive {
    let mut fx = Drive::new(sr);
    fx.set_param(MODE, mode);
    fx.set_param(DRIVE, 20.0);
    fx.set_param(TONE, 3000.0);
    fx.set_param(MIX, 0.8);
    fx
}

fn note(sr: f32, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| 0.5 * (std::f32::consts::TAU * 110.0 * i as f32 / sr).sin())
        .collect()
}

/// Frames of the 5 ms crossfade, rounded up with one to spare.
fn fade_frames(sr: f32) -> usize {
    (FADE_S * sr).ceil() as usize + 1
}

/// Every change that involves a pedal, both ways: once the crossfade is over,
/// the drive is bit for bit one that started in the new mode, from rest, at
/// the change. Before that it is neither.
#[test]
fn a_change_crossfades_over_5_ms_to_a_chain_from_rest() {
    let at = 640;
    for sr in RATES {
        let input = note(sr, 4096);
        let fade = fade_frames(sr);
        for (from, to) in changes().filter(|&(from, to)| from.max(to) > 1.0) {
            let mut fx = drive_at(sr, from);
            render(&mut fx, &input[..at]);
            fx.set_param(MODE, to);
            let after = render(&mut fx, &input[at..]);
            let rest = render(&mut drive_at(sr, to), &input[at..]);
            let what = format!("{from} to {to} at {sr}");
            assert_eq!(after[fade..], rest[fade..], "{what}");
            let half = fade / 2;
            assert_ne!(after[half..fade], rest[half..fade], "{what}");
        }
    }
}

/// Every change from one mode to another.
fn changes() -> impl Iterator<Item = (f32, f32)> {
    let pairs = MODES
        .into_iter()
        .flat_map(|from| MODES.map(|to| (from, to)));
    pairs.filter(|(from, to)| from != to)
}

/// The greatest step and peak of a stretch of output.
fn measure(v: &[f32]) -> [f32; 2] {
    [max_step(v), v.iter().fold(0.0f32, |m, y| m.max(y.abs()))]
}

/// Renders a held note in `from`, then in `to`, and returns the greatest step
/// and peak of the change and of what each mode does by itself: left alone,
/// and, for the step, `to` starting from rest where the change is made.
fn switch_under_a_note(from: f32, to: f32) -> ([f32; 2], [f32; 2]) {
    let input = note(SR, 48_000);
    let steady = |mode| measure(&render(&mut drive_at(SR, mode), &input)[24_000..]);
    let (a, b) = (steady(from), steady(to));
    let mut natural = [a[0].max(b[0]), a[1].max(b[1])];
    let mut worst = [0.0f32; 2];
    // Changes at several phases of the note.
    for at in (24_000..24_448).step_by(64) {
        let mut fx = drive_at(SR, from);
        render(&mut fx, &input[..at]);
        fx.set_param(MODE, to);
        let got = measure(&render(&mut fx, &input[at..at + 4800]));
        worst = [worst[0].max(got[0]), worst[1].max(got[1])];
        let onset = render(&mut drive_at(SR, to), &input[at..at + 4800]);
        natural[0] = natural[0].max(measure(&onset)[0]);
    }
    (worst, natural)
}

/// The DC blocker of a pedal has not settled when its 5 ms fade ends, and the
/// asymmetric curves of the pedals make DC: a change under a held note still
/// has no step and stays near the level of the two modes.
#[test]
fn a_change_under_a_held_note_has_no_step_or_thump() {
    for (from, to) in changes() {
        let ([step, peak], [natural_step, natural_peak]) = switch_under_a_note(from, to);
        assert!(step <= natural_step * 1.25, "{from} to {to}: step {step}");
        assert!(peak <= natural_peak * 1.25, "{from} to {to}: peak {peak}");
    }
}

/// A change that comes while a crossfade runs waits for it to end, and only
/// the last one counts.
#[test]
fn only_the_last_mode_asked_during_a_fade_is_followed() {
    let input = note(SR, 2048);
    let fade = 240;
    let mut fx = drive_at(SR, 0.0);
    render(&mut fx, &input[..64]);
    fx.set_param(MODE, 2.0);
    let first = render(&mut fx, &input[64..128]);
    let mut same = drive_at(SR, 0.0);
    render(&mut same, &input[..64]);
    same.set_param(MODE, 2.0);
    assert_eq!(first, render(&mut same, &input[64..128]));
    for mode in [4.0, 1.0, 3.0] {
        fx.set_param(MODE, mode);
        same.set_param(MODE, 3.0);
    }
    let out = render(&mut fx, &input[128..]);
    assert_eq!(out, render(&mut same, &input[128..]));
    // The first fade ends at frame 64 + fade; the chain of mode 3 starts
    // there, and alone after its own fade.
    let second = 64 + fade;
    let rest = render(&mut drive_at(SR, 3.0), &input[second..]);
    let alone = fade_frames(SR);
    assert_eq!(out[second - 128 + alone..], rest[alone..]);
}

/// A lane that sweeps the mode changes it faster than the fades end.
#[test]
fn a_swept_mode_stays_bounded_and_ends_in_the_last_mode() {
    let input = note(SR, 64 * 600);
    let loudest = MODES
        .map(|m| {
            let out = render(&mut drive_at(SR, m), &input);
            out.iter().fold(0.0f32, |m, y| m.max(y.abs()))
        })
        .into_iter()
        .fold(0.0f32, f32::max);
    let mut fx = drive_at(SR, 0.0);
    let mut out = Vec::new();
    for (block, chunk) in input.chunks(64).enumerate() {
        // Up and down through all modes, a block each, then fuzz to the end.
        let step = block % 8;
        let mode = if block < 160 { step.min(8 - step) } else { 4 };
        fx.set_param(MODE, mode as f32);
        out.extend(render(&mut fx, chunk));
    }
    assert!(out.iter().all(|y| y.abs() <= loudest * 1.25), "{loudest}");
    let fuzz = render(&mut drive_at(SR, 4.0), &input);
    let tail = input.len() - 2000;
    let off = out[tail..].iter().zip(&fuzz[tail..]);
    assert!(off.fold(0.0f32, |m, (a, b)| m.max((a - b).abs())) < 1e-3);
}

/// At mix 0 a pedal mode gives its input through the pedal's resampler, not
/// the input itself, and the mix is linear between that and the wet signal.
#[test]
fn mix_blends_the_resampled_dry_with_the_wet() {
    let input = sine(0.5, 2000.0, 4000);
    for (kind, mode) in PedalKind::ALL.into_iter().zip(PEDAL_MODES) {
        let at = |mix| render(&mut drive_with(&[(MODE, mode), (MIX, mix)]), &input);
        let (dry, half, wet) = (at(0.0), at(0.5), at(1.0));
        let mut pedal = Pedal::new(kind, SR);
        let want: Vec<f32> = input
            .iter()
            .map(|&x| pedal.process([x, x], 1.0).dry[0])
            .collect();
        assert_eq!(dry, want, "{mode}");
        assert_ne!(dry, input, "{mode}");
        for i in 0..input.len() {
            assert!((half[i] - 0.5 * (dry[i] + wet[i])).abs() < 1e-6, "{mode}");
        }
    }
}

#[test]
fn drive_tone_and_output_act_on_a_pedal() {
    for mode in PEDAL_MODES {
        // The octave fuzz takes a high note away before its rectifier.
        let hz = if mode == 5.0 { 440.0 } else { 3000.0 };
        let input = sine(0.3, hz, 9600);
        let level = |id, v| {
            let mut fx = drive_with(&[(MODE, mode), (id, v)]);
            rms(&render(&mut fx, &input)[4800..])
        };
        let driven = |v| render(&mut drive_with(&[(MODE, mode), (DRIVE, v)]), &input);
        let (clean, hot) = (driven(0.0), driven(30.0));
        let apart = clean[4800..].iter().zip(&hot[4800..]);
        let apart = apart.fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(apart > 0.01, "{mode}: {apart}");
        assert!(level(TONE, 500.0) < 0.5 * level(TONE, 20_000.0), "{mode}");
        let half = level(OUTPUT, -6.0206) / level(OUTPUT, 0.0);
        assert!((half - 0.5).abs() < 1e-3, "{mode}: {half}");
    }
}

#[test]
fn pedals_are_finite_audible_and_without_latency_at_every_rate() {
    for sr in RATES {
        for mode in PEDAL_MODES {
            let mut fx = drive_at(sr, mode);
            fx.prepare(sr, 64);
            assert_eq!(fx.latency(), 0);
            let out = render(&mut fx, &note(sr, 9600));
            assert!(out.iter().all(|y| y.is_finite()), "{mode} at {sr}");
            let level = rms(&out[4800..]);
            assert!(level > 0.05 && level < 0.5, "{mode} at {sr}: {level}");
        }
    }
}

#[test]
fn pedals_are_silent_on_silence_and_safe_from_bad_input() {
    for mode in PEDAL_MODES {
        let mut fx = drive_with(&[(MODE, mode), (DRIVE, 36.0), (TONE, 1000.0)]);
        assert!(render(&mut fx, &[0.0; 512]).iter().all(|&y| y == 0.0));
        let bad = [f32::NAN, f32::INFINITY, 0.3, f32::NEG_INFINITY, f32::MAX];
        assert!(render(&mut fx, &bad).iter().all(|y| y.is_finite()));
        let after = render(&mut fx, &sine(0.5, 440.0, 48_000));
        assert!(after.iter().all(|y| y.is_finite()), "{mode}");
        let level = rms(&after[24_000..]);
        assert!(level > 0.02, "{mode}: {level}");
    }
}

/// `reset` runs on the audio thread when a strip is parked: it drops a fade
/// and starts the mode last asked for from rest.
#[test]
fn reset_during_a_fade_starts_the_last_mode_from_rest() {
    let input = note(SR, 1024);
    for mode in MODES {
        let mut fx = drive_at(SR, 2.0);
        render(&mut fx, &input);
        fx.set_param(MODE, 4.0);
        render(&mut fx, &input[..64]);
        fx.set_param(MODE, mode);
        fx.reset();
        let got = render(&mut fx, &input);
        assert_eq!(got, render(&mut drive_at(SR, mode), &input), "{mode}");
    }
}

#[test]
fn the_frame_of_the_fade_is_the_same_for_any_block_length() {
    let input = note(SR, 1024);
    let in_blocks = |size: usize| {
        let mut fx = drive_at(SR, 1.0);
        fx.set_param(DRIVE, 12.0);
        let mut out = Vec::new();
        for (i, chunk) in input.chunks(size).enumerate() {
            if i * size == 256 {
                fx.set_param(MODE, 3.0);
            }
            let mut b = StereoBuf::SILENT;
            b.l[..chunk.len()].copy_from_slice(chunk);
            b.r[..chunk.len()].copy_from_slice(chunk);
            fx.process(&mut b, &ctx(), chunk.len());
            out.extend_from_slice(&b.r[..chunk.len()]);
        }
        out
    };
    let whole = in_blocks(64);
    for size in [1, 16, 32] {
        assert_eq!(in_blocks(size), whole, "{size}");
    }
}

/// The Drive is smoothed here and followed by the pedal once per control
/// period: a jump over the whole range, and a lane's sweep, make no step
/// larger than the pedal makes by itself.
#[test]
fn a_moving_drive_makes_no_step_in_a_pedal() {
    let input = note(SR, 64 * 750);
    let run = |mode: f32, knob: &dyn Fn(usize) -> f32| -> Vec<f32> {
        let mut fx = drive_with(&[(MODE, mode), (DRIVE, knob(0))]);
        let mut out = Vec::new();
        for (block, chunk) in input.chunks(64).enumerate() {
            fx.set_param(DRIVE, knob(block));
            out.extend(render(&mut fx, chunk));
        }
        out[4800..].to_vec()
    };
    type Knob = fn(usize) -> f32;
    let moves: [(&str, Knob); 3] = [
        ("up", |block| if block < 375 { 0.0 } else { 36.0 }),
        ("down", |block| if block < 375 { 36.0 } else { 0.0 }),
        ("sweep", |block| block as f32 * 36.0 / 750.0),
    ];
    for mode in PEDAL_MODES {
        let still = (0..=6)
            .map(|i| max_step(&run(mode, &|_| 6.0 * i as f32)))
            .fold(0.0f32, f32::max);
        for (name, knob) in moves {
            let got = max_step(&run(mode, &knob));
            assert!(got <= still * 1.25, "{mode} {name}: {got} against {still}");
        }
    }
}
