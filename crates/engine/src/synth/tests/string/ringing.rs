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

/// A note straight after all-notes-off, while the stop still fades: the same
/// note again reuses its voice, another takes a new one.
#[test]
fn a_note_right_after_a_stop_rings_in_full() {
    let rest = |s: &mut SynthInstrument, note: u8| {
        // Short, so that what the stop would swallow is most of the note.
        play(s, &[on(note, 127)], 0.02);
        play(s, &[off(note)], 0.5);
        rms(&play(s, &[], 0.3))
    };
    // The reused string rings on under the new pick, so it is only about as loud.
    for (note, near) in [(52, 0.3..3.0), (45, 0.8..1.25)] {
        let fresh = rest(&mut synth(ringing(1.0)), note);
        let mut s = synth(ringing(1.0));
        play(&mut s, &[on(52, 127)], 0.5);
        s.all_notes_off();
        let ratio = rest(&mut s, note) / fresh;
        assert!(near.contains(&ratio), "{note}: {ratio}");
    }
}

#[test]
fn a_voice_killed_by_a_stop_no_longer_feeds_the_ringing() {
    let mut s = synth(ringing(1.0));
    play(&mut s, &[on(52, 127)], 0.3);
    s.all_notes_off();
    let (bp, mut out, mut sum) = (s.runtime.bp, StereoBuf::SILENT, [0.0; BLOCK]);
    s.voices[0].render(&bp, &mut out, 0..BLOCK);
    s.voices[0].take_feed(&mut sum, 0..BLOCK);
    assert!(peak(&out.l) > 1e-3, "it still sounds");
    assert_eq!(peak(&sum), 0.0);
}

#[test]
fn turning_the_ringing_off_forgets_what_rang() {
    let mut s = synth(ringing(1.0));
    assert!(peak(&after_a_note(&mut s, 0.1)) > 1e-3);
    play(&mut s, &[param(p::STRING_RING, 0.0)], 0.1);
    assert!(s.ring.is_idle());
    let back = play(&mut s, &[param(p::STRING_RING, 1.0)], 0.1);
    assert_eq!(peak(&back), 0.0);
}

/// With only the ringing left, a lane on the trim still glides.
#[test]
fn a_lane_glides_while_only_the_ringing_sounds() {
    let mut s = synth(ringing(1.0));
    after_a_note(&mut s, 0.1);
    assert_eq!(s.active_voices(), 0);
    s.set_lanes(&[(p::TRIM_DB, -24.0)]);
    play(&mut s, &[], BLOCK as f32 / SR);
    assert!(s.runtime.bp.out_l.step < 0.0);
}

#[test]
fn the_ringing_follows_the_trim_and_the_volume_slot() {
    let rest = |change: &dyn Fn(&mut SynthPatch)| {
        let patch = string_with(|p| {
            p.string.ring = 1.0;
            change(p);
        });
        rms(&after_a_note(&mut synth(patch), 0.3))
    };
    let whole = rest(&|_| {});
    let trimmed = rest(&|p| p.trim_db = -12.0) / whole;
    assert!((trimmed - 0.251).abs() < 0.01, "{trimmed}");
    let silenced = rest(&|p| {
        p.mods.0[0] = ModSlot {
            from: ModSource::Velocity,
            to: ModDest::Volume,
            amount: -1.0,
            ..ModSlot::default()
        };
    });
    assert_eq!(silenced, 0.0);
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
