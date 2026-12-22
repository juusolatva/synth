//! Brickwall lookahead peak limiter for the master bus (PLAN.md 5.3, item 6).
//!
//! Gain computer: for each input frame the required gain is
//! `min(1, ceiling / peak)`, with `peak = max(|L|, |R|)` (stereo-linked).
//! A sliding minimum over `L` frames followed by a moving average over `L`
//! frames gives a smooth gain curve that, applied to audio delayed by `L - 1`
//! frames, is never above the required gain of the frame it multiplies:
//! every minimum in the averaging window already includes that frame.
//! Release smoothing only slows gain *increases*, so it keeps that property.
//! A final per-sample clamp catches float rounding (counted, should be ~0).
//! The running average is an f64 sum, exact enough for peaks up to about 1e6;
//! beyond that the clamp still holds the ceiling but starts counting. The
//! master chain bounds its input to 1e4, well inside that range.
//!
//! Sample-peak only; true-peak limiting is v2.

/// Stereo-linked lookahead limiter. All buffers are allocated in [`Limiter::new`].
#[derive(Debug, Clone)]
pub struct Limiter {
    ceiling: f32,
    window: usize,
    // Audio delay line of `window - 1` frames.
    delay_l: Box<[f32]>,
    delay_r: Box<[f32]>,
    delay_pos: usize,
    // Monotonic deque for the sliding minimum, as a ring of capacity `window`.
    dq_time: Box<[u64]>,
    dq_gain: Box<[f32]>,
    dq_head: usize,
    dq_len: usize,
    now: u64,
    // Moving average of the sliding minimum.
    avg: Box<[f64]>,
    avg_pos: usize,
    avg_sum: f64,
    // Release smoothing.
    // f64: an f32 release step rounds back to `env` near 1.0 and stalls.
    env: f64,
    release_coeff: f32,
    rounding_clamps: u32,
    sample_rate: f32,
    // After the ceiling is lowered, the lookahead window still holds gains
    // computed for the old ceiling; clamp hits are not counted while it drains.
    ceiling_grace_samples: usize,
}

/// What a [`Limiter`] is built from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LimiterConfig {
    pub sample_rate: f32,
    /// About 3 ms in practice.
    pub lookahead_s: f32,
    pub release_s: f32,
    /// Typically -1.
    pub ceiling_db: f32,
}

impl Limiter {
    #[must_use]
    pub fn new(config: LimiterConfig) -> Self {
        let LimiterConfig {
            sample_rate,
            lookahead_s,
            release_s,
            ceiling_db,
        } = config;
        let window = ((lookahead_s * sample_rate).round() as usize).max(1);
        let delay = window - 1;
        Self {
            ceiling: ceiling_gain(ceiling_db),
            window,
            delay_l: vec![0.0; delay].into_boxed_slice(),
            delay_r: vec![0.0; delay].into_boxed_slice(),
            delay_pos: 0,
            dq_time: vec![0; window].into_boxed_slice(),
            dq_gain: vec![1.0; window].into_boxed_slice(),
            dq_head: 0,
            dq_len: 0,
            now: 0,
            avg: vec![1.0; window].into_boxed_slice(),
            avg_pos: 0,
            avg_sum: window as f64,
            env: 1.0,
            release_coeff: release_coeff(release_s, sample_rate),
            rounding_clamps: 0,
            sample_rate,
            ceiling_grace_samples: 0,
        }
    }

    /// Sets the ceiling. Lowering it starts a grace window of one lookahead
    /// length in which clamp hits are not counted as overshoots; the ceiling
    /// itself is never exceeded. Allocation-free.
    pub fn set_ceiling_db(&mut self, db: f32) {
        let ceiling = ceiling_gain(db);
        if ceiling < self.ceiling {
            self.ceiling_grace_samples = self.window;
        }
        self.ceiling = ceiling;
    }

