//! The pick: one period of low-passed noise, combed by the pick position,
//! made sample by sample so that no buffer is needed.

use crate::coeff::one_pole_alpha;
use crate::noise::WhiteNoise;

/// Low-passed noise from a seed. Two clones give the same sequence.
#[derive(Debug, Clone)]
struct Source {
    noise: WhiteNoise,
    z: f32,
}

impl Source {
    #[inline]
    fn next(&mut self, a: f32) -> f32 {
        self.z += a * (self.noise.next_sample() - self.z);
        self.z
    }
}

/// What a pluck asks of the burst.
#[derive(Debug, Clone, Copy)]
pub(super) struct Pick {
    pub(super) seed: u32,
    /// The low-pass of the noise: how hard the pick is.
    pub(super) cutoff_hz: f32,
    /// RMS of the period of noise.
    pub(super) level: f32,
    /// Samples of noise: one period.
    pub(super) period: u32,
    /// The pick position's comb in samples.
    pub(super) comb: u32,
}

#[derive(Debug, Clone)]
pub(super) struct Burst {
    now: Source,
    /// The same noise, `comb` samples later.
    before: Source,
    a: f32,
    mean: f32,
    amp: f32,
    n: u32,
    period: u32,
    comb: u32,
}

impl Default for Burst {
    /// Nothing left to play.
    fn default() -> Self {
        let source = Source {
            noise: WhiteNoise::new(0),
            z: 0.0,
        };
        Self {
            now: source.clone(),
            before: source,
            a: 0.0,
            mean: 0.0,
            amp: 0.0,
            n: 0,
            period: 0,
            comb: 0,
        }
    }
}

impl Burst {
    /// Runs through the period once to find its mean and RMS, so that every
    /// burst comes out at the asked level with no offset.
    pub(super) fn new(pick: Pick, sample_rate: f32) -> Self {
        let a = one_pole_alpha(pick.cutoff_hz, sample_rate);
        let source = Source {
            noise: WhiteNoise::new(pick.seed),
            z: 0.0,
        };
        let mut pass = source.clone();
        let (mut sum, mut squares) = (0.0f32, 0.0f32);
        for _ in 0..pick.period {
            let v = pass.next(a);
            sum += v;
            squares += v * v;
        }
        let count = pick.period.max(1) as f32;
        let mean = sum / count;
        let rms = (squares / count - mean * mean).max(1e-12).sqrt();
        Self {
            now: source.clone(),
            before: source,
            a,
            mean,
            amp: pick.level / rms,
            n: 0,
            period: pick.period,
            comb: pick.comb,
        }
    }

    pub(super) fn is_done(&self) -> bool {
        self.n >= self.period + self.comb
    }

    #[inline]
    pub(super) fn next_sample(&mut self) -> f32 {
        if self.is_done() {
            return 0.0;
        }
        let mut v = 0.0;
        if self.n < self.period {
            v += self.now.next(self.a) - self.mean;
        }
        if self.n >= self.comb {
            v -= self.before.next(self.a) - self.mean;
        }
        self.n += 1;
        v * self.amp
    }
}
