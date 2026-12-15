//! Deterministic white noise (PLAN.md 3.3). No `rand` on the audio path, and a
//! fixed seed per voice makes renders bit-identical.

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
}