    /// Sets the release time constant. Allocation-free.
    pub fn set_release_s(&mut self, release_s: f32) {
        self.release_coeff = release_coeff(release_s, self.sample_rate);
    }

    /// Latency in frames (the output is delayed by this much).
    #[must_use]
    pub fn latency(&self) -> usize {
        self.window - 1
    }

    #[must_use]
    pub fn ceiling(&self) -> f32 {
        self.ceiling
    }

    /// Current gain reduction as a linear gain (1.0 = none).
    #[must_use]
    pub fn gain(&self) -> f32 {
        self.env as f32
    }

    /// Times the final clamp caught an overshoot larger than float rounding
    /// (relative 1e-5) since the last call; resets the count. Should stay ~0.
    pub fn take_rounding_clamps(&mut self) -> u32 {
        std::mem::take(&mut self.rounding_clamps)
    }

    /// Processes equal-length channel slices in place. Inputs must be finite.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        debug_assert_eq!(l.len(), r.len());
        for (xl, xr) in l.iter_mut().zip(r.iter_mut()) {
            let peak = xl.abs().max(xr.abs());
            let required = if peak > self.ceiling {
                self.ceiling / peak
            } else {
                1.0
            };
            let min = self.push_min(required);

            self.avg_sum += f64::from(min) - self.avg[self.avg_pos];
            self.avg[self.avg_pos] = f64::from(min);
            self.avg_pos = (self.avg_pos + 1) % self.window;
            let target = ((self.avg_sum / self.window as f64) as f32).min(1.0);

            self.env = self.smooth(target);
            let gain = self.env as f32;

            let (dl, dr) = self.delay(*xl, *xr);
            *xl = self.clamp(dl * gain);
            *xr = self.clamp(dr * gain);
            self.ceiling_grace_samples = self.ceiling_grace_samples.saturating_sub(1);
        }
    }

    /// Instant attack, one-pole release. Snaps onto the target once the gap
    /// is negligible (or below `env`) so the gain settles at exactly 1.0 after a peak.
    #[inline]
    fn smooth(&self, target: f32) -> f64 {
        let target = f64::from(target);
        let gap = target - self.env;
        if gap < 1e-9 {
            target
        } else {
            self.env + gap * f64::from(self.release_coeff)
        }
    }

    fn push_min(&mut self, gain: f32) -> f32 {
        let cap = self.window;
        // Expire entries that fall out of the window *before* pushing, so the
        // ring never holds more than `cap` entries.
        while self.dq_len > 0 && self.dq_time[self.dq_head] + cap as u64 <= self.now {
            self.dq_head = (self.dq_head + 1) % cap;
            self.dq_len -= 1;
        }
        // Drop entries that are not smaller than the new one.
        while self.dq_len > 0 {
            let back = (self.dq_head + self.dq_len - 1) % cap;
            if self.dq_gain[back] >= gain {
                self.dq_len -= 1;
            } else {
                break;
            }
        }
        let slot = (self.dq_head + self.dq_len) % cap;
        self.dq_time[slot] = self.now;
        self.dq_gain[slot] = gain;
        self.dq_len += 1;
        debug_assert!(self.dq_len <= cap);
        self.now += 1;
        self.dq_gain[self.dq_head]
    }

    fn delay(&mut self, l: f32, r: f32) -> (f32, f32) {
        if self.delay_l.is_empty() {
            return (l, r);
        }
        let out = (self.delay_l[self.delay_pos], self.delay_r[self.delay_pos]);
        self.delay_l[self.delay_pos] = l;
        self.delay_r[self.delay_pos] = r;
        self.delay_pos = (self.delay_pos + 1) % self.delay_l.len();
        out
    }

    #[inline]
    fn clamp(&mut self, y: f32) -> f32 {
        if y.abs() > self.ceiling {
            if self.ceiling_grace_samples == 0 && y.abs() > self.ceiling * (1.0 + 1e-5) {
                self.rounding_clamps += 1;
            }
            self.ceiling.copysign(y)
        } else {
            y
        }
    }
}

