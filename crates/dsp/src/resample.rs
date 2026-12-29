//! Sample rate conversion of a whole stereo buffer with a windowed sinc. For
//! sounds calculated once at one rate and played at another; it allocates, so
//! not for the audio thread.
//!
//! Made for device rates of 44.1 kHz and up. Going down further, the fixed
//! number of taps is too few to stop aliases as well, and the top of the band
//! is lost.

use std::f64::consts::PI;

/// Input frames that make one output frame.
const TAPS: usize = 32;
/// The cutoff, as a part of the lower Nyquist frequency. From 48 to 44.1 kHz
/// the rest is room for the filter to fall before anything folds back.
const CUTOFF: f64 = 0.89;
/// Shape of the Kaiser window.
const BETA: f64 = 5.0;
/// The most positions between two input frames that get their own taps.
const MAX_PHASES: u64 = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rates {
    pub from_hz: u32,
    pub to_hz: u32,
}

impl Rates {
    /// Whether there is nothing to convert, or no rate to convert to or from.
    fn is_trivial(self) -> bool {
        let none = self.from_hz.min(self.to_hz) == 0;
        none || self.from_hz == self.to_hz
    }
}

/// `x` at the other rate, with silence taken before and after it. Equal rates,
/// or a rate of zero, give `x` back as it is.
#[must_use]
pub fn resample(x: Vec<[f32; 2]>, rates: Rates) -> Vec<[f32; 2]> {
    if rates.is_trivial() {
        return x;
    }
    let (from, to) = (u64::from(rates.from_hz), u64::from(rates.to_hz));
    let table = Table::new(rates);
    let frames = (x.len() as u64 * to).div_ceil(from);
    (0..frames)
        .map(|n| {
            // whole numbers, so that the position never drifts
            let at = n * from;
            let phase = ((at % to) * table.phases + to / 2) / to;
            table.frame(&x, (at / to) as usize, phase as usize)
        })
        .collect()
}

/// The taps of every phase.
struct Table {
    phases: u64,
    /// `phases + 1` rows: rounding can reach the next input frame.
    taps: Vec<[f32; TAPS]>,
}

impl Table {
    fn new(rates: Rates) -> Self {
        let (from, to) = (u64::from(rates.from_hz), u64::from(rates.to_hz));
        let phases = (to / gcd(from, to)).min(MAX_PHASES);
        // cycles per input frame
        let cutoff = CUTOFF * 0.5 * from.min(to) as f64 / from as f64;
        let taps = (0..=phases)
            .map(|p| phase_taps(p as f64 / phases as f64, cutoff))
            .collect();
        Self { phases, taps }
    }

    /// The output frame that lies `phase` after input frame `at`.
    fn frame(&self, x: &[[f32; 2]], at: usize, phase: usize) -> [f32; 2] {
        let first = at as isize - (TAPS as isize / 2 - 1);
        let mut out = [0.0; 2];
        for (k, &tap) in self.taps[phase].iter().enumerate() {
            let i = first + k as isize;
            if let Some(v) = usize::try_from(i).ok().and_then(|i| x.get(i)) {
                out[0] += tap * v[0];
                out[1] += tap * v[1];
            }
        }
        out
    }
}

/// The taps for a position `frac` after an input frame, with unit gain at 0 Hz.
fn phase_taps(frac: f64, cutoff: f64) -> [f32; TAPS] {
    let half = TAPS as f64 / 2.0;
    let raw: [f64; TAPS] = std::array::from_fn(|k| {
        let t = k as f64 - (half - 1.0) - frac;
        let u = 2.0 * cutoff * t;
        let sinc = if u.abs() < 1e-9 {
            1.0
        } else {
            (PI * u).sin() / (PI * u)
        };
        let edge = (1.0 - (t / half).powi(2)).max(0.0);
        sinc * bessel_i0(BETA * edge.sqrt())
    });
    let sum: f64 = raw.iter().sum();
    raw.map(|v| (v / sum) as f32)
}

/// The modified Bessel function of order zero, from its series.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..32 {
        term *= (x / (2.0 * f64::from(k))).powi(2);
        sum += term;
    }
    sum
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    const FROM: u32 = 48_000;

    /// A tenth of a second of a sine at 48 kHz.
    fn sine(hz: f64) -> Vec<[f32; 2]> {
        (0..4800)
            .map(|i| {
                let v = (std::f64::consts::TAU * hz * f64::from(i) / f64::from(FROM)).sin();
                [v as f32, -v as f32]
            })
            .collect()
    }

    fn to(x: Vec<[f32; 2]>, to_hz: u32) -> Vec<[f32; 2]> {
        resample(
            x,
            Rates {
                from_hz: FROM,
                to_hz,
            },
        )
    }

    /// The level of the steady middle part against a full scale sine, dB.
    fn level_db(x: &[[f32; 2]]) -> f64 {
        let mid = &x[x.len() / 4..3 * x.len() / 4];
        let power: f64 = mid.iter().map(|v| f64::from(v[0]).powi(2)).sum();
        10.0 * (2.0 * power / mid.len() as f64).max(1e-20).log10()
    }

    #[test]
    fn the_same_rate_changes_nothing() {
        let x = sine(1234.0);
        assert_eq!(to(x.clone(), FROM), x);
        let zero = Rates {
            from_hz: FROM,
            to_hz: 0,
        };
        assert_eq!(resample(x.clone(), zero), x);
    }

    #[test]
    fn the_length_follows_the_rate() {
        for (rate, frames) in [(44_100, 4410), (96_000, 9600), (192_000, 19_200)] {
            assert_eq!(to(sine(100.0), rate).len(), frames, "{rate}");
        }
        assert!(to(Vec::new(), 44_100).is_empty());
    }

    #[test]
    fn flat_up_to_16_khz() {
        for rate in [44_100, 47_999, 88_200, 96_000, 192_000] {
            for hz in [50.0, 1000.0, 5000.0, 10_000.0, 13_000.0, 15_000.0, 16_000.0] {
                let got = level_db(&to(sine(hz), rate));
                assert!(got.abs() < 0.5, "{rate}: {got} dB at {hz} Hz");
            }
        }
    }

    #[test]
    fn a_sine_keeps_its_shape_and_time() {
        let out = to(sine(1000.0), 44_100);
        for (i, v) in out.iter().enumerate().skip(100).take(4000) {
            let want = (std::f64::consts::TAU * 1000.0 * i as f64 / 44_100.0).sin() as f32;
            assert!((v[0] - want).abs() < 0.01, "frame {i}: {} for {want}", v[0]);
            assert_eq!(v[1], -v[0]);
        }
    }

    /// What 44.1 kHz cannot hold must not fold back, and going up to 96 kHz
    /// must not add a mirror image of the tone.
    #[test]
    fn aliases_and_images_stay_low() {
        for hz in [22_300.0, 22_500.0, 23_000.0, 23_500.0, 23_900.0] {
            let got = level_db(&to(sine(hz), 44_100));
            assert!(got < -35.0, "{got} dB at {hz} Hz");
        }
        for hz in [5000.0, 10_000.0, 16_000.0] {
            let out = to(sine(hz), 96_000);
            // what is left when the tone itself is taken away
            let rest: Vec<[f32; 2]> = out
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let t = i as f64 / 96_000.0;
                    let want = (std::f64::consts::TAU * hz * t).sin() as f32;
                    [v[0] - want, 0.0]
                })
                .collect();
            let got = level_db(&rest);
            assert!(got < -35.0, "{got} dB beside {hz} Hz");
        }
    }
}
