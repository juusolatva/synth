//! The pedals of the drive effect (PLAN.md 5.3): an overdrive, a distortion,
//! a fuzz and an octave fuzz. Each is a chain of filters and one or two
//! clippers, oversampled and antialiased, then a DC blocker. Filters, gains,
//! bias and gate follow the Drive ([`voicing`]).
//!
//! [`Pedal`] also returns the input taken through the same resampler, so that
//! a dry/wet mix does not comb because of it. The filters of the wet path
//! still shift its phase.
//!
//! The amps of the cabinet effect ([`Amp`]) are chains of the same kind,
//! between the same resamplers, with no knob of their own.

use crate::coeff::{limit, sanitize};
use crate::onepole::OnePoleLp;
use crate::oversample::{Decimator, Factor, Frame, Stereo, Upsampler};

mod adaa;
mod amp;
mod chain;
mod shaper;
mod voicing;

pub use amp::{Amp, AmpKind};
use chain::Chain;
use voicing::Voice;

/// The most samples [`Pedal::process_run`] takes.
pub const MAX_RUN: usize = chain::CONTROL as usize;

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

/// One output sample of each channel: the input and the pedal, level with each other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PedalOut {
    pub dry: Stereo,
    pub wet: Stereo,
}

/// The resamplers round a chain, and the DC blocker after it: the wet path of
/// a pedal and of an amp, in stereo.
#[derive(Debug, Clone)]
struct Path {
    ratio: usize,
    up: Upsampler,
    down: Decimator,
    chain: Chain,
    /// Its state is what the DC blocker takes away.
    dc: [OnePoleLp; 2],
}

impl Path {
    fn new(voice: Voice, sample_rate: f32) -> Self {
        let factor = Factor::of(sample_rate);
        let ratio = factor.ratio();
        let mut dc = OnePoleLp::default();
        dc.set_cutoff(voicing::DC_HZ, sample_rate);
        Self {
            ratio,
            up: Upsampler::new(factor),
            down: Decimator::new(factor),
            chain: Chain::new(voice, sample_rate * ratio as f32),
            dc: [dc; 2],
        }
    }

    /// One input sample at the high rate. Anything that is not finite counts
    /// as 0.
    #[inline]
    fn raise(&mut self, x: Stereo) -> Frame {
        self.up
            .process(x.map(|x| limit(sanitize(x), -MAX_INPUT, MAX_INPUT)))
    }

    /// The chain's output for those samples, back at the sample rate.
    #[inline]
    fn shape(&mut self, high: Frame) -> Stereo {
        let mut wet = high.map(|v| v.map(|v| v * voicing::INPUT_GAIN));
        self.chain.process(&mut wet[..self.ratio]);
        self.lower(wet)
    }

    /// Back at the sample rate, without the DC.
    #[inline]
    fn lower(&mut self, wet: Frame) -> Stereo {
        let low = self.down.process(wet);
        [0, 1].map(|ch| low[ch] - self.dc[ch].process(low[ch]))
    }

    /// [`Path::raise`] for each of `x`, the high-rate samples without gaps.
    fn raise_run(&mut self, x: &[Stereo], high: &mut [Stereo]) {
        for (&x, high) in x.iter().zip(high.chunks_exact_mut(self.ratio)) {
            high.copy_from_slice(&self.raise(x)[..self.ratio]);
        }
    }

    /// [`Path::shape`] for each of `out`, through a steady chain.
    fn shape_run(&mut self, high: &mut [Stereo], out: &mut [Stereo]) {
        for v in &mut *high {
            *v = v.map(|v| v * voicing::INPUT_GAIN);
        }
        self.chain.process_long(high);
        self.chain.skip_control(out.len());
        for (out, high) in out.iter_mut().zip(high.chunks_exact(self.ratio)) {
            *out = self.lower(frame_of(high));
        }
    }

    fn reset(&mut self) {
        self.up.reset();
        self.down.reset();
        self.chain.reset();
        self.dc.iter_mut().for_each(OnePoleLp::reset);
    }
}

/// At most [`crate::oversample::MAX_FACTOR`] samples as a [`Frame`].
#[inline]
fn frame_of(samples: &[Stereo]) -> Frame {
    let mut frame = Frame::default();
    frame[..samples.len()].copy_from_slice(samples);
    frame
}

/// A stereo pedal. Building one does not allocate.
#[derive(Debug, Clone)]
pub struct Pedal {
    path: Path,
    dry: Decimator,
    /// The last input sample at the high rate.
    last: Stereo,
}

impl Pedal {
    #[must_use]
    pub fn new(kind: PedalKind, sample_rate: f32) -> Self {
        Self {
            path: Path::new(Voice::Pedal(kind), sample_rate),
            dry: Decimator::new(Factor::of(sample_rate)),
            last: [0.0; 2],
        }
    }

    /// The next sample of each channel with the Drive at `drive_db`, which moves the filters
    /// and clippers within a control period of 32 samples. The first sample
    /// after a reset takes it at once. Anything that is not finite counts
    /// as 0.
    ///
    /// The dry output is the mean of neighbouring samples at the high rate,
    /// which is what the antialiasing does to a signal too small to be shaped.
    #[inline]
    pub fn process(&mut self, x: Stereo, drive_db: f32) -> PedalOut {
        self.path.chain.control(sanitize(drive_db));
        let high = self.path.raise(x);
        let dry = self.dry(&high[..self.path.ratio]);
        let wet = self.path.shape(high);
        PedalOut { dry, wet }
    }

    /// The dry output for the high-rate samples of one input sample.
    #[inline]
    fn dry(&mut self, high: &[Stereo]) -> Stereo {
        let mut dry = Frame::default();
        for (&v, d) in high.iter().zip(&mut dry) {
            *d = [0, 1].map(|ch| 0.5 * (v[ch] + self.last[ch]));
            self.last = v;
        }
        self.dry.process(dry)
    }

    /// [`Pedal::process`] for up to [`MAX_RUN`] samples with the Drive standing
    /// still, the same bit for bit and faster once the pedal has settled there.
    /// `dry` is the input at first and `wet` is only written; they must be
    /// equally long.
    pub fn process_run(&mut self, dry: &mut [Stereo], wet: &mut [Stereo], drive_db: f32) {
        if !self.path.chain.is_steady(sanitize(drive_db)) {
            for (dry, wet) in dry.iter_mut().zip(wet) {
                let out = self.process(*dry, drive_db);
                (*dry, *wet) = (out.dry, out.wet);
            }
            return;
        }
        let ratio = self.path.ratio;
        let mut high = [[0.0; 2]; chain::LONGEST];
        let high = &mut high[..dry.len() * ratio];
        self.path.raise_run(dry, high);
        for (dry, high) in dry.iter_mut().zip(high.chunks_exact(ratio)) {
            *dry = self.dry(high);
        }
        self.path.shape_run(high, wet);
    }

    pub fn reset(&mut self) {
        self.path.reset();
        self.dry.reset();
        self.last = [0.0; 2];
    }
}

#[cfg(test)]
mod tests;
