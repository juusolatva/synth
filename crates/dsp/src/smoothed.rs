//! One-pole parameter smoothing (PLAN.md 3.8).

/// Exponentially approaches a target value. Settles exactly on the target once
/// within 1e-6 or once a step no longer changes the value, so tails never decay
/// into subnormals and never stall short of the target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Smoothed {
    value: f32,
    target: f32,
    coeff: f32,
}

impl Smoothed {
    /// Starts settled at `value`, with a time constant of `time_s` seconds
    /// (about 99% of a step after 4.6 time constants).
    #[must_use]
    pub fn new(value: f32, time_s: f32, sample_rate: f32) -> Self {
        let mut s = Self {
            value,
            target: value,
            coeff: 1.0,
        };
        s.set_time(time_s, sample_rate);
        s
    }

    pub fn set_time(&mut self, time_s: f32, sample_rate: f32) {
        self.coeff = if time_s > 0.0 && sample_rate > 0.0 {
            1.0 - (-1.0 / (time_s * sample_rate)).exp()
        } else {
            1.0
        };
    }

    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    /// Jumps straight to `value` (use when nothing is sounding).
    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
    }

    #[inline]
    pub fn next_value(&mut self) -> f32 {
        let d = self.target - self.value;
        let next = self.value + d * self.coeff;
        // Snap once close, or once the step is below f32 resolution. Without the
        // second check, long time constants stall a few ulps short of the target.
        self.value = if d.abs() < 1e-6 || next == self.value {
            self.target
        } else {
            next
        };
        self.value
    }

    #[must_use]
    pub fn value(&self) -> f32 {
        self.value
    }

    #[must_use]
    pub fn target(&self) -> f32 {
        self.target
    }

    #[must_use]
    pub fn is_settled(&self) -> bool {
        self.value == self.target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reaches_target_after_about_five_time_constants() {
        let sr = 48_000.0;
        let mut s = Smoothed::new(0.0, 0.010, sr);
        s.set_target(1.0);
        let tau = (0.010 * sr) as usize;
        for _ in 0..tau {
            s.next_value();
        }
        assert!(
            (s.value() - (1.0 - (-1.0f32).exp())).abs() < 0.01,
            "63% after one time constant"
        );
        for _ in 0..(20 * tau) {
            s.next_value();
        }
        assert!(s.is_settled());
        assert_eq!(s.value(), 1.0);
    }

    #[test]
    fn monotonic_and_no_overshoot() {
        let mut s = Smoothed::new(1.0, 0.005, 44_100.0);
        s.set_target(0.0);
        let mut prev = s.value();
        for _ in 0..10_000 {
            let v = s.next_value();
            assert!(v <= prev && v >= 0.0);
            prev = v;
        }
        assert_eq!(prev, 0.0, "settles exactly, no subnormal tail");
    }

    #[test]
    fn long_time_constants_still_settle() {
        for &(from, to) in &[
            (0.0, 1.0),
            (1.0, 0.0),
            (0.0, 0.25),
            (-1.0, 1.0),
            (0.001, 0.002),
        ] {
            let mut s = Smoothed::new(from, 0.5, 96_000.0);
            s.set_target(to);
            let mut n = 0;
            while !s.is_settled() {
                s.next_value();
                n += 1;
                assert!(
                    n < 96_000 * 20,
                    "{from} -> {to} never settled (stuck at {})",
                    s.value()
                );
            }
        }
    }

    #[test]
    fn zero_time_is_instant() {
        let mut s = Smoothed::new(0.0, 0.0, 48_000.0);
        s.set_target(0.7);
        assert_eq!(s.next_value(), 0.7);
    }
}
