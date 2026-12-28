//! The bank of the other open strings.

use super::*;

/// The lead line of the listening round: (MIDI note, length in seconds).
const PHRASE: [(u8, f32); 18] = [
    (66, 0.42),
    (73, 0.21),
    (71, 0.21),
    (69, 0.42),
    (64, 0.21),
    (69, 0.21),
    (73, 0.42),
    (74, 0.21),
    (78, 0.63),
    (76, 0.21),
    (73, 0.21),
    (78, 0.21),
    (81, 0.21),
    (85, 0.42),
    (83, 0.21),
    (88, 2.1),
    (81, 0.42),
    (78, 1.5),
];

/// The phrase on one string, each note taking over from the last.
fn phrase(rate: Rate, notes: &[(u8, f32)]) -> Vec<f32> {
    let mut string = StringVoice::new(1, rate.0);
    let mut out = Vec::new();
    for &(note, seconds) in notes {
        string.hush();
        string.pluck(Note(note).hz().0, note, 0.8);
        out.extend(string.play(Note(note).hz(), Secs(seconds)));
    }
    out
}

fn ringing(ring: &mut StringRing, input: &[f32], level: f32) -> Vec<f32> {
    let _ftz = FtzGuard::new();
    input.iter().map(|&v| ring.next_sample(v, level)).collect()
}

/// The ringing under the notes, in dB.
fn under(rate: Rate, notes: &[(u8, f32)]) -> f64 {
    let dry = phrase(rate, notes);
    let wet = ringing(&mut StringRing::new(rate.0), &dry, 1.0);
    (wet.rms() / dry.rms()).db()
}

#[test]
fn rings_13_db_under_a_lead_phrase() {
    let got = under(SR, &PHRASE);
    assert!((got + 13.0).abs() < 1.0, "{got} dB");
}

#[test]
fn rings_alike_at_other_rates() {
    let want = under(SR, &PHRASE[..9]);
    for rate in [Rate(44_100.0), Rate(192_000.0)] {
        let got = under(rate, &PHRASE[..9]);
        assert!((got - want).abs() < 2.0, "{rate:?}: {got} dB, {want} dB");
    }
}

#[test]
fn costs_nothing_and_says_nothing_at_level_0() {
    let mut ring = StringRing::new(SR.0);
    let dry = phrase(SR, &PHRASE[..2]);
    assert_eq!(ringing(&mut ring, &dry, 0.0).peak(), 0.0);
    assert!(ring.is_idle());
}

/// Lets `ring` go on in silence at `level` beside a copy left as it was, and
/// checks that it leaves it by an even ramp over `over`, not at once.
fn assert_ramps_down(ring: &mut StringRing, mut kept: StringRing, level: f32, over: Secs) {
    let silence = vec![0.0; SR.frames(Secs(over.0 + 0.01))];
    let got = ringing(ring, &silence, level);
    let full = ringing(&mut kept, &silence, 1.0);
    let frames = SR.frames(over) as f32;
    let allowed = 3.0 * full.peak() / frames;
    assert!(full.peak() > 0.004, "{}", full.peak());
    for (i, (got, full)) in got.iter().zip(&full).enumerate() {
        let want = full * (1.0 - (i + 1) as f32 / frames).max(0.0);
        assert!((got - want).abs() <= allowed, "frame {i}: {got}, {want}");
    }
    assert!(ring.is_idle());
}

#[test]
fn turning_the_level_down_ramps_over_10_ms() {
    let mut ring = StringRing::new(SR.0);
    ringing(&mut ring, &phrase(SR, &PHRASE[..2]), 1.0);
    let kept = ring.clone();
    assert_ramps_down(&mut ring, kept, 0.0, Secs(0.01));
}

#[test]
fn rings_on_for_its_t60_of_2_8_s() {
    let mut ring = StringRing::new(SR.0);
    let mut noise = WhiteNoise::new(5);
    let pick: Vec<f32> = (0..600).map(|_| noise.next_sample()).collect();
    ringing(&mut ring, &pick, 1.0);
    let out = ringing(&mut ring, &vec![0.0; SR.frames(Secs(2.5))], 1.0);
    // the fundamental of the lowest string: upper partials die sooner
    let level = |from: f32| {
        let part = out.part(SR, Secs(from), Secs(from + 0.5));
        part.amplitude(SR, Hz(82.407)).db()
    };
    let t60 = 60.0 / (level(1.5) - level(0.5)).abs();
    assert!((t60 - 2.8).abs() < 0.3, "{t60} s");
}

#[test]
fn clears_itself_when_it_has_died_away() {
    let mut ring = StringRing::new(SR.0);
    ringing(&mut ring, &phrase(SR, &PHRASE[..3]), 1.0);
    let silence = vec![0.0; SR.frames(Secs(8.0))];
    let out = ringing(&mut ring, &silence, 1.0);
    assert!(out[..4800].rms() > 1e-3);
    assert!(ring.is_idle());
    assert!(out.iter().all(|v| !v.is_subnormal()));
}

#[test]
fn stop_fades_and_leaves_a_fresh_bank() {
    let dry = phrase(SR, &PHRASE[..3]);
    let mut ring = StringRing::new(SR.0);
    ringing(&mut ring, &dry, 1.0);
    let kept = ring.clone();
    ring.stop();
    assert_ramps_down(&mut ring, kept, 1.0, Secs(0.03));
    let again = ringing(&mut ring, &dry, 1.0);
    assert_eq!(again, ringing(&mut StringRing::new(SR.0), &dry, 1.0));
}

#[test]
fn a_restart_during_a_stop_fades_the_old_and_feeds_in_full() {
    let dry = phrase(SR, &PHRASE[..3]);
    let mut ring = StringRing::new(SR.0);
    ringing(&mut ring, &dry, 1.0);
    let mut kept = ring.clone();
    ring.restart();
    assert_eq!(
        ringing(&mut ring, &dry[..64], 1.0),
        ringing(&mut kept, &dry[..64], 1.0),
        "nothing to do without a stop"
    );
    ring.stop();
    let before = ringing(&mut ring, &[0.0; 64], 1.0)[63];
    ring.restart();
    let got = ringing(&mut ring, &dry, 1.0);
    let fresh = ringing(&mut StringRing::new(SR.0), &dry, 1.0);
    // the fresh bank's level ramps up over the first 10 ms, the restarted
    // one's is there already
    assert_eq!(got[960..], fresh[960..]);
    let step = (got[0] - before).abs();
    assert!(before.abs() > 1e-3 && step < 0.1 * before.abs(), "{step}");
}

#[test]
fn hostile_input_stays_finite() {
    let mut ring = StringRing::new(f32::NAN);
    for v in [f32::NAN, f32::INFINITY, -1e30, 1e30] {
        for _ in 0..200 {
            assert!(ring.next_sample(v, v).is_finite());
            assert!(ring.next_sample(0.5, 1.0).is_finite());
        }
    }
}

#[test]
fn what_a_restart_cuts_off_fades_over_2_ms() {
    let mut ring = StringRing::new(SR.0);
    ringing(&mut ring, &phrase(SR, &PHRASE[..3]), 1.0);
    ring.stop();
    let before = ringing(&mut ring, &[0.0; 64], 1.0)[63];
    ring.restart();
    let tail = ringing(&mut ring, &[0.0; 100], 1.0);
    assert!(before.abs() > 1e-3, "{before}");
    assert!((tail[47] / before - 0.5).abs() < 0.03, "{}", tail[47]);
    assert_eq!(tail[96..], [0.0; 4]);
}
