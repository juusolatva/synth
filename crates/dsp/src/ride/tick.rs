//! The strike: a burst of filtered noise with a fast and a slow tail.

use std::f32::consts::PI;

use super::{Chain, REFERENCE_RATE, SEED, biquad};
use crate::biquad::BiquadKind;
use crate::noise::WhiteNoise;

/// Below this the tick is over and its filters and generators rest.
const SILENT: f32 = 1e-6;
/// Where the common part is matched between sample rates.
const MATCH_HZ: f32 = 10_000.0;

#[derive(Debug, Clone)]
pub(super) struct Tick {
    eq: [Chain<4>; 2],
    low: [Chain<2>; 2],
    env_fast: f32,
    env_slow: f32,
    k_fast: f32,
    k_slow: f32,
    /// The last common noise sample, for its difference.
    common_hp: f32,
    /// Keeps that difference as strong at every sample rate.
    common_gain: f32,
    /// Left, right and common.
    rng: [WhiteNoise; 3],
}

impl Tick {
    pub(super) fn new(sample_rate: f32) -> Self {
        let k = |t: f32| (-1.0 / (t * sample_rate)).exp();
        let match_hz = MATCH_HZ.min(0.45 * sample_rate);
        let difference = |rate: f32| (PI * match_hz / rate).sin();
        Self {
            eq: [eq(sample_rate), eq(sample_rate)],
            low: [low(sample_rate), low(sample_rate)],
            env_fast: 0.0,
            env_slow: 0.0,
            k_fast: k(0.0042),
            k_slow: k(0.025),
            common_hp: 0.0,
            common_gain: difference(REFERENCE_RATE) / difference(sample_rate),
            rng: [1, 2, 3].map(|i| WhiteNoise::new(SEED + i)),
        }
    }

    pub(super) fn hit(&mut self, amp: f32) {
        self.env_fast += 0.95 * amp;
        self.env_slow += 0.5 * amp;
    }

    #[inline]
    pub(super) fn add_to(&mut self, (mut l, mut r): (f32, f32)) -> (f32, f32) {
        let env = self.env_fast + self.env_slow;
        if env > SILENT {
            let n = [0, 1, 2].map(|i| self.rng[i].next_sample());
            // the common part is mostly in the top octave
            let common = 0.5 * (n[2] - self.common_hp) * self.common_gain;
            self.common_hp = n[2];
            for (ch, out) in [&mut l, &mut r].into_iter().enumerate() {
                let x = (0.8 * n[ch] + 0.75 * common) * env;
                *out += self.eq[ch].run(x) + 0.16 * self.low[ch].run(n[ch] * env);
            }
            self.env_fast *= self.k_fast;
            self.env_slow *= self.k_slow;
        }
        (l, r)
    }

    pub(super) fn clear(&mut self) {
        self.env_fast = 0.0;
        self.env_slow = 0.0;
        self.common_hp = 0.0;
        self.eq.iter_mut().for_each(Chain::reset);
        self.low.iter_mut().for_each(Chain::reset);
    }
}

fn eq(sample_rate: f32) -> Chain<4> {
    use BiquadKind::{HighPass, LowPass, Peaking};
    let band = |kind, hz, q| biquad(sample_rate, kind, hz, q);
    Chain([
        band(HighPass, 3600.0, 0.7),
        band(LowPass, 19500.0, 0.8),
        band(Peaking { gain_db: -1.0 }, 5200.0, 1.0),
        band(LowPass, 20000.0, 1.0),
    ])
}

fn low(sample_rate: f32) -> Chain<2> {
    Chain([
        biquad(sample_rate, BiquadKind::HighPass, 200.0, 0.7),
        biquad(sample_rate, BiquadKind::LowPass, 3200.0, 0.7),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A difference of neighbouring samples gets weaker as the rate goes up.
    #[test]
    fn the_common_part_is_as_strong_at_every_sample_rate() {
        let strength = |rate: f32| Tick::new(rate).common_gain * (PI * MATCH_HZ / rate).sin();
        assert_eq!(Tick::new(REFERENCE_RATE).common_gain, 1.0);
        for rate in [44_100.0, 96_000.0, 192_000.0] {
            let ratio = strength(rate) / strength(REFERENCE_RATE);
            assert!((ratio - 1.0).abs() < 1e-4, "{rate}: {ratio}");
        }
    }
}
