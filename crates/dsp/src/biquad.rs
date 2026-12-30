//! RBJ cookbook biquads with f64 coefficients and state (EQ bands, HP/LP).

mod cascade;

pub use cascade::process_cascade;

use core::f64::consts::TAU;

const MIN_FREQ_HZ: f32 = 10.0;
const MAX_FREQ_RATIO: f32 = 0.49;
const MIN_Q: f32 = 0.1;
const MAX_Q: f32 = 20.0;
const MAX_GAIN_DB: f32 = 36.0;
const DENORMAL_FLOOR: f64 = 1e-30;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BiquadKind {
    LowPass,
    HighPass,
    Peaking { gain_db: f32 },
    LowShelf { gain_db: f32 },
    HighShelf { gain_db: f32 },
}

impl BiquadKind {
    /// The gain in dB clamped to +-36 dB (NaN gives 0 dB); 0 for the pass
    /// filters, which have none.
    fn clamped_gain_db(self) -> f64 {
        match self {
            Self::LowPass | Self::HighPass => 0.0,
            Self::Peaking { gain_db }
            | Self::LowShelf { gain_db }
            | Self::HighShelf { gain_db } => {
                if gain_db.is_nan() {
                    0.0
                } else {
                    f64::from(gain_db.clamp(-MAX_GAIN_DB, MAX_GAIN_DB))
                }
            }
        }
    }
}

/// What a design is for: the sample rate, the centre or corner frequency and
/// the quality factor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Band {
    pub sample_rate: f32,
    pub freq_hz: f32,
    pub q: f32,
}

/// A frequency to measure the response at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Probe {
    pub sample_rate: f32,
    pub freq_hz: f32,
}

/// The cookbook intermediates of one design: `cos(w0)`, `alpha` and the
/// clamped gain.
#[derive(Debug, Clone, Copy)]
struct Warp {
    gain_db: f64,
    cos: f64,
    alpha: f64,
}

/// Normalised coefficients (`a0 == 1`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiquadCoeffs {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

/// Unnormalised `[b0, b1, b2, a0, a1, a2]`.
type Raw = [f64; 6];

impl BiquadCoeffs {
    pub const IDENTITY: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    /// RBJ cookbook design. `freq_hz` is clamped to `[10 Hz, 0.49 * sr]`, `q` to
    /// `[0.1, 20]` and the gain to +-36 dB. NaN freq gives 1000 Hz, NaN q gives
    /// 0.7071 and NaN gain gives 0 dB.
    #[must_use]
    pub fn design(kind: BiquadKind, band: Band) -> Self {
        let Band {
            sample_rate,
            freq_hz,
            q,
        } = band;
        let max_hz = (sample_rate * MAX_FREQ_RATIO).max(MIN_FREQ_HZ);
        let freq = if freq_hz.is_nan() { 1000.0 } else { freq_hz };
        let q = if q.is_nan() {
            std::f32::consts::FRAC_1_SQRT_2
        } else {
            q
        };
        let w0 = TAU * f64::from(freq.clamp(MIN_FREQ_HZ, max_hz)) / f64::from(sample_rate);
        let alpha = w0.sin() / (2.0 * f64::from(q.clamp(MIN_Q, MAX_Q)));
        let warp = Warp {
            gain_db: kind.clamped_gain_db(),
            cos: w0.cos(),
            alpha,
        };
        normalise(raw(kind, warp))
    }

    /// `|H(e^jw)|` at `freq_hz`, for tests and UI curves.
    #[must_use]
    pub fn magnitude_at(&self, probe: Probe) -> f64 {
        let Probe {
            sample_rate,
            freq_hz,
        } = probe;
        let w = TAU * f64::from(freq_hz) / f64::from(sample_rate);
        let (c1, s1) = (w.cos(), w.sin());
        let (c2, s2) = ((2.0 * w).cos(), (2.0 * w).sin());
        let num = (
            self.b0 + self.b1 * c1 + self.b2 * c2,
            -(self.b1 * s1 + self.b2 * s2),
        );
        let den = (
            1.0 + self.a1 * c1 + self.a2 * c2,
            -(self.a1 * s1 + self.a2 * s2),
        );
        (num.0.hypot(num.1)) / den.0.hypot(den.1)
    }
}

