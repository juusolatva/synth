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
fn the_string_steps_back_for_sines_at_one_two_and_three_times_the_note() {
    let (_, plain) = held(0.0, Secs(3.0));
    let (_, turned) = held(1.0, Secs(3.0));
    // what the turned note has beyond 0.4 of the plain one is the sines
    let sines: Vec<f32> = turned
        .iter()
        .zip(&plain)
        .map(|(t, p)| t - 0.4 * p)
        .collect();
    let late = Secs(2.4);
    let first = harmonic(&sines, 1.0, late);
    for (h, share) in [(2.0, 0.7f64 / 0.6), (3.0, 0.12 / 0.6)] {
        let got = harmonic(&sines, h, late) - first;
        assert!((got - share.db()).abs() < 0.5, "partial {h}: {got} dB");
    }
    // the string's own fourth harmonic is all taken out
    assert!(harmonic(&sines, 4.0, late) < harmonic(&plain, 4.0, late) - 30.0);
}

#[test]
fn picking_again_ramps_the_sines_away_and_measures_anew() {
    let (mut string, _) = held(1.0, Secs(2.5));
    let sounding = string.state.bloom.sine_gain.value();
    assert!(sounding > 0.01, "{sounding}");
    string.pluck(NOTE.hz().0, NOTE.0, 0.8);
    assert_eq!(string.state.bloom.level, 0.0);
    string.next_sample();
    assert!(string.state.bloom.sine_gain.value() > 0.9 * sounding);
    string.play(NOTE.hz(), Secs(0.1));
    assert_eq!(string.state.bloom.sine_gain.value(), 0.0);
}

#[test]
fn a_released_note_moved_by_legato_feeds_back_again() {
    let (mut string, _) = held(1.0, Secs(1.0));
    string.release();
    string.play(NOTE.hz(), Secs(0.05));
    string.legato(59);
    let out = string.play(Note(59).hz(), Secs(3.0));
    assert!(out[SR.frames(Secs(2.5))..].rms() > 0.01);
}

/// The sines are to be as strong as the string was from 0.3 to 0.6 s, and are
/// half way there 0.65 s later.
#[test]
fn the_sines_rise_over_1_3_s_to_the_level_of_the_string() {
    let (string, _) = held(1.0, Secs(1.25));
    let (_, plain) = held(0.0, Secs(0.6));
    let bloom = &string.state.bloom;
    let measured = plain.part(SR, Secs(0.3), Secs(0.6)).rms() * 2f64.sqrt();
    let off = f64::from(bloom.level) / measured - 1.0;
    assert!(off.abs() < 0.01, "{} for {measured}", bloom.level);
    let risen = bloom.sine_gain.value() / bloom.level;
    assert!((risen - 0.5).abs() < 0.02, "{risen}");
}
