//! Silence, bad input, resets and the dry path.

use super::*;
use crate::pedal::adaa::Adaa;

const RATES: [f32; 3] = [48_000.0, 96_000.0, 192_000.0];
const TOP_DRIVE: f32 = 36.0;

/// The greatest difference between a pedal's dry output and a signal too small
/// to be shaped that went through `curve` between the same resamplers,
/// relative to its amplitude.
fn null_error(curve: Curve, rate: f32) -> f32 {
    const AMP: f32 = 1e-3;
    let factor = Factor::of(rate);
    let (mut up, mut down) = (Upsampler::new(factor), Decimator::new(factor));
    let mut adaa = Adaa::default();
    let mut pedal = Pedal::new(PedalKind::Distortion, rate);
    let worst = sine(AMP, 1000.0, 4800)
        .chain(sine(AMP, 11_000.0, 4800))
        .map(|x| {
            let high = up.process(x);
            let mut out = Frame::default();
            for (o, v) in out.iter_mut().zip(high).take(factor.ratio()) {
                *o = adaa.process(f64::from(v), 0.0, curve) as f32;
            }
            (pedal.process(x, 0.0).dry - down.process(out)).abs()
        })
        .fold(0.0f32, f32::max);
    worst / AMP
}

/// The fuzz has a gap at 0 and so no small signal to null.
#[test]
fn dry_and_antialiased_null_on_a_small_signal() {
    for rate in RATES {
        for curve in [Curve::Soft, Curve::Hard] {
            let error = null_error(curve, rate);
            assert!(error < 1e-5, "{curve:?} at {rate}: {error}");
        }
    }
}

/// The dry output is what the resampler makes of the input, not the input:
/// otherwise a mix would comb.
#[test]
fn dry_is_resampled_and_keeps_its_level() {
    for rate in RATES {
        let mut pedal = Pedal::new(PedalKind::Fuzz, rate);
        let (mut peak, mut furthest) = (0.0f32, 0.0f32);
        for i in 0..9600 {
            let x = (std::f32::consts::TAU * 9000.0 * i as f32 / rate).sin();
            let dry = pedal.process(x, 20.0).dry;
            if i >= 4800 {
                peak = peak.max(dry.abs());
                furthest = furthest.max((dry - x).abs());
            }
        }
        assert!((0.9..1.002).contains(&peak), "{rate}: {peak}");
        assert!(furthest > 0.1, "{rate}: {furthest}");
    }
}

/// Silence through a pedal whose Drive drops half way, so also while the knob
/// moves.
fn stays_silent(kind: PedalKind, rate: f32) {
    let mut pedal = Pedal::new(kind, rate);
    for i in 0..1000 {
        let drive = if i < 500 { TOP_DRIVE } else { 0.0 };
        let out = pedal.process(0.0, drive);
        assert_eq!((out.dry, out.wet), (0.0, 0.0), "{kind:?} at {rate}, {i}");
    }
}

#[test]
fn zero_in_gives_zero_out() {
    for kind in PedalKind::ALL {
        for rate in RATES {
            stays_silent(kind, rate);
        }
    }
}

#[test]
fn silence_after_a_signal_ends_in_exact_zero() {
    for kind in PedalKind::ALL {
        let mut pedal = Pedal::new(kind, SR);
        for x in sine(0.8, 110.0, 4800) {
            pedal.process(x, TOP_DRIVE);
        }
        let mut out = PedalOut { dry: 1.0, wet: 1.0 };
        for _ in 0..96_000 {
            out = pedal.process(0.0, TOP_DRIVE);
            assert!(!out.dry.is_subnormal() && !out.wet.is_subnormal());
        }
        assert_eq!((out.dry, out.wet), (0.0, 0.0), "{kind:?}");
    }
}

/// The asymmetric curves and the rectifier make DC, which the blocker takes
/// away.
#[test]
fn no_dc_is_left_or_builds_up() {
    for kind in PedalKind::ALL {
        let mut pedal = Pedal::new(kind, SR);
        // Whole cycles of 100 Hz in every block of a second.
        let mut second = || {
            let out: Vec<f32> = sine(0.3, 100.0, 48_000)
                .map(|x| pedal.process(x, 24.0).wet)
                .collect();
            let peak = out.iter().fold(0.0f32, |m, y| m.max(y.abs()));
            (out.iter().sum::<f32>() / out.len() as f32, peak)
        };
        let (_, first_peak) = second();
        for _ in 0..3 {
            let (mean, peak) = second();
            assert!(mean.abs() < 1e-3, "{kind:?}: {mean}");
            assert!(peak <= first_peak * 1.001, "{kind:?}: {peak}");
        }
    }
}

const BAD: [f32; 5] = [
    f32::NAN,
    f32::INFINITY,
    f32::NEG_INFINITY,
    f32::MAX,
    -f32::MAX,
];

/// Every bad input at every bad Drive and a good one, each followed by a good
/// sample.
fn feed_bad_input(pedal: &mut Pedal) {
    let drives = BAD.into_iter().chain([20.0]);
    let pairs = drives.flat_map(|drive| BAD.map(|x| (x, drive)));
    for (bad, drive) in pairs {
        for x in [bad, 0.5] {
            let out = pedal.process(x, drive);
            assert!(out.dry.is_finite() && out.wet.is_finite(), "{bad} {drive}");
        }
    }
}

#[test]
fn non_finite_and_huge_input_is_safe() {
    for kind in PedalKind::ALL {
        let mut pedal = Pedal::new(kind, SR);
        feed_bad_input(&mut pedal);
        // And it comes back: the states were not poisoned.
        let after: Vec<PedalOut> = sine(0.2, 440.0, 96_000)
            .map(|x| pedal.process(x, 12.0))
            .collect();
        let last = &after[95_000..];
        assert!(last.iter().any(|o| o.wet.abs() > 0.01), "{kind:?}");
        assert!(last.iter().all(|o| o.dry.abs() < 0.25 && o.wet.abs() < 1.0));
    }
}

#[test]
fn reset_starts_again_bit_for_bit() {
    for kind in PedalKind::ALL {
        let mut pedal = Pedal::new(kind, SR);
        let run = |pedal: &mut Pedal| -> Vec<PedalOut> {
            sine(0.6, 220.0, 500)
                .map(|x| pedal.process(x, 18.0))
                .collect()
        };
        let first = run(&mut pedal);
        pedal.process(0.5, TOP_DRIVE);
        pedal.reset();
        assert_eq!(run(&mut pedal), first, "{kind:?}");
    }
}
