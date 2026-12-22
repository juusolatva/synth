//! One-pole low-pass for tone, damping and key filters (PLAN.md 5.3).

use crate::coeff::{flush, one_pole_alpha, sanitize};

/// `z += a * (x - z)`, flushed. Starts as a pass-through until a cutoff is set
/// (`a = 1`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OnePoleLp {
    z: f32,
    a: f32,
}

impl Default for OnePoleLp {
    fn default() -> Self {
        Self { z: 0.0, a: 1.0 }
    }
}

impl OnePoleLp {
    pub fn set_cutoff(&mut self, hz: f32, sample_rate: f32) {
        self.a = one_pole_alpha(hz, sample_rate);
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let x = sanitize(x);
        self.z = flush(self.z + self.a * (x - self.z));
        self.z
    }

    /// Follows `x` without filtering (use while the stage is skipped, so
    /// re-enabling it starts clean).
    #[inline]
    pub fn track(&mut self, x: f32) {
        self.z = flush(sanitize(x));
    }

    pub fn reset(&mut self) {
        self.z = 0.0;
    }

    #[must_use]
    pub fn state(&self) -> f32 {
        self.z
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn onepole_dc_gain_one_and_flushes() {
        let mut f = OnePoleLp::default();
        f.set_cutoff(1000.0, 48_000.0);
        let mut y = 0.0;
        for _ in 0..4800 {
            y = f.process(1.0);
        }
        assert!((y - 1.0).abs() < 1e-6, "{y}");
        // The decay after the input stops ends in an exact 0, never subnormal.
        for _ in 0..48_000 {
            y = f.process(0.0);
            assert!(!y.is_subnormal());
        }
        assert_eq!(y, 0.0);
    }

    #[test]
    fn onepole_track_follows_input() {
        let mut f = OnePoleLp::default();
        f.set_cutoff(100.0, 48_000.0);
        f.track(0.7);
        assert_eq!(f.state(), 0.7);
        // A filter that starts at the tracked value does not move on DC.
        assert!((f.process(0.7) - 0.7).abs() < 1e-7);
        f.track(f32::NAN);
        assert_eq!(f.state(), 0.0);
    }

    #[test]
    fn onepole_nan_input_is_safe() {
        let mut f = OnePoleLp::default();
        f.set_cutoff(500.0, 48_000.0);
        assert!(f.process(f32::NAN).is_finite());
        assert!(f.process(f32::INFINITY).is_finite());
    }
}