fn raw(kind: BiquadKind, warp: Warp) -> Raw {
    let Warp {
        gain_db,
        cos,
        alpha,
    } = warp;
    match kind {
        BiquadKind::LowPass => {
            let b = (1.0 - cos) / 2.0;
            [b, 1.0 - cos, b, 1.0 + alpha, -2.0 * cos, 1.0 - alpha]
        }
        BiquadKind::HighPass => {
            let b = (1.0 + cos) / 2.0;
            [b, -(1.0 + cos), b, 1.0 + alpha, -2.0 * cos, 1.0 - alpha]
        }
        BiquadKind::Peaking { .. } => {
            let a = 10f64.powf(gain_db / 40.0);
            [
                1.0 + alpha * a,
                -2.0 * cos,
                1.0 - alpha * a,
                1.0 + alpha / a,
                -2.0 * cos,
                1.0 - alpha / a,
            ]
        }
        BiquadKind::LowShelf { .. } => low_shelf(warp),
        BiquadKind::HighShelf { .. } => high_shelf(warp),
    }
}

fn low_shelf(warp: Warp) -> Raw {
    let Warp {
        gain_db,
        cos,
        alpha,
    } = warp;
    let a = 10f64.powf(gain_db / 40.0);
    let t = 2.0 * a.sqrt() * alpha;
    [
        a * ((a + 1.0) - (a - 1.0) * cos + t),
        2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
        a * ((a + 1.0) - (a - 1.0) * cos - t),
        (a + 1.0) + (a - 1.0) * cos + t,
        -2.0 * ((a - 1.0) + (a + 1.0) * cos),
        (a + 1.0) + (a - 1.0) * cos - t,
    ]
}

/// The high shelf is the low shelf mirrored in frequency: `cos` flips sign and
/// the odd (first-order) coefficients change sign.
fn high_shelf(warp: Warp) -> Raw {
    let mut r = low_shelf(Warp {
        cos: -warp.cos,
        ..warp
    });
    r[1] = -r[1];
    r[4] = -r[4];
    r
}

fn normalise(r: Raw) -> BiquadCoeffs {
    let a0 = r[3];
    BiquadCoeffs {
        b0: r[0] / a0,
        b1: r[1] / a0,
        b2: r[2] / a0,
        a1: r[4] / a0,
        a2: r[5] / a0,
    }
}

/// Transposed direct form II with f64 state. One channel.
#[derive(Debug, Clone)]
pub struct Biquad {
    c: BiquadCoeffs,
    z1: f64,
    z2: f64,
}

impl Biquad {
    #[must_use]
    pub fn new(c: BiquadCoeffs) -> Self {
        Self {
            c,
            z1: 0.0,
            z2: 0.0,
        }
    }

    /// Swaps the coefficients and keeps the state.
    pub fn set_coeffs(&mut self, c: BiquadCoeffs) {
        self.c = c;
    }

    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    /// A non-finite input resets the state and returns 0.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        if !x.is_finite() {
            self.reset();
            return 0.0;
        }
        let x = f64::from(x);
        let c = &self.c;
        let y = c.b0 * x + self.z1;
        self.z1 = flush(c.b1 * x - c.a1 * y + self.z2);
        self.z2 = flush(c.b2 * x - c.a2 * y);
        y as f32
    }
}

/// The same filter for the left and the right channel, bit for bit two
/// [`Biquad`]s with one set of coefficients. Side by side they cost little more
/// than one: a processor computes both at once.
#[derive(Debug, Clone)]
pub struct StereoBiquad {
    c: BiquadCoeffs,
    z1: [f64; 2],
    z2: [f64; 2],
}

