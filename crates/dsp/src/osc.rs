//! Oscillators (PLAN.md 3.3). M1 has the sine; saw, square, triangle and noise
//! arrive in M2.

use std::sync::LazyLock;

const TABLE_SIZE: usize = 2048;

/// One sine cycle plus a guard point, so interpolation never wraps.
static SINE_TABLE: LazyLock<[f32; TABLE_SIZE + 1]> = LazyLock::new(|| {
    let mut t = [0.0; TABLE_SIZE + 1];
    for (i, v) in t.iter_mut().enumerate() {
        *v = (i as f64 / TABLE_SIZE as f64 * std::f64::consts::TAU).sin() as f32;
    }
    t
});

/// Table-lookup sine with linear interpolation and an `f64` phase accumulator.
#[derive(Debug, Clone)]
pub struct SineOsc {
    phase: f64, // 0..1
    inc: f64,
    sample_rate: f64,
}

impl SineOsc {
    /// Builds the shared table on first use, so the audio thread never does.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        LazyLock::force(&SINE_TABLE);
        Self {
            phase: 0.0,
            inc: 0.0,
            sample_rate: f64::from(sample_rate),
        }
    }

    /// Sets the frequency, clamped to `0..0.45 * sample_rate`. Phase is kept,
    /// so frequency changes are continuous.
    pub fn set_freq(&mut self, hz: f32) {
        let hz = f64::from(hz).clamp(0.0, 0.45 * self.sample_rate);
        self.inc = hz / self.sample_rate;
    }

    pub fn reset_phase(&mut self) {
        self.phase = 0.0;
    }

    #[inline]
    pub fn next_sample(&mut self) -> f32 {
        let pos = self.phase * TABLE_SIZE as f64;
        let i = pos as usize; // phase < 1, so i < TABLE_SIZE
        let frac = (pos - i as f64) as f32;
        let t = &*SINE_TABLE;
        let out = t[i] + (t[i + 1] - t[i]) * frac;
        self.phase += self.inc;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_sin_closely() {
        let sr = 48_000.0;
        let mut osc = SineOsc::new(sr);
        osc.set_freq(1000.0);
        for n in 0..4800 {
            let expected = (std::f64::consts::TAU * 1000.0 * f64::from(n) / f64::from(sr)).sin();
            let got = f64::from(osc.next_sample());
            assert!(
                (got - expected).abs() < 1e-5,
                "sample {n}: {got} vs {expected}"
            );
        }
    }

    #[test]
    fn frequency_by_zero_crossings() {
        let sr = 44_100.0;
        let mut osc = SineOsc::new(sr);
        osc.set_freq(440.0);
        let mut prev = osc.next_sample();
        let mut rising = 0;
        for _ in 0..44_100 {
            let s = osc.next_sample();
            if prev < 0.0 && s >= 0.0 {
                rising += 1;
            }
            prev = s;
        }
        assert!(
            (439..=441).contains(&rising),
            "{rising} cycles in one second"
        );
    }

    #[test]
    fn frequency_is_clamped_below_nyquist() {
        let mut osc = SineOsc::new(48_000.0);
        osc.set_freq(1.0e6);
        assert!((osc.inc - 0.45).abs() < 1e-12);
        osc.set_freq(-5.0);
        assert_eq!(osc.inc, 0.0);
    }
}
