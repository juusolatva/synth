//! Modes 2 to 5: a stereo pedal of each kind, each with its tone filter, so
//! that two can run while one fades into the other. Their sound is set in
//! `dsp::pedal::voicing`.

use dsp::pedal::{Pedal, PedalKind};

use super::Frame;
use super::shaper::{Corner, Tone};

/// One pedal in stereo.
#[derive(Debug)]
struct Channels {
    pedal: [Pedal; 2],
    tone: [Tone; 2],
}

impl Channels {
    fn new(kind: PedalKind, sr: f32) -> Self {
        Self {
            pedal: [Pedal::new(kind, sr), Pedal::new(kind, sr)],
            tone: [Tone::default(); 2],
        }
    }

    fn reset(&mut self) {
        for p in &mut self.pedal {
            p.reset();
        }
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
        [0, 1].map(|ch| {
            let out = channels.pedal[ch].process(f.x[ch], f.drive_db);
            let wet = channels.tone[ch].process(out.wet);
            f.blend(out.dry, wet)
        })
    }
}