impl StereoBiquad {
    #[must_use]
    pub const fn new(c: BiquadCoeffs) -> Self {
        Self {
            c,
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    /// Swaps the coefficients and keeps the state.
    pub fn set_coeffs(&mut self, c: BiquadCoeffs) {
        self.c = c;
    }

    pub fn reset(&mut self) {
        self.z1 = [0.0; 2];
        self.z2 = [0.0; 2];
    }

    /// The next sample of each channel. Both must be finite.
    #[inline]
    #[must_use]
    pub fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        let mut run = [x];
        self.process_run(&mut run);
        run[0]
    }

    /// As [`StereoBiquad::process`] for any input: a channel that is not finite
    /// resets its state and returns 0, as [`Biquad::process`] does.
    #[inline]
    #[must_use]
    pub fn process_any(&mut self, mut x: [f32; 2]) -> [f32; 2] {
        if !(x[0].is_finite() && x[1].is_finite()) {
            self.silence_bad(&mut x);
        }
        self.process(x)
    }

    #[cold]
    fn silence_bad(&mut self, x: &mut [f32; 2]) {
        for (ch, x) in x.iter_mut().enumerate().filter(|(_, x)| !x.is_finite()) {
            *x = 0.0;
            self.z1[ch] = 0.0;
            self.z2[ch] = 0.0;
        }
    }

    /// Filters a run of samples in place, all of them finite. One long run is
    /// faster than many short ones: the state stays in registers.
    #[inline]
    pub fn process_run(&mut self, run: &mut [[f32; 2]]) {
        let mut filter = self.clone();
        for v in run {
            *v = filter.step(v.map(f64::from)).map(|y| y as f32);
        }
        *self = filter;
    }

    /// One sample of each channel, both finite, rounded to what an `f32` holds.
    #[inline]
    fn step(&mut self, x: [f64; 2]) -> [f64; 2] {
        let c = &self.c;
        let y = [c.b0 * x[0] + self.z1[0], c.b0 * x[1] + self.z1[1]];
        self.z1 = [
            flush(c.b1 * x[0] - c.a1 * y[0] + self.z2[0]),
            flush(c.b1 * x[1] - c.a1 * y[1] + self.z2[1]),
        ];
        self.z2 = [
            flush(c.b2 * x[0] - c.a2 * y[0]),
            flush(c.b2 * x[1] - c.a2 * y[1]),
        ];
        y.map(|y| f64::from(y as f32))
    }
}

#[inline]
fn flush(z: f64) -> f64 {
    if z.abs() < DENORMAL_FLOOR { 0.0 } else { z }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    const BUTTERWORTH: f32 = std::f32::consts::FRAC_1_SQRT_2;

    fn db(x: f64) -> f64 {
        20.0 * x.log10()
    }

    fn mag_db(kind: BiquadKind, band: Band, at: Probe) -> f64 {
        db(BiquadCoeffs::design(kind, band).magnitude_at(at))
    }

    /// A band at `SR` with the Butterworth Q, unless stated otherwise.
    const fn band_at(freq_hz: f32) -> Band {
        Band {
            sample_rate: SR,
            freq_hz,
            q: BUTTERWORTH,
        }
    }

    const fn probe(freq_hz: f32) -> Probe {
        Probe {
            sample_rate: SR,
            freq_hz,
        }
    }

    #[test]
    fn corner_is_minus_3_db() {
        let lp = mag_db(BiquadKind::LowPass, band_at(1000.0), probe(1000.0));
        let hp = mag_db(BiquadKind::HighPass, band_at(1000.0), probe(1000.0));
        assert!(
            (lp + 3.01).abs() < 0.02 && (hp + 3.01).abs() < 0.02,
            "{lp} {hp}"
        );
    }

    #[test]
    fn lp_and_hp_pass_and_stop() {
        let lp = BiquadCoeffs::design(BiquadKind::LowPass, band_at(1000.0));
        let hp = BiquadCoeffs::design(BiquadKind::HighPass, band_at(1000.0));
        assert!(lp.magnitude_at(probe(20.0)) > 0.999 && lp.magnitude_at(probe(10_000.0)) < 0.02);
        assert!(hp.magnitude_at(probe(20_000.0)) > 0.99 && hp.magnitude_at(probe(50.0)) < 0.01);
    }

    #[test]
    fn peaking_gain_at_centre_equals_gain_db() {
        for g in [-12.0f32, -3.0, 2.0, 12.0] {
            let got = mag_db(
                BiquadKind::Peaking { gain_db: g },
                Band {
                    q: 1.0,
                    ..band_at(3000.0)
                },
                probe(3000.0),
            );
            assert!((got - f64::from(g)).abs() < 0.01, "{g}: {got}");
        }
    }

    #[test]
    fn shelves_reach_their_far_band_gains() {
        let lo = BiquadKind::LowShelf { gain_db: 9.0 };
        let hi = BiquadKind::HighShelf { gain_db: -9.0 };
        let got = [
            mag_db(lo, band_at(500.0), probe(20.0)),
            mag_db(lo, band_at(500.0), probe(15_000.0)),
            mag_db(hi, band_at(4000.0), probe(20_000.0)),
            mag_db(hi, band_at(4000.0), probe(50.0)),
        ];
        let want = [9.0, 0.0, -9.0, 0.0];
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < 0.1, "{got:?}");
        }
    }

    fn stable(c: &BiquadCoeffs) -> bool {
        // Triangle condition for a monic z^2 + a1 z + a2.
        c.a2.abs() < 1.0 && c.a1.abs() < 1.0 + c.a2
    }

    #[test]
    fn design_clamps_hostile_input_into_stable_coefficients() {
        let kinds = [
            BiquadKind::LowPass,
            BiquadKind::HighPass,
            BiquadKind::Peaking { gain_db: f32::NAN },
            BiquadKind::LowShelf { gain_db: 1e9 },
            BiquadKind::HighShelf { gain_db: -1e9 },
        ];
        let hostile = [f32::NAN, 0.0, -5.0, 1e9, f32::INFINITY];
        for kind in kinds {
            for f in hostile {
                for q in hostile {
                    let c = BiquadCoeffs::design(
                        kind,
                        Band {
                            sample_rate: SR,
                            freq_hz: f,
                            q,
                        },
                    );
                    let finite = [c.b0, c.b1, c.b2, c.a1, c.a2].iter().all(|x| x.is_finite());
                    assert!(finite && stable(&c), "{kind:?} {f} {q}: {c:?}");
                }
            }
        }
    }

    #[test]
    fn impulse_response_decays() {
        for kind in [BiquadKind::LowPass, BiquadKind::Peaking { gain_db: 12.0 }] {
            let mut b = Biquad::new(BiquadCoeffs::design(
                kind,
                Band {
                    q: 10.0,
                    ..band_at(200.0)
                },
            ));
            let mut out: Vec<f32> = (0..48_000)
                .map(|i| b.process(if i == 0 { 1.0 } else { 0.0 }))
                .collect();
            let tail = out.split_off(46_000);
            assert!(tail.iter().all(|x| x.abs() < 1e-6), "{kind:?}");
        }
    }

    #[test]
    fn process_flushes_denormals_and_survives_non_finite_input() {
        let mut b = Biquad::new(BiquadCoeffs::design(BiquadKind::LowPass, band_at(50.0)));
        b.process(1.0);
        for _ in 0..200_000 {
            b.process(0.0);
        }
        assert_eq!((b.z1, b.z2), (0.0, 0.0), "state decays to exact zero");
        b.process(1.0);
        assert_eq!(b.process(f32::NAN), 0.0);
        assert_eq!((b.z1, b.z2), (0.0, 0.0));
        assert_eq!(b.process(f32::INFINITY), 0.0);
    }

    /// `input` through the filters `before`, then `after` from sample `at` on.
    fn two_single_filters(
        input: &[[f32; 2]],
        [before, after]: [BiquadCoeffs; 2],
        at: usize,
    ) -> Vec<[f32; 2]> {
        let (first, rest) = input.split_at(at);
        let mut single = [Biquad::new(before), Biquad::new(before)];
        let mut run = |part: &[[f32; 2]], c| -> Vec<[f32; 2]> {
            single.iter_mut().for_each(|f| f.set_coeffs(c));
            let frame = |x: &[f32; 2]| [single[0].process(x[0]), single[1].process(x[1])];
            part.iter().map(frame).collect()
        };
        [run(first, before), run(rest, after)].concat()
    }

    /// Two channels in runs of any length, with a change of coefficients under
    /// way, are bit for bit two single filters.
    #[test]
    fn stereo_matches_two_single_filters() {
        let coeffs = [300.0, 2000.0].map(|freq_hz| {
            let band = Band {
                sample_rate: SR,
                freq_hz,
                q: 0.9,
            };
            BiquadCoeffs::design(BiquadKind::Peaking { gain_db: 9.0 }, band)
        });
        let input: Vec<[f32; 2]> = (0..1000)
            .map(|i| [(i as f32 * 0.05).sin(), (i as f32 * 0.31).cos() * 1e-3])
            .collect();
        let mut pair = StereoBiquad::new(coeffs[0]);
        let mut out = input.clone();
        let (first, rest) = out.split_at_mut(142);
        for run in first.chunks_mut(5) {
            pair.process_run(run);
        }
        pair.set_coeffs(coeffs[1]);
        for run in rest.chunks_mut(64) {
            pair.process_run(run);
        }
        let bits =
            |v: &[[f32; 2]]| -> Vec<u32> { v.as_flattened().iter().map(|x| x.to_bits()).collect() };
        assert_eq!(bits(&out), bits(&two_single_filters(&input, coeffs, 142)));
    }

    #[test]
    fn identity_passes_through_and_coeff_swap_keeps_state() {
        let mut b = Biquad::new(BiquadCoeffs::IDENTITY);
        assert_eq!(b.process(0.25), 0.25);
        let mut lp = Biquad::new(BiquadCoeffs::design(BiquadKind::LowPass, band_at(100.0)));
        lp.process(1.0);
        let z = lp.z1;
        lp.set_coeffs(BiquadCoeffs::IDENTITY);
        assert_eq!(lp.z1, z);
        lp.reset();
        assert_eq!(lp.process(0.5), 0.5);
    }

    #[test]
    fn zero_gain_cascade_is_identity() {
        let kinds = [
            BiquadKind::Peaking { gain_db: 0.0 },
            BiquadKind::LowShelf { gain_db: 0.0 },
            BiquadKind::HighShelf { gain_db: 0.0 },
            BiquadKind::Peaking { gain_db: 0.0 },
        ];
        let freqs = [120.0, 250.0, 6000.0, 1500.0];
        let mut stages: Vec<Biquad> = kinds
            .iter()
            .zip(freqs)
            .map(|(&k, f)| {
                Biquad::new(BiquadCoeffs::design(
                    k,
                    Band {
                        q: 0.9,
                        ..band_at(f)
                    },
                ))
            })
            .collect();
        let mut seed = 0x9E37_79B9u32;
        let (mut err, mut sig) = (0.0f64, 0.0f64);
        for _ in 0..(SR as usize * 10) {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let x = (seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * 0.5;
            let y = stages.iter_mut().fold(x, |v, s| s.process(v));
            assert!(y.is_finite());
            err += f64::from(y - x).powi(2);
            sig += f64::from(x).powi(2);
        }
        assert!(
            (err / sig).sqrt() < 1e-6,
            "relative error {}",
            (err / sig).sqrt()
        );
    }

    #[test]
    fn nyquist_is_never_reached() {
        let c = BiquadCoeffs::design(
            BiquadKind::HighPass,
            Band {
                sample_rate: 8000.0,
                freq_hz: 1e9,
                q: 1.0,
            },
        );
        let probe = Probe {
            sample_rate: 8000.0,
            freq_hz: 3900.0,
        };
        assert!(stable(&c) && c.magnitude_at(probe).is_finite());
    }
}
