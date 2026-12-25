//! The amps' chosen sound: response and where they clip, and that they are
//! safe.

use super::*;

/// The app's nominal level of one instrument, dBFS RMS.
const NOMINAL_DB: f32 = -28.0;

/// The RMS in dB of the output over the second half of a second of a sine.
fn out_db(kind: AmpKind, hz: f32, level_db: f32) -> f32 {
    let mut amp = Amp::new(kind, SR);
    let out: Vec<f32> = sine(amplitude(level_db), hz, 48_000)
        .map(|x| amp.process(x))
        .skip(24_000)
        .collect();
    10.0 * (out.iter().map(|y| y * y).sum::<f32>() / out.len() as f32).log10()
}

/// `(hz, input dBFS, output dB)` against a 440 Hz sine at the nominal level.
/// The first seven rows are the response, the last four where clipping sets
/// in.
type Levels = [(f32, f32, f32); 11];

const CLEAN: Levels = [
    (55.0, -28.0, 12.34),
    (110.0, -28.0, 10.28),
    (220.0, -28.0, 5.37),
    (880.0, -28.0, 3.45),
    (1760.0, -28.0, 9.48),
    (3520.0, -28.0, 17.61),
    (7040.0, -28.0, 18.60),
    (440.0, -52.0, -23.99),
    (440.0, -40.0, -11.99),
    (440.0, -16.0, 11.85),
    (440.0, -10.0, 17.40),
];
const CRUNCH: Levels = [
    (55.0, -28.0, -24.80),
    (110.0, -28.0, -12.25),
    (220.0, -28.0, -3.61),
    (880.0, -28.0, 2.78),
    (1760.0, -28.0, 1.92),
    (3520.0, -28.0, 1.87),
    (7040.0, -28.0, -2.04),
    (440.0, -52.0, -20.73),
    (440.0, -40.0, -9.02),
    (440.0, -16.0, 3.00),
    (440.0, -10.0, 3.36),
];
const MODERN: Levels = [
    (55.0, -28.0, 11.42),
    (110.0, -28.0, 13.74),
    (220.0, -28.0, 7.49),
    (880.0, -28.0, 1.36),
    (1760.0, -28.0, 9.53),
    (3520.0, -28.0, 12.29),
    (7040.0, -28.0, 14.42),
    (440.0, -52.0, -23.51),
    (440.0, -40.0, -11.54),
    (440.0, -16.0, 8.16),
    (440.0, -10.0, 9.98),
];

#[test]
fn response_and_clip_onset_are_the_chosen_ones() {
    for (kind, levels) in AmpKind::ALL.into_iter().zip([CLEAN, CRUNCH, MODERN]) {
        let reference = out_db(kind, 440.0, NOMINAL_DB);
        for (hz, level_db, want) in levels {
            let got = out_db(kind, hz, level_db) - reference;
            let what = format!("{kind:?}: {hz} Hz {level_db}");
            assert!((got - want).abs() < 0.5, "{what}: {got:.2}, not {want}");
        }
    }
}

/// An amp clips gently: a soft note 12 dB under a nominal one comes through
/// about 12 dB under it, and a loud one loses level.
#[test]
fn crunch_and_modern_compress_a_loud_note() {
    for kind in [AmpKind::Crunch, AmpKind::Modern] {
        let [soft, normal, loud] = [-40.0, NOMINAL_DB, -10.0].map(|l| out_db(kind, 440.0, l));
        assert!(
            (normal - soft - 12.0).abs() < 4.0,
            "{kind:?}: {}",
            normal - soft
        );
        assert!(loud - normal < 12.0, "{kind:?}: {}", loud - normal);
    }
}

fn silent_in_silent_out(kind: AmpKind, rate: f32) {
    let mut amp = Amp::new(kind, rate);
    for i in 0..1000 {
        assert_eq!(amp.process(0.0), 0.0, "{kind:?} at {rate}, {i}");
    }
}

#[test]
fn zero_in_gives_zero_out() {
    for kind in AmpKind::ALL {
        for rate in [44_100.0, 96_000.0, 192_000.0] {
            silent_in_silent_out(kind, rate);
        }
    }
}

#[test]
fn bad_input_is_safe_and_reset_starts_again() {
    let bad = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        -f32::MAX,
    ];
    for kind in AmpKind::ALL {
        let mut amp = Amp::new(kind, SR);
        let run =
            |amp: &mut Amp| -> Vec<f32> { sine(0.2, 220.0, 500).map(|x| amp.process(x)).collect() };
        let first = run(&mut amp);
        assert!(bad.iter().all(|&x| amp.process(x).is_finite()), "{kind:?}");
        amp.reset();
        assert_eq!(run(&mut amp), first, "{kind:?}");
    }
}

#[test]
fn silence_after_a_signal_ends_in_exact_zero() {
    for kind in AmpKind::ALL {
        let mut amp = Amp::new(kind, SR);
        for x in sine(0.8, 110.0, 4800) {
            amp.process(x);
        }
        let mut last = 1.0f32;
        for _ in 0..96_000 {
            last = amp.process(0.0);
            assert!(!last.is_subnormal());
        }
        assert_eq!(last, 0.0, "{kind:?}");
    }
}
