//! Master output chain (PLAN.md 5.4): NaN guard, fader, brickwall limiter,
//! final safety clamp. Present from M1 so nothing can reach the speakers hot.

use dsp::limiter::Limiter;
use dsp::smoothed::Smoothed;
use dsp::{BLOCK, StereoBuf};

const LOOKAHEAD_S: f32 = 0.003;
const RELEASE_S: f32 = 0.080;
const CEILING_DB: f32 = -1.0;
const FADER_SMOOTH_S: f32 = 0.010;
const FADER_MAX_DB: f32 = 6.0;
/// Samples are bounded to this after the fader (+80 dBFS). Far above anything
/// legitimate, it stops finite-but-huge input from overflowing to infinity in
/// the fader multiply and keeps the limiter in its exact range.
const PRE_LIMITER_BOUND: f32 = 1.0e4;

#[derive(Debug)]
pub(crate) struct MasterChain {
    fader: Smoothed,
    limiter: Limiter,
}

/// What one block of master processing observed.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct MasterStats {
    pub(crate) peak: f32,
    pub(crate) non_finite: u32,
    pub(crate) limiter_overshoots: u32,
}

impl MasterChain {
    pub(crate) fn new(sample_rate: f32) -> Self {
        Self {
            fader: Smoothed::new(1.0, FADER_SMOOTH_S, sample_rate),
            limiter: Limiter::new(sample_rate, LOOKAHEAD_S, RELEASE_S, CEILING_DB),
        }
    }

    pub(crate) fn latency(&self) -> usize {
        self.limiter.latency()
    }

    /// Fader in dB, clamped to `-inf..=+6`; at or below -90 dB is silence.
    pub(crate) fn set_fader_db(&mut self, db: f32) {
        let db = if db.is_nan() {
            dsp::db::SILENCE_DB
        } else {
            db.min(FADER_MAX_DB)
        };
        self.fader.set_target(dsp::db::db_to_gain(db));
    }

    pub(crate) fn process(&mut self, buf: &mut StereoBuf) -> MasterStats {
        let mut stats = MasterStats::default();
        for i in 0..BLOCK {
            let g = self.fader.next_value();
            for x in [&mut buf.l[i], &mut buf.r[i]] {
                if !x.is_finite() {
                    *x = 0.0;
                    stats.non_finite += 1;
                }
                *x = (*x * g).clamp(-PRE_LIMITER_BOUND, PRE_LIMITER_BOUND);
            }
        }
        self.limiter.process(&mut buf.l, &mut buf.r);
        stats.limiter_overshoots = self.limiter.take_rounding_clamps();
        for x in buf.l.iter_mut().chain(buf.r.iter_mut()) {
            *x = output_guard(*x);
            stats.peak = stats.peak.max(x.abs());
        }
        stats
    }
}

/// Last line of defence before the device: never NaN, never beyond +-1.0.
/// (`f32::clamp` alone would pass NaN through.) The limiter's ceiling is
/// already lower, so this only matters if something upstream is broken.
#[inline]
fn output_guard(x: f32) -> f32 {
    if x.is_finite() {
        x.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_finite_input_becomes_silence_and_never_poisons_state() {
        let mut m = MasterChain::new(48_000.0);
        let mut buf = StereoBuf::SILENT;
        buf.l[3] = f32::NAN;
        buf.r[5] = f32::INFINITY;
        buf.l[7] = f32::NEG_INFINITY;
        let stats = m.process(&mut buf);
        assert_eq!(stats.non_finite, 3);
        for _ in 0..10 {
            let mut b = StereoBuf {
                l: [0.3; BLOCK],
                r: [0.3; BLOCK],
            };
            m.process(&mut b);
            assert!(b.l.iter().chain(&b.r).all(|x| x.is_finite()));
        }
    }

    /// -1 dBFS, written out so a changed constant fails the tests.
    const EXPECTED_CEILING: f32 = 0.891_250_9;

    #[test]
    fn ceiling_and_lookahead_are_as_specified() {
        assert!((dsp::db::db_to_gain(CEILING_DB) - EXPECTED_CEILING).abs() < 1e-6);
        assert_eq!(
            MasterChain::new(48_000.0).latency(),
            143,
            "3 ms window at 48 kHz"
        );
        assert_eq!(
            MasterChain::new(44_100.0).latency(),
            131,
            "3 ms window at 44.1 kHz"
        );
    }

    #[test]
    fn huge_finite_input_with_fader_gain_never_produces_nan() {
        let mut m = MasterChain::new(48_000.0);
        m.set_fader_db(6.0);
        for _ in 0..400 {
            m.process(&mut StereoBuf::default());
        }
        let mut right_out = Vec::new();
        for k in 0..10 {
            let mut b = StereoBuf {
                l: [3.0e38; BLOCK],
                r: [0.1; BLOCK],
            };
            if k % 2 == 1 {
                b.l = [-f32::MAX; BLOCK];
            }
            if k == 9 {
                b.l = [0.2; BLOCK];
                b.l[17] = 1.0e12; // finite, but far outside the limiter's exact range
            }
            let stats = m.process(&mut b);
            right_out.extend_from_slice(&b.r);
            assert!(
                b.l.iter()
                    .chain(&b.r)
                    .all(|x| x.is_finite() && x.abs() <= EXPECTED_CEILING),
                "block {k}"
            );
            assert_eq!(
                stats.limiter_overshoots, 0,
                "input stays in the limiter's exact range"
            );
        }
        // The quiet right channel is turned down with the left, not replaced by
        // silence (which is what an overflow to infinity would cause).
        assert!(
            right_out[3 * BLOCK..].iter().all(|&x| x > 0.0),
            "right channel survives, scaled down"
        );
    }

    #[test]
    fn output_guard_blocks_nan_and_overs() {
        assert_eq!(output_guard(f32::NAN), 0.0);
        assert_eq!(output_guard(f32::INFINITY), 0.0);
        assert_eq!(output_guard(f32::NEG_INFINITY), 0.0);
        assert_eq!(output_guard(1.5), 1.0);
        assert_eq!(output_guard(-7.0), -1.0);
        assert_eq!(output_guard(0.25), 0.25);
    }

    #[test]
    fn hot_input_is_held_under_the_ceiling() {
        let mut m = MasterChain::new(44_100.0);
        m.set_fader_db(100.0); // clamped to +6 dB
        let ceiling = EXPECTED_CEILING;
        for k in 0..200 {
            let mut b = StereoBuf::SILENT;
            for i in 0..BLOCK {
                let s = ((k * BLOCK + i) as f32 * 0.07).sin() * 3.0;
                b.l[i] = s;
                b.r[i] = -s;
            }
            let stats = m.process(&mut b);
            assert!(stats.peak <= ceiling, "block {k}: {}", stats.peak);
            assert_eq!(stats.limiter_overshoots, 0);
        }
    }

    #[test]
    fn nan_fader_means_silence() {
        let mut m = MasterChain::new(48_000.0);
        m.set_fader_db(f32::NAN);
        let mut last = StereoBuf::SILENT;
        for _ in 0..400 {
            // 400 blocks = 25600 frames = 53 fader time constants: fully settled.
            last = StereoBuf {
                l: [0.5; BLOCK],
                r: [0.5; BLOCK],
            };
            m.process(&mut last);
        }
        assert!(last.l.iter().all(|&x| x == 0.0));
    }
}
