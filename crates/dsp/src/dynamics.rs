//! Compressor gain computer and gain smoother (PLAN.md 5.3).
//!
//! The static curve is the soft-knee form of Giannoulis, Massberg and Reiss,
//! "Digital Dynamic Range Compressor Design" (JAES 2012).

use crate::coeff::{limit, time_const_coeff};

/// Static compression curve: threshold, ratio and knee width, all in dB.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curve {
    pub threshold_db: f32,
    pub ratio: f32,
    pub knee_db: f32,
}

/// Sanitising range for a detector level in dB (NaN becomes the lower bound).
const LEVEL_MIN_DB: f32 = -120.0;
const LEVEL_MAX_DB: f32 = 100.0;

/// Output level in dB for an input level in dB. The input is sanitised to
/// -120 ..= 100 dB, so NaN and infinities give finite results.
#[must_use]
pub fn static_out_db(x_db: f32, c: Curve) -> f32 {
    let x = limit(x_db, LEVEL_MIN_DB, LEVEL_MAX_DB);
    let w = c.knee_db;
    let r = c.ratio.max(1.0);
    let d = x - c.threshold_db;
    if w < 0.01 {
        return if d <= 0.0 { x } else { c.threshold_db + d / r };
    }
    if 2.0 * d < -w {
        x
    } else if 2.0 * d.abs() <= w {
        let t = d + w / 2.0;
        x + (1.0 / r - 1.0) * t * t / (2.0 * w)
    } else {
        c.threshold_db + d / r
    }
}

/// Gain reduction in dB (>= 0) for an input level in dB. NaN gives 0.
#[must_use]
pub fn reduction_db(x_db: f32, c: Curve) -> f32 {
    let x = limit(x_db, LEVEL_MIN_DB, LEVEL_MAX_DB);
    (x - static_out_db(x, c)).max(0.0)
}

/// Branching one-pole on the gain reduction in dB: attack when the target
/// reduction grows, release when it shrinks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GainSmoother {
    gr_db: f32,
    att: f32,
    rel: f32,
}

impl GainSmoother {
    #[must_use]
    pub fn new(attack_ms: f32, release_ms: f32, sample_rate: f32) -> Self {
        let mut s = Self {
            gr_db: 0.0,
            att: 0.0,
            rel: 0.0,
        };
        s.set_times(attack_ms, release_ms, sample_rate);
        s
    }

    /// Attack and release are 63% time constants (90% takes 2.3 of them).
    pub fn set_times(&mut self, attack_ms: f32, release_ms: f32, sample_rate: f32) {
        self.att = time_const_coeff(attack_ms / 1000.0, sample_rate);
        self.rel = time_const_coeff(release_ms / 1000.0, sample_rate);
    }

    /// Advances one sample towards `target_gr_db` (NaN and infinities count as
    /// 0) and returns the smoothed reduction. Snaps to exactly 0 once the
    /// target is 0 and the reduction is below 1e-4 dB.
    #[inline]
    pub fn step(&mut self, target_gr_db: f32) -> f32 {
        let target = if target_gr_db.is_finite() {
            target_gr_db
        } else {
            0.0
        };
        let coef = if target > self.gr_db {
            self.att
        } else {
            self.rel
        };
        self.gr_db = coef * self.gr_db + (1.0 - coef) * target;
        if target == 0.0 && self.gr_db < 1e-4 {
            self.gr_db = 0.0;
        }
        self.gr_db
    }

    pub fn reset(&mut self) {
        self.gr_db = 0.0;
    }

