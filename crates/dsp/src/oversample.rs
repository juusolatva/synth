//! 2x and 4x resampling around a nonlinearity (PLAN.md 5.3): polyphase IIR
//! half-bands, each the sum of two chains of first-order allpasses.
//!
//! The filters do not have linear phase and add a few samples of delay at low
//! frequencies (more near the top of the band), which is not reported as
//! latency. The coefficients are in units of the sample rate they run at, so
//! one table serves every rate.

use crate::coeff::flush;

/// The most samples per input sample.
pub const MAX_FACTOR: usize = 4;

/// A sample of the left and of the right channel.
pub type Stereo = [f32; 2];

/// One input sample at the higher rate. Only the first [`Factor::ratio`]
/// entries are used and the rest are 0.
pub type Frame = [Stereo; MAX_FACTOR];

const SILENT: Stereo = [0.0; 2];

/// Between the sample rate and twice it: an elliptic half-band of 8 sections
/// with a transition band of 0.05 of the higher rate, so it passes up to 0.45
/// of the sample rate and stops by 106 dB from 0.55 of it.
const FIRST: [f32; 8] = [
    0.035_832_79,
    0.134_090_14,
    0.272_040_13,
    0.424_324_87,
    0.572_057_2,
    0.706_292_15,
    0.827_124_8,
    0.941_503_1,
];

/// Between twice and four times: 4 sections with a transition band of 0.25,
/// enough because the signal is already far from the edge; 116 dB.
const SECOND: [f32; 4] = [0.042_454_71, 0.170_739_84, 0.393_319_9, 0.745_713_6];

/// How many samples the nonlinearity runs per input sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Factor {
    X1,
    X2,
    X4,
}

impl Factor {
    /// 4x up to 50 kHz, 2x up to 100 kHz and none above.
    #[must_use]
    pub fn of(sample_rate: f32) -> Self {
        if sample_rate <= 50_000.0 {
            Self::X4
        } else if sample_rate <= 100_000.0 {
            Self::X2
        } else {
            Self::X1
        }
    }

    #[must_use]
    pub fn ratio(self) -> usize {
        match self {
            Self::X1 => 1,
            Self::X2 => 2,
            Self::X4 => 4,
        }
    }
}

/// Two paths of a half-band for two channels, computed side by side: the even
/// path of left and right, then the odd path of left and right.
type Lanes = [f32; 4];

/// `y = a (x - y1) + x1` on every lane, at the lower rate of its half-band.
#[derive(Debug, Clone, Copy, Default)]
struct Allpass {
    a: Lanes,
    x1: Lanes,
    y1: Lanes,
}

impl Allpass {
    #[inline]
    fn process(&mut self, x: Lanes) -> Lanes {
        let mut y = [0.0; 4];
        for (i, y) in y.iter_mut().enumerate() {
            *y = flush(self.a[i] * (x[i] - self.y1[i]) + self.x1[i]);
        }
        self.x1 = x;
        self.y1 = y;
        y
    }
}

/// A stereo half-band of `2 N` sections: the even-numbered coefficients make
/// one path and the odd-numbered the other. It runs one way, up or down.
#[derive(Debug, Clone, Copy)]
struct HalfBand<const N: usize> {
    sections: [Allpass; N],
}

impl<const N: usize> HalfBand<N> {
    fn new(coeffs: &[f32]) -> Self {
        Self {
            sections: std::array::from_fn(|i| {
                let (even, odd) = (coeffs[2 * i], coeffs[2 * i + 1]);
                Allpass {
                    a: [even, even, odd, odd],
                    ..Allpass::default()
                }
            }),
        }
    }

    #[inline]
    fn run(&mut self, x: Lanes) -> Lanes {
        self.sections.iter_mut().fold(x, |v, s| s.process(v))
    }

    /// Two samples at twice the rate of `x`.
    #[inline]
    fn up(&mut self, [l, r]: Stereo) -> [Stereo; 2] {
        let [el, er, ol, or] = self.run([l, r, l, r]);
        [[el, er], [ol, or]]
    }

    /// One sample at half the rate of `v`.
    #[inline]
    fn down(&mut self, [first, second]: [Stereo; 2]) -> Stereo {
        let [el, er, ol, or] = self.run([second[0], second[1], first[0], first[1]]);
        [0.5 * (el + ol), 0.5 * (er + or)]
    }

    fn reset(&mut self) {
        for section in &mut self.sections {
            section.x1 = [0.0; 4];
            section.y1 = [0.0; 4];
        }
    }
}

/// Raises the rate by a [`Factor`], in stereo; the input must be finite.
#[derive(Debug, Clone)]
pub struct Upsampler {
    factor: Factor,
    first: HalfBand<4>,
    second: HalfBand<2>,
}

impl Upsampler {
    #[must_use]
    pub fn new(factor: Factor) -> Self {
        Self {
            factor,
            first: HalfBand::new(&FIRST),
            second: HalfBand::new(&SECOND),
        }
    }

    #[inline]
    pub fn process(&mut self, x: Stereo) -> Frame {
        match self.factor {
            Factor::X1 => [x, SILENT, SILENT, SILENT],
            Factor::X2 => {
                let [a, b] = self.first.up(x);
                [a, b, SILENT, SILENT]
            }
            Factor::X4 => {
                let [a, b] = self.first.up(x);
                let [c, d] = self.second.up(a);
                let [e, f] = self.second.up(b);
                [c, d, e, f]
            }
        }
    }

    pub fn reset(&mut self) {
        self.first.reset();
        self.second.reset();
    }
}

/// Lowers the rate by a [`Factor`], in stereo; the input must be finite.
#[derive(Debug, Clone)]
pub struct Decimator {
    factor: Factor,
    first: HalfBand<4>,
    second: HalfBand<2>,
}

impl Decimator {
    #[must_use]
    pub fn new(factor: Factor) -> Self {
        Self {
            factor,
            first: HalfBand::new(&FIRST),
            second: HalfBand::new(&SECOND),
        }
    }

    #[inline]
    pub fn process(&mut self, v: Frame) -> Stereo {
        match self.factor {
            Factor::X1 => v[0],
            Factor::X2 => self.first.down([v[0], v[1]]),
            Factor::X4 => {
                let a = self.second.down([v[0], v[1]]);
                let b = self.second.down([v[2], v[3]]);
                self.first.down([a, b])
            }
        }
    }

    pub fn reset(&mut self) {
        self.first.reset();
        self.second.reset();
    }
}

#[cfg(test)]
mod tests;
