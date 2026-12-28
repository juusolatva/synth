//! The open strings ringing along.

use super::*;

fn ringing(ring: f32) -> SynthPatch {
    string_with(|p| p.string.ring = ring)
}

/// A short note and then `seconds` of what is left of it.
fn after_a_note(s: &mut SynthInstrument, seconds: f32) -> Vec<f32> {
    play(s, &[on(52, 127)], 0.3);
    play(s, &[off(52)], 0.5);
    play(s, &[], seconds)
}

#[test]
fn the_ringing_sounds_only_when_asked_and_dies() {
    let mut off = synth(ringing(0.0));
    assert!(peak(&after_a_note(&mut off, 0.5)) < 1e-6);
    let mut on = synth(ringing(1.0));
    let rest = after_a_note(&mut on, 0.5);
    assert_eq!(on.active_voices(), 0);
    assert!(peak(&rest) > 1e-3, "{}", peak(&rest));
    play(&mut on, &[], 12.0);
    assert!(on.ring.is_idle());
    assert_eq!(peak(&play(&mut on, &[], 0.1)), 0.0);
}

#[test]
fn the_ringing_is_the_same_on_both_sides_and_ignores_the_pan() {
    let mut s = synth(string_with(|p| {
        p.string.ring = 1.0;
        p.pan = 1.0;
    }));
    play(&mut s, &[on(52, 127)], 0.3);
    play(&mut s, &[off(52)], 0.5);
    let (l, r) = run(&mut s, &[], blocks(0.2));
    assert!(peak(&l) > 1e-3);
    assert_eq!(l, r);
}

#[test]
fn all_notes_off_stops_the_ringing() {
    let mut s = synth(ringing(1.0));
    play(&mut s, &[on(52, 127)], 0.5);
    s.all_notes_off();
    play(&mut s, &[], 0.1);
    assert!(s.ring.is_idle(), "nothing may start it again");
    assert_eq!(peak(&play(&mut s, &[], 0.5)), 0.0);
}

/// What was played while the ringing was off must not ring when it is turned
/// on: here the last block of a note that ended at once.
#[test]
fn turning_the_ringing_on_later_brings_nothing_back() {
    let mut s = synth(string_with(|p| p.amp_env.release_s = 0.001));
    play(&mut s, &[on(52, 127)], 0.3);
    play(&mut s, &[off(52)], 0.5);
    assert_eq!(s.active_voices(), 0);
    let out = play(&mut s, &[param(p::STRING_RING, 1.0)], 0.5);
    assert_eq!(peak(&out), 0.0);
}

#[test]
fn drum_pads_have_no_ringing_strings() {
    let hit = |ring| {
        let pad = PadConfig {
            note: 36,
            tune: 45,
            choke: 0,
            patch: ringing(ring),
        };
        let mut kit = DrumKit::new(SR, &[pad]);
        let event = NoteEvent::On {
            pitch: 36,
            vel: 127,
        };
        let mut left = Vec::new();
        for block in 0..blocks(0.3) {
            let mut out = StereoBuf::SILENT;
            let events = [TimedEvent { frame: 0, event }];
            kit.render(if block == 0 { &events } else { &[] }, &mut out);
            left.extend(out.l);
        }
        left
    };
    assert_eq!(hit(1.0), hit(0.0));
}