fn ceiling_gain(ceiling_db: f32) -> f32 {
    crate::db::db_to_gain(ceiling_db).clamp(1e-6, 1.0)
}

fn release_coeff(release_s: f32, sample_rate: f32) -> f32 {
    if release_s > 0.0 {
        1.0 - (-1.0 / (release_s * sample_rate)).exp()
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn limiter() -> Limiter {
        Limiter::new(LimiterConfig {
            sample_rate: SR,
            lookahead_s: 0.003,
            release_s: 0.08,
            ceiling_db: -1.0,
        })
    }

    /// Deterministic xorshift noise in -1..1.
    fn noise(seed: &mut u32) -> f32 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 17;
        *seed ^= *seed << 5;
        (*seed as f32 / u32::MAX as f32) * 2.0 - 1.0
    }

    fn run(lim: &mut Limiter, l: &mut [f32], r: &mut [f32]) {
        for (cl, cr) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
            lim.process(cl, cr);
        }
    }

    #[test]
    fn full_scale_sweep_never_exceeds_ceiling() {
        let mut lim = limiter();
        let n = SR as usize * 4;
        let (mut l, mut r) = (vec![0.0f32; n], vec![0.0f32; n]);
        let mut phase = 0.0f64;
        for i in 0..n {
            // Exponential sweep 20 Hz -> 20 kHz at +12 dBFS, right channel inverted and quieter.
            let f = 20.0 * 1000f64.powf(i as f64 / n as f64);
            phase += f / f64::from(SR);
            let s = (phase * std::f64::consts::TAU).sin() as f32 * 4.0;
            l[i] = s;
            r[i] = -0.5 * s;
        }
        run(&mut lim, &mut l, &mut r);
        let peak = l.iter().chain(&r).fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(
            peak <= lim.ceiling(),
            "peak {peak} > ceiling {}",
            lim.ceiling()
        );
        assert!(
            peak > lim.ceiling() * 0.99,
            "a loud sweep should be held right at the ceiling"
        );
        assert_eq!(
            lim.take_rounding_clamps(),
            0,
            "the gain curve itself should do the limiting"
        );
    }

    #[test]
    fn loud_noise_and_impulses_never_exceed_ceiling() {
        let mut lim = limiter();
        let mut seed = 0x1234_5678;
        let n = SR as usize * 2;
        let (mut l, mut r) = (vec![0.0f32; n], vec![0.0f32; n]);
        for i in 0..n {
            let amp = if i % 9_000 == 0 {
                100.0
            } else {
                8.0 * ((i / 4_000) % 3) as f32
            };
            l[i] = noise(&mut seed) * amp;
            r[i] = noise(&mut seed) * amp;
        }
        run(&mut lim, &mut l, &mut r);
        assert!(l.iter().chain(&r).all(|x| x.abs() <= lim.ceiling()));
    }

    #[test]
    fn transparent_below_ceiling_apart_from_latency() {
        let mut lim = limiter();
        let n = 4_800;
        let input: Vec<f32> = (0..n).map(|i| 0.5 * (i as f32 * 0.05).sin()).collect();
        let (mut l, mut r) = (input.clone(), input.clone());
        run(&mut lim, &mut l, &mut r);
        let d = lim.latency();
        assert_eq!(d, 143, "3 ms at 48 kHz is a 144-frame window");
        assert!(l[..d].iter().all(|&x| x == 0.0));
        for i in d..n {
            assert!((l[i] - input[i - d]).abs() < 1e-6, "frame {i}");
        }
    }

    #[test]
    fn recovers_after_a_peak() {
        let mut lim = limiter();
        let (mut l, mut r) = (vec![0.0f32; 48_000], vec![0.0f32; 48_000]);
        l[100] = 10.0;
        for x in &mut l[1_000..] {
            *x = 0.5;
        }
        r.copy_from_slice(&l);
        run(&mut lim, &mut l, &mut r);
        assert!(
            lim.gain() > 0.999_99,
            "gain recovers fully within one second at 80 ms release"
        );
        assert!((l[47_999] - 0.5).abs() < 1e-3);
    }

    /// Gain after one peak followed by `seconds` of silence.
    fn gain_after_peak(sample_rate: f32, release_s: f32, seconds: f32) -> f32 {
        let mut lim = Limiter::new(LimiterConfig {
            sample_rate,
            lookahead_s: 0.003,
            release_s,
            ceiling_db: -1.0,
        });
        let n = (sample_rate * seconds) as usize;
        let (mut l, mut r) = (vec![0.0f32; n], vec![0.0f32; n]);
        l[100] = 10.0;
        run(&mut lim, &mut l, &mut r);
        lim.gain()
    }

    #[test]
    fn gain_returns_to_unity_at_long_releases_and_high_rates() {
        // 14 time constants of a 2 s release: the exact curve is within 1e-6
        // of unity. An f32 step stalls at 0.9971 (48 kHz) and 0.977 (384 kHz).
        for sr in [48_000.0, 192_000.0, 384_000.0] {
            let gain = gain_after_peak(sr, 2.0, 28.0);
            assert!(gain > 0.999_99, "{sr} Hz: gain stuck at {gain}");
        }
    }

    #[test]
    fn sliding_minimum_matches_brute_force() {
        let mut lim = Limiter::new(LimiterConfig {
            sample_rate: SR,
            lookahead_s: 0.0002,
            release_s: 0.05,
            ceiling_db: -1.0,
        }); // window of 10
        let w = lim.window;
        let mut seed = 99;
        let gains: Vec<f32> = (0..5_000).map(|_| noise(&mut seed).abs()).collect();
        for (n, &g) in gains.iter().enumerate() {
            let got = lim.push_min(g);
            let lo = n.saturating_sub(w - 1);
            let want = gains[lo..=n].iter().copied().fold(f32::INFINITY, f32::min);
            assert_eq!(got, want, "frame {n}");
        }
    }

    #[test]
    fn stereo_linked_when_the_right_channel_is_louder() {
        let mut lim = limiter();
        let n = 9_600;
        let l_in: Vec<f32> = (0..n).map(|i| 0.1 * (i as f32 * 0.01).sin()).collect();
        let r_in: Vec<f32> = (0..n).map(|i| 4.0 * (i as f32 * 0.013).sin()).collect();
        let (mut l, mut r) = (l_in.clone(), r_in.clone());
        run(&mut lim, &mut l, &mut r);
        let d = lim.latency();
        assert!(
            r.iter().all(|x| x.abs() <= lim.ceiling()),
            "the louder right channel is limited"
        );
        for i in (d + 2_000..n).step_by(97) {
            let (gl, gr) = (l[i] / l_in[i - d], r[i] / r_in[i - d]);
            if l_in[i - d].abs() > 1e-3 && r_in[i - d].abs() > 1e-3 {
                assert!(
                    (gl - gr).abs() < 1e-4,
                    "frame {i}: left gain {gl} != right gain {gr}"
                );
            }
        }
        assert!(
            l[d + 2_000..]
                .iter()
                .zip(&l_in[2_000..])
                .any(|(o, i)| (o - i).abs() > 1e-3),
            "left is turned down too"
        );
    }

    /// Feeds one frame at a time and returns the gain after each frame.
    fn gain_trace(lim: &mut Limiter, input: &[f32]) -> Vec<f32> {
        input
            .iter()
            .map(|&x| {
                let (mut l, mut r) = ([x], [x]);
                lim.process(&mut l, &mut r);
                lim.gain()
            })
            .collect()
    }

    #[test]
    fn attack_is_smooth_and_release_follows_the_time_constant() {
        let mut lim = limiter(); // 144-frame window, 80 ms release at 48 kHz
        let w = lim.window;
        let mut input = vec![0.1f32; 48_000];
        input[1_000] = 0.891_250_9 * 4.0; // needs a gain of 0.25
        let g = gain_trace(&mut lim, &input);
        let min = g.iter().copied().fold(1.0, f32::min);
        assert!(
            (min - 0.25).abs() < 1e-4,
            "reaches exactly the required gain, got {min}"
        );
        // Boxcar smoothing: the gain moves at most (1 - 0.25) / window per frame.
        let max_step = g
            .windows(2)
            .map(|p| (p[1] - p[0]).abs())
            .fold(0.0, f32::max);
        assert!(
            max_step <= 0.75 / w as f32 + 1e-6,
            "gain step {max_step} is not smoothed"
        );
        // Release: the target is back at 1.0 once the spike leaves both windows.
        let release_start = 1_000 + 2 * w;
        let tau = (0.080 * 48_000.0) as usize;
        let recovered =
            |n: usize| (g[release_start + n] - g[release_start]) / (1.0 - g[release_start]);
        assert!(recovered(10) < 0.01, "release is not instant");
        assert!(
            (recovered(tau) - 0.632).abs() < 0.02,
            "63% after one time constant, got {}",
            recovered(tau)
        );
    }

    #[test]
    fn tiny_window_still_limits() {
        let mut lim = Limiter::new(LimiterConfig {
            sample_rate: SR,
            lookahead_s: 0.0,
            release_s: 0.01,
            ceiling_db: -6.0,
        });
        assert_eq!(lim.latency(), 0);
        let (mut l, mut r) = ([2.0f32, -3.0, 0.1], [0.0f32; 3]);
        lim.process(&mut l, &mut r);
        assert!(l.iter().all(|x| x.abs() <= lim.ceiling()));
    }

    #[test]
    fn setters_change_ceiling_and_release() {
        let mut lim = limiter();
        lim.set_ceiling_db(-6.0);
        assert!((lim.ceiling() - 0.501_187).abs() < 1e-4);
        lim.set_ceiling_db(0.0);
        assert_eq!(lim.ceiling(), 1.0);
        lim.set_release_s(0.0);
        assert_eq!(lim.release_coeff, 1.0);
        lim.set_release_s(0.2);
        let want = 1.0 - (-1.0 / (0.2 * SR)).exp();
        assert!((lim.release_coeff - want).abs() < 1e-9);
    }

    #[test]
    fn ceiling_still_holds_on_a_sweep_after_a_change() {
        let mut lim = limiter();
        lim.set_ceiling_db(-6.0);
        let n = SR as usize;
        let mut l: Vec<f32> = (0..n).map(|i| 3.0 * (i as f32 * 0.02).sin()).collect();
        let mut r = l.clone();
        run(&mut lim, &mut l, &mut r);
        assert!(l.iter().chain(&r).all(|x| x.abs() <= lim.ceiling()));
    }

    #[test]
    fn lowering_the_ceiling_mid_signal_never_exceeds_it() {
        let mut lim = limiter();
        let mut seed = 7;
        let mut block = |lim: &mut Limiter| {
            let mut l: Vec<f32> = (0..4_800).map(|_| noise(&mut seed) * 8.0).collect();
            let mut r: Vec<f32> = (0..4_800).map(|_| noise(&mut seed) * 8.0).collect();
            run(lim, &mut l, &mut r);
            (l, r)
        };
        block(&mut lim);
        let before = lim.take_rounding_clamps();
        lim.set_ceiling_db(-12.0);
        let (l, r) = block(&mut lim);
        assert!(
            l.iter()
                .chain(&r)
                .all(|x| x.is_finite() && x.abs() <= lim.ceiling())
        );
        assert_eq!((before, lim.take_rounding_clamps()), (0, 0));
        assert!(lim.ceiling() < 0.26);
    }
}
