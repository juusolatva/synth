//! Master output chain (PLAN.md 5.4): NaN guard, fader, brickwall limiter,
//! final safety clamp. Present from M1 so nothing can reach the speakers hot.

use dsp::limiter::{Limiter, LimiterConfig};
use dsp::smoothed::Smoothed;
use dsp::{BLOCK, StereoBuf};

use crate::mixer::level::clamp_level_db;

const LOOKAHEAD_S: f32 = 0.003;
const RELEASE_S: f32 = 0.080;
const CEILING_DB: f32 = -1.0;
const FADER_SMOOTH_S: f32 = 0.010;
const CEILING_MIN_DB: f32 = -24.0;
const CEILING_MAX_DB: f32 = 0.0;
const RELEASE_MIN_MS: f32 = 1.0;
const RELEASE_MAX_MS: f32 = 2000.0;
/// Samples are bounded to this after the fader (+80 dBFS). Far above anything
/// legitimate, it stops finite-but-huge input from overflowing to infinity in
/// the fader multiply and keeps the limiter in its exact range.
const PRE_LIMITER_BOUND: f32 = 1.0e4;

#[derive(Debug)]
pub(crate) struct MasterChain {
    fader: Smoothed,
    limiter: Limiter,
    fader_db: f32,
    ceiling_db: f32,
    release_ms: f32,
}

/// What one block of master processing observed. Levels are measured on the
/// final output (after the safety clamp), per channel.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct MasterStats {
    pub(crate) peak_l: f32,
    pub(crate) peak_r: f32,
    pub(crate) sum_sq_l: f64,
    pub(crate) sum_sq_r: f64,
    /// Output samples at or beyond full scale.
    pub(crate) clips: u32,
    /// Limiter gain reduction at the end of the block, in dB (>= 0).
    pub(crate) gr_db: f32,
    pub(crate) non_finite: u32,
    pub(crate) limiter_overshoots: u32,
}

impl MasterChain {
    pub(crate) fn new(sample_rate: f32) -> Self {
        Self {
            fader: Smoothed::new(1.0, FADER_SMOOTH_S, sample_rate),
            limiter: Limiter::new(LimiterConfig {
                sample_rate,
                lookahead_s: LOOKAHEAD_S,
                release_s: RELEASE_S,
                ceiling_db: CEILING_DB,
            }),
            fader_db: 0.0,
            ceiling_db: CEILING_DB,
            release_ms: RELEASE_S * 1000.0,
        }
    }

    pub(crate) fn latency(&self) -> usize {
        self.limiter.latency()
    }

    /// Fader in dB, clamped like a strip fader to `-120..=+6`; at or below
    /// -90 dB is silence.
    /// NaN is ignored (the single NaN rule, PLAN.md 5.3).
    pub(crate) fn set_fader_db(&mut self, db: f32) {
        if db.is_nan() {
            return;
        }
        self.fader_db = clamp_level_db(db);
        self.fader.set_target(dsp::db::db_to_gain(self.fader_db));
    }

    /// Jumps the fader to its target (a fresh build settles instead of ramping).
    pub(crate) fn snap_fader(&mut self) {
        self.fader.snap(self.fader.target());
    }

    /// Limiter ceiling in dB, clamped to -24..=0. NaN is ignored.
    pub(crate) fn set_limiter_ceiling_db(&mut self, db: f32) {
        if db.is_nan() {
            return;
        }
        self.ceiling_db = db.clamp(CEILING_MIN_DB, CEILING_MAX_DB);
        self.limiter.set_ceiling_db(self.ceiling_db);
    }

    /// Limiter release in ms, clamped to 1..=2000. NaN is ignored.
    pub(crate) fn set_limiter_release_ms(&mut self, ms: f32) {
        if ms.is_nan() {
            return;
        }
        self.release_ms = ms.clamp(RELEASE_MIN_MS, RELEASE_MAX_MS);
        self.limiter.set_release_s(self.release_ms * 0.001);
    }

    /// The fader target as last set (after the clamp).
    pub(crate) fn fader_db(&self) -> f32 {
        self.fader_db
    }

    pub(crate) fn ceiling_db(&self) -> f32 {
        self.ceiling_db
    }

    pub(crate) fn release_ms(&self) -> f32 {
        self.release_ms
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
        stats.gr_db = (-dsp::db::gain_to_db(self.limiter.gain())).max(0.0);
        for x in buf.l.iter_mut().chain(buf.r.iter_mut()) {
            *x = output_guard(*x);
        }
        measure_output(buf, &mut stats);
        stats
    }
}

