//! The pedal voicings of the drive effect (PLAN.md 5.3): an overdrive, a
//! distortion and a fuzz, each a high-pass, an oversampled and antialiased
//! shaper, a low-pass and a DC blocker.
//!
//! [`Pedal`] also returns the input taken through the same resampler, so that
//! a dry/wet mix does not comb because of it. The filters of the wet path
//! still shift its phase.

use crate::biquad::{Band, Biquad, BiquadCoeffs, BiquadKind};
use crate::coeff::{limit, sanitize};
use crate::onepole::OnePoleLp;
use crate::oversample::{Decimator, Factor, Frame, Upsampler};

mod adaa;
mod shaper;
pub mod voicing;

use adaa::Adaa;
use voicing::{PostFilter, Voicing};

/// Inputs are limited to this, far beyond any signal, so that no filter can
/// overflow.
const MAX_INPUT: f32 = 1e6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PedalKind {
    Overdrive,
    Distortion,
    Fuzz,
}

impl PedalKind {
    pub const ALL: [Self; 3] = [Self::Overdrive, Self::Distortion, Self::Fuzz];

    #[must_use]
    pub fn voicing(self) -> Voicing {
        match self {
            Self::Overdrive => voicing::OVERDRIVE,
            Self::Distortion => voicing::DISTORTION,
            Self::Fuzz => voicing::FUZZ,
        }
    }
}

/// One output sample: the input and the pedal, level with each other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PedalOut {
    pub dry: f32,
    pub wet: f32,
}

/// The resampler around the antialiased shaper.
#[derive(Debug, Clone)]
struct Stage {
    kind: PedalKind,
    ratio: usize,
    up: Upsampler,
    wet: Decimator,
    dry: Decimator,
    adaa: Adaa,
    /// The last input sample at the high rate.
    last: f32,
}

impl Stage {
    fn new(kind: PedalKind, factor: Factor) -> Self {
        Self {
            kind,
            ratio: factor.ratio(),
            up: Upsampler::new(factor),
            wet: Decimator::new(factor),
            dry: Decimator::new(factor),
            adaa: Adaa::default(),
            last: 0.0,
        }
    }

    /// `drive` turns a sample at the high rate into the shaper's input. The
    /// dry output is the mean of neighbouring samples, which is what the
    /// antialiasing does to a signal too small to be shaped.
    #[inline]
    fn process(&mut self, x: f32, mut drive: impl FnMut(f32) -> f64) -> PedalOut {
        let high = self.up.process(x);
        let (mut dry, mut wet) = (Frame::default(), Frame::default());
        for ((&v, d), w) in high.iter().zip(&mut dry).zip(&mut wet).take(self.ratio) {
            *d = 0.5 * (v + self.last);
            self.last = v;
            *w = self.adaa.process(drive(v), self.kind);
        }
        PedalOut {
            dry: self.dry.process(dry),
            wet: self.wet.process(wet),
        }
    }

    fn reset(&mut self) {
        self.up.reset();
        self.wet.reset();
        self.dry.reset();
        self.adaa.reset();
        self.last = 0.0;
    }
}

#[derive(Debug, Clone)]
enum Post {
    OnePole(OnePoleLp),
    Biquad(Biquad),
}

impl Post {
    fn new(filter: PostFilter, sample_rate: f32) -> Self {
        match filter {
            PostFilter::OnePole { hz } => {
                let mut lp = OnePoleLp::default();
                lp.set_cutoff(hz, sample_rate);
                Self::OnePole(lp)
            }
            PostFilter::Biquad { hz, q } => {
                let band = Band {
                    sample_rate,
                    freq_hz: hz,
                    q,
                };
                let coeffs = BiquadCoeffs::design(BiquadKind::LowPass, band);
                Self::Biquad(Biquad::new(coeffs))
            }
        }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        match self {
            Self::OnePole(lp) => lp.process(x),
            Self::Biquad(biquad) => biquad.process(x),
        }
    }

    fn reset(&mut self) {
        match self {
            Self::OnePole(lp) => lp.reset(),
            Self::Biquad(biquad) => biquad.reset(),
        }
    }
}

/// One channel of a pedal. Building one does not allocate.
#[derive(Debug, Clone)]
pub struct Pedal {
    voicing: Voicing,
    /// Its state is what the high-pass takes away; it runs at the high rate.
    pre: OnePoleLp,
    stage: Stage,
    post: Post,
    dc: OnePoleLp,
}

impl Pedal {
    #[must_use]
    pub fn new(kind: PedalKind, sample_rate: f32) -> Self {
        let voicing = kind.voicing();
        let factor = Factor::of(sample_rate);
        let mut pre = OnePoleLp::default();
        pre.set_cutoff(voicing.pre_hp_hz, sample_rate * factor.ratio() as f32);
        let mut dc = OnePoleLp::default();
        dc.set_cutoff(voicing.dc_hz, sample_rate);
        Self {
            voicing,
            pre,
            stage: Stage::new(kind, factor),
            post: Post::new(voicing.post, sample_rate),
            dc,
        }
    }

    /// The next sample, with `drive_gain` (a factor, not dB) on top of the
    /// voicing's own. A non-finite input or gain counts as 0.
    #[inline]
    pub fn process(&mut self, x: f32, drive_gain: f32) -> PedalOut {
        let x = limit(sanitize(x), -MAX_INPUT, MAX_INPUT);
        let gain = f64::from(sanitize(drive_gain)) * f64::from(self.voicing.gain);
        let (pre, bleed) = (&mut self.pre, self.voicing.bleed);
        let out = self
            .stage
            .process(x, |v| gain * f64::from(v - pre.process(v) + bleed * v));
        let low = self.post.process(out.wet);
        let wet = (low - self.dc.process(low)) * self.voicing.trim;
        PedalOut { dry: out.dry, wet }
    }

    pub fn reset(&mut self) {
        self.pre.reset();
        self.stage.reset();
        self.post.reset();
        self.dc.reset();
    }
}

#[cfg(test)]
mod tests;
