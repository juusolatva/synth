//! Linear ramps for mute and bypass fades, and per-block ramps for strip gains.

use crate::BLOCK;
use crate::smoothed::Smoothed;

/// Moves toward `target` by a fixed step per sample, then snaps onto it.
/// The ends are exact (0.0 and 1.0 for a mute fade).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinearRamp {
    value: f32,
    target: f32,
    step: f32,
}

impl LinearRamp {
    /// `ramp_s` is the time for a full 0..1 move; `ramp_s <= 0` jumps at once.
    #[must_use]
    pub fn new(value: f32, ramp_s: f32, sample_rate: f32) -> Self {
        let step = if ramp_s > 0.0 && sample_rate > 0.0 {
            1.0 / (ramp_s * sample_rate)
        } else {
            1.0
        };
        Self {
            value,
            target: value,
            step,
        }
    }

    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    /// Jumps straight to `v` (use when nothing is sounding).
    pub fn snap(&mut self, v: f32) {
        self.value = v;
        self.target = v;
    }

    #[inline]
    pub fn next_value(&mut self) -> f32 {
        let d = self.target - self.value;
        self.value = if d.abs() <= self.step {
            self.target
        } else {
            self.value + self.step.copysign(d)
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

/// Start and end value of one block.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BlockSpan {
    pub start: f32,
    pub end: f32,
}

impl BlockSpan {
    /// Value at sample `i` (0..BLOCK): `start + (end - start) * (i + 1) / BLOCK`.
    /// The last sample is exactly `end`; a flat span is exactly `end` everywhere.
    #[inline]
    #[must_use]
    pub fn at(&self, i: usize) -> f32 {
        if self.is_flat() || i + 1 >= BLOCK {
            self.end
        } else {
            self.start + (self.end - self.start) * ((i + 1) as f32 / BLOCK as f32)
        }
    }

    /// The whole block at once: `values()[i]` is bit-identical to `at(i)`.
    /// Computed once per block so per-sample loops carry no branch.
    #[inline]
    #[must_use]
    pub fn values(&self) -> [f32; BLOCK] {
        if self.is_flat() {
            return [self.end; BLOCK];
        }
        std::array::from_fn(|i| self.at(i))
    }

    #[must_use]
    pub fn is_flat(&self) -> bool {
        self.start == self.end
    }
}

/// One value per block: a [`Smoothed`] stepped at block rate and interpolated
/// linearly inside the block.
#[derive(Debug, Clone, Copy)]
pub struct BlockRamp {
    smoothed: Smoothed,
    prev: f32,
}

impl BlockRamp {
    /// `block_rate_hz` is the sample rate divided by [`BLOCK`].
    #[must_use]
    pub fn new(value: f32, time_s: f32, block_rate_hz: f32) -> Self {
        Self {
            smoothed: Smoothed::new(value, time_s, block_rate_hz),
            prev: value,
        }
    }

    pub fn set_target(&mut self, target: f32) {
        self.smoothed.set_target(target);
    }

    pub fn snap(&mut self, v: f32) {
        self.smoothed.snap(v);
        self.prev = v;
    }

    #[must_use]
    pub fn target(&self) -> f32 {
        self.smoothed.target()
    }

    /// Steps once and returns the span for the block.
    pub fn next_block(&mut self) -> BlockSpan {
        let end = self.smoothed.next_value();
        let span = BlockSpan {
            start: self.prev,
            end,
        };
        self.prev = end;
        span
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    #[test]
    fn linear_ramp_takes_5_ms_and_ends_exactly() {
        let mut r = LinearRamp::new(0.0, 0.005, SR);
        r.set_target(1.0);
        let mut n = 0;
        let mut prev = 0.0;
        while !r.is_settled() {
            let v = r.next_value();
            assert!(v >= prev && v <= 1.0);
            prev = v;
            n += 1;
        }
        assert!((240..=241).contains(&n), "{n} steps");
        assert_eq!(r.value(), 1.0);
        r.set_target(0.0);
        for _ in 0..241 {
            r.next_value();
        }
        assert_eq!((r.value(), r.is_settled()), (0.0, true));
    }

    #[test]
    fn linear_ramp_without_time_jumps_and_snap_settles() {
        let mut r = LinearRamp::new(0.3, 0.0, SR);
        r.set_target(0.9);
        assert_eq!(r.next_value(), 0.9);
        r.snap(0.1);
        assert_eq!((r.value(), r.target(), r.is_settled()), (0.1, 0.1, true));
    }

    #[test]
    fn linear_ramp_partial_move_is_proportional() {
        let mut r = LinearRamp::new(0.0, 0.005, SR);
        r.set_target(0.5);
        let mut n = 0;
        while !r.is_settled() {
            r.next_value();
            n += 1;
        }
        assert!((119..=121).contains(&n), "{n} steps");
    }

    #[test]
    fn block_ramp_is_flat_when_settled() {
        let mut r = BlockRamp::new(0.7, 0.01, SR / BLOCK as f32);
        let s = r.next_block();
        assert!(s.is_flat());
        assert!((0..BLOCK).all(|i| s.at(i) == 0.7));
    }

    #[test]
    fn block_ramp_ends_exactly_without_overshoot() {
        let mut r = BlockRamp::new(0.0, 0.01, SR / BLOCK as f32);
        r.set_target(1.0);
        let mut prev_end = 0.0;
        let mut last = BlockSpan::default();
        for _ in 0..2000 {
            last = r.next_block();
            assert_eq!(last.start, prev_end, "spans are contiguous");
            assert!(last.end >= last.start && last.end <= 1.0);
            assert!((0..BLOCK).all(|i| (last.start..=last.end).contains(&last.at(i))));
            prev_end = last.end;
        }
        assert!(last.is_flat() && last.end == 1.0);
        assert_eq!(r.target(), 1.0);
    }

    #[test]
    fn block_span_values_are_bit_identical_to_at() {
        for (start, end) in [(0.0, 6.4), (1.0, 1.0), (0.3, 0.0), (-2.5, 7.25), (0.0, 0.0)] {
            let s = BlockSpan { start, end };
            let v = s.values();
            for (i, x) in v.iter().enumerate() {
                assert_eq!(x.to_bits(), s.at(i).to_bits(), "{start}..{end} at {i}");
            }
        }
    }

    #[test]
    fn block_span_interpolates_linearly_and_ends_on_end() {
        let s = BlockSpan {
            start: 0.0,
            end: 6.4,
        };
        assert!((s.at(0) - 0.1).abs() < 1e-6);
        assert!((s.at(31) - 3.2).abs() < 1e-5);
        assert_eq!(s.at(BLOCK - 1), 6.4);
    }

    #[test]
    fn block_ramp_snap_cancels_the_move() {
        let mut r = BlockRamp::new(0.0, 0.01, SR / BLOCK as f32);
        r.set_target(1.0);
        r.next_block();
        r.snap(0.25);
        assert_eq!(
            r.next_block(),
            BlockSpan {
                start: 0.25,
                end: 0.25
            }
        );
    }
}