/// Fills the level fields of `stats` from the final output block.
fn measure_output(buf: &StereoBuf, stats: &mut MasterStats) {
    for (ch, peak, sum_sq) in [
        (&buf.l, &mut stats.peak_l, &mut stats.sum_sq_l),
        (&buf.r, &mut stats.peak_r, &mut stats.sum_sq_r),
    ] {
        for &x in ch {
            *peak = peak.max(x.abs());
            *sum_sq += f64::from(x) * f64::from(x);
            stats.clips += u32::from(x.abs() >= 1.0);
        }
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
            let peak = stats.peak_l.max(stats.peak_r);
            assert!(peak <= ceiling, "block {k}: {peak}");
            assert_eq!(stats.limiter_overshoots, 0);
        }
    }

    #[test]
    fn nan_setters_are_ignored_and_infinities_clamp() {
        let mut m = MasterChain::new(48_000.0);
        m.set_fader_db(-3.0);
        m.set_limiter_ceiling_db(-6.0);
        m.set_limiter_release_ms(200.0);
        m.set_fader_db(f32::NAN);
        m.set_limiter_ceiling_db(f32::NAN);
        m.set_limiter_release_ms(f32::NAN);
        assert_eq!(
            (m.fader_db(), m.ceiling_db(), m.release_ms()),
            (-3.0, -6.0, 200.0)
        );
        m.set_fader_db(f32::INFINITY);
        m.set_limiter_ceiling_db(f32::INFINITY);
        m.set_limiter_release_ms(f32::NEG_INFINITY);
        assert_eq!(
            (m.fader_db(), m.ceiling_db(), m.release_ms()),
            (6.0, 0.0, 1.0)
        );
        m.set_fader_db(f32::NEG_INFINITY);
        assert_eq!(m.fader_db(), -120.0, "the strip floor, not -inf");
        m.set_fader_db(-500.0);
        assert_eq!(m.fader_db(), -120.0);
        m.set_limiter_ceiling_db(-100.0);
        m.set_limiter_release_ms(1.0e9);
        assert_eq!(
            (m.fader_db() == -120.0, m.ceiling_db(), m.release_ms()),
            (true, -24.0, 2000.0)
        );
    }

    #[test]
    fn nan_fader_is_ignored() {
        let mut m = MasterChain::new(48_000.0);
        m.set_fader_db(f32::NAN);
        let mut last = StereoBuf::SILENT;
        for _ in 0..50 {
            last = StereoBuf {
                l: [0.5; BLOCK],
                r: [0.5; BLOCK],
            };
            m.process(&mut last);
        }
        assert!(last.l.iter().all(|&x| x > 0.4), "unity gain stays");
    }

    #[test]
    fn stats_measure_the_final_output_per_channel() {
        let mut m = MasterChain::new(48_000.0);
        let mut stats = MasterStats::default();
        for _ in 0..10 {
            let mut b = StereoBuf {
                l: [0.5; BLOCK],
                r: [0.25; BLOCK],
            };
            stats = m.process(&mut b);
        }
        assert_eq!((stats.peak_l, stats.peak_r, stats.clips), (0.5, 0.25, 0));
        let rms_l = (stats.sum_sq_l / BLOCK as f64).sqrt();
        assert!((rms_l - 0.5).abs() < 1e-6, "{rms_l}");
        assert_eq!(stats.gr_db, 0.0);
    }

    #[test]
    fn gain_reduction_and_clips_are_reported() {
        let mut m = MasterChain::new(48_000.0);
        m.set_limiter_ceiling_db(-6.0);
        let mut stats = MasterStats::default();
        for _ in 0..50 {
            let mut b = StereoBuf {
                l: [0.9; BLOCK],
                r: [0.9; BLOCK],
            };
            stats = m.process(&mut b);
        }
        assert!(stats.gr_db > 2.0, "{}", stats.gr_db);
        assert_eq!(stats.clips, 0);
    }

    /// Output level 100 ms after a loud burst ends, with `release_ms` set.
    fn level_after_burst(release_ms: f32) -> f32 {
        let mut m = MasterChain::new(48_000.0);
        m.set_limiter_ceiling_db(-12.0);
        m.set_limiter_release_ms(release_ms);
        let mut level = 0.0;
        for k in 0..180 {
            let v = if k < 50 { 0.9 } else { 0.1 };
            let mut b = StereoBuf {
                l: [v; BLOCK],
                r: [v; BLOCK],
            };
            m.process(&mut b);
            level = b.l[BLOCK - 1];
        }
        level
    }

    #[test]
    fn the_release_setting_is_in_milliseconds() {
        // The burst holds the gain near ceiling / 0.9; the quiet input then
        // recovers to 0.1 at a speed set by the release. 100 ms later 10 ms
        // is fully back and 2000 ms has barely moved, so a release given in
        // seconds by mistake (or ignored) fails one of the two.
        let (fast, slow) = (level_after_burst(10.0), level_after_burst(2000.0));
        assert!((fast - 0.1).abs() < 0.002, "10 ms release recovers: {fast}");
        assert!(slow < 0.07, "2000 ms release is still recovering: {slow}");
    }

    #[test]
    fn limiter_setters_move_the_ceiling_and_release() {
        let mut m = MasterChain::new(48_000.0);
        m.set_limiter_ceiling_db(-12.0);
        m.set_limiter_release_ms(10.0);
        let ceiling = dsp::db::db_to_gain(-12.0);
        for k in 0..100 {
            let mut b = StereoBuf {
                l: [0.9; BLOCK],
                r: [-0.9; BLOCK],
            };
            let stats = m.process(&mut b);
            if k > 20 {
                assert!(stats.peak_l <= ceiling + 1e-6, "block {k}");
            }
        }
    }
}
