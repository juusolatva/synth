//! Stereo pan laws for per-channel balance on a stereo strip (PLAN.md 5.2).

use core::f64::consts::FRAC_PI_4;

/// How much level a centred signal keeps. The names give the centre gain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanLaw {
    Zero,
    Minus3dB,
    Minus4_5dB,
    Minus6dB,
}

/// Gains below this are flushed to exactly 0.0 (avoids a stray `6e-17` at hard pan).
const FLUSH: f64 = 1e-12;

/// `pan` in -1..=1 (NaN is centre, out of range is clamped). Returns `(gain_l, gain_r)`.
/// At hard pan the loud side is always exactly 1.0 and the other side 0.0.
#[must_use]
pub fn pan_gains(law: PanLaw, pan: f32) -> (f32, f32) {
    let p = if pan.is_nan() {
        0.0
    } else {
        f64::from(pan).clamp(-1.0, 1.0)
    };
    let (gl, gr) = match law {
        PanLaw::Zero => zero(p),
        PanLaw::Minus3dB => equal_power(p),
        PanLaw::Minus6dB => linear(p),
        PanLaw::Minus4_5dB => {
            let (pl, pr) = equal_power(p);
            let (ll, lr) = linear(p);
            ((pl * ll).sqrt(), (pr * lr).sqrt())
        }
    };
    (flush(gl), flush(gr))
}

fn zero(p: f64) -> (f64, f64) {
    ((1.0 - p).min(1.0), (1.0 + p).min(1.0))
}

fn equal_power(p: f64) -> (f64, f64) {
    let theta = (p + 1.0) * FRAC_PI_4;
    (theta.cos(), theta.sin())
}

fn linear(p: f64) -> (f64, f64) {
    ((1.0 - p) / 2.0, (1.0 + p) / 2.0)
}

fn flush(g: f64) -> f32 {
    if g < FLUSH { 0.0 } else { g as f32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAWS: [PanLaw; 4] = [
        PanLaw::Zero,
        PanLaw::Minus3dB,
        PanLaw::Minus4_5dB,
        PanLaw::Minus6dB,
    ];

    #[test]
    fn power_sum_is_one_for_minus_3_db() {
        for i in -100..=100 {
            let (l, r) = pan_gains(PanLaw::Minus3dB, i as f32 * 0.01);
            assert!((l * l + r * r - 1.0).abs() < 1e-6, "pan {i}");
        }
    }

    #[test]
    fn centre_gain_per_law() {
        let got: Vec<f32> = LAWS.iter().map(|&law| pan_gains(law, 0.0).0).collect();
        let want = [1.0, std::f32::consts::FRAC_1_SQRT_2, 0.5946, 0.5];
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < 1e-4, "{g} vs {w}");
        }
        assert!(LAWS.iter().all(|&l| {
            let (a, b) = pan_gains(l, 0.0);
            a == b
        }));
    }

    #[test]
    fn hard_pan_is_exact_for_every_law() {
        for law in LAWS {
            assert_eq!(
                (pan_gains(law, -1.0), pan_gains(law, 1.0)),
                ((1.0, 0.0), (0.0, 1.0)),
                "{law:?}"
            );
        }
    }

    #[test]
    fn nan_is_centre_and_range_is_clamped() {
        for law in LAWS {
            assert_eq!(pan_gains(law, f32::NAN), pan_gains(law, 0.0));
            assert_eq!(pan_gains(law, 5.0), pan_gains(law, 1.0));
            assert_eq!(pan_gains(law, f32::NEG_INFINITY), pan_gains(law, -1.0));
        }
    }

    #[test]
    fn the_opposite_side_falls_monotonically() {
        for law in LAWS {
            let mut prev = pan_gains(law, 0.0);
            for i in 1..=100 {
                let g = pan_gains(law, i as f32 * 0.01);
                assert!(g.0 <= prev.0 && g.1 >= prev.1, "{law:?} step {i}");
                prev = g;
            }
        }
    }
}
