//! Small shared helpers for the M12 primitives: time constants, one-pole
//! coefficients and the flush/sanitise rules for recirculating state
//! (PLAN.md 5.3; the existing limiter/smoothed/ramp copies are left alone so
//! their audio stays bit-identical).

/// Values below this magnitude are flushed to exactly 0 before they are stored
/// in recirculating state. Far above the subnormal range, so feedback tails
/// reach zero without ever producing subnormals, with or without `FtzGuard`.
pub const FLUSH: f32 = 1e-18;

/// Exponential time-constant coefficient: the per-sample decay `exp(-1/(t*sr))`
/// of a one-pole that reaches 63% of a step after `t_s` seconds.
#[inline]
#[must_use]
pub fn time_const_coeff(t_s: f32, sample_rate: f32) -> f32 {
    (-1.0 / (t_s.max(1e-6) * sample_rate)).exp()
}

/// One-pole low-pass smoothing factor `1 - exp(-2 pi fc / sr)`, with the cutoff
/// limited to 1 Hz ..= 0.45 sr (NaN gives 1 Hz).
#[inline]
#[must_use]
pub fn one_pole_alpha(cutoff_hz: f32, sample_rate: f32) -> f32 {
    let fc = limit(cutoff_hz, 1.0, 0.45 * sample_rate);
    1.0 - (-core::f32::consts::TAU * fc / sample_rate).exp()
}

/// Limits `x` to `lo ..= hi` with `max`/`min`, which return the non-NaN operand:
/// NaN becomes `lo`. (`f32::clamp` would propagate NaN.)
#[inline]
#[must_use]
#[allow(clippy::manual_clamp)]
pub fn limit(x: f32, lo: f32, hi: f32) -> f32 {
    x.max(lo).min(hi)
}

/// Flushes tiny values to exactly 0 (see [`FLUSH`]).
#[inline]
#[must_use]
pub fn flush(x: f32) -> f32 {
    if x.abs() < FLUSH { 0.0 } else { x }
}

/// Replaces NaN and infinities with 0. Used at the entry of every recirculating
/// structure so one bad sample cannot poison its state.
#[inline]
#[must_use]
pub fn sanitize(x: f32) -> f32 {
    if x.is_finite() { x } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_const_is_one_over_e_after_t() {
        let c = time_const_coeff(0.01, 48_000.0);
        let v = c.powi(480);
        assert!((v - (-1.0_f32).exp()).abs() < 1e-3, "{v}");
        assert!(time_const_coeff(0.0, 48_000.0) < 1e-3);
    }

    #[test]
    fn alpha_is_limited_and_nan_safe() {
        let sr = 48_000.0;
        assert!(one_pole_alpha(1.0e9, sr) < 1.0);
        assert!(one_pole_alpha(f32::NAN, sr) > 0.0);
        assert!(one_pole_alpha(1000.0, sr) > one_pole_alpha(100.0, sr));
    }

    #[test]
    fn limit_maps_nan_to_lower_bound() {
        assert_eq!(limit(f32::NAN, -1.0, 1.0), -1.0);
        assert_eq!(limit(5.0, -1.0, 1.0), 1.0);
        assert_eq!(limit(-5.0, -1.0, 1.0), -1.0);
        assert_eq!(limit(0.25, -1.0, 1.0), 0.25);
    }

    #[test]
    fn flush_and_sanitize() {
        assert_eq!(flush(1e-19), 0.0);
        assert_eq!(flush(-1e-19), 0.0);
        assert_eq!(flush(1e-3), 1e-3);
        assert_eq!(sanitize(f32::NAN), 0.0);
        assert_eq!(sanitize(f32::INFINITY), 0.0);
        assert_eq!(sanitize(0.5), 0.5);
    }
}
