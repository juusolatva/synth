//! State-variable filter (PLAN.md 3.5): the Cytomic / Zavalishin TPT form,
//! 12 dB per octave, stable under per-sample coefficient changes.
//!
//! Coefficients are computed in `f64` (the `tan` near Nyquist is very steep)
//! and stored as `f32`; the state and the audio path are `f32`.
//!
//! With `q` the resonance in `0..=0.98` and `k = 2 - 2q` (the damping):
//! - low-pass: magnitude `1/k` at the cutoff, so `q = 1 - sqrt(2)/2` is
//!   Butterworth (-3.01 dB at the cutoff);
//! - band-pass: `k * v1`, normalized to unity gain at the centre for every
//!   resonance, so raising the resonance only narrows it;
//! - high-pass: `x - k*v1 - v2`;
//! - notch: `x - k*v1` (low-pass plus high-pass).

/// Highest resonance; keeps `k` at 0.04 so the filter never self-oscillates.
pub const MAX_RESONANCE: f32 = 0.98;
/// Lowest cutoff in Hz.
pub const MIN_CUTOFF_HZ: f32 = 10.0;
/// Highest cutoff as a fraction of the sample rate.
pub const MAX_CUTOFF_RATIO: f32 = 0.49;

/// Filter response. Discrete: switching keeps the state, so it does not click.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilterMode {
    #[default]
    LowPass,
    HighPass,
    BandPass,
    Notch,
}

impl FilterMode {
    pub const ALL: [Self; 4] = [Self::LowPass, Self::HighPass, Self::BandPass, Self::Notch];

    /// The mode at `index` in [`Self::ALL`], used by `SetParam` values.
    #[must_use]
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    #[must_use]
    pub fn index(self) -> usize {
        self as usize
    }
}

/// Mono TPT state-variable filter.
#[derive(Debug, Clone)]
pub struct Svf {
    sample_rate: f32,
    mode: FilterMode,
    drive: f32,
    k: f32,
    a1: f32,
    a2: f32,
    a3: f32,
    ic1eq: f32,
    ic2eq: f32,
}

