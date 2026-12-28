//! A voice that goes from a string to the oscillators and back, and one that
//! is used again.

use project::patch::NoiseKind;

use super::*;

/// What `script` gives: each step is a patch, events and a time.
fn played(script: &[(SynthPatch, &[TimedEvent], f32)]) -> (Vec<f32>, Vec<f32>) {
    let mut s = synth(script[0].0);
    let (mut l, mut r) = (Vec::new(), Vec::new());
    for &(patch, events, seconds) in script {
        s.set_patch(&patch);
        let out = run(&mut s, events, blocks(seconds));
        l.extend(out.0);
        r.extend(out.1);
    }
    (l, r)
}

/// `patch` with the velocity moving `to` by `amount`.
fn slotted(mut patch: SynthPatch, to: ModDest, amount: f32) -> SynthPatch {
    patch.mods.0[0] = ModSlot {
        from: ModSource::Velocity,
        to,
        amount,
        ..ModSlot::default()
    };
    patch
}

fn mono(mut patch: SynthPatch) -> SynthPatch {
    patch.voices = 1;
    patch
}

/// The last output of the old source is what the voice was playing, so a level
/// from a mod slot counts in it as the knob's does.
#[test]
fn a_slot_level_fades_out_as_the_knob_level_does() {
    let level = |mut patch: SynthPatch, level: f32| {
        patch.oscs[0].level = level;
        mono(patch)
    };
    let knob = [level(SynthPatch::sine(), 0.5), level(string_patch(), 0.5)];
    let slot = [SynthPatch::sine(), string_patch()]
        .map(|p| slotted(level(p, 1.0), ModDest::Osc1Level, -0.5));
    let [a, b] = [knob, slot].map(|[sine, string]| {
        let steps: [(_, &[_], _); 2] =
            [(sine, &[on(45, 127)], 0.25), (string, &[on(64, 127)], 0.05)];
        played(&steps)
    });
    assert!(a == b);
}

#[test]
fn a_slot_noise_level_is_heard_on_a_string_and_fades_with_it() {
    let noisy = |mut patch: SynthPatch| {
        patch.noise_kind = NoiseKind::White;
        patch.noise_level = 0.5;
        mono(patch)
    };
    let routed = |patch| slotted(mono(patch), ModDest::NoiseLevel, 0.5);
    let knob = [noisy(string_patch()), noisy(SynthPatch::sine())];
    let slot = [routed(string_patch()), routed(SynthPatch::sine())];
    let [a, b] = [knob, slot].map(|[string, sine]| {
        let steps: [(_, &[_], _); 2] =
            [(string, &[on(45, 127)], 0.25), (sine, &[on(64, 127)], 0.05)];
        played(&steps)
    });
    assert!(a == b);
}

/// Both instruments have picked a string once before the same note, so their
/// noise is at the same place; what the pick left behind is not.
fn ends_alike(first: [&[(SynthPatch, &[TimedEvent], f32)]; 2]) {
    let note = [on(52, 127)];
    let [a, b] = first.map(|script| {
        let mut script = script.to_vec();
        script.push((mono(string_patch()), &[], 0.0));
        let before = played(&script).0.len();
        script.pop();
        script.push((mono(string_patch()), &note, 0.3));
        played(&script).0.split_off(before)
    });
    assert!(a == b);
}

#[test]
fn a_reused_voice_starts_with_a_clean_string() {
    let short = mono(string_with(|p| p.amp_env.release_s = 0.001));
    ends_alike([
        &[(short, &[on(40, 127)], 0.3), (short, &[off(40)], 0.2)],
        &[(short, &[on(76, 127)], 0.3), (short, &[off(76)], 0.2)],
    ]);
}

#[test]
fn a_voice_back_from_the_oscillators_starts_with_a_clean_string() {
    let (string, sine) = (mono(string_patch()), mono(SynthPatch::sine()));
    ends_alike([
        &[(string, &[on(40, 127)], 0.3), (sine, &[on(57, 127)], 0.3)],
        &[(string, &[on(76, 127)], 0.3), (sine, &[on(57, 127)], 0.3)],
    ]);
}

/// The spread of a unison sound must not stay with the voice past a string:
/// the right side would fade from a filter of its own.
#[test]
fn a_spread_voice_is_in_the_middle_after_a_string() {
    let mut spread = mono(SynthPatch::sine());
    spread.oscs[0].unison_voices = 5;
    spread.oscs[0].uni_detune_cents = 30.0;
    spread.unison_spread = 1.0;
    let (string, sine) = (mono(string_patch()), mono(SynthPatch::sine()));
    let steps: [(_, &[_], _); 3] = [
        (spread, &[on(45, 127)], 0.25),
        (string, &[on(52, 127)], 0.25),
        (sine, &[on(57, 127)], 0.25),
    ];
    let (l, r) = played(&steps);
    let last = l.len() - (0.25 * SR) as usize;
    assert!(peak(&l[last..]) > 0.1);
    assert!(l[last..] == r[last..]);
}
