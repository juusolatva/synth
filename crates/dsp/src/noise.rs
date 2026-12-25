//! Deterministic white noise, and the filter that turns it pink (PLAN.md 3.3).
//! No `rand` on the audio path, and a fixed seed per voice makes renders
//! bit-identical.

/// xorshift32 white noise, uniform in `-1.0..1.0`.
#[derive(Debug, Clone)]
pub struct WhiteNoise {
    state: u32,
}

/// murmur3's 32-bit finalizer: spreads nearby seeds (voice 0, 1, 2...) so their
/// sequences are unrelated from the first sample.
const fn mix(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x85eb_ca6b);
    x ^= x >> 13;
    x = x.wrapping_mul(0xc2b2_ae35);
    x ^= x >> 16;
    x
}

impl WhiteNoise {
    #[must_use]
    pub const fn new(seed: u32) -> Self {
        let state = mix(seed);
        // xorshift has one fixed point, zero; avoid it.
        Self {
            state: if state == 0 { 0x9e37_79b9 } else { state },
        }
    }

    #[inline]
    pub fn next_sample(&mut self) -> f32 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.state = x;
        // Reinterpret as signed and scale: exactly uniform over -1.0..1.0.
        x.cast_signed() as f32 * (1.0 / 2_147_483_648.0)
    }
}

/// Scales the pink filter's output to the RMS of the white noise it is fed.
const PINK_GAIN: f32 = 0.327;

/// Paul Kellet's "pk3" filter: white noise in, -3 dB per octave out. The
/// coefficients are the same at every sample rate, because a pink spectrum
/// keeps its shape when frequencies are scaled; within 0.04 dB up to 96 kHz.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Pink {
    b: [f32; 7],
}

impl Pink {
    #[inline]
    pub fn process(&mut self, white: f32) -> f32 {
        let [b0, b1, b2, b3, b4, b5, b6] = &mut self.b;
        *b0 = 0.998_86 * *b0 + white * 0.055_517_9;
        *b1 = 0.993_32 * *b1 + white * 0.075_075_9;
        *b2 = 0.969_00 * *b2 + white * 0.153_852;
        *b3 = 0.866_50 * *b3 + white * 0.310_485_6;
        *b4 = 0.550_00 * *b4 + white * 0.532_952_2;
        *b5 = -0.761_6 * *b5 - white * 0.016_898_0;
        let sum = *b0 + *b1 + *b2 + *b3 + *b4 + *b5 + *b6 + white * 0.536_2;
        *b6 = white * 0.115_926;
        sum * PINK_GAIN
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_per_seed_and_different_between_seeds() {
        let take = |seed| {
            let mut n = WhiteNoise::new(seed);
            (0..64).map(|_| n.next_sample()).collect::<Vec<_>>()
        };
        assert_eq!(take(1), take(1));
        assert_ne!(take(1), take(2));
        // Even seed 0 (the xorshift fixed point if unmixed) makes noise.
        assert!(take(0).iter().any(|&x| x != 0.0));
    }

    #[test]
    fn neighbouring_seeds_are_uncorrelated_from_the_start() {
        let take = |seed| {
            let mut n = WhiteNoise::new(seed);
            (0..4096)
                .map(|_| f64::from(n.next_sample()))
                .collect::<Vec<_>>()
        };
        let (a, b) = (take(1), take(2));
        let dot: f64 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
        let norm =
            (a.iter().map(|x| x * x).sum::<f64>() * b.iter().map(|y| y * y).sum::<f64>()).sqrt();
        assert!((dot / norm).abs() < 0.05, "correlation {}", dot / norm);
        // Voices use seeds 0..16. Unmixed xorshift from a small state starts
        // with tiny values (seed 1 gives 1.3e-4), so every voice's noise would
        // fade in. Mixed, the first samples are uniform: mean |x| about 0.5.
        let first: f64 = (0..16)
            .map(|seed| f64::from(WhiteNoise::new(seed).next_sample()).abs())
            .sum::<f64>()
            / 16.0;
        assert!(first > 0.25, "mean |first sample| {first}");
    }

    #[test]
    fn white_noise_statistics() {
        let mut n = WhiteNoise::new(7);
        let count = 200_000;
        let xs: Vec<f64> = (0..count).map(|_| f64::from(n.next_sample())).collect();
        let mean = xs.iter().sum::<f64>() / count as f64;
        let var = xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / count as f64;
        assert!(mean.abs() < 0.01, "mean {mean}");
        assert!(
            (var - 1.0 / 3.0).abs() < 0.01,
            "uniform variance 1/3, got {var}"
        );
        assert!(xs.iter().all(|x| (-1.0..1.0).contains(x)));
        // Lag-1 autocorrelation of white noise is about 0.
        let lag1 = xs
            .windows(2)
            .map(|w| (w[0] - mean) * (w[1] - mean))
            .sum::<f64>()
            / (count as f64 * var);
        assert!(lag1.abs() < 0.01, "lag-1 correlation {lag1}");
    }

    /// The gain of the pink filter at `hz`, in dB, from its impulse response.
    fn pink_db(response: &[f64], hz: f64, sample_rate: f64) -> f64 {
        let step = std::f64::consts::TAU * hz / sample_rate;
        let (mut re, mut im) = (0.0, 0.0);
        for (n, x) in response.iter().enumerate() {
            let (sin, cos) = (step * n as f64).sin_cos();
            re += x * cos;
            im -= x * sin;
        }
        10.0 * (re * re + im * im).log10()
    }

    #[test]
    fn pink_falls_three_db_per_octave_at_every_common_rate() {
        let mut pink = Pink::default();
        let response: Vec<f64> = (0..32_768)
            .map(|n| f64::from(pink.process(if n == 0 { 1.0 } else { 0.0 })))
            .collect();
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            // A pink power spectrum times its frequency is flat.
            let flat: Vec<f64> = (0..=200)
                .map(|k| 20.0 * 1000f64.powf(f64::from(k) / 200.0))
                .map(|hz| pink_db(&response, hz, rate) + 10.0 * hz.log10())
                .collect();
            let hi = flat.iter().fold(f64::MIN, |m, v| m.max(*v));
            let lo = flat.iter().fold(f64::MAX, |m, v| m.min(*v));
            assert!(hi - lo < 0.15, "{} dB apart at {rate}", hi - lo);
        }
    }

    #[test]
    fn pink_is_as_loud_as_the_white_noise_it_filters() {
        let mut white = WhiteNoise::new(7);
        let mut pink = Pink::default();
        let (mut w, mut p) = (0.0f64, 0.0f64);
        for _ in 0..2_000_000 {
            let x = white.next_sample();
            w += f64::from(x * x);
            p += f64::from(pink.process(x).powi(2));
        }
        let ratio = (p / w).sqrt();
        assert!((ratio - 1.0).abs() < 0.03, "{ratio}");
    }
}
