//! The attack of the noise level envelope (PLAN.md 3.3).

use super::*;

/// The patch of [`hiss`] with a 0.5 s noise decay, an attack and a hold.
#[derive(Clone, Copy)]
struct Shape {
    attack_s: f32,
    hold_s: f32,
}

const SHORTEST: Shape = Shape {
    attack_s: 0.0,
    hold_s: 0.0,
};
const SLOW: Shape = Shape {
    attack_s: 0.2,
    hold_s: 0.0,
};

fn shaped_hiss(shape: Shape) -> SynthPatch {
    SynthPatch {
        noise_env_attack_s: shape.attack_s,
        noise_env_hold_s: shape.hold_s,
        ..hiss(HALF_S)
    }
}

/// The noise at full level throughout.
fn full_level(seconds: f32, rate: f32) -> Vec<f32> {
    render_at(rate, hiss(HELD), seconds)
}

fn render_at(rate: f32, patch: SynthPatch, seconds: f32) -> Vec<f32> {
    let mut s = SynthInstrument::new(rate, patch);
    run(&mut s, &[on(93, 127)], blocks(seconds * rate / SR)).0
}

/// The level of `out` against `dry` around `at_s`.
fn level_at(out: &[f32], dry: &[f32], at_s: f32, rate: f32) -> f32 {
    let range = (at_s * rate) as usize..((at_s + 0.005) * rate) as usize;
    peak(&out[range.clone()]) / peak(&dry[range])
}

#[test]
fn the_noise_rises_over_its_attack_at_any_sample_rate() {
    for rate in [44_100.0, SR, 96_000.0] {
        let out = render_at(rate, shaped_hiss(SLOW), 0.8);
        let dry = full_level(0.8, rate);
        let at = |t| level_at(&out, &dry, t, rate);
        assert!(at(0.01) < 0.2, "{} at {rate}", at(0.01));
        assert!((0.3..0.95).contains(&at(0.08)), "{}", at(0.08));
        assert!(at(0.195) > 0.9, "full at the end of the attack");
        assert!(at(0.45) < 0.1, "then it falls");
    }
}

#[test]
fn the_decay_starts_when_the_attack_ends() {
    let out = render_at(SR, shaped_hiss(SLOW), 0.8);
    let dry = full_level(0.8, SR);
    let from = (SLOW.attack_s * SR) as usize;
    assert_half_second_decay(&out[from..], &dry[from..]);
}

#[test]
fn the_hold_starts_after_the_attack() {
    let both = Shape {
        hold_s: 0.2,
        ..SLOW
    };
    let out = render_at(SR, shaped_hiss(both), 1.0);
    let dry = full_level(1.0, SR);
    let held = (0.21 * SR) as usize..(0.39 * SR) as usize;
    assert!(
        out[held.clone()]
            .iter()
            .zip(&dry[held])
            .all(|(a, b)| (a - b).abs() < 1e-6),
        "full level from the end of the attack to the end of the hold"
    );
    let from = (0.4 * SR) as usize;
    assert_half_second_decay(&out[from..], &dry[from..]);
}

#[test]
fn an_attack_of_zero_one_millisecond_or_without_a_decay_changes_nothing() {
    let shortest = Shape {
        attack_s: 0.001,
        ..SHORTEST
    };
    assert_eq!(held(shaped_hiss(SHORTEST)), held(hiss(HALF_S)));
    assert_eq!(held(shaped_hiss(shortest)), held(hiss(HALF_S)));
    let no_decay = SynthPatch {
        noise_env_attack_s: 0.2,
        ..hiss(HELD)
    };
    assert_eq!(held(no_decay), held(hiss(HELD)));
}

#[test]
fn the_noise_attack_leaves_the_oscillators_alone() {
    let mut patch = tone(HALF_S);
    patch.noise_env_attack_s = 0.2;
    assert_eq!(held(patch), held(tone(HALF_S)));
}

#[test]
fn a_live_attack_change_reaches_sounding_and_idle_voices() {
    let changes: [Change; 2] = [
        |s| s.set_param(ParamId::synth(0, p::NOISE_ENV_ATTACK_S), 0.2),
        |s| s.set_patch(&shaped_hiss(SLOW)),
    ];
    let want = held(shaped_hiss(SLOW));
    for change in changes {
        // Idle voices, then a note.
        let mut s = synth(shaped_hiss(SHORTEST));
        change(&mut s);
        assert_eq!(run(&mut s, &[on(93, 127)], blocks(0.5)).0, want);
        // A voice that sounds and has not rendered yet.
        let mut s = synth(shaped_hiss(SHORTEST));
        s.handle(NoteEvent::On {
            pitch: 93,
            vel: 127,
        });
        change(&mut s);
        assert_eq!(run(&mut s, &[], blocks(0.5)).0, want);
    }
}

#[test]
fn a_re_hit_during_the_decay_rises_from_the_current_level() {
    let mut patch = shaped_hiss(SLOW);
    patch.amp_env.attack_s = 0.001;
    let mut s = synth(patch);
    run(&mut s, &[on(93, 127)], blocks(0.3));
    let before = peak(&run(&mut s, &[], 4).0);
    let after = peak(&run(&mut s, &[on(93, 127)], 4).0);
    assert!(
        before > 0.0 && after > 0.7 * before,
        "{after} after {before}"
    );
}
