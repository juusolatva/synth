//! Which of the two kinds of source sounds, and the crossfade from the one
//! before it.

use dsp::pedal::PedalKind;

use super::FADE_S;

/// The value of the `mode` parameter, a whole number in its range.
#[derive(Debug, Clone, Copy)]
pub(super) struct Mode(pub(super) f32);

/// What makes the wet signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    /// Tanh and hard clip, modes 0 and 1.
    Shaper,
    Pedal(PedalKind),
}

impl Source {
    pub(super) fn of(mode: Mode) -> Self {
        match mode.0 as u8 {
            2 => Self::Pedal(PedalKind::Overdrive),
            3 => Self::Pedal(PedalKind::Distortion),
            4 => Self::Pedal(PedalKind::Fuzz),
            5 => Self::Pedal(PedalKind::OctaveFuzz),
            _ => Self::Shaper,
        }
    }
}

/// A linear crossfade from one source to another, counted in frames so that
/// it takes the same number every time.
#[derive(Debug, Clone, Copy)]
pub(super) struct Switch {
    current: Source,
    previous: Source,
    /// Frames of the fade done; `length` when none runs.
    done: u32,
    length: u32,
}

impl Switch {
    pub(super) fn new(sr: f32) -> Self {
        let mut switch = Self {
            current: Source::Shaper,
            previous: Source::Shaper,
            done: 0,
            length: 0,
        };
        switch.prepare(sr);
        switch
    }

    /// The length of the fade at `sr`; a fade that runs is dropped.
    pub(super) fn prepare(&mut self, sr: f32) {
        self.length = (FADE_S * sr).round().max(1.0) as u32;
        self.done = self.length;
    }

    pub(super) fn current(&self) -> Source {
        self.current
    }

    /// The source that fades out.
    pub(super) fn previous(&self) -> Source {
        self.previous
    }

    pub(super) fn running(&self) -> bool {
        self.done < self.length
    }

    pub(super) fn start(&mut self, to: Source) {
        self.previous = self.current;
        self.current = to;
        self.done = 0;
    }

    /// The weight of the current source for the next frame of a running fade.
    #[inline]
    pub(super) fn advance(&mut self) -> f32 {
        self.done += 1;
        self.done as f32 / self.length as f32
    }

    pub(super) fn snap(&mut self, to: Source) {
        self.current = to;
        self.previous = to;
        self.done = self.length;
    }
}
