//! The two delay lines, interleaved in one buffer with one write position.

use super::coeffs::{FLOOR_HZ, MIN_LINE};
use crate::coeff::limit;

/// The third-order Lagrange weights for a delay `d` of 1..2 samples after the
/// first tap.
#[inline]
pub(super) fn lagrange(d: f32) -> [f32; 4] {
    let (a, b, c, e) = (d, d - 1.0, d - 2.0, d - 3.0);
    [
        -b * c * e * (1.0 / 6.0),
        a * c * e * 0.5,
        -a * b * e * 0.5,
        a * b * c * (1.0 / 6.0),
    ]
}

/// A clear only forgets how many samples are valid, so it costs the same at any
/// length. The buffer is written once when built, so that the audio thread
/// never meets a page that was not mapped yet.
#[derive(Debug, Clone)]
pub(super) struct Lines {
    buf: Box<[[f32; 2]]>,
    write: usize,
    /// Samples pushed since the last clear.
    age: usize,
}

impl Lines {
    pub(super) fn new(sample_rate: f32) -> Self {
        let longest = (f64::from(sample_rate) / FLOOR_HZ) as usize;
        let len = (longest + 8).next_power_of_two();
        // not zero: a zeroed allocation may stay untouched until first use
        Self {
            buf: vec![[1.0; 2]; len].into_boxed_slice(),
            write: 0,
            age: 0,
        }
    }

    pub(super) fn clear(&mut self) {
        self.age = 0;
    }

    /// Line `k` as it was `back` pushes ago (1 = the latest), 0 before the
    /// last clear.
    #[inline]
    fn tap(&self, k: usize, back: usize) -> f32 {
        if back > self.age {
            return 0.0;
        }
        let mask = self.buf.len() - 1;
        self.buf[self.write.wrapping_sub(back) & mask][k]
    }

    /// Line `k` delayed by `delay` samples (at least 2), third-order Lagrange.
    #[inline]
    pub(super) fn read(&self, k: usize, delay: f32) -> f32 {
        // limited, as a ramp that was not ticked again runs on
        let delay = limit(delay, MIN_LINE, (self.buf.len() - 4) as f32);
        let first = delay as usize - 1;
        let weights = lagrange(delay - first as f32);
        let mut sum = 0.0;
        for (j, weight) in weights.into_iter().enumerate() {
            sum += weight * self.tap(k, first + j);
        }
        sum
    }

    /// Both lines delayed by `delay` samples (at least 1), linear.
    #[inline]
    pub(super) fn read_linear(&self, delay: f32) -> [f32; 2] {
        let delay = limit(delay, 1.0, (self.buf.len() - 4) as f32);
        let whole = delay as usize;
        let frac = delay - whole as f32;
        std::array::from_fn(|k| {
            let near = self.tap(k, whole);
            near + (self.tap(k, whole + 1) - near) * frac
        })
    }

    #[inline]
    pub(super) fn push(&mut self, frame: [f32; 2]) {
        let mask = self.buf.len() - 1;
        self.buf[self.write & mask] = frame;
        self.write = self.write.wrapping_add(1);
        self.age = (self.age + 1).min(self.buf.len());
    }
}
