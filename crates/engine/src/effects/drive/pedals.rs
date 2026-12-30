//! Modes 2 to 5: a stereo pedal of each kind, each with its tone filter, so
//! that two can run while one fades into the other. Their sound is set in
//! `dsp::pedal::voicing`.

use std::ops::Range;

use dsp::StereoBuf;
use dsp::coeff::sanitize;
use dsp::pedal::{MAX_RUN, Pedal, PedalKind};

use super::Frame;
use super::shaper::{Corner, Tone};

/// One pedal in stereo.
#[derive(Debug)]
struct Channels {
    pedal: Pedal,
    tone: [Tone; 2],
}

impl Channels {
    fn new(kind: PedalKind, sr: f32) -> Self {
        Self {
            pedal: Pedal::new(kind, sr),
            tone: [Tone::default(); 2],
        }
    }

    fn reset(&mut self) {
        self.pedal.reset();
        for t in &mut self.tone {
            t.reset();
        }
    }
}

/// Every pedal, built beforehand: a mode change allocates nothing.
#[derive(Debug)]
pub(super) struct Pedals {
    /// In the order of [`PedalKind::ALL`].
    all: [Channels; 4],
}

impl Pedals {
    pub(super) fn new(sr: f32) -> Self {
        Self {
            all: PedalKind::ALL.map(|kind| Channels::new(kind, sr)),
        }
    }

    /// The pedals for another sample rate; the tone is to be set again.
    pub(super) fn prepare(&mut self, sr: f32) {
        self.all = PedalKind::ALL.map(|kind| Channels::new(kind, sr));
    }

    pub(super) fn set_tone(&mut self, corner: Corner) {
        for channels in &mut self.all {
            for t in &mut channels.tone {
                t.set(corner);
            }
        }
    }

    fn channels(&mut self, kind: PedalKind) -> &mut Channels {
        let [overdrive, distortion, fuzz, octave] = &mut self.all;
        match kind {
            PedalKind::Overdrive => overdrive,
            PedalKind::Distortion => distortion,
            PedalKind::Fuzz => fuzz,
            PedalKind::OctaveFuzz => octave,
        }
    }

    /// Puts the pedal of `kind` at rest, to be faded in.
    pub(super) fn restart(&mut self, kind: PedalKind) {
        self.channels(kind).reset();
    }

    pub(super) fn reset(&mut self) {
        for channels in &mut self.all {
            channels.reset();
        }
    }

    #[inline]
    pub(super) fn process(&mut self, kind: PedalKind, f: &Frame) -> [f32; 2] {
        let channels = self.channels(kind);
        let out = channels.pedal.process(f.x, f.drive_db);
        [0, 1].map(|ch| {
            let wet = channels.tone[ch].process(out.wet[ch]);
            f.blend(out.dry[ch], wet)
        })
    }

    /// [`Pedals::process`] for the frames `range` of `buf`, all at the settings
    /// of `f`, whose own sample is not looked at.
    pub(super) fn process_run(
        &mut self,
        kind: PedalKind,
        f: &Frame,
        (buf, range): (&mut StereoBuf, Range<usize>),
    ) {
        let channels = self.channels(kind);
        let (left, right) = (&mut buf.l[range.clone()], &mut buf.r[range]);
        for (left, right) in left.chunks_mut(MAX_RUN).zip(right.chunks_mut(MAX_RUN)) {
            let (mut dry, mut wet) = ([[0.0; 2]; MAX_RUN], [[0.0; 2]; MAX_RUN]);
            let (dry, wet) = (&mut dry[..left.len()], &mut wet[..left.len()]);
            for ((x, l), r) in dry.iter_mut().zip(&*left).zip(&*right) {
                *x = [sanitize(*l), sanitize(*r)];
            }
            channels.pedal.process_run(dry, wet, f.drive_db);
            for (i, (l, r)) in left.iter_mut().zip(right).enumerate() {
                let [tone_l, tone_r] = &mut channels.tone;
                *l = f.blend(dry[i][0], tone_l.process(wet[i][0]));
                *r = f.blend(dry[i][1], tone_r.process(wet[i][1]));
            }
        }
    }
}
