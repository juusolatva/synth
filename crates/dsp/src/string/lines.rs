//! The two delay lines, interleaved in one buffer with one write position.

use super::coeffs::{FLOOR_HZ, MIN_LINE};
use crate::coeff::limit;

/// The third-order Lagrange weights for a delay `d` of 1..2 samples after the
/// first tap. Laid out as four products of the same shape, so that they are
/// calculated together.
#[inline]
pub(super) fn lagrange(d: f32) -> [f32; 4] {
    let (a, b, c, e) = (d, d - 1.0, d - 2.0, d - 3.0);
    let factors = [
        [-b, a, -a, a],
        [c, c, b, b],
        [e, e, e, c],
        [1.0 / 6.0, 0.5, 0.5, 1.0 / 6.0],
    ];
    std::array::from_fn(|j| factors[0][j] * factors[1][j] * factors[2][j] * factors[3][j])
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

    /// `N` samples of line `k`, the first `back` pushes ago and each one older
    /// than the one before. They lie side by side unless the buffer wraps or
    /// was cleared within them.
    #[inline]
    fn taps<const N: usize>(&self, k: usize, back: usize) -> [f32; N] {
        let oldest = back + N - 1;
        let start = self.write.wrapping_sub(oldest) & (self.buf.len() - 1);
        match self.buf[start..].first_chunk::<N>() {
            Some(run) if oldest <= self.age => std::array::from_fn(|j| run[N - 1 - j][k]),
            _ => std::array::from_fn(|j| self.tap(k, back + j)),
        }
    }

    /// Each line delayed by its own `delays` samples (at least 2), third-order
    /// Lagrange.
    #[inline]
    pub(super) fn read(&self, delays: [f32; 2]) -> [f32; 2] {
        let longest = (self.buf.len() - 4) as f32;
        std::array::from_fn(|k| {
            // limited, as a ramp that was not ticked again runs on
            let delay = limit(delays[k], MIN_LINE, longest);
            // by way of i32, which is a cheaper conversion than to usize
            let first = delay as i32 - 1;
            let weights = lagrange(delay - first as f32);
            let taps = self.taps::<4>(k, first as usize);
            let parts: [f32; 4] = std::array::from_fn(|j| weights[j] * taps[j]);
            parts.iter().fold(0.0, |sum, part| sum + part)
        })
    }

    /// Both lines delayed by `delay` samples (at least 1), linear.
    #[inline]
    pub(super) fn read_linear(&self, delay: f32) -> [f32; 2] {
        let delay = limit(delay, 1.0, (self.buf.len() - 4) as f32);
        let whole = delay as i32;
        let frac = delay - whole as f32;
        std::array::from_fn(|k| {
            let [near, far] = self.taps::<2>(k, whole as usize);
            near + (far - near) * frac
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
