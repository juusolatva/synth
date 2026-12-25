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
    /// before the `tan`; a NaN cutoff keeps the previous coefficients and
    /// resonance, a NaN resonance counts as 0. Not for the audio rate: it calls `tan`.
    pub fn set(&mut self, cutoff_hz: f32, resonance: f32) {
        let q = if resonance.is_nan() {
            0.0
        } else {
            resonance.clamp(0.0, MAX_RESONANCE)
        };
        if cutoff_hz.is_nan() {
            return;
        }
        let k = 2.0 - 2.0 * f64::from(q);
        let max_hz = MAX_CUTOFF_RATIO * self.sample_rate;
        let fc = cutoff_hz.clamp(MIN_CUTOFF_HZ, max_hz.max(MIN_CUTOFF_HZ));
        let g = (std::f64::consts::PI * f64::from(fc) / f64::from(self.sample_rate)).tan();
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        self.a1 = a1 as f32;
        self.a2 = a2 as f32;
        self.a3 = (g * a2) as f32;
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

    /// Takes `other`'s coefficients, mode and drive and keeps the own state:
    /// the second channel of a pair, without working them out twice.
    #[inline]
    pub fn follow(&mut self, other: &Self) {
        self.mode = other.mode;
        self.drive = other.drive;
        self.k = other.k;
        self.a1 = other.a1;
        self.a2 = other.a2;
        self.a3 = other.a3;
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

/// Inputs of [`magnitude`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MagnitudeQuery {
    pub mode: FilterMode,
    pub cutoff_hz: f32,
    pub resonance: f32,
    /// The frequency to evaluate the response at.
    pub freq_hz: f32,
    pub sample_rate: f32,
}

/// Cutoff used for a NaN cutoff in [`magnitude`] (the [`Svf::new`] default).
const DEFAULT_CUTOFF_HZ: f32 = 1000.0;
/// Lowest and highest frequency of [`response_db`].
const RESPONSE_MIN_HZ: f32 = 20.0;
const RESPONSE_MAX_HZ: f32 = 20_000.0;
/// Floor of [`response_db`], for silent notches.
const RESPONSE_FLOOR_DB: f32 = -120.0;

fn usable_rate(sr: f64) -> bool {
    sr.is_finite() && sr > 0.0
}

/// Linear gain of the filter at `freq_hz`, from the analytic response of the
/// same prewarped `g` and `k` as [`Svf::set`] (same clamps). Drive is ignored.
/// A NaN cutoff counts as 1 kHz, a NaN resonance as 0; a NaN frequency or an
/// unusable sample rate gives 0. For display only: it calls `tan`.
#[must_use]
pub fn magnitude(q: MagnitudeQuery) -> f32 {
    let sr = f64::from(q.sample_rate);
    if q.freq_hz.is_nan() || !usable_rate(sr) {
        return 0.0;
    }
    let res = if q.resonance.is_nan() {
        0.0
    } else {
        q.resonance.clamp(0.0, MAX_RESONANCE)
    };
    let k = 2.0 - 2.0 * f64::from(res);
    let cutoff = if q.cutoff_hz.is_nan() {
        DEFAULT_CUTOFF_HZ
    } else {
        q.cutoff_hz
    };
    let max_hz = (MAX_CUTOFF_RATIO * q.sample_rate).max(MIN_CUTOFF_HZ);
    let fc = f64::from(cutoff.clamp(MIN_CUTOFF_HZ, max_hz));
    let g = (std::f64::consts::PI * fc / sr).tan();
    let f = f64::from(q.freq_hz).clamp(0.0, 0.4999 * sr);
    // Bilinear transform: the digital response at `f` is the analog one at x.
    let x = (std::f64::consts::PI * f / sr).tan() / g;
    let den = ((1.0 - x * x).powi(2) + (k * x).powi(2)).sqrt();
    let num = match q.mode {
        FilterMode::LowPass => 1.0,
        FilterMode::BandPass => k * x,
        FilterMode::HighPass => x * x,
        FilterMode::Notch => (1.0 - x * x).abs(),
    };
    let m = (num / den) as f32;
    if m.is_finite() { m } else { 0.0 }
}

/// Fills `out` with the response in dB at log-spaced frequencies from 20 Hz
/// to the lower of 20 kHz and 0.49 times the sample rate. `base.freq_hz` is
/// ignored. Values are floored at -120 dB.
pub fn response_db(base: MagnitudeQuery, out: &mut [f32]) {
    let hi = RESPONSE_MAX_HZ
        .min(MAX_CUTOFF_RATIO * base.sample_rate)
        .max(RESPONSE_MIN_HZ);
    let last = out.len().saturating_sub(1).max(1) as f32;
    for (i, o) in out.iter_mut().enumerate() {
        let freq_hz = RESPONSE_MIN_HZ * (hi / RESPONSE_MIN_HZ).powf(i as f32 / last);
        let m = magnitude(MagnitudeQuery { freq_hz, ..base });
        *o = (20.0 * m.max(1e-9).log10()).max(RESPONSE_FLOOR_DB);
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
        b.set(f32::NAN, 0.9); // a different resonance must be ignored too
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

    fn query(mode: FilterMode, fc: f32, q: f32, freq: f32) -> MagnitudeQuery {
        MagnitudeQuery {
            mode,
            cutoff_hz: fc,
            resonance: q,
            freq_hz: freq,
            sample_rate: 48_000.0,
        }
    }

    fn db(m: f32) -> f32 {
        20.0 * m.log10()
    }

    #[test]
    fn magnitude_lp_butterworth_minus_3db_at_cutoff() {
        for fc in [100.0, 1000.0, 10_000.0] {
            let m = magnitude(query(FilterMode::LowPass, fc, BUTTERWORTH_Q, fc));
            assert!((db(m) + 3.01).abs() < 0.05, "{fc}: {}", db(m));
        }
    }

    #[test]
    fn magnitude_bp_unity_at_cutoff() {
        for q in [0.0, 0.3, 0.7, 0.98] {
            let m = magnitude(query(FilterMode::BandPass, 2000.0, q, 2000.0));
            assert!(db(m).abs() < 0.01, "q {q}: {}", db(m));
        }
    }

    #[test]
    fn magnitude_notch_and_highpass_relations() {
        let at = |mode, f| magnitude(query(mode, 2000.0, 0.4, f));
        assert!(at(FilterMode::Notch, 2000.0) < 1e-4);
        assert!((at(FilterMode::Notch, 20.0) - 1.0).abs() < 0.01);
        assert!((at(FilterMode::HighPass, 20_000.0) - 1.0).abs() < 0.2);
        assert!(at(FilterMode::HighPass, 20.0) < 1e-3);
        // Low-pass and high-pass at the cutoff are both 1/k.
        let k = 2.0 - 0.8;
        assert!((at(FilterMode::HighPass, 2000.0) - 1.0 / k).abs() < 1e-4);
    }

    #[test]
    fn magnitude_matches_measured_all_modes() {
        let sr = 48_000.0;
        for mode in FilterMode::ALL {
            for freq in [200.0, 1000.0, 1800.0, 3000.0, 8000.0] {
                let mut f = filter(sr, mode, 2000.0, 0.4);
                let measured = gain_db(&mut f, sr, freq, 0.5);
                let formula = db(magnitude(query(mode, 2000.0, 0.4, freq)));
                assert!(
                    (measured - f64::from(formula)).abs() < 0.2,
                    "{mode:?} at {freq}: measured {measured}, formula {formula}"
                );
            }
        }
    }

    #[test]
    fn magnitude_clamps_cutoff_and_resonance_like_set() {
        let m = |fc, q| magnitude(query(FilterMode::LowPass, fc, q, 500.0));
        assert_eq!(m(1.0, 0.5), m(MIN_CUTOFF_HZ, 0.5));
        assert_eq!(m(1e9, 0.5), m(MAX_CUTOFF_RATIO * 48_000.0, 0.5));
        assert_eq!(m(1000.0, 5.0), m(1000.0, MAX_RESONANCE));
        assert_eq!(m(1000.0, -1.0), m(1000.0, 0.0));
        assert_eq!(m(1000.0, f32::NAN), m(1000.0, 0.0));
    }

    #[test]
    fn magnitude_never_nan_for_nan_inputs() {
        let nan = f32::NAN;
        for mode in FilterMode::ALL {
            for v in [nan, f32::INFINITY, -1.0, 0.0] {
                let qs = [
                    query(mode, v, 0.5, 1000.0),
                    query(mode, 1000.0, v, 1000.0),
                    query(mode, 1000.0, 0.5, v),
                    MagnitudeQuery {
                        sample_rate: v,
                        ..query(mode, 1000.0, 0.5, 1000.0)
                    },
                ];
                for q in qs {
                    assert!(magnitude(q).is_finite(), "{q:?}");
                }
            }
        }
        let mut out = [0.0; 8];
        response_db(query(FilterMode::Notch, nan, nan, nan), &mut out);
        assert!(out.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn response_db_spans_the_audible_range() {
        let mut out = [0.0; 64];
        response_db(query(FilterMode::LowPass, 1000.0, 0.0, 0.0), &mut out);
        assert!(out[0].abs() < 0.1, "flat at 20 Hz");
        assert!(out[63] < -30.0, "steep at 20 kHz");
        response_db(query(FilterMode::LowPass, 1000.0, 0.0, 0.0), &mut []);
    }
}
