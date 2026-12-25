use std::f64::consts::TAU;

use super::shaper::Curve;
use super::*;

mod alias;
mod amps;
mod safety;
mod voiced;

const SR: f32 = 48_000.0;

fn sine(amp: f32, hz: f32, n: usize) -> impl Iterator<Item = f32> {
    (0..n).map(move |i| amp * (std::f32::consts::TAU * hz * i as f32 / SR).sin())
}

/// The peak amplitude of a sine at `level_db`, dBFS RMS.
fn amplitude(level_db: f32) -> f32 {
    10f32.powf(level_db / 20.0) * std::f32::consts::SQRT_2
}

#[test]
fn antiderivatives_match_numeric_integrals() {
    const STEP: f64 = 1e-4;
    let fuzz = [0.02, 0.12, 0.5, 2.47].map(|gap| Curve::Fuzz { gap });
    for curve in [Curve::Soft, Curve::Hard].into_iter().chain(fuzz) {
        assert_eq!(curve.value(0.0), 0.0);
        assert_eq!(curve.integral(0.0), 0.0);
        for side in [1.0, -1.0] {
            let mut sum = 0.0;
            for i in 0..60_000 {
                let (a, b) = (side * STEP * f64::from(i), side * STEP * f64::from(i + 1));
                sum += 0.5 * (curve.value(a) + curve.value(b)) * (b - a);
                let off = (curve.integral(b) - sum).abs();
                assert!(off < 1e-6, "{curve:?} at {b}: off by {off}");
                assert!(curve.value(b).abs() <= 1.0, "{curve:?} at {b}");
                // No jumps.
                assert!((curve.value(b) - curve.value(a)).abs() <= STEP * 1.001);
            }
        }
    }
}