impl Svf {
    /// A low-pass at 1 kHz with no resonance and no drive.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let mut f = Self {
            sample_rate,
            mode: FilterMode::LowPass,
            drive: 0.0,
            k: 2.0,
            a1: 0.0,
            a2: 0.0,
            a3: 0.0,
            ic1eq: 0.0,
            ic2eq: 0.0,
        };
        f.set(1000.0, 0.0);
        f
    }

    /// Sets the cutoff and resonance without touching the state. The cutoff is
    /// clamped to [`MIN_CUTOFF_HZ`]..[`MAX_CUTOFF_RATIO`] times the sample rate
    /// before the `tan`; a NaN cutoff keeps the previous coefficients, a NaN
    /// resonance counts as 0. Not for the audio rate: it calls `tan`.
    pub fn set(&mut self, cutoff_hz: f32, resonance: f32) {
        let q = if resonance.is_nan() {
            0.0
        } else {
            resonance.clamp(0.0, MAX_RESONANCE)
        };
        let k = 2.0 - 2.0 * f64::from(q);
        if !cutoff_hz.is_nan() {
            let max_hz = MAX_CUTOFF_RATIO * self.sample_rate;
            let fc = cutoff_hz.clamp(MIN_CUTOFF_HZ, max_hz.max(MIN_CUTOFF_HZ));
            let g = (std::f64::consts::PI * f64::from(fc) / f64::from(self.sample_rate)).tan();
            let a1 = 1.0 / (1.0 + g * (g + k));
            let a2 = g * a1;
            self.a1 = a1 as f32;
            self.a2 = a2 as f32;
            self.a3 = (g * a2) as f32;
        }
        self.k = k as f32;
    }

    pub fn set_mode(&mut self, mode: FilterMode) {
        self.mode = mode;
    }

    /// Input saturation amount `0..=1` (NaN gives 0). 0 is an exact bypass.
    /// Otherwise the input goes through `s(g*x) / s(g)` with `s(x) = x/(1+|x|)`
    /// and `g = 1 + 9*drive`: unity for `|x| = 1`, small signals are boosted by
    /// `1 + g`, and the output never exceeds `(1+g)/g` in magnitude.
    pub fn set_drive(&mut self, drive: f32) {
        self.drive = if drive.is_nan() {
            0.0
        } else {
            drive.clamp(0.0, 1.0)
        };
    }

    /// Clears the state.
    pub fn reset(&mut self) {
        self.ic1eq = 0.0;
        self.ic2eq = 0.0;
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let x = if self.drive > 0.0 {
            let g = 1.0 + 9.0 * self.drive;
            let gx = g * x;
            (gx / (1.0 + gx.abs())) * ((1.0 + g) / g)
        } else {
            x
        };
        let v3 = x - self.ic2eq;
        let v1 = self.a1 * self.ic1eq + self.a2 * v3;
        let v2 = self.ic2eq + self.a2 * self.ic1eq + self.a3 * v3;
        let ic1 = 2.0 * v1 - self.ic1eq;
        let ic2 = 2.0 * v2 - self.ic2eq;
        if !(ic1.is_finite() && ic2.is_finite()) {
            self.reset();
            return 0.0;
        }
        self.ic1eq = ic1;
        self.ic2eq = ic2;
        match self.mode {
            FilterMode::LowPass => v2,
            FilterMode::BandPass => self.k * v1,
            FilterMode::HighPass => x - self.k * v1 - v2,
            FilterMode::Notch => x - self.k * v1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    const BUTTERWORTH_Q: f32 = 1.0 - std::f32::consts::FRAC_1_SQRT_2 * 1.0;

    fn filter(sr: f32, mode: FilterMode, fc: f32, q: f32) -> Svf {
        let mut f = Svf::new(sr);
        f.set_mode(mode);
        f.set(fc, q);
        f
    }

    /// Steady-state gain in dB for a sine at `freq`.
    fn gain_db(f: &mut Svf, sr: f32, freq: f32, seconds: f32) -> f64 {
        let n = (sr * seconds) as usize;
        let (mut si, mut so, mut count) = (0.0f64, 0.0f64, 0usize);
        for i in 0..n {
            let x = (TAU * f64::from(freq) * i as f64 / f64::from(sr)).sin() as f32;
            let y = f.process(x);
            if i >= n / 2 {
                si += f64::from(x * x);
                so += f64::from(y * y);
                count += 1;
            }
        }
        assert!(count > 0);
        10.0 * (so / si).log10()
    }

    #[test]
    fn indexes_round_trip() {
        for (i, m) in FilterMode::ALL.iter().enumerate() {
            assert_eq!(m.index(), i);
            assert_eq!(FilterMode::from_index(i), Some(*m));
        }
        assert_eq!(FilterMode::from_index(4), None);
        assert_eq!(FilterMode::default(), FilterMode::LowPass);
    }

    #[test]
    fn lowpass_is_minus_3_db_at_cutoff() {
        for sr in [48_000.0, 44_100.0] {
            for fc in [100.0, 1000.0, 10_000.0] {
                let mut f = filter(sr, FilterMode::LowPass, fc, BUTTERWORTH_Q);
                let db = gain_db(&mut f, sr, fc, 1.0);
                assert!((db + 3.0).abs() < 0.1, "sr {sr} fc {fc}: {db} dB");
            }
        }
    }

    #[test]
    fn lowpass_rolls_off_at_12_db_per_octave() {
        let mut f = filter(48_000.0, FilterMode::LowPass, 500.0, BUTTERWORTH_Q);
        let db = gain_db(&mut f, 48_000.0, 4000.0, 1.0);
        // 3 octaves above: about -36 dB, a little less near the warped region.
        assert!((-40.0..-32.0).contains(&db), "{db}");
    }

    #[test]
    fn dc_behaviour() {
        for q in [0.0, 0.5, MAX_RESONANCE] {
            let mut lp = filter(48_000.0, FilterMode::LowPass, 1000.0, q);
            let mut hp = filter(48_000.0, FilterMode::HighPass, 1000.0, q);
            let (mut l, mut h) = (0.0, 1.0);
            for _ in 0..96_000 {
                l = lp.process(1.0);
                h = hp.process(1.0);
            }
            assert!((l - 1.0).abs() < 1e-4, "lp dc {l} q {q}");
            assert!(h.abs() < 1e-4, "hp dc {h} q {q}");
        }
    }

    #[test]
    fn bandpass_is_unity_at_centre_for_any_resonance() {
        for q in [0.0, 0.5, 0.9, MAX_RESONANCE] {
            let mut f = filter(48_000.0, FilterMode::BandPass, 1000.0, q);
            let db = gain_db(&mut f, 48_000.0, 1000.0, 3.0);
            assert!(db.abs() < 0.1, "q {q}: {db} dB");
        }
    }

    #[test]
    fn notch_nulls_the_cutoff() {
        let mut f = filter(48_000.0, FilterMode::Notch, 1000.0, 0.5);
        let db = gain_db(&mut f, 48_000.0, 1000.0, 2.0);
        assert!(db < -40.0, "{db}");
        // Far from the cutoff it passes.
        let mut f = filter(48_000.0, FilterMode::Notch, 1000.0, 0.5);
        assert!(gain_db(&mut f, 48_000.0, 100.0, 1.0).abs() < 0.5);
    }

    /// The 1/k factors of the outputs only show away from q = 0.5 (k = 1).
    #[test]
    fn highpass_and_notch_follow_resonance() {
        for q in [0.0f32, 0.3, 0.9] {
            let k = f64::from(2.0 - 2.0 * q);
            // High-pass gain at the cutoff is 1/k, like the low-pass.
            let mut hp = filter(48_000.0, FilterMode::HighPass, 1000.0, q);
            let db = gain_db(&mut hp, 48_000.0, 1000.0, 3.0);
            let want = -20.0 * k.log10();
            assert!((db - want).abs() < 0.2, "hp q {q}: {db} vs {want} dB");
            // The notch nulls the cutoff for every resonance.
            let mut nt = filter(48_000.0, FilterMode::Notch, 1000.0, q);
            let db = gain_db(&mut nt, 48_000.0, 1000.0, 3.0);
            assert!(db < -40.0, "notch q {q}: {db} dB");
            // Notch = low-pass + high-pass, sample by sample.
            let mut modes = [FilterMode::LowPass, FilterMode::HighPass, FilterMode::Notch]
                .map(|m| filter(48_000.0, m, 1500.0, q));
            for i in 0..2000 {
                let x = (TAU * 700.0 * f64::from(i) / 48_000.0).sin() as f32 + 0.3;
                let [lp, hp, nt] = modes.each_mut().map(|f| f.process(x));
                assert!((nt - (lp + hp)).abs() < 1e-5, "q {q} sample {i}");
            }
        }
    }

    #[test]
    fn resonance_peak_is_near_one_over_k() {
        let q = 0.95;
        let k = f64::from(2.0 - 2.0 * q);
        let mut peak = f64::MIN;
        for step in 0..=20 {
            let freq = 900.0 + 10.0 * step as f32;
            let mut f = filter(48_000.0, FilterMode::LowPass, 1000.0, q);
            peak = peak.max(gain_db(&mut f, 48_000.0, freq, 2.0));
        }
        let want = 20.0 * (1.0 / k).log10();
        assert!((peak - want).abs() < 1.0, "peak {peak} dB, want {want} dB");
    }

    /// Full-scale saw or noise through a q = 0.98 filter whose cutoff sweeps
    /// from the minimum to the maximum and back, changing every 16 samples.
    #[test]
    fn resonant_sweep_stays_bounded() {
        let sr = 48_000.0f32;
        for mode in FilterMode::ALL {
            for noise in [false, true] {
                let mut f = filter(sr, mode, 1000.0, MAX_RESONANCE);
                f.set_mode(mode);
                let mut rng = 0x1234_5678u32;
                let n = 2 * 48_000usize;
                let bound = 25.0 * 20.0;
                for i in 0..n {
                    if i % 16 == 0 {
                        let t = i as f64 / n as f64;
                        let tri = 1.0 - (2.0 * t - 1.0).abs();
                        let lo = f64::from(MIN_CUTOFF_HZ).ln();
                        let hi = f64::from(MAX_CUTOFF_RATIO * sr).ln();
                        f.set((lo + (hi - lo) * tri).exp() as f32, MAX_RESONANCE);
                    }
                    let x = if noise {
                        rng ^= rng << 13;
                        rng ^= rng >> 17;
                        rng ^= rng << 5;
                        rng.cast_signed() as f32 / 2_147_483_648.0
                    } else {
                        ((i % 109) as f32 / 109.0) * 2.0 - 1.0
                    };
                    let y = f.process(x);
                    assert!(y.is_finite() && y.abs() < bound, "{mode:?} {noise}: {y}");
                    assert!(f.ic1eq.abs() < bound && f.ic2eq.abs() < bound);
                }
            }
        }
    }

    #[test]
    fn extreme_set_values_are_clamped() {
        let sr = 48_000.0;
        let reference = |fc: f32, q: f32| {
            let mut f = filter(sr, FilterMode::LowPass, fc, q);
            (0..256)
                .map(|i| f.process(if i % 50 < 25 { 1.0 } else { -1.0 }))
                .collect::<Vec<_>>()
        };
        let top = MAX_CUTOFF_RATIO * sr;
        assert_eq!(reference(1e9, 0.5), reference(top, 0.5));
        assert_eq!(reference(f32::INFINITY, 0.5), reference(top, 0.5));
        assert_eq!(reference(-5.0, 0.5), reference(MIN_CUTOFF_HZ, 0.5));
        assert_eq!(
            reference(f32::NEG_INFINITY, 0.5),
            reference(MIN_CUTOFF_HZ, 0.5)
        );
        assert_eq!(reference(1000.0, 5.0), reference(1000.0, MAX_RESONANCE));
        assert_eq!(reference(1000.0, -1.0), reference(1000.0, 0.0));
        assert_eq!(reference(1000.0, f32::NAN), reference(1000.0, 0.0));
        assert!(reference(top, MAX_RESONANCE).iter().all(|y| y.is_finite()));
    }

    #[test]
    fn nan_cutoff_keeps_previous_coefficients() {
        let mut a = filter(48_000.0, FilterMode::LowPass, 2000.0, 0.3);
        let mut b = a.clone();
        b.set(f32::NAN, 0.3);
        for i in 0..200 {
            let x = (i as f32 * 0.37).sin();
            assert_eq!(a.process(x).to_bits(), b.process(x).to_bits());
        }
    }

    #[test]
    fn non_finite_input_resets_and_recovers() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut f = filter(48_000.0, FilterMode::LowPass, 1000.0, 0.9);
            for i in 0..100 {
                f.process((i as f32 * 0.1).sin());
            }
            assert_eq!(f.process(bad), 0.0);
            assert_eq!((f.ic1eq, f.ic2eq), (0.0, 0.0));
            for i in 0..1000 {
                assert!(f.process((i as f32 * 0.1).sin()).is_finite());
            }
        }
    }

    #[test]
    fn drive_zero_is_bit_exact_bypass_of_the_input_stage() {
        let sig = |i: usize| (i as f32 * 0.071).sin() * 0.8;
        let mut a = filter(48_000.0, FilterMode::LowPass, 3000.0, 0.4);
        let mut b = a.clone();
        b.set_drive(0.0);
        b.set_drive(f32::NAN);
        for i in 0..500 {
            assert_eq!(a.process(sig(i)).to_bits(), b.process(sig(i)).to_bits());
        }
    }

    #[test]
    fn drive_saturates_and_bounds_the_output() {
        for drive in [0.1, 0.5, 1.0] {
            let g = 1.0 + 9.0 * drive;
            let mut f = filter(48_000.0, FilterMode::HighPass, 20.0, 0.0);
            f.set_drive(drive);
            // A high-pass at 20 Hz passes the saturated input almost unchanged.
            let mut peak = 0.0f32;
            for i in 0..4800 {
                let x = 100.0 * (i as f32 * 0.05).sin();
                peak = peak.max(f.process(x).abs());
            }
            assert!(peak < 2.0 * (1.0 + g) / g, "drive {drive}: {peak}");
            assert!(peak > 0.9, "drive {drive}: {peak}");
        }
        // Unity at |x| = 1: the first output of a wide-open filter is a1-ish
        // scaled, so check the stage directly via DC through a low-pass.
        let mut f = filter(48_000.0, FilterMode::LowPass, 5000.0, 0.0);
        f.set_drive(1.0);
        let mut y = 0.0;
        for _ in 0..4800 {
            y = f.process(1.0);
        }
        assert!((y - 1.0).abs() < 1e-4, "{y}");
    }

    #[test]
    fn repeated_set_does_not_disturb_the_output() {
        let mut a = filter(48_000.0, FilterMode::LowPass, 1500.0, 0.6);
        let mut b = a.clone();
        for i in 0..400 {
            if i % 7 == 0 {
                b.set(1500.0, 0.6);
            }
            let x = (i as f32 * 0.13).sin();
            assert_eq!(a.process(x).to_bits(), b.process(x).to_bits());
        }
    }

    #[test]
    fn mode_change_keeps_state() {
        let mut f = filter(48_000.0, FilterMode::LowPass, 1000.0, 0.5);
        for _ in 0..100 {
            f.process(1.0);
        }
        let (s1, s2) = (f.ic1eq, f.ic2eq);
        f.set_mode(FilterMode::HighPass);
        assert_eq!((f.ic1eq, f.ic2eq), (s1, s2));
    }
}