    #[must_use]
    pub fn value(&self) -> f32 {
        self.gr_db
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curve(w: f32) -> Curve {
        Curve {
            threshold_db: -20.0,
            ratio: 4.0,
            knee_db: w,
        }
    }

    /// Independent closed form in f64: output = x - reduction, with the
    /// reduction written as a function of the distance above the knee start.
    fn closed_form(x: f64, t: f64, r: f64, w: f64) -> f64 {
        let over = x - t + w / 2.0; // distance above the start of the knee
        let red = if w == 0.0 {
            (x - t).max(0.0) * (1.0 - 1.0 / r)
        } else if over <= 0.0 {
            0.0
        } else if over >= w {
            (x - t) * (1.0 - 1.0 / r)
        } else {
            (1.0 - 1.0 / r) * over * over / (2.0 * w)
        };
        x - red
    }

    #[test]
    fn static_out_db_matches_formula_grid() {
        for w in [0.0_f32, 6.0, 12.0] {
            let c = curve(w);
            let mut x = -80.0_f32;
            while x <= 0.0 {
                let want = closed_form(f64::from(x), -20.0, 4.0, f64::from(w));
                let got = f64::from(static_out_db(x, c));
                assert!((got - want).abs() < 1e-4, "w {w} x {x}: {got} vs {want}");
                x += 0.5;
            }
        }
    }

    #[test]
    fn knee_is_continuous_and_slope_changes() {
        let c = curve(12.0);
        let (lo, hi) = (-26.0_f32, -14.0_f32);
        let eps = 1e-3;
        // Continuous at both knee edges.
        for edge in [lo, hi] {
            let a = static_out_db(edge - eps, c);
            let b = static_out_db(edge + eps, c);
            assert!((a - b).abs() < 5e-3, "edge {edge}: {a} {b}");
        }
        let slope = |x: f32| (static_out_db(x + 0.01, c) - static_out_db(x, c)) / 0.01;
        assert!((slope(-40.0) - 1.0).abs() < 1e-3);
        assert!((slope(-5.0) - 0.25).abs() < 1e-3);
        let mid = slope(-20.0);
        assert!(mid > 0.25 && mid < 1.0, "{mid}");
        assert!(slope(-24.0) > slope(-16.0));
    }

    #[test]
    fn interior_point_is_between_the_two_lines() {
        let c = curve(12.0);
        // At the threshold, the knee output is below the unity line and above
        // the hard-knee compressed line extended from the knee end.
        let y = static_out_db(-20.0, c);
        assert!(y < -20.0 && y > -20.0 - 3.0, "{y}");
        // Exact value: (1/4 - 1) * 6^2 / 24 = -1.125 dB.
        assert!((y - (-20.0 - 1.125)).abs() < 1e-5, "{y}");
    }

    #[test]
    fn levels_far_above_full_scale_are_not_clamped_at_24_db() {
        // Hard knee, -20 dB threshold, 4:1: reduction = 0.75 * (x + 20).
        let c = curve(0.0);
        assert!((reduction_db(36.0, c) - 42.0).abs() < 1e-4);
        assert!((reduction_db(60.0, c) - 60.0).abs() < 1e-4);
    }

    #[test]
    fn ratio_one_is_identity() {
        for w in [0.0, 6.0] {
            let c = Curve {
                threshold_db: -20.0,
                ratio: 1.0,
                knee_db: w,
            };
            for x in [-60.0, -20.0, -3.0, 0.0] {
                assert!((static_out_db(x, c) - x).abs() < 1e-6);
                assert!(reduction_db(x, c).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn hard_knee_has_no_nan() {
        for w in [0.0, 0.005, 0.01, 0.011] {
            let c = curve(w);
            for x in [-20.0, -20.005, -19.995, -20.0 + w / 2.0, -20.0 - w / 2.0] {
                assert!(static_out_db(x, c).is_finite(), "w {w} x {x}");
                assert!(reduction_db(x, c).is_finite());
            }
        }
    }

    #[test]
    fn nan_and_inf_inputs_are_safe() {
        let c = curve(6.0);
        for x in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(static_out_db(x, c).is_finite());
            assert!(reduction_db(x, c).is_finite());
        }
        assert_eq!(reduction_db(f32::NAN, c), 0.0);
        let mut s = GainSmoother::new(10.0, 100.0, 48_000.0);
        s.step(6.0);
        for x in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(s.step(x).is_finite());
        }
        let mut s = GainSmoother::new(10.0, 100.0, 48_000.0);
        assert_eq!(s.step(f32::NAN), 0.0);
    }

    #[test]
    fn gain_smoother_63_percent_at_one_time_constant() {
        let mut s = GainSmoother::new(10.0, 100.0, 48_000.0);
        let mut y = 0.0;
        for _ in 0..480 {
            y = s.step(10.0);
        }
        assert!((y - 10.0 * (1.0 - (-1.0_f32).exp())).abs() < 5e-3, "{y}");
        // Release uses its own constant: 100 ms to fall to 37%.
        let start = y;
        for _ in 0..4800 {
            y = s.step(0.0);
        }
        assert!((y / start - (-1.0_f32).exp()).abs() < 5e-3, "{y}");
    }

    #[test]
    fn gain_smoother_settles_to_exact_zero() {
        let mut s = GainSmoother::new(1.0, 50.0, 44_100.0);
        for _ in 0..1000 {
            s.step(20.0);
        }
        let mut n = 0;
        while s.step(0.0) != 0.0 {
            n += 1;
            assert!(n < 441_000, "never settled");
        }
        assert_eq!(s.value(), 0.0);
        assert_eq!(s.step(0.0), 0.0);
    }
}
