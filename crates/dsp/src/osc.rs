//! Oscillators (PLAN.md 3.3): table sine, PolyBLEP saw and pulse, naive
//! triangle, and the [`SineOsc`] used by simple test signals.
//!
//! Every waveform starts at a rising zero crossing at phase 0, so a voice that
//! resets its phase on a fresh note starts without a step. The exception is a
//! pulse narrower or wider than 0.5: with its DC removed it starts at `1 - 2*pw`
//! (the attack envelope still starts from 0, so there is no step at the output).

use std::sync::LazyLock;

const TABLE_SIZE: usize = 2048;

/// Narrowest and widest pulse width. A 2% pulse is already very thin. The two
/// edges are at least one sample apart only up to about `0.02 * sample_rate`
/// (960 Hz at 48 kHz); above that PolyBLEP corrections overlap and a narrow
/// pulse is only approximately band-limited.
pub const PW_MIN: f32 = 0.02;
pub const PW_MAX: f32 = 0.98;

/// Highest frequency, as a fraction of the sample rate. Keeps `dt < 0.5`, which
/// PolyBLEP assumes.
pub(crate) const MAX_FREQ_RATIO: f64 = 0.45;

/// One sine cycle plus a guard point, so interpolation never wraps.
static SINE_TABLE: LazyLock<[f32; TABLE_SIZE + 1]> = LazyLock::new(|| {
    let mut t = [0.0; TABLE_SIZE + 1];
    for (i, v) in t.iter_mut().enumerate() {
        *v = (i as f64 / TABLE_SIZE as f64 * std::f64::consts::TAU).sin() as f32;
    }
    t
});

/// Linear-interpolated table sine for a phase in `0..1`.
#[inline]
pub(crate) fn table_sine(phase: f64) -> f32 {
    let pos = phase * TABLE_SIZE as f64;
    let i = (pos as usize).min(TABLE_SIZE - 1);
    let frac = (pos - i as f64) as f32;
    let t = &*SINE_TABLE;
    t[i] + (t[i + 1] - t[i]) * frac
}

