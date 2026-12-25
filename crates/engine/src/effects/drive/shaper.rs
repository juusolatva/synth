//! Modes 0 and 1: tanh and hard clip at the sample rate, with their own 5 ms
//! crossfade, and the tone filter after them.

use dsp::onepole::OnePoleLp;
use dsp::shaper::{Shape, shape};

use super::switch::Mode;
use super::{FADE_S, Frame, TONE_OFF_HZ};

/// Where the tone low-pass stands, at a sample rate.
#[derive(Debug, Clone, Copy)]
pub(super) struct Corner {
    pub(super) hz: f32,
    pub(super) sr: f32,
}

/// Crossfade weight of the hard-clip shaper: 0 is tanh, 1 is hard clip,
/// moving linearly so a reversal mid-fade stays continuous.
#[derive(Debug, Clone, Copy)]
struct ModeFade {
    weight: f32,
    target: f32,
    step: f32,
}

impl ModeFade {
    fn new(sr: f32) -> Self {
        Self {
            weight: 0.0,
            target: 0.0,
            step: 1.0 / (FADE_S * sr).max(1.0),
        }
    }

    fn advance(&mut self) -> f32 {
        let d = self.target - self.weight;
        self.weight += d.clamp(-self.step, self.step);
        self.weight
    }
}

/// The tone low-pass of one channel, skipped bit-exactly when open, but its
/// state keeps following the signal.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Tone {
    lp: OnePoleLp,
    open: bool,
}

impl Tone {
    pub(super) fn set(&mut self, corner: Corner) {
        self.open = corner.hz >= TONE_OFF_HZ;
        self.lp.set_cutoff(corner.hz, corner.sr);
    }

    #[inline]
    pub(super) fn process(&mut self, y: f32) -> f32 {
        if self.open {
            self.lp.track(y);
            y
        } else {
            self.lp.process(y)
        }
    }

    pub(super) fn reset(&mut self) {
        self.lp.reset();
    }
}

#[derive(Debug)]
pub(super) struct Shaper {
    fade: ModeFade,
    tone: [Tone; 2],
}

impl Shaper {
    pub(super) fn new(sr: f32) -> Self {
        Self {
            fade: ModeFade::new(sr),
            tone: [Tone::default(); 2],
        }
    }

    pub(super) fn prepare(&mut self, sr: f32) {
        self.fade.step = 1.0 / (FADE_S * sr).max(1.0);
    }

    pub(super) fn set_tone(&mut self, corner: Corner) {
        for t in &mut self.tone {
            t.set(corner);
        }
    }

    /// Glides to `mode`, 0 or 1.
    #[inline]
    pub(super) fn aim(&mut self, mode: Mode) {
        self.fade.target = mode.0;
    }

    /// Takes `mode` at once. A pedal's number leaves the shaper as it is: it
    /// takes its own mode again when it is next faded in.
    pub(super) fn snap(&mut self, mode: Mode) {
        if mode.0 <= 1.0 {
            self.fade.target = mode.0;
        }
        self.fade.weight = self.fade.target;
    }

    /// Starts again at `mode`, 0 or 1, to be faded in.
    pub(super) fn restart(&mut self, mode: Mode) {
        self.snap(mode);
        self.reset();
    }

    pub(super) fn reset(&mut self) {
        for t in &mut self.tone {
            t.reset();
        }
    }

    /// The shaped sample, blending the two shapers while a mode fade runs.
    #[inline]
    fn shaped(x: f32, drive_db: f32, weight: f32) -> f32 {
        if weight <= 0.0 {
            shape(x, drive_db, Shape::Tanh)
        } else if weight >= 1.0 {
            shape(x, drive_db, Shape::HardClip)
        } else {
            shape(x, drive_db, Shape::Tanh) * (1.0 - weight)
                + shape(x, drive_db, Shape::HardClip) * weight
        }
    }

    #[inline]
    pub(super) fn process(&mut self, f: &Frame) -> [f32; 2] {
        let weight = self.fade.advance();
        [0, 1].map(|ch| {
            let x = f.x[ch];
            let y = self.tone[ch].process(Self::shaped(x, f.drive_db, weight));
            f.blend(x, y)
        })
    }
}
