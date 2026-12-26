use std::f64::consts::{PI, TAU};

use super::*;

/// The same signal on both channels, which must stay the same.
fn mono([l, r]: Stereo) -> f32 {
    assert_eq!(l.to_bits(), r.to_bits());
    l
}

impl Upsampler {
    /// One channel.
    pub(crate) fn one(&mut self, x: f32) -> [f32; MAX_FACTOR] {
        self.process([x, x]).map(mono)
    }
}

impl Decimator {
    /// One channel.
    pub(crate) fn one(&mut self, v: [f32; MAX_FACTOR]) -> f32 {
        mono(self.process(v.map(|x| [x, x])))
    }
}

/// Input samples before the measured window, and in it.
const WARM: usize = 4096;
const WINDOW: usize = 4096;

/// The amplitude of the sine of `bin` cycles per `samples.len()`.
fn amplitude(samples: &[f32], bin: usize) -> f64 {
    let step = TAU * bin as f64 / samples.len() as f64;
    let (mut re, mut im) = (0.0, 0.0);
    for (i, &x) in samples.iter().enumerate() {
        let (s, c) = (step * i as f64).sin_cos();
        re += f64::from(x) * c;
        im += f64::from(x) * s;
    }
    2.0 * re.hypot(im) / samples.len() as f64
}

fn db(x: f64) -> f64 {
    20.0 * x.max(1e-30).log10()
}

/// A unit sine of `bin` cycles per window of [`WINDOW`] input samples, at the
/// input sample `t`.
fn sine(bin: usize, t: f64) -> f32 {
    (TAU * bin as f64 * t / WINDOW as f64).sin() as f32
}

/// The upsampled window of the sine of `bin`.
fn raised(factor: Factor, bin: usize) -> Vec<f32> {
    let mut up = Upsampler::new(factor);
    let mut out = Vec::new();
    for i in 0..WARM + WINDOW {
        let frame = up.one(sine(bin, i as f64));
        if i >= WARM {
            out.extend_from_slice(&frame[..factor.ratio()]);
        }
    }
    out
}

/// The decimated window of a sine of `bin` cycles per window at the high rate.
fn lowered(factor: Factor, bin: usize) -> Vec<f32> {
    let mut down = Decimator::new(factor);
    let l = factor.ratio();
    (0..WARM + WINDOW)
        .map(|i| {
            let mut frame = [0.0; MAX_FACTOR];
            for (j, x) in frame.iter_mut().take(l).enumerate() {
                *x = sine(bin, (i * l + j) as f64 / l as f64);
            }
            down.one(frame)
        })
        .skip(WARM)
        .collect()
}

/// Bins of the input window up to 0.41 of the sample rate (18 kHz at 44.1 kHz).
const PASSBAND: [usize; 6] = [3, 401, 911, 1301, 1531, 1671];

#[test]
fn halfband_passband_is_flat_both_ways() {
    for factor in [Factor::X2, Factor::X4] {
        for bin in PASSBAND {
            let up = db(amplitude(&raised(factor, bin), bin));
            assert!(up.abs() < 0.001, "up {factor:?} {bin}: {up} dB");
            let down = db(amplitude(&lowered(factor, bin), bin));
            assert!(down.abs() < 0.001, "down {factor:?} {bin}: {down} dB");
        }
    }
}

#[test]
fn halfband_stops_the_images_of_upsampling() {
    for factor in [Factor::X2, Factor::X4] {
        for bin in PASSBAND {
            let high = raised(factor, bin);
            // Every other frequency of the high rate is an image: k windows of
            // the input rate, plus or minus the input.
            let images = (1..=factor.ratio() / 2)
                .flat_map(|k| [k * WINDOW - bin, k * WINDOW + bin])
                .filter(|&image| image < high.len() / 2);
            for image in images {
                let level = db(amplitude(&high, image));
                assert!(level < -90.0, "{factor:?} {bin} {image}: {level} dB");
            }
        }
    }
}

#[test]
fn halfband_stops_what_would_fold_when_decimating() {
    for factor in [Factor::X2, Factor::X4] {
        // From 0.55 of the low rate, where the first stage stops, to the top
        // of the high rate.
        let top = factor.ratio() * WINDOW / 2;
        for bin in (WINDOW * 55 / 100 + 1..top).step_by(197) {
            let out = lowered(factor, bin);
            let rms =
                (out.iter().map(|&y| f64::from(y).powi(2)).sum::<f64>() / WINDOW as f64).sqrt();
            let level = db(rms * std::f64::consts::SQRT_2);
            assert!(level < -90.0, "{factor:?} {bin}: {level} dB");
        }
    }
}

/// The elliptic two-path allpass design (Valenzuela and Constantinides, as in
/// de Soras' HIIR): `n` coefficients for a transition band `tbw`, a fraction of
/// the higher rate centred on a quarter of it.
fn design(n: usize, tbw: f64) -> Vec<f64> {
    let k = ((1.0 - tbw * 2.0) * PI / 4.0).tan().powi(2);
    let root = (1.0 - k * k).powf(0.25);
    let e = 0.5 * (1.0 - root) / (1.0 + root);
    let e4 = e.powi(4);
    let q = e * (1.0 + e4 * (2.0 + e4 * (15.0 + 150.0 * e4)));
    let order = (2 * n + 1) as f64;
    (1..=n)
        .map(|c| {
            let angle = c as f64 * PI / order;
            // Both theta series converge within a few terms.
            let num: f64 = (0..8)
                .map(|i| {
                    let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
                    sign * q.powi(i * (i + 1)) * (f64::from(2 * i + 1) * angle).sin()
                })
                .sum();
            let den: f64 = (1..8)
                .map(|i| {
                    let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
                    sign * q.powi(i * i) * (f64::from(2 * i) * angle).cos()
                })
                .sum();
            let ww = (num * q.powf(0.25) / (den + 0.5)).powi(2);
            let x = ((1.0 - ww * k) * (1.0 - ww / k)).sqrt() / (1.0 + ww);
            (1.0 - x) / (1.0 + x)
        })
        .collect()
}

#[test]
fn halfband_coefficients_are_those_of_the_design() {
    for (literals, tbw) in [(&FIRST[..], 0.05), (&SECOND[..], 0.25)] {
        let made = design(literals.len(), tbw);
        for (&literal, &made) in literals.iter().zip(&made) {
            let off = (f64::from(literal) - made).abs();
            assert!(off < 1e-7, "{literal} against {made}");
        }
    }
}

#[test]
fn factor_follows_the_sample_rate() {
    let ratios = [
        (44_100.0, 4),
        (48_000.0, 4),
        (50_000.0, 4),
        (88_200.0, 2),
        (96_000.0, 2),
        (100_000.0, 2),
        (176_400.0, 1),
        (192_000.0, 1),
    ];
    for (rate, ratio) in ratios {
        assert_eq!(Factor::of(rate).ratio(), ratio, "{rate}");
    }
}

#[test]
fn reset_and_silence_give_exact_zero() {
    let mut up = Upsampler::new(Factor::X4);
    let mut down = Decimator::new(Factor::X4);
    for i in 0..100 {
        down.one(up.one(sine(401, f64::from(i))));
    }
    up.reset();
    down.reset();
    assert_eq!(down.one(up.one(0.0)), 0.0);
    // Without a reset the tail decays to an exact 0, never a subnormal.
    down.one(up.one(1.0));
    let mut last = 1.0;
    for _ in 0..4096 {
        last = down.one(up.one(0.0));
        assert!(!last.is_subnormal());
    }
    assert_eq!(last, 0.0);
}
