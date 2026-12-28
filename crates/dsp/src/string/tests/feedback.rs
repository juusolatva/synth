//! A held note turning towards its octave.

use super::*;

const NOTE: Note = Note(57);

/// A held note with `feedback`, played for `time`.
fn held(feedback: f32, time: Secs) -> (StringVoice, Vec<f32>) {
    let mut string = string_with(SR, |s| s.feedback = feedback);
    string.pluck(NOTE.hz().0, NOTE.0, 0.8);
    let out = string.play(NOTE.hz(), time);
    (string, out)
}

/// The level of harmonic `h` in the 0.3 s from `from`.
fn harmonic(x: &[f32], h: f32, from: Secs) -> f64 {
    let part = x.part(SR, from, Secs(from.0 + 0.3));
    part.amplitude(SR, Hz(h * NOTE.hz().0)).db()
}

#[test]
fn a_held_note_turns_to_its_octave() {
    let (_, plain) = held(0.0, Secs(3.0));
    let (_, turned) = held(1.0, Secs(3.0));
    // nothing before the level is known
    let early = SR.frames(Secs(0.6));
    assert_eq!(plain[..early], turned[..early]);
    let late = Secs(2.4);
    let octave = |x: &[f32]| harmonic(x, 2.0, late) - harmonic(x, 1.0, late);
    assert!(octave(&turned) > 0.0, "{}", octave(&turned));
    assert!(harmonic(&turned, 2.0, late) > harmonic(&plain, 2.0, late) + 10.0);
    // the octave is as loud late in the note as when it has just arrived
    let drift = harmonic(&turned, 2.0, Secs(2.0)) - harmonic(&turned, 2.0, Secs(2.6));
    assert!(drift.abs() < 3.0);
}

#[test]
fn the_feedback_ends_within_30_ms_of_the_release() {
    let (mut string, _) = held(1.0, Secs(2.5));
    string.release();
    assert!(string.state.bloom.is_active(1.0));
    string.play(NOTE.hz(), Secs(0.031));
    assert!(!string.state.bloom.is_active(1.0));
}

#[test]
fn a_dead_string_stays_awake_while_it_feeds_back() {
    let (mut string, _) = held(1.0, Secs(1.0));
    let settings = StringSettings {
        feedback: 1.0,
        decay_s: 0.3,
        ..StringSettings::default()
    };
    string.set(&settings);
    let out = string.play(NOTE.hz(), Secs(3.0));
    assert!(!string.is_asleep());
    assert!(out[SR.frames(Secs(2.5))..].rms() > 0.01);
}

#[test]
fn picking_again_takes_the_sines_away_without_a_click() {
    let (mut string, before) = held(1.0, Secs(2.5));
    let usual = before[..9600].max_step();
    string.pluck(NOTE.hz().0, NOTE.0, 0.8);
    let after = string.play(NOTE.hz(), Secs(0.1));
    let joined = [&before[before.len() - 100..], &after[..]].concat();
    assert!(joined.max_step() <= 1.5 * usual);
}
