//! Noise modulating the pitch of the oscillators (PLAN.md 3.3): the voice
//! noise through two one-pole low-passes, scaled to an RMS deviation.

use dsp::coeff::{flush, one_pole_alpha};

/// Largest relative RMS deviation.
pub(crate) const MAX_FM_DEPTH: f32 = 0.5;
/// Range of the corner of the low-pass on the modulating noise.
pub(crate) const MIN_FM_HZ: f32 = 10.0;
pub(crate) const MAX_FM_HZ: f32 = 5000.0;

/// The coefficients, the same for every voice. The default is off.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct NoiseFm {
    alpha: f32,
    gain: f32,
    /// Scales the low-passed noise to an RMS of 1; depends on the rate only.
    norm: f32,
}

impl NoiseFm {
    /// For a sanitized `depth` and `rate_hz`.
    pub(crate) fn new(depth: f32, rate_hz: f32, sample_rate: f32) -> Self {
        if depth <= 0.0 {
            return Self::default();
        }
        let alpha = one_pole_alpha(rate_hz, sample_rate);
        // Power gain of the two poles; uniform white noise has power 1/3.
        let (a, x) = (f64::from(alpha), (1.0 - f64::from(alpha)).powi(2));
        let power = a.powi(4) * (1.0 + x) / (1.0 - x).powi(3) / 3.0;
        let norm = (1.0 / power.sqrt()) as f32;
        Self {
            alpha,
            gain: depth * norm,
            norm,
        }
    }

    pub(crate) fn is_on(self) -> bool {
        self.gain > 0.0
    }
}

/// The low-pass states of one voice.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct FmState {
    poles: [f32; 2],
    /// The [`NoiseFm::norm`] the states were filtered with (0 = none yet).
    norm: f32,
}

impl FmState {
    /// The frequency factor of this frame, from the frame's noise sample.
    #[inline]
    pub(crate) fn bend(&mut self, fm: NoiseFm, white: f32) -> f32 {
        if self.norm != fm.norm {
            self.rescale(fm.norm);
        }
        let [a, b] = &mut self.poles;
        *a = flush(*a + fm.alpha * (white - *a));
        *b = flush(*b + fm.alpha * (*a - *b));
        1.0 + fm.gain * *b
    }

    /// Keeps the scaled deviation continuous across a rate change: a slower
    /// rate has a larger norm, which would blow up what a faster one left.
    fn rescale(&mut self, norm: f32) {
        if self.norm != 0.0 {
            let ratio = self.norm / norm;
            self.poles = self.poles.map(|x| x * ratio);
        }
        self.norm = norm;
    }
}

#[cfg(test)]
mod tests {
    use dsp::noise::WhiteNoise;

    use super::*;

    /// `bend - 1` for four seconds.
    fn deviation(fm: NoiseFm, sample_rate: f32) -> Vec<f64> {
        let mut noise = WhiteNoise::new(3);
        let mut state = FmState::default();
        (0..(4.0 * sample_rate) as usize)
            .map(|_| f64::from(state.bend(fm, noise.next_sample()) - 1.0))
            .collect()
    }

    fn correlation(x: &[f64], lag: usize) -> f64 {
        x.iter().zip(&x[lag..]).map(|(a, b)| a * b).sum::<f64>() / (x.len() - lag) as f64
    }

    #[test]
    fn deviation_and_bandwidth_do_not_depend_on_the_sample_rate() {
        const RATE_HZ: f32 = 200.0;
        for sample_rate in [44_100.0, 96_000.0] {
            let x = deviation(NoiseFm::new(0.2, RATE_HZ, sample_rate), sample_rate);
            let rms = correlation(&x, 0).sqrt();
            assert!((rms / 0.2 - 1.0).abs() < 0.05, "{rms} at {sample_rate}");
            // Two poles at the corner: the correlation after 1 / (2 pi fc) s
            // is 2 / e.
            let lag = (sample_rate / (std::f32::consts::TAU * RATE_HZ)).round() as usize;
            let got = correlation(&x, lag) / correlation(&x, 0);
            assert!((got - 0.736).abs() < 0.04, "{got} at {sample_rate}");
        }
    }

    #[test]
    fn a_live_rate_change_does_not_burst() {
        const DEPTH: f32 = 0.5;
        const SR: f32 = 48_000.0;
        let [slow, fast] = [10.0, 5000.0].map(|hz| NoiseFm::new(DEPTH, hz, SR));
        for (from, to) in [(fast, slow), (slow, fast)] {
            for seed in 0..16 {
                let mut noise = WhiteNoise::new(seed);
                let mut state = FmState::default();
                for _ in 0..SR as usize / 2 {
                    state.bend(from, noise.next_sample());
                }
                let worst = (0..SR as usize / 10)
                    .map(|_| (state.bend(to, noise.next_sample()) - 1.0).abs())
                    .fold(0.0, f32::max);
                assert!(worst < 4.0 * DEPTH, "{worst} with seed {seed}");
            }
        }
    }

    #[test]
    fn depth_zero_is_off() {
        assert!(!NoiseFm::new(0.0, 300.0, 48_000.0).is_on());
        assert!(NoiseFm::new(0.001, 300.0, 48_000.0).is_on());
    }
}
