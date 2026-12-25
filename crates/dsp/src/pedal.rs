//! The pedals of the drive effect (PLAN.md 5.3): an overdrive, a distortion,
//! a fuzz and an octave fuzz. Each is a chain of filters and one or two
//! clippers, oversampled and antialiased, then a DC blocker. Filters, gains,
//! bias and gate follow the Drive ([`voicing`]).
//!
//! [`Pedal`] also returns the input taken through the same resampler, so that
//! a dry/wet mix does not comb because of it. The filters of the wet path
//! still shift its phase.

use crate::coeff::{limit, sanitize};
use crate::onepole::OnePoleLp;
use crate::oversample::{Decimator, Factor, Frame, Upsampler};

mod adaa;
mod chain;
mod shaper;
mod voicing;

use chain::Chain;

/// Inputs are limited to this, far beyond any signal, so that no filter can
/// overflow.
const MAX_INPUT: f32 = 1e6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PedalKind {
    Overdrive,
    Distortion,
    Fuzz,
    OctaveFuzz,
}

impl PedalKind {
    pub const ALL: [Self; 4] = [
        Self::Overdrive,
        Self::Distortion,
        Self::Fuzz,
        Self::OctaveFuzz,
    ];
}

/// One output sample: the input and the pedal, level with each other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PedalOut {
    pub dry: f32,
    pub wet: f32,
}

/// One channel of a pedal. Building one does not allocate.
#[derive(Debug, Clone)]
pub struct Pedal {
    ratio: usize,
    up: Upsampler,
    wet: Decimator,
    dry: Decimator,
    /// The last input sample at the high rate.
    last: f32,
    chain: Chain,
    /// Its state is what the DC blocker takes away.
    dc: OnePoleLp,
}

impl Pedal {
    #[must_use]
    pub fn new(kind: PedalKind, sample_rate: f32) -> Self {
        let factor = Factor::of(sample_rate);
        let ratio = factor.ratio();
        let mut dc = OnePoleLp::default();
        dc.set_cutoff(voicing::DC_HZ, sample_rate);
        Self {
            ratio,
            up: Upsampler::new(factor),
            wet: Decimator::new(factor),
            dry: Decimator::new(factor),
            last: 0.0,
            chain: Chain::new(kind, sample_rate * ratio as f32),
            dc,
        }
    }

    /// The next sample with the Drive at `drive_db`, which moves the filters
    /// and clippers within a control period of 32 samples. The first sample
    /// after a reset takes it at once. Anything that is not finite counts
    /// as 0.
    ///
    /// The dry output is the mean of neighbouring samples at the high rate,
    /// which is what the antialiasing does to a signal too small to be shaped.
    #[inline]
    pub fn process(&mut self, x: f32, drive_db: f32) -> PedalOut {
        let x = limit(sanitize(x), -MAX_INPUT, MAX_INPUT);
        self.chain.control(sanitize(drive_db));
        let high = self.up.process(x);
        let (mut dry, mut wet) = (Frame::default(), Frame::default());
        for ((&v, d), w) in high.iter().zip(&mut dry).zip(&mut wet).take(self.ratio) {
            *d = 0.5 * (v + self.last);
            self.last = v;
            *w = self.chain.process(v * voicing::INPUT_GAIN);
        }
        let low = self.wet.process(wet);
        PedalOut {
            dry: self.dry.process(dry),
            wet: low - self.dc.process(low),
        }
    }

    pub fn reset(&mut self) {
        self.up.reset();
        self.wet.reset();
        self.dry.reset();
        self.last = 0.0;
        self.chain.reset();
        self.dc.reset();
    }
}

#[cfg(test)]
mod tests;
