//! Fractional delay line with an O(1) reset (PLAN.md 5.3).

use crate::coeff::{flush, limit, sanitize};

/// Circular buffer read with linear interpolation. A tap is `d` pushes back:
/// right after `push(x)`, `read(1.0)` returns `x`; calling `read` before the
/// next `push` therefore delays by exactly `d` samples with no latency on a dry
/// path. `reset` forgets everything without touching the buffer (a 4 s stereo
/// line at 192 kHz is about 6 MB), by tracking how many samples are valid.
#[derive(Debug, Clone)]
pub struct DelayLine {
    buf: Box<[f32]>,
    write: usize,
    valid: usize,
    max_delay: f32,
}

impl DelayLine {
    /// Allocates `max_delay_samples + 4` slots (UI thread only).
    #[must_use]
    pub fn new(max_delay_samples: usize) -> Self {
        Self {
            buf: vec![0.0; max_delay_samples + 4].into_boxed_slice(),
            write: 0,
            valid: 0,
            max_delay: max_delay_samples.max(1) as f32,
        }
    }

    /// Largest readable delay in samples.
    #[must_use]
    pub fn max_delay(&self) -> f32 {
        self.max_delay
    }

    #[inline]
    pub fn push(&mut self, x: f32) {
        self.buf[self.write] = flush(sanitize(x));
        self.write += 1;
        if self.write == self.buf.len() {
            self.write = 0;
        }
        self.valid = (self.valid + 1).min(self.buf.len());
    }

    /// The sample pushed `back` pushes ago (1 = the latest); 0 if older than
    /// the valid history.
    #[inline]
    fn tap(&self, back: usize) -> f32 {
        if back > self.valid {
            return 0.0;
        }
        let len = self.buf.len();
        let mut i = self.write + len - back;
        if i >= len {
            i -= len;
        }
        self.buf[i]
    }

    /// Linear-interpolated read, `delay_samples` clamped to `[1, max]` (NaN
    /// reads as 1).
    #[inline]
    #[must_use]
    pub fn read(&self, delay_samples: f32) -> f32 {
        let d = limit(delay_samples, 1.0, self.max_delay);
        let whole = d as usize;
        let frac = d - whole as f32;
        let a = self.tap(whole);
        if frac == 0.0 {
            return a;
        }
        a + (self.tap(whole + 1) - a) * frac
    }

    /// O(1): no memset. Old samples are masked by `valid`.
    pub fn reset(&mut self) {
        self.write = 0;
        self.valid = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_line_integer_delay_is_exact() {
        let mut l = DelayLine::new(100);
        for n in 0..300 {
            let out = l.read(10.0);
            let want = if n >= 10 { (n - 10) as f32 } else { 0.0 };
            assert_eq!(out, want, "n {n}");
            l.push(n as f32);
        }
        // Right after a push, delay 1 is the sample just written.
        assert_eq!(l.read(1.0), 299.0);
    }

    #[test]
    fn delay_line_fractional_interpolates() {
        let mut l = DelayLine::new(100);
        for n in 0..50 {
            l.push(n as f32);
        }
        // Samples are 0..49; back 10 is 40, back 11 is 39.
        assert!((l.read(10.25) - 39.75).abs() < 1e-5);
        assert!((l.read(10.5) - 39.5).abs() < 1e-5);
        assert_eq!(l.read(10.0), 40.0);
    }

    #[test]
    fn delay_line_boundary_read_does_not_panic() {
        let mut l = DelayLine::new(64);
        for n in 0..1000 {
            l.push((n % 7) as f32);
            for d in [
                f32::NEG_INFINITY,
                -5.0,
                0.0,
                0.999,
                1.0,
                63.9,
                64.0,
                64.5,
                1e9,
                f32::INFINITY,
                f32::NAN,
            ] {
                assert!(l.read(d).is_finite());
            }
        }
        assert_eq!(l.read(0.0), l.read(1.0));
        assert_eq!(l.read(1e9), l.read(64.0));
    }

    #[test]
    fn delay_line_nan_push_is_stored_as_zero() {
        let mut l = DelayLine::new(8);
        l.push(f32::NAN);
        l.push(1e-20);
        assert_eq!(l.read(2.0), 0.0);
        assert_eq!(l.read(1.0), 0.0);
    }

    #[test]
    fn delay_line_reset_is_o1_and_equals_fresh() {
        let max = 4 * 192_000;
        let mut used = DelayLine::new(max);
        for n in 0..max + 1000 {
            used.push(1.0 + (n % 5) as f32);
        }
        used.reset();
        // O(1): the buffer was not cleared.
        assert!(used.buf.iter().any(|&v| v != 0.0));
        let mut fresh = DelayLine::new(max);
        for n in 0..300 {
            let x = if n == 0 { 1.0 } else { 0.0 };
            for d in [1.0, 2.5, 100.0, 299.0, 300.0, 48_000.5, max as f32] {
                assert_eq!(used.read(d), fresh.read(d), "n {n} d {d}");
            }
            used.push(x);
            fresh.push(x);
        }
    }
}
