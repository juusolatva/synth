//! Waveshapers for the drive effect (PLAN.md 5.3).

use crate::coeff::sanitize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Tanh,
    HardClip,
}

/// Shapes `x` with `drive_db` of pre-gain.
///
/// - `Tanh`: `tanh(g x) / tanh(g)` with `g = max(lin - 1, 0.01)`: near-identity
///   at 0 dB (small-signal gain `1 + 3e-5`) and a full-scale input maps to
///   exactly +-1 at every drive.
/// - `HardClip`: `clamp(lin x, -1, 1)`: unity at 0 dB, always bounded by 1.
///
/// Non-finite input gives 0.
#[inline]
#[must_use]
pub fn shape(x: f32, drive_db: f32, kind: Shape) -> f32 {
    let x = sanitize(x);
    let lin = 10.0_f32.powf(drive_db / 20.0);
    match kind {
        Shape::Tanh => {
            let g = (lin - 1.0).max(0.01);
            (g * x).tanh() / g.tanh()
        }
        Shape::HardClip => (lin * x).clamp(-1.0, 1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRIVES: [f32; 7] = [0.0, 1.0, 6.0, 12.0, 24.0, 36.0, 48.0];

    #[test]
    fn shaper_tanh_identity_at_0_db() {
        for x in [-1.0_f32, -0.5, -0.01, 0.0, 0.01, 0.5, 1.0] {
            let y = shape(x, 0.0, Shape::Tanh);
            assert!((y - x).abs() < 1e-4, "{x} -> {y}");
        }
        let small = shape(1e-3, 0.0, Shape::Tanh) / 1e-3;
        assert!((small - 1.0).abs() < 1e-4, "{small}");
    }

    #[test]
    fn shaper_tanh_full_scale_maps_to_one() {
        for d in DRIVES {
            assert!((shape(1.0, d, Shape::Tanh) - 1.0).abs() < 1e-6, "{d}");
            assert!((shape(-1.0, d, Shape::Tanh) + 1.0).abs() < 1e-6, "{d}");
        }
    }

    #[test]
    fn shaper_no_dc_on_symmetric_sine() {
        for kind in [Shape::Tanh, Shape::HardClip] {
            for d in DRIVES {
                let n = 4800;
                let sum: f64 = (0..n)
                    .map(|i| {
                        let ph = core::f32::consts::TAU * 10.0 * i as f32 / n as f32;
                        f64::from(shape(0.8 * ph.sin(), d, kind))
                    })
                    .sum();
                assert!((sum / f64::from(n)).abs() < 1e-6, "{kind:?} {d}: {sum}");
            }
        }
    }

    #[test]
    fn shaper_hard_clip_bound() {
        for d in DRIVES {
            for x in [-2.0, -1.0, -0.5, 0.0, 0.5, 1.0, 1.9953, 2.0] {
                assert!(shape(x, d, Shape::HardClip).abs() <= 1.0, "{d} {x}");
            }
        }
        // Unity at 0 dB inside the range.
        assert_eq!(shape(0.3, 0.0, Shape::HardClip), 0.3);
        assert_eq!(shape(2.0, 0.0, Shape::HardClip), 1.0);
    }

    #[test]
    fn shaper_zero_in_zero_out_and_nan_safe() {
        for kind in [Shape::Tanh, Shape::HardClip] {
            for d in DRIVES {
                assert_eq!(shape(0.0, d, kind), 0.0);
                for x in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                    assert_eq!(shape(x, d, kind), 0.0);
                }
            }
        }
    }
}