/// Two-sample polynomial band-limited step residual for a discontinuity at
/// phase 0 (Valimaki and Huovilainen). `t` is the phase in `0..1` and `dt` the
/// phase increment, `0 < dt < 0.5`.
#[inline]
fn poly_blep(t: f64, dt: f64) -> f64 {
    if t < dt {
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

#[inline]
fn wrap01(x: f64) -> f64 {
    if x >= 1.0 { x - 1.0 } else { x }
}

/// Oscillator waveform. Discrete: switching takes effect on the next sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Waveform {
    #[default]
    Sine,
    /// Naive in v1: its harmonics fall off as 1/n^2, so aliasing is low.
    Triangle,
    /// PolyBLEP.
    Saw,
    /// PolyBLEP pulse with variable width; 0.5 is a square.
    Square,
}

impl Waveform {
    pub const ALL: [Self; 4] = [Self::Sine, Self::Triangle, Self::Saw, Self::Square];

    /// The waveform at `index` in [`Self::ALL`], used by `SetParam` values.
    #[must_use]
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    #[must_use]
    pub fn index(self) -> usize {
        self as usize
    }
}

/// A band-limited (where it matters) oscillator with an `f64` phase.
#[derive(Debug, Clone)]
pub struct Osc {
    // The unison bank plays in this oscillator's place, from the same settings.
    pub(crate) phase: f64, // 0..1
    pub(crate) inc: f64,
    sample_rate: f64,
    pub(crate) wave: Waveform,
    pub(crate) pulse_width: f64,
}

impl Osc {
    /// Builds the shared sine table on first use, so the audio thread never does.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        LazyLock::force(&SINE_TABLE);
        Self {
            phase: 0.0,
            inc: 0.0,
            sample_rate: f64::from(sample_rate),
            wave: Waveform::Sine,
            pulse_width: 0.5,
        }
    }

    pub fn set_wave(&mut self, wave: Waveform) {
        self.wave = wave;
    }

    #[must_use]
    pub fn wave(&self) -> Waveform {
        self.wave
    }

    /// Clamped to [`PW_MIN`]..=[`PW_MAX`]; NaN means a square.
    pub fn set_pulse_width(&mut self, pw: f32) {
        let pw = if pw.is_nan() {
            0.5
        } else {
            pw.clamp(PW_MIN, PW_MAX)
        };
        self.pulse_width = f64::from(pw);
    }

    /// Sets the frequency, clamped to `0..0.45 * sample_rate` (NaN is 0). The
    /// phase is kept, so frequency changes are continuous.
    pub fn set_freq(&mut self, hz: f32) {
        let hz = f64::from(hz);
        let hz = if hz.is_nan() {
            0.0
        } else {
            hz.clamp(0.0, MAX_FREQ_RATIO * self.sample_rate)
        };
        self.inc = hz / self.sample_rate;
    }

    /// The (clamped) frequency in Hz.
    #[must_use]
    pub fn freq(&self) -> f32 {
        (self.inc * self.sample_rate) as f32
    }

    pub fn reset_phase(&mut self) {
        self.phase = 0.0;
    }

    /// [`Self::next_sample`] with the frequency multiplied by `bend` for this
    /// sample only (clamped like [`Self::set_freq`]; negative and NaN count
    /// as 0).
    #[inline]
    pub fn next_bent(&mut self, bend: f32) -> f32 {
        let inc = self.inc;
        self.inc = (inc * f64::from(bend.max(0.0))).min(MAX_FREQ_RATIO);
        let out = self.next_sample();
        self.inc = inc;
        out
    }

    #[inline]
    pub fn next_sample(&mut self) -> f32 {
        let t = self.phase;
        let dt = self.inc;
        let out = match self.wave {
            Waveform::Sine => table_sine(t),
            Waveform::Triangle => {
                let x = if t < 0.25 {
                    4.0 * t
                } else if t < 0.75 {
                    2.0 - 4.0 * t
                } else {
                    4.0 * t - 4.0
                };
                x as f32
            }
            Waveform::Saw => {
                // Shifted half a cycle so the ramp crosses zero at phase 0 and
                // jumps from +1 to -1 at phase 0.5.
                let s = wrap01(t + 0.5);
                (2.0 * s - 1.0 - poly_blep(s, dt)) as f32
            }
            Waveform::Square => {
                let pw = self.pulse_width;
                let naive = if t < pw { 1.0 } else { -1.0 };
                let edges = poly_blep(t, dt) - poly_blep(wrap01(t + 1.0 - pw), dt);
                // Remove the DC a non-square pulse carries (as an AC-coupled
                // analog output would). The peak is then `2 - 2 * min(pw, 1 - pw)`
                // (1.96 at pw 0.02), so a narrow pulse is quiet in RMS terms but
                // not lower in peak: it leaves no extra headroom.
                (naive + edges - (2.0 * pw - 1.0)) as f32
            }
        };
        self.phase = wrap01(self.phase + self.inc);
        out
    }
}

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

    /// Sets the frequency, clamped to `0..0.45 * sample_rate`; NaN means 0.
    /// Phase is kept, so frequency changes are continuous.
    pub fn set_freq(&mut self, hz: f32) {
        let hz = if hz.is_nan() {
            0.0
        } else {
            f64::from(hz).clamp(0.0, MAX_FREQ_RATIO * self.sample_rate)
        };
        self.inc = hz / self.sample_rate;
    }

    pub fn reset_phase(&mut self) {
        self.phase = 0.0;
    }

    #[inline]
    pub fn next_sample(&mut self) -> f32 {
        let out = table_sine(self.phase);
        self.phase = wrap01(self.phase + self.inc);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn osc(wave: Waveform, hz: f32, sr: f32) -> Osc {
        let mut o = Osc::new(sr);
        o.set_wave(wave);
        o.set_freq(hz);
        o
    }

    fn rising_crossings(o: &mut Osc, n: usize) -> usize {
        let mut prev = o.next_sample();
        let mut count = 0;
        for _ in 0..n {
            let s = o.next_sample();
            if prev < 0.0 && s >= 0.0 {
                count += 1;
            }
            prev = s;
        }
        count
    }

    #[test]
    fn a_bent_sample_scales_that_step_only_and_stays_in_range() {
        let mut osc = Osc::new(48_000.0);
        osc.set_freq(1000.0);
        for bend in [1.0, 2.0, -3.0, f32::NAN, 1e9] {
            let before = osc.phase;
            osc.next_bent(bend);
            let step = (osc.phase - before).rem_euclid(1.0);
            let want = (1000.0 / 48_000.0 * f64::from(bend.max(0.0))).min(MAX_FREQ_RATIO);
            assert!((step - want).abs() < 1e-12, "{bend}: {step}");
            assert!((osc.freq() - 1000.0).abs() < 1e-3);
        }
    }

    #[test]
    fn sine_matches_sin_closely() {
        let sr = 48_000.0;
        let mut o = SineOsc::new(sr);
        o.set_freq(1000.0);
        let mut w = osc(Waveform::Sine, 1000.0, sr);
        for n in 0..4800 {
            let expected = (std::f64::consts::TAU * 1000.0 * f64::from(n) / f64::from(sr)).sin();
            let a = f64::from(o.next_sample());
            let b = f64::from(w.next_sample());
            assert!((a - expected).abs() < 1e-5, "sample {n}: {a} vs {expected}");
            assert_eq!(a, b, "Osc sine is the same table");
        }
    }

    #[test]
    fn every_waveform_has_the_right_frequency_by_zero_crossings() {
        for sr in [44_100.0f32, 48_000.0] {
            for wave in Waveform::ALL {
                for hz in [55.0f32, 440.0, 1234.5, 5000.0] {
                    let mut o = osc(wave, hz, sr);
                    let got = rising_crossings(&mut o, sr as usize);
                    let want = hz.round() as usize;
                    assert!(
                        got.abs_diff(want) <= 1,
                        "{wave:?} {hz} Hz at {sr}: {got} crossings in 1 s"
                    );
                }
            }
        }
    }

    #[test]
    fn narrow_pulses_have_the_right_frequency_and_no_dc() {
        let sr = 48_000.0;
        for pw in [PW_MIN, 0.1, 0.3, 0.7, PW_MAX] {
            let mut o = osc(Waveform::Square, 200.0, sr);
            o.set_pulse_width(pw);
            // Exactly 200 cycles: the mean is the DC offset.
            let n = 48_000;
            let mean = (0..n).map(|_| f64::from(o.next_sample())).sum::<f64>() / f64::from(n);
            assert!(mean.abs() < 1e-3, "pw {pw}: dc {mean}");
        }
    }

    #[test]
    fn pulse_peak_stays_within_two_over_the_pw_range() {
        let sr = 48_000.0;
        for pw in [PW_MIN, 0.1, 0.3, 0.5, 0.7, 0.9, PW_MAX] {
            let mut o = osc(Waveform::Square, 100.0, sr);
            o.set_pulse_width(pw);
            let peak = (0..48_000)
                .map(|_| o.next_sample().abs())
                .fold(0.0f32, f32::max);
            let want = 2.0 - 2.0 * pw.min(1.0 - pw);
            assert!(peak <= want + 0.05, "pw {pw}: peak {peak} > {want}");
            assert!(peak > want - 0.05, "pw {pw}: peak {peak} < {want}");
        }
    }

    #[test]
    fn waveforms_start_at_zero_and_stay_in_range() {
        let sr = 48_000.0;
        for wave in Waveform::ALL {
            let mut o = osc(wave, 100.0, sr);
            let first = o.next_sample();
            assert!(first.abs() < 0.02, "{wave:?} starts at {first}");
            let second = o.next_sample();
            assert!(second > first, "{wave:?} starts rising");
            for _ in 0..48_000 {
                let s = o.next_sample();
                // PolyBLEP overshoots very slightly; a pulse without DC can
                // swing to 2 - 2*pw, which is 1 for a square.
                assert!(s.abs() <= 1.0 + 1e-6, "{wave:?}: {s}");
            }
        }
    }

    #[test]
    fn shapes_match_the_ideal_waveforms_away_from_the_edges() {
        // 100 Hz at 48 kHz: 480 samples per cycle. PolyBLEP only touches the
        // sample on each side of an edge.
        let sr = 48_000.0;
        let n = 480;
        for wave in [Waveform::Saw, Waveform::Triangle, Waveform::Square] {
            let mut o = osc(wave, 100.0, sr);
            for i in 0..2 * n {
                let t = (i % n) as f64 / n as f64;
                let ideal = match wave {
                    Waveform::Saw => 2.0 * wrap01(t + 0.5) - 1.0,
                    Waveform::Triangle => {
                        if t < 0.25 {
                            4.0 * t
                        } else if t < 0.75 {
                            2.0 - 4.0 * t
                        } else {
                            4.0 * t - 4.0
                        }
                    }
                    _ => {
                        if t < 0.5 {
                            1.0
                        } else {
                            -1.0
                        }
                    }
                };
                let got = f64::from(o.next_sample());
                let near_edge = [0.0, 0.5, 1.0]
                    .iter()
                    .any(|e| (t - e).abs() * n as f64 <= 1.01);
                if !near_edge {
                    assert!(
                        (got - ideal).abs() < 1e-4,
                        "{wave:?} sample {i}: {got} vs {ideal}"
                    );
                }
            }
        }
    }

    #[test]
    fn duty_cycle_follows_the_pulse_width() {
        let sr = 48_000.0;
        for pw in [0.1f32, 0.25, 0.5, 0.8] {
            let mut o = osc(Waveform::Square, 200.0, sr);
            o.set_pulse_width(pw);
            let n = 48_000;
            // With the DC removed the levels are 1 - dc and -1 - dc, so the
            // midpoint between them is -dc.
            let dc = 2.0 * pw - 1.0;
            let high = (0..n).filter(|_| o.next_sample() > -dc).count();
            let duty = high as f32 / n as f32;
            assert!((duty - pw).abs() < 0.005, "pw {pw}: duty {duty}");
        }
    }

    #[test]
    fn sine_osc_nan_frequency_is_silent_and_recovers() {
        let mut s = SineOsc::new(48_000.0);
        s.set_freq(f32::NAN);
        for _ in 0..10 {
            assert!(s.next_sample().is_finite());
        }
        s.set_freq(440.0);
        let peak = (0..480).map(|_| s.next_sample().abs()).fold(0.0, f32::max);
        assert!(peak > 0.9, "oscillator recovered after NaN, peak {peak}");
    }

    #[test]
    fn narrow_pulse_starts_at_its_dc_offset() {
        let mut o = osc(Waveform::Square, 100.0, 48_000.0);
        o.set_pulse_width(0.1);
        assert!(
            (o.next_sample() - 0.8).abs() < 1e-6,
            "1 - 2 * pw, as documented"
        );
    }

    #[test]
    fn pulse_width_and_frequency_are_clamped() {
        let mut o = Osc::new(48_000.0);
        o.set_pulse_width(0.0);
        assert_eq!(o.pulse_width, f64::from(PW_MIN));
        o.set_pulse_width(5.0);
        assert_eq!(o.pulse_width, f64::from(PW_MAX));
        o.set_pulse_width(f32::NAN);
        assert_eq!(o.pulse_width, 0.5);
        o.set_freq(1.0e6);
        assert!((o.inc - 0.45).abs() < 1e-12);
        assert!((o.freq() - 21_600.0).abs() < 1e-2);
        o.set_freq(f32::NAN);
        assert_eq!(o.inc, 0.0);
        o.set_freq(-3.0);
        assert_eq!(o.inc, 0.0);

        let mut s = SineOsc::new(48_000.0);
        s.set_freq(1.0e6);
        assert!((s.inc - 0.45).abs() < 1e-12);
        s.set_freq(-5.0);
        assert_eq!(s.inc, 0.0);
    }

    #[test]
    fn waveform_index_round_trip() {
        for (i, w) in Waveform::ALL.iter().enumerate() {
            assert_eq!(Waveform::from_index(i), Some(*w));
            assert_eq!(w.index(), i);
        }
        assert_eq!(Waveform::from_index(4), None);
    }

    /// Energy outside the harmonics of `f0` (aliases and noise) relative to the
    /// total, by a plain DFT. With `f0` on an exact bin and a whole number of
    /// cycles in the window, harmonics land on bins `k * f0_bin` and every
    /// other bin holds only aliased energy.
    fn alias_ratio(samples: &[f32], f0_bin: usize) -> f64 {
        let n = samples.len();
        let (mut harmonic, mut alias) = (0.0f64, 0.0f64);
        for k in 1..n / 2 {
            let w = std::f64::consts::TAU * k as f64 / n as f64;
            let (step_s, step_c) = w.sin_cos();
            let (mut s, mut c) = (0.0f64, 1.0f64); // rotating phasor: no sin_cos per sample
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for &x in samples {
                re += f64::from(x) * c;
                im -= f64::from(x) * s;
                (s, c) = (s * step_c + c * step_s, c * step_c - s * step_s);
            }
            let p = re * re + im * im;
            if k % f0_bin == 0 {
                harmonic += p;
            } else {
                alias += p;
            }
        }
        alias / (harmonic + alias)
    }

    #[test]
    fn polyblep_cuts_aliasing() {
        // 4096-point window at 48 kHz; bin 197 is about 2.3 kHz, so harmonics
        // above number 10 fold back between them. Measured: about -28 dB with
        // PolyBLEP and -12 to -14 dB naive.
        let n = 4096;
        let sr = 48_000.0f32;
        let f0_bin = 197;
        let hz = f0_bin as f32 * sr / n as f32;
        for wave in [Waveform::Saw, Waveform::Square] {
            let mut o = osc(wave, hz, sr);
            let blep: Vec<f32> = (0..n).map(|_| o.next_sample()).collect();
            // The naive waveform, for comparison.
            let mut phase = 0.0f64;
            let inc = f64::from(hz) / f64::from(sr);
            let naive: Vec<f32> = (0..n)
                .map(|_| {
                    let v = match wave {
                        Waveform::Saw => 2.0 * wrap01(phase + 0.5) - 1.0,
                        _ => {
                            if phase < 0.5 {
                                1.0
                            } else {
                                -1.0
                            }
                        }
                    };
                    phase = wrap01(phase + inc);
                    v as f32
                })
                .collect();
            let (b, nv) = (alias_ratio(&blep, f0_bin), alias_ratio(&naive, f0_bin));
            let (b_db, nv_db) = (10.0 * b.log10(), 10.0 * nv.log10());
            assert!(
                b_db < -25.0 && b_db < nv_db - 12.0,
                "{wave:?}: alias energy {b_db:.1} dB with PolyBLEP vs {nv_db:.1} dB naive"
            );
        }
    }
}
