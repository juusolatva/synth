//! In tune from E2 to E6 at every common rate, as the settled pitch without
//! vibrato, sag or feedback.

use super::*;

const E2: u8 = 40;
const E6: u8 = 88;

/// Where each polarisation sits at the default beating, in cents.
const DETUNE_CENTS: [f32; 2] = [-1.2, 1.8];

/// One note: each polarisation within 1 cent of its own pitch and the whole
/// string within 3 of the note.
fn check(rate: Rate, note: Note, brightness: f32) {
    let mut string = string_with(rate, |s| s.brightness = brightness);
    let hz = note.hz();
    string.pluck(hz.0, note.0, 0.8);
    let (out, lines) = string.play_lines(hz, Secs(0.35));
    let settled = |x: &[f32], target: Hz| x[rate.frames(Secs(0.1))..].cents_off(rate, target);
    let case = format!("{} Hz, {note:?}, brightness {brightness}", rate.0);
    for (line, detune) in lines.iter().zip(DETUNE_CENTS) {
        let off = settled(line, Hz(hz.0 * (detune / 1200.0).exp2()));
        assert!(off.abs() < 1.0, "{case}, line {detune}: {off} cents");
    }
    let off = settled(&out, hz);
    assert!(off.abs() < 3.0, "{case}: {off} cents");
}

fn every_note(rate: Rate) {
    for note in E2..=E6 {
        check(rate, Note(note), 0.7);
    }
    for note in [E2, 52, 64, 76, E6] {
        check(rate, Note(note), 0.0);
        check(rate, Note(note), 1.0);
    }
}

#[test]
fn in_tune_at_44100() {
    every_note(Rate(44_100.0));
}

#[test]
fn in_tune_at_48000() {
    every_note(Rate(48_000.0));
}

#[test]
fn in_tune_at_88200() {
    every_note(Rate(88_200.0));
}

#[test]
fn in_tune_at_96000() {
    every_note(Rate(96_000.0));
}

#[test]
fn in_tune_at_192000() {
    every_note(Rate(192_000.0));
}

#[test]
fn a_glide_stays_in_tune() {
    // under a semitone the loop's coefficients are held; further they are not
    let mut string = string_with(SR, |s| s.beat_cents = 0.0);
    let hz = Note(52).hz();
    string.pluck(hz.0, 52, 0.8);
    string.play(hz, Secs(0.1));
    for ratio in [1.05, 2.0, 0.75] {
        let to = Hz(hz.0 * ratio);
        string.play(to, Secs(0.05));
        let off = string.play(to, Secs(0.25)).cents_off(SR, to);
        assert!(off.abs() < 1.0, "{to:?}: {off} cents");
    }
}
