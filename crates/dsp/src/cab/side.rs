//! One side of the cabinet's crossfade: an amp, if any, into a speaker.

use super::CONTROL;
use super::bank::{Bank, Spec};
use super::voicing::Knobs;
use crate::pedal::{Amp, AmpKind};

/// What a side is faded in to play.
#[derive(Debug, Clone, Copy)]
pub(super) struct Next {
    pub amp: Option<AmpKind>,
    pub spec: Spec,
    pub knobs: Knobs,
}

#[derive(Debug, Clone)]
pub(super) struct Side {
    amp: Option<Amp>,
    pub bank: Bank,
}

impl Side {
    /// Passes the input through until the bank is configured.
    pub fn new() -> Self {
        Self {
            amp: None,
            bank: Bank::new(),
        }
    }

    pub fn amp_kind(&self) -> Option<AmpKind> {
        self.amp.as_ref().map(Amp::kind)
    }

    /// Takes the amp, at rest.
    pub fn set_amp(&mut self, kind: Option<AmpKind>, sample_rate: f32) {
        self.amp = kind.map(|k| Amp::new(k, sample_rate));
    }

    /// Makes this side ready to be faded in from `live`: an amp that stays the
    /// same carries on where `live` has it, a new one starts at rest, and so
    /// does the speaker.
    pub fn follow(&mut self, live: &Self, next: Next) {
        if live.amp_kind() == next.amp {
            self.amp.clone_from(&live.amp);
        } else {
            self.set_amp(next.amp, next.spec.sample_rate);
        }
        self.bank.reset();
        self.bank.configure(next.spec, next.knobs);
    }

    /// The next wet frame; `pos` is the write position of the speaker's rings.
    #[inline]
    pub fn frame(&mut self, x: [f32; 2], pos: usize) -> [f32; 2] {
        let x = match &mut self.amp {
            Some(amp) => amp.process(x),
            None => x,
        };
        self.bank.frame(x, pos)
    }

    /// As [`Side::frame`] for at most [`CONTROL`] samples in place, while the speaker's
    /// filters are not moving.
    pub fn run(&mut self, [left, right]: [&mut [f32]; 2], pos: usize) {
        if let Some(amp) = &mut self.amp {
            let mut run = [[0.0; 2]; CONTROL];
            let run = &mut run[..left.len()];
            for ((x, l), r) in run.iter_mut().zip(&*left).zip(&*right) {
                *x = [*l, *r];
            }
            amp.process_run(run);
            for ((x, l), r) in run.iter().zip(&mut *left).zip(&mut *right) {
                [*l, *r] = *x;
            }
        }
        self.bank.run([left, right], pos);
    }
}
